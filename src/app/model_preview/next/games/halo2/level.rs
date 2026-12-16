//! Halo 2's level drawables on the wgpu renderer (package LV-2): the
//! structure's and the level models' vertices, and one material per
//! resolved level pass (`h2::shader::level_resolve`) whose values come from
//! the level view, not from a GL preview frame.
//!
//! - **Vertices** ([`h2_level_layout`], [`H2_LEVEL_STRIDE`] bytes): the object
//!   preview's skinned vertex (so every written-out dx9 stage reads it as the
//!   object frame's passes do), then the world lightmap stages' three:
//!   `secondary texcoord` (the lightmap UV, TEXCOORD1), the `incident
//!   radiosity` direction (TEXCOORD2; its length is the "accuracy", 1-h2-level
//!   §3.5) and a per-vertex bucket's colour (COLOR0). Every vertex is bound to
//!   node 0 with weight 1: node 0 is the draw's placement.
//! - **Placement**: the GL stages place a vertex through `skinned_pose`, so
//!   each draw writes its placement as bone 0 (`u_animated` 1, `u_bones[0..3]`
//!   the rows of the instance's `real_matrix4x3`, as the HLSL's
//!   classification 1 reads its node matrix `c[50..52]`); a cluster's is the
//!   identity (classification 0 reads world positions). A sky's is
//!   `render_sky_build_matrices`' (M `0x6BC990`, 1-h2-level §4.3): scale
//!   `render model scale`, yaw `global sky rotation`, translation the camera
//!   × `movement scale`; it is pinned to the far plane (`*_sky` vertex
//!   shaders) with culling off and no depth write.
//! - **Values**, per draw: the view's eye and axes, the pass's texture rows,
//!   tints and constants at the scene's clock, the decal bias, and the
//!   lighting record. Structure draws with the NULL record
//!   (`visibility_collection_submit_clusters` submits clusters with none,
//!   2-h2-placed §2.7): every `LIGHTMAP object …` colour and vector black,
//!   `env brightness` 1. An object draws with its own record
//!   ([`object_extern_value`], 2-h2-placed §2.1).
//! - **Textures**: what the object frame binds ([`pass_textures`]), and the
//!   `LIGHTMAP` extern bound per draw to the instance's lightmap page
//!   (`cluster/instance render info[i].bitmap index` of the lightmap tag's
//!   `bitmap group`, stored values, no palette: 1-h2-level §3.3–3.4), or
//!   `rasterizer\default_2d` where it has none.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::geometry::geometry_definitions::LevelMesh;
use blam_sim::render::render_objects_static_lighting_halo2::Halo2RenderLighting;
use blam_sim::scenario::scenario_fog_halo2::Halo2RenderFog;
use blam_sim::scenario::scenario_lightmap::PerVertexBlock;
use blam_tags::bitmap::BitmapType;

use super::materials::{h2_pass_state, pass_textures, write_member};
use super::shaders::{DEPTH_BIAS_MEMBER, H2Stages, PIN_FAR_MEMBER, level_pass_stages};
use blam_sim::models::models::RenderModelVertex;
use crate::app::model_preview::dx9::passes::DX9_REFLECTION_SCALE;
use blam_sim::render::pass_animation_dx9::Dx9Clock;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use crate::app::model_preview::h2::shader::level_resolve::H2LevelPass;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render::HEADER_BYTES;
use crate::core::source::TagSource;

/// Bytes of one [`h2_level_layout`] vertex: the skinned 88, then the
/// lightmap UV (8), the incident radiosity (12) and the bucket colour (12).
pub const H2_LEVEL_STRIDE: u32 = 120;

/// The bitmap the `LIGHTMAP` extern binds where a part has no lightmap
/// page (globals `rasterizer data` `default 2D`, 1-h2-level §3.3).
pub const DEFAULT_LIGHTMAP: &str = "rasterizer\\default_2d";

/// The level's vertex (see the module doc).
pub fn h2_level_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: H2_LEVEL_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 12),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 24),
            attribute("TANGENT0", VertexFormat::Float32x3, 32),
            attribute("BINORMAL0", VertexFormat::Float32x3, 44),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 56),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 72),
            attribute("TEXCOORD1", VertexFormat::Float32x2, 88),
            attribute("TEXCOORD2", VertexFormat::Float32x3, 96),
            attribute("COLOR0", VertexFormat::Float32x3, 108),
        ],
    }
}

/// One vertex's floats in [`h2_level_layout`] order.
struct LevelVertexRecord {
    position: [f32; 3],
    normal: [f32; 3],
    texcoord: [f32; 2],
    tangent: [f32; 3],
    binormal: [f32; 3],
    lightmap: [f32; 2],
    incident: [f32; 3],
    color: [f32; 3],
}

impl LevelVertexRecord {
    fn write(&self, bytes: &mut Vec<u8>) {
        // Node 0, weight 1: placed by the draw's bone 0.
        const NODES: [f32; 4] = [0.0; 4];
        const WEIGHTS: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
        let floats = self
            .position
            .iter()
            .chain(&self.normal)
            .chain(&self.texcoord)
            .chain(&self.tangent)
            .chain(&self.binormal)
            .chain(&NODES)
            .chain(&WEIGHTS)
            .chain(&self.lightmap)
            .chain(&self.incident)
            .chain(&self.color);
        for value in floats {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
}

/// Vertex `k` of a Halo 2 geometry bucket: its colour and its incident
/// direction (six floats, each its `f32` bits split low word first:
/// `structures_halo2`'s `PerVertexEncoding::Halo2Bucket`).
pub fn bucket_vertex(block: &PerVertexBlock, k: usize) -> Option<([f32; 3], [f32; 3])> {
    let stride = usize::from(block.stride);
    let words = block.halves.get(k * stride..k * stride + 12)?;
    let float = |i: usize| f32::from_bits(u32::from(words[2 * i]) | (u32::from(words[2 * i + 1]) << 16));
    Some(([float(0), float(1), float(2)], [float(3), float(4), float(5)]))
}

/// `mesh`'s vertices as [`h2_level_layout`] records. With `bucket` (a
/// per-vertex instance's geometry bucket and its first vertex, `instance
/// bucket refs[i].section offsets[0]`) each vertex's colour, and its
/// incident direction where the bucket has one, come from the bucket
/// (1-h2-level §3.3); else the section's own incident direction.
pub fn structure_vertex_bytes(mesh: &LevelMesh, bucket: Option<(&PerVertexBlock, usize)>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * H2_LEVEL_STRIDE as usize);
    for (i, v) in mesh.vertices.iter().enumerate() {
        let own = [v.color.i, v.color.j, v.color.k];
        let (color, incident) = match bucket.and_then(|(block, first)| Some((block, bucket_vertex(block, first + i)?))) {
            Some((block, (color, incident))) => (if block.has_color { color } else { [0.0; 3] }, if block.has_incident_direction { incident } else { own }),
            None => ([0.0; 3], own),
        };
        LevelVertexRecord {
            position: [v.position.x, v.position.y, v.position.z],
            normal: [v.normal.i, v.normal.j, v.normal.k],
            texcoord: [v.texcoord.x, v.texcoord.y],
            tangent: [v.tangent.i, v.tangent.j, v.tangent.k],
            binormal: [v.binormal.i, v.binormal.j, v.binormal.k],
            lightmap: [v.lightmap_texcoord.x, v.lightmap_texcoord.y],
            incident,
            color,
        }
        .write(&mut bytes);
    }
    bytes
}

/// A level model's vertices (a sky's): the preview's vertex in its default
/// pose, bound to node 0 (the draw's placement), no lightmap data.
///
/// `prt` (F16 H2-MAT): the model's PRT cluster and four weights per vertex
/// (`H2Prt::vertices`, parallel to `vertices`), packed into the world-lightmap
/// slots an object's stages never read, as `level_resolve::level_prt_stage`
/// reads them back: `lightmap` = (cluster, weight 0), `incident` = weights
/// 1..3. A vertex past the PRT's own reads zero.
///
/// `lit` (F16 H2-MAT): a per-vertex scenery's bucket colour and incident
/// direction per vertex, in the slots the per-vertex lightmap stage reads
/// (`incident`, `color`); it takes the place of the PRT packing.
pub(crate) fn model_vertex_bytes(vertices: &[RenderModelVertex], prt: Option<&[[f32; 5]]>, lit: Option<&[([f32; 3], [f32; 3])]>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * H2_LEVEL_STRIDE as usize);
    for (at, v) in vertices.iter().enumerate() {
        let [cluster, w0, w1, w2, w3] = prt.and_then(|p| p.get(at)).copied().unwrap_or([0.0; 5]);
        let (lightmap, incident, color) = match lit.and_then(|l| l.get(at)) {
            Some((color, incident)) => ([0.0; 2], *incident, *color),
            None => ([cluster, w0], [w1, w2, w3], [0.0; 3]),
        };
        LevelVertexRecord {
            position: v.position,
            normal: v.normal,
            texcoord: v.texcoord,
            tangent: v.tangent,
            binormal: v.binormal,
            lightmap,
            incident,
            color,
        }
        .write(&mut bytes);
    }
    bytes
}

/// A scene transform (three scaled axes, then the position) as the three
/// rows of its affine matrix: bone 0's `u_bones` rows.
pub fn bone_rows(transform: &[f32; 12]) -> [[f32; 4]; 3] {
    std::array::from_fn(|r| [transform[r], transform[3 + r], transform[6 + r], transform[9 + r]])
}

/// `render_sky_build_matrices` (see the module doc): scale, yaw about world
/// up `[inferred: the up axis]`, translation the camera × `movement`.
pub fn sky_transform(scale: f32, rotation: f32, movement: f32, camera: [f32; 3]) -> [f32; 12] {
    let (sin, cos) = rotation.sin_cos();
    [
        cos * scale,
        sin * scale,
        0.0,
        -sin * scale,
        cos * scale,
        0.0,
        0.0,
        0.0,
        scale,
        camera[0] * movement,
        camera[1] * movement,
        camera[2] * movement,
    ]
}

/// The view's right, up and back (toward the viewer) axes in the world.
pub fn view_axes(view: &View) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let f = view.forward;
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let normalize = |v: [f32; 3]| {
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if length > 1e-6 { v.map(|c| c / length) } else { [0.0, -1.0, 0.0] }
    };
    let right = normalize(cross(f, [0.0, 0.0, 1.0]));
    let up = cross(right, f);
    (right, up, f.map(|c| -c))
}

/// An object lighting extern's value (2-h2-placed §2.1, `rasterizer_get_
/// value_extern`) for `record`; `None` is the NULL record structure draws
/// with: black colours and vectors, `env brightness` 1. The direct,
/// indirect, specular and ambient scales are 1 and the shader's ambient bias
/// 0 `[inferred: their globals were not read]`; `GLOBAL lightmap shadow
/// darkening` is `M 0xEB9CAC` = 1. `None` for any other extern.
pub fn object_extern_value(name: &str, record: Option<&Halo2RenderLighting>, specular_brightness: f32) -> Option<[f32; 4]> {
    let clamp = |c: [f32; 3]| c.map(|v| v.clamp(0.0, 1.0));
    let rgb = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
    let luminance = |c: [f32; 3]| (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]).clamp(0.0, 1.0);
    if name == "GLOBAL lightmap shadow darkening" {
        return Some([1.0; 4]);
    }
    let Some(r) = record else {
        return match name {
            "LIGHTMAP object env brightness" => Some([1.0; 4]),
            _ if name.starts_with("LIGHTMAP object") => Some([0.0, 0.0, 0.0, 1.0]),
            _ => None,
        };
    };
    Some(match name {
        "LIGHTMAP object direct vector" => rgb(r.primary_direction),
        "LIGHTMAP object direct color" => rgb(r.primary_color),
        "LIGHTMAP object indirect vector" => rgb(r.secondary_direction),
        "LIGHTMAP object indirect color" => rgb(r.secondary_color),
        "LIGHTMAP object specular color" => rgb(clamp(r.primary_color.map(|c| c * specular_brightness))),
        "LIGHTMAP object specular color times one half" => rgb(clamp(r.primary_color.map(|c| c * specular_brightness * 0.5))),
        "LIGHTMAP object ambient color" | "LIGHTMAP object ambient factor" => rgb(clamp(r.ambient)),
        "LIGHTMAP object env brightness" => [luminance(std::array::from_fn(|i| r.ambient[i] + r.primary_color[i])); 4],
        _ => return None,
    })
}

/// What the planar fog pass reads of one view: its vertex rows (c12, c16,
/// c14, c13 of `rasterizer_fog_set_vertex_constants` M `0x934BA0`) and the
/// view's fog for its `FOG …` externs.
#[derive(Debug, Clone, Default)]
pub struct H2FogView {
    pub rows: [[f32; 4]; 4],
    /// The vertex fog's c12, c13, c14, c15 ([`particle_fog`]'s rows), which
    /// the `transparent_generic*` stages read as `u_h2_fog`.
    pub vertex: [[f32; 4]; 4],
    pub fog: Halo2RenderFog,
}

/// The view's fog, shared by the planar fog materials and set each frame.
pub type H2FogShared = Arc<Mutex<H2FogView>>;

/// The planar fog pass's vertex rows for `fog` seen from `camera` looking
/// along `forward` (3-h2-carryover §2.3), each `(xyz, w)` dotted with
/// `(P, 1)`: c12 the atmospheric coordinate `(P·F − E·F − min₁)/(max₁ −
/// min₁)`, c16 the secondary's, c14 the planar distance `(P·F − E·F −
/// planar min distance)/Dmax`, c13 the depth below the plane `(d − N·P)/Hmax`.
/// Denominators are floored at 1e-4.
pub fn fog_rows(fog: &Halo2RenderFog, camera: [f32; 3], forward: [f32; 3]) -> [[f32; 4]; 4] {
    let ef = camera[0] * forward[0] + camera[1] * forward[1] + camera[2] * forward[2];
    let distance = |min: f32, max: f32| {
        let range = (max - min).max(1e-4);
        [forward[0] / range, forward[1] / range, forward[2] / range, -(min + ef) / range]
    };
    let planar = &fog.planar;
    let dmax = planar.max_distance.max(1e-4);
    let hmax = planar.max_depth.max(1e-4);
    let n = &planar.plane;
    [
        distance(fog.atmospheric.start, fog.atmospheric.opaque),
        distance(fog.secondary.start, fog.secondary.opaque),
        [forward[0] / dmax, forward[1] / dmax, forward[2] / dmax, -(planar.min_distance + ef) / dmax],
        [-n.i / hmax, -n.j / hmax, -n.k / hmax, n.d / hmax],
    ]
}

/// The particle fog's vertex constants for `fog` seen from `camera` along
/// `forward` (`rasterizer_fog_set_vertex_constants` M `0x934BA0`, F16
/// H2-FOG): c12 and c14 and c13 as [`fog_rows`] gives them, and c15 =
/// (clamp01(−eye distance / opaque depth), 0, atmospheric max density,
/// planar max density), the opaque depth floored at 1e-4 as the game does.
pub fn particle_fog(fog: &Halo2RenderFog, camera: [f32; 3], forward: [f32; 3]) -> crate::app::model_preview::next::effects::shader::H2ParticleFog {
    let [c12, _, c14, c13] = fog_rows(fog, camera, forward);
    let eye = (-fog.planar.eye_distance / fog.planar.max_depth.max(1e-4)).clamp(0.0, 1.0);
    let c15 = [eye, 0.0, fog.atmospheric.max_density, fog.planar.max_density];
    crate::app::model_preview::next::effects::shader::H2ParticleFog { rows: [c12, c13, c14, c15] }
}

/// The vertex fog's rows every pass reads (`u_h2_fog`, the
/// `transparent_generic*` stages' c12..c15 → `oD1`), skies included: the
/// constants are set once per window (`rasterizer_window_begin_set` M
/// `0x910670` → `rasterizer_fog_set_vertex_constants`), `render_sky` (M
/// `0x6BC5E0`) and `rasterizer_sky_draw` set none of c12..c15, and the
/// sky's vertices are in the world (`render_sky_build_matrices` M
/// `0x6BC990`: scale, rotation and the camera × movement, our
/// [`sky_transform`]).
pub fn vertex_fog(fog: &H2FogView) -> Vec<f32> {
    fog.vertex.as_flattened().to_vec()
}

/// A particle system's c15 (`sub_936850` M `0x936850`, around each `part
/// system` draw in `sub_5DFC30` / `sub_5E0280`): a system whose cluster is
/// not in the view's planar fog (`structure_cluster_in_planar_fog`) draws
/// with c15.w, the planar max density, 0 (no planar fog; the atmospheric
/// term stays).
pub fn particle_fog_in_cluster(fog: crate::app::model_preview::next::effects::shader::H2ParticleFog, in_planar_fog: bool) -> crate::app::model_preview::next::effects::shader::H2ParticleFog {
    let mut rows = fog.rows;
    if !in_planar_fog {
        rows[3][3] = 0.0;
    }
    crate::app::model_preview::next::effects::shader::H2ParticleFog { rows }
}

/// A `FOG …` extern's value for `fog` (3-h2-carryover §2.3's table: the
/// colours, their `adj` × density, the densities, the two blends and the
/// planar eye density with their `adj` / `adj inv`); `None` for any other.
/// The sky fog's density is its alpha `[inferred]`.
pub fn fog_extern_value(name: &str, fog: &Halo2RenderFog) -> Option<[f32; 4]> {
    let (d1, d2, dp) = (fog.atmospheric.max_density, fog.secondary.max_density, fog.planar.max_density);
    let (b, a, e) = (fog.planar.atmospheric_planar_blend, fog.atmospheric_secondary_blend, fog.planar.eye_density);
    let color = |c: [f32; 3], scale: f32| [c[0] * scale, c[1] * scale, c[2] * scale, 1.0];
    Some(match name {
        "FOG atmospheric color" => color(fog.atmospheric.color, 1.0),
        "FOG atmospheric color adj" => color(fog.atmospheric.color, d1),
        "FOG secondary color" => color(fog.secondary.color, 1.0),
        "FOG secondary color adj" => color(fog.secondary.color, d2),
        "FOG sky color" => color(fog.sky_fog_color, 1.0),
        "FOG sky color adj" => color(fog.sky_fog_color, fog.sky_fog_alpha),
        "FOG planar color" => color(fog.planar.color, 1.0),
        "FOG planar color adj" => color(fog.planar.color, dp),
        "FOG atmospheric max density" => [d1; 4],
        "FOG secondary max density" => [d2; 4],
        "FOG planar max density" => [dp; 4],
        "FOG sky density" => [fog.sky_fog_alpha; 4],
        "FOG atmospheric-planar blend" => [b; 4],
        "FOG atmospheric-planar blend adj" => [b * d1; 4],
        "FOG atmospheric-planar blend adj inv" => [(1.0 - b) * dp; 4],
        "FOG atmospheric-secondary blend" => [a; 4],
        "FOG atmospheric-secondary blend adj" => [a * d1; 4],
        "FOG atmospheric-secondary blend adj inv" => [(1.0 - a) * d2; 4],
        "FOG planar eye density" => [e; 4],
        "FOG planar eye density adj" => [e * dp; 4],
        "FOG planar eye density adj inv" => [(1.0 - e) * dp; 4],
        _ => return None,
    })
}

/// The stages of `level_pass` bound to a flat image, with the address modes
/// its pass gives them (`materials::unit_address`, MCC's `AddressU/V/W` per
/// stage).
pub(in crate::app::model_preview) fn stage_addresses(level_pass: &H2LevelPass) -> Vec<(u32, [wgpu::AddressMode; 3])> {
    level_pass.pass.textures.iter().filter_map(|unit| Some((unit.slot, super::materials::unit_address(unit)?))).collect()
}

/// The engine's vertex constant bank (`float4 c[208]`) as a translated
/// stage reads it, from what the kit's HLSL shows of it: `c0..c3` the
/// view-projection's rows (here the view's own reversed-depth matrix, so
/// the clip position needs no fix-up), `c5.w` ½ (the ×½+½ packing),
/// `c6` the eye vector with the reflection scale in `w` (`lightmap_*`), `c7`
/// the eye (`c[7] − position`), `c18..c27` the pass's texture rows
/// (`c[18 + n]`), `c50..c52` the node matrix (classification 1's `_XFORM`;
/// the draw's placement), `c170`/`c171` the position decompression and
/// `c172` the texcoord's (identity: raw vertices). The rest 0, among them a
/// decorator's own `c203..c207` (its placement rows, not composed yet).
pub fn engine_bank(view: &View, bones: &[[f32; 4]; 3], rows: &[[f32; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS], back: [f32; 3]) -> Vec<[f32; 4]> {
    let mut bank = vec![[0.0f32; 4]; 208];
    let vp = view.view_projection();
    for (r, slot) in bank.iter_mut().take(4).enumerate() {
        *slot = [vp[0][r], vp[1][r], vp[2][r], vp[3][r]];
    }
    // `sub_9108A0` (M 0x9108A0), the window's constants: c4..c6 the
    // view-to-world axes (`render_cameras.cpp` M 0x6A63B0: right, up and
    // −forward) with w 1, ½ and 2; c7 the eye with w 768 (F16 H2-MAT).
    let (right, up, _) = view_axes(view);
    bank[4] = [right[0], right[1], right[2], 1.0];
    bank[5] = [up[0], up[1], up[2], 0.5];
    bank[6] = [back[0], back[1], back[2], DX9_REFLECTION_SCALE];
    bank[7] = [view.position[0], view.position[1], view.position[2], 768.0];
    for (n, row) in rows.iter().enumerate() {
        bank[18 + n] = *row;
    }
    bank[50..53].copy_from_slice(bones);
    bank[170] = [1.0, 1.0, 1.0, 0.0];
    bank[172] = [1.0, 1.0, 0.0, 0.0];
    bank
}

/// A lightmap page: one image of the lightmap tag's bitmap group, as
/// stored (no sRGB decode, as every Halo 2 combine reads stored values).
pub struct H2LightmapSource {
    pub source: TagSource,
    pub path: String,
    pub image: usize,
}

impl TextureSource for H2LightmapSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        // Read once for every page of the bitmap a burst decodes (TAG-LOAD W1).
        let tag = blam_render::cache::texture_cache_burst_tags::bitmap_tag(&self.source, &self.path)?;
        let stored = blam_sim::bitmaps::bitmap_stored::stored_bitmap(&tag, self.image).map_err(|e| format!("{} image {}: {e}", self.path, self.image))?;
        if !matches!(stored.kind, BitmapType::TwoDimensional) {
            return Err(format!("{} image {}: not a 2D image", self.path, self.image));
        }
        // A palettized image (`p8`, `p8_bump`) has no GPU format: its stored
        // levels decoded with the bitmap's own palette, linear, as every
        // Halo 2 combine reads stored values (H4-WARTHOG; the upload refuses
        // a palette it does not know).
        if matches!(stored.format, blam_tags::bitmap::BitmapFormat::P8 | blam_tags::bitmap::BitmapFormat::P8Bump) {
            let palette = blam_tags::bitmap::Bitmap::new(&tag).map_err(|e| format!("{}: {e}", self.path))?.p8_palette();
            let mips = stored.mips.max(1);
            let mut bytes = Vec::new();
            for level in 0..mips {
                let (w, h) = ((stored.width >> level).max(1), (stored.height >> level).max(1));
                let at = blam_tags::bitmap::subresource_offset(stored.format, stored.width, stored.height, mips, 1, stored.order, 0, level) as usize;
                let size = stored.format.level_bytes(w, h) as usize;
                let input = stored.bytes.get(at..at + size).ok_or_else(|| format!("{} image {}: level {level} past its bytes", self.path, self.image))?;
                bytes.extend(blam_tags::bitmap::decode::decode_to_rgba8(stored.format, w, h, input, palette).map_err(|e| format!("{}: {e}", self.path))?);
            }
            return Ok(OwnedTexture::Raw {
                format: wgpu::TextureFormat::Rgba8Unorm,
                kind: TextureKind::D2,
                width: stored.width,
                height: stored.height,
                mips,
                order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
                bytes,
            });
        }
        Ok(OwnedTexture::Bitmap {
            format: stored.format,
            kind: TextureKind::D2,
            width: stored.width,
            height: stored.height,
            mips: stored.mips.max(1),
            srgb: false,
            order: stored.order,
            bytes: stored.bytes,
        })
    }
}

/// Image `image` of the bitmap `path` as the `LIGHTMAP` extern's texture:
/// bilinear and clamped `[inferred: the address mode was not read]`.
pub fn lightmap_texture(source: &TagSource, path: &str, image: usize) -> MaterialTexture {
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
    bitmap_texture(source, path, image, sampler)
}

/// Image `image` of the 2D bitmap `path` as stored (its own mips), sampled
/// by `sampler` (a decal's bitmap too).
pub fn bitmap_texture(source: &TagSource, path: &str, image: usize, sampler: SamplerState) -> MaterialTexture {
    MaterialTexture {
        key: TextureKey::in_source(source.root_path(), &format!("<halo2 bitmap {path}>"), image as u32),
        sampler,
        source: Arc::new(H2LightmapSource { source: source.clone(), path: path.to_owned(), image }),
    }
}

/// Where a level material's draws are placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum H2Placement {
    /// By its instance's transform (structure, objects).
    Instance,
    /// A sky (module doc).
    Sky { scale: f32, rotation: f32, movement: f32 },
}

/// What one scene instance's draws read beyond their material.
#[derive(Clone, Default)]
pub struct H2InstanceData {
    /// The `LIGHTMAP` extern's page.
    pub lightmap: Option<MaterialTexture>,
    /// An object's lighting record; `None` is structure's NULL record.
    pub lighting: Option<Halo2RenderLighting>,
    /// An object's own state: its change colours and its functions (W9b).
    /// `None` for structure, whose passes read neither.
    pub object: Option<Arc<H2ObjectState>>,
    /// A dynamic light's receiver (W9d): the light its light passes draw.
    pub light: Option<H2DrawLight>,
    /// An effect light's receiver (H2-FX-AUDIT): the light, worked out per
    /// draw at the level's clock in place of [`Self::light`].
    pub effect_light: Option<Arc<super::dynamic_lights::H2LevelEffectLight>>,
    /// A PRT model's lighting (F16 H2-MAT): `None` for anything else.
    pub prt: Option<Arc<H2PrtLighting>>,
}

/// What a PRT object's `sh prt` passes read (F16 H2-MAT,
/// `prt_build_cluster_constants` M `0x6CB6E0`, `prt_setup_draw` M
/// `0x6CC030`): its clusters projected from the level probe at its origin
/// (rotated into the model's frame), and that probe's `bump direction`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct H2PrtLighting {
    pub clusters: Vec<[f32; 4]>,
    pub light: [f32; 3],
}

/// What a dynamic light hands its passes (W9d, `rasterizer_light_begin` M
/// `0x947870`): its position and radius (the light stages' `to_light ×
/// −0.5/radius + 0.5` into the `LIGHT falloff` volume, as the GL preview's
/// `Dx9Light`), and its colours (`LIGHT diffuse color`, `LIGHT specular
/// color`), each already scaled by its brightness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2DrawLight {
    pub position: [f32; 3],
    pub radius: f32,
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
}

/// What an object's passes read of the object itself (W9b): its change
/// colours (`object_choose_change_colors` at creation, then
/// `object_compute_change_colors` by its function values) and its function
/// values, which the passes' animations read by name (`Dx9Clock::values`).
pub struct H2ObjectState {
    /// The definition's change colours and the four the object chose.
    pub change: Option<(Arc<blam_sim::objects::object_change_colors_halo2::Halo2ChangeColors>, [[f32; 3]; 4])>,
    /// The definition's functions (the object preview's evaluator).
    pub functions: Option<blam_sim::objects::object_functions::ObjectFunctions>,
    /// Identity the evaluator keys its inputs by (none are set: at rest).
    pub geometry_id: u64,
    /// The names asked for so far, and the values at the last time asked.
    cache: Mutex<H2FunctionCache>,
}

#[derive(Default)]
struct H2FunctionCache {
    names: Vec<String>,
    last: Option<(u32, usize, Arc<blam_sim::objects::object_functions::FunctionValues>)>,
}

impl H2ObjectState {
    pub fn new(
        change: Option<(Arc<blam_sim::objects::object_change_colors_halo2::Halo2ChangeColors>, [[f32; 3]; 4])>,
        functions: Option<blam_sim::objects::object_functions::ObjectFunctions>,
        geometry_id: u64,
    ) -> Self {
        Self { change, functions, geometry_id, cache: Mutex::new(H2FunctionCache::default()) }
    }

    /// The object's function values at `time` (no input set: an idle
    /// object, `object_type_export_function_values` giving each export's
    /// rest value), with every name in `wanted` answered (an export the
    /// object lacks reads its type's idle value). `None` without functions.
    pub fn values(&self, time: f32, wanted: &[&str]) -> Option<Arc<blam_sim::objects::object_functions::FunctionValues>> {
        let functions = self.functions.as_ref()?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        for name in wanted {
            if !cache.names.iter().any(|known| known == name) {
                cache.names.push((*name).to_owned());
            }
        }
        let key = (time.to_bits(), cache.names.len());
        if let Some((bits, count, values)) = &cache.last
            && (*bits, *count) == key
        {
            return Some(Arc::clone(values));
        }
        let rest = blam_sim::objects::object_functions::FunctionInputs::default();
        let values = Arc::new(functions.values(&rest, self.geometry_id, &cache.names, time, 0));
        cache.last = Some((key.0, key.1, Arc::clone(&values)));
        Some(values)
    }

    /// The four change colours the passes read now: the chosen ones worked
    /// by the colours' functions at `values` (white without change colours).
    pub fn change_colors(&self, values: Option<&blam_sim::objects::object_functions::FunctionValues>) -> [[f32; 3]; 4] {
        let Some((definition, chosen)) = &self.change else { return [[1.0; 3]; 4] };
        let lookup = |name: &str| values.and_then(|v| v.get(name).copied());
        blam_sim::objects::object_change_colors_halo2::compute_change_colors(definition, chosen, &lookup)
    }
}

/// Every instance's data, set once the scene is built.
pub type H2Instances = Arc<std::sync::RwLock<Arc<HashMap<u32, H2InstanceData>>>>;

/// One resolved level pass as a material (module doc).
pub struct H2LevelPassMaterial {
    entry: EntryName,
    pass: Dx9DrawPass,
    stages: H2Stages,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    /// Where in [`Self::textures`] the `LIGHTMAP` extern binds.
    lightmap_place: Option<usize>,
    blend_constant: Option<[f64; 4]>,
    object_externs: Vec<(u32, usize, String)>,
    /// Constants the pixel stage names by their own name (F16 H2-MAT,
    /// `H2LevelPass::named`), filled from their register.
    named: Vec<(String, u32)>,
    specular_brightness: f32,
    placement: H2Placement,
    /// The shader's transparent sort layer (`H2LevelShader::sort_layer`).
    sort_layer: u8,
    /// The object function outputs the pass's animations read: a sky's
    /// shader functions are forced to 1 at draw (1-h2-level §4.1); none
    /// elsewhere.
    outputs: [f32; 4],
    instances: H2Instances,
    default_lightmap: MaterialTexture,
    /// The view's fog, for a planar fog pass's rows and `FOG …` externs.
    fog: Option<H2FogShared>,
    /// A light layer's pass reads the light's specular colour (layer 13)
    /// rather than its diffuse one (W9d).
    specular_light: bool,
    /// The pass's `bitmap index` flipbooks (`H2LevelFlipbook`): where in
    /// [`Self::textures`] each binds, its images, and its animation.
    flipbooks: Vec<(usize, Vec<MaterialTexture>, crate::app::model_preview::h2::shader::level_resolve::IndexAnimation)>,
    /// The registers the pass leaves to the pixel constant cache
    /// (`H2LevelPass::carried_bumpenv`) and the drawn water whose
    /// `render_water` bump turns they then hold ([`Self::with_carried_water`]).
    carried_bumpenv: Vec<u32>,
    carried_water: Option<Arc<blam_sim::render::render_water_halo2::Halo2Water>>,
}

impl H2LevelPassMaterial {

    /// The level's drawn water (`render_water` runs each frame): the pass's
    /// [`Self::carried_bumpenv`] registers then read its bump turns for the
    /// view (`water::water_pixel_constants`), as MCC's constant cache holds
    /// them when the pass draws. No effect on a pass that fills them.
    pub(in crate::app::model_preview) fn with_carried_water(mut self, water: Option<Arc<blam_sim::render::render_water_halo2::Halo2Water>>) -> Self {
        self.carried_water = water.filter(|_| !self.carried_bumpenv.is_empty());
        self
    }

    /// [`Self::new`] with `externs`' textures bound to the stages its pass
    /// gives those externs (the fog's gradients), and the view's `fog`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::model_preview) fn with_externs(
        level_pass: &H2LevelPass,
        entry: EntryName,
        specular_brightness: f32,
        sort_layer: u8,
        placement: H2Placement,
        instances: H2Instances,
        default_lightmap: MaterialTexture,
        externs: &[(&str, MaterialTexture)],
        fog: Option<H2FogShared>,
    ) -> Result<Self, String> {
        let pass = &level_pass.pass;
        let stages = level_pass_stages(pass)?;
        let (mut state, blend_constant) = h2_pass_state(pass, false);
        let sky = matches!(placement, H2Placement::Sky { .. });
        if sky {
            // `render_sky`: cull none, depth write off.
            state.cull = CullKey::NONE;
            state.depth_write = false;
        }
        let pass_ref = PassRef {
            vertex: stages.vertex.id(),
            fragment: Some(stages.fragment.id()),
            layout: h2_level_layout().id(),
            interface: Some(stages.interface.clone()),
            state,
        };
        let mut textures = pass_textures(pass, &stages.interface);
        // `pass_textures` samples each image stage with the pass's own
        // address modes (`materials::unit_address`); a flipbook's frames too.
        let addressed = stage_addresses(level_pass);
        for (slot, name) in &level_pass.extern_textures {
            let Some((_, texture)) = externs.iter().find(|(known, _)| known == name) else { continue };
            let binding = format!("s{slot}");
            if let Some(at) = stages.interface.textures.iter().position(|b| b.name == binding) {
                textures[at] = texture.clone();
            }
        }
        let flipbooks = level_pass
            .flipbooks
            .iter()
            .filter_map(|flipbook| {
                let name = format!("s{}", flipbook.slot);
                let at = stages.interface.textures.iter().position(|binding| binding.name == name)?;
                let kind = stages.interface.textures[at].kind;
                let address = addressed.iter().find(|(slot, _)| *slot == flipbook.slot).map(|(_, modes)| *modes);
                let frames = flipbook
                    .frames
                    .iter()
                    .map(|(image, mips)| {
                        let mut frame = super::materials::flipbook_texture(image, mips.as_ref(), kind);
                        if let Some(modes) = address {
                            frame.sampler.address = modes;
                        }
                        frame
                    })
                    .collect();
                Some((at, frames, flipbook.animation.clone()))
            })
            .collect();
        let lightmap_place = level_pass.lightmap_slot.and_then(|slot| {
            let name = format!("s{slot}");
            stages.interface.textures.iter().position(|binding| binding.name == name)
        });
        Ok(Self {
            entry,
            pass: pass.clone(),
            stages,
            pass_ref,
            textures,
            lightmap_place,
            blend_constant,
            object_externs: level_pass.object_externs.clone(),
            named: level_pass.named.clone(),
            specular_brightness,
            placement,
            sort_layer,
            outputs: if sky { [1.0; 4] } else { [0.0; 4] },
            instances,
            default_lightmap,
            fog,
            specular_light: level_pass.layer == blam_sim::render::render_layers_dx9::Dx9Layer::LightSpecular,
            flipbooks,
            carried_bumpenv: level_pass.carried_bumpenv.clone(),
            carried_water: None,
        })
    }

    /// `textures` with each flipbook's binding set to its image at `time`
    /// (the scene clock: held when the view does not animate).
    pub(in crate::app::model_preview) fn bind_flipbooks(&self, textures: &mut [MaterialTexture], time: f32) {
        for (at, frames, animation) in &self.flipbooks {
            if let (Some(slot), Some(frame)) = (textures.get_mut(*at), frames.get(animation.frame_at(time, frames.len()))) {
                *slot = frame.clone();
            }
        }
    }

    /// The level's instance table as it stands (a patch replaces it, P3-C).
    fn table(&self) -> Arc<HashMap<u32, H2InstanceData>> {
        Arc::clone(&self.instances.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The draw's placement (module doc): a moving instance's this frame.
    pub fn placement_of(&self, draw: &DrawContext<'_>) -> [f32; 12] {
        match self.placement {
            // Where the instance is this frame: a moving one (a turning
            // gear, `Scene::moving`) where its motion puts it.
            H2Placement::Instance => draw.scene.placed(draw.instance).unwrap_or(blam_sim::math::bounds::IDENTITY_TRANSFORM),
            H2Placement::Sky { scale, rotation, movement } => sky_transform(scale, rotation, movement, draw.view.position),
        }
    }

    /// The block past the header for one draw (module doc).
    pub fn block_for(&self, view: &View, transform: &[f32; 12], time: f32, data: Option<&H2InstanceData>) -> Vec<u8> {
        let Some(block) = self.stages.interface.block.as_ref() else { return Vec::new() };
        let object = data.and_then(|d| d.object.as_deref());
        let wanted: Vec<&str> = if object.is_some() { self.pass.function_inputs().collect() } else { Vec::new() };
        let values = object.and_then(|o| o.values(time, &wanted));
        let change_colors = object.map_or([[1.0; 3]; 4], |o| o.change_colors(values.as_deref()));
        let clock = Dx9Clock { time, values: values.as_deref() };
        let lighting = data.and_then(|d| d.lighting.as_ref());
        // A receiver's light: an effect's at `time`, else the placed one.
        let light: Option<H2DrawLight> = match data.and_then(|d| d.effect_light.as_ref()) {
            Some(effect) => Some(effect.draw_light_or_out(time)),
            None => data.and_then(|d| d.light),
        };
        let rows = self.pass.texture_rows_at(clock, &self.outputs);
        let (facing, glancing) = self.pass.tints_at(clock);
        let (right, up, back) = view_axes(view);
        let bones = bone_rows(transform);
        // An object's lightmap stage lights by its record's vectors; the
        // NULL record keeps the pass's own (its colours are black).
        let (direct, indirect) = match lighting {
            Some(record) if self.pass.stage.is_lightmap() => (record.primary_direction, record.secondary_direction),
            _ => (self.pass.light_direct, self.pass.light_indirect),
        };
        let fog = self.fog.as_ref().map(|shared| shared.lock().unwrap_or_else(PoisonError::into_inner).clone());
        let mut constants: HashMap<u32, [f32; 4]> = HashMap::with_capacity(self.pass.constants.len());
        if let Some(water) = &self.carried_water {
            let turns = super::water::water_pixel_constants(water, view.forward);
            for &register in &self.carried_bumpenv {
                if let Some(row) = turns.get(register as usize) {
                    constants.insert(register, *row);
                }
            }
        }
        for (register, value) in &self.pass.constants {
            if self.carried_water.is_some() && self.carried_bumpenv.contains(register) {
                continue;
            }
            let mut value = *value;
            self.pass.animate_constant(*register, &mut value, clock);
            if let Some(animation) = &self.pass.own_animation {
                animation.constant(*register, &mut value, time, &change_colors, &self.outputs);
            }
            // `OBJECT change color …` (`rasterizer_get_color_extern`): the
            // object's colours as the GL preview's `PassValues` fill them.
            for (changed, component, channel) in &self.pass.change_colors {
                if changed == register {
                    value[*component] = change_colors[*channel][*component];
                }
            }
            // A receiver's light (W9d): `LIGHT diffuse color` / `LIGHT
            // specular color` (the pass reader's `light_colors`, as the GL
            // preview's `PassValues` fill them from its `Dx9Light`).
            if let Some(light) = light.as_ref() {
                let color = if self.specular_light { light.specular } else { light.diffuse };
                for (changed, component) in &self.pass.light_colors {
                    if changed == register {
                        value[*component] = color[*component];
                    }
                }
            }
            for (changed, component, name) in &self.object_externs {
                let filled = match &fog {
                    Some(view) if name.starts_with("FOG ") => fog_extern_value(name, &view.fog),
                    _ => object_extern_value(name, lighting, self.specular_brightness),
                };
                if changed == register
                    && let Some(filled) = filled
                {
                    value[*component] = filled[*component];
                }
            }
            constants.insert(*register, value);
        }
        let pin = if matches!(self.placement, H2Placement::Sky { .. }) { 1.0 } else { 0.0 };
        let value = |name: &str| -> Option<Vec<f32>> {
            Some(match name {
                "u_animated" => vec![1.0],
                "u_bones" => bones.as_flattened().to_vec(),
                "u_eye" => view.position.to_vec(),
                "u_view_size" => vec![view.size[0] as f32, view.size[1] as f32],
                "u_view_right" => right.to_vec(),
                "u_view_up" => up.to_vec(),
                "u_view_back" => back.to_vec(),
                "u_texture_rows" => rows.as_flattened().to_vec(),
                "u_tint_facing" => facing.to_vec(),
                "u_tint_glancing" => glancing.to_vec(),
                "u_reflection_scale" => vec![DX9_REFLECTION_SCALE],
                "u_light_direct" => direct.to_vec(),
                "u_light_indirect" => indirect.to_vec(),
                "zwriteout" => vec![1.0; 4],
                "u_fog_rows" => fog.as_ref()?.rows.as_flattened().to_vec(),
                "u_h2_fog" => vertex_fog(fog.as_ref()?),
                "u_light_position" => light?.position.to_vec(),
                "u_light_falloff" => vec![0.5 / light?.radius],
                // F16 H2-MAT: a PRT object's clusters lit at its probe and
                // the probe's bump direction (`prt_setup_draw` M `0x6CC030`:
                // c70.. and c68).
                "u_prt" => data?.prt.as_ref()?.clusters.as_flattened().to_vec(),
                "u_prt_light" => data?.prt.as_ref()?.light.to_vec(),
                "c" => {
                    let mut bank = engine_bank(view, &bones, &rows, back);
                    if super::shaders::level_bank_is_turned(&self.pass) {
                        super::shaders::turn_bank_clip(&mut bank);
                    }
                    bank.as_flattened().to_vec()
                }
                _ if name == DEPTH_BIAS_MEMBER => vec![self.pass.depth_bias],
                _ if name == PIN_FAR_MEMBER => vec![pin],
                _ => {
                    let register = match name.strip_prefix('c').and_then(|r| r.parse::<u32>().ok()) {
                        Some(register) => register,
                        None => self.named.iter().find(|(known, _)| known == name)?.1,
                    };
                    constants.get(&register)?.to_vec()
                }
            })
        };
        let mut bytes = vec![0u8; (block.size as usize).saturating_sub(HEADER_BYTES)];
        for member in &block.members {
            if let Some(found) = value(&member.name) {
                write_member(&mut bytes, member, &found);
            }
        }
        bytes
    }
}

impl MaterialPasses for H2LevelPassMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// Every draw carries its own placement and lightmap.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != self.entry {
            return Vec::new();
        }
        let mut textures = self.textures.clone();
        self.bind_flipbooks(&mut textures, draw.scene.constants.view.time);
        if let Some(slot) = self.lightmap_place.and_then(|at| textures.get_mut(at)) {
            *slot = self.table().get(&draw.instance).and_then(|d| d.lightmap.clone()).unwrap_or_else(|| self.default_lightmap.clone());
        }
        textures
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        let transform = self.placement_of(draw);
        let table = self.table();
        self.block_for(draw.view, &transform, draw.scene.constants.view.time, table.get(&draw.instance))
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        Vec::new()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if entry == self.entry { self.blend_constant } else { None }
    }

    /// The transparent sort's layer first (`rasterizer_transparent_geometry`
    /// comparator M `0x9336F0`: sort layer ascending, then far to near).
    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.sort_layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::geometry::geometry_definitions::LevelVertex;
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};

    fn float(bytes: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// F16 H2-FOG: the vertex fog constants are the game's c12..c15
    /// (`rasterizer_fog_set_vertex_constants` M `0x934BA0`): c12 the
    /// atmospheric row, c13 the depth below the plane, c14 the planar
    /// distance, c15 (clamp01(−eye distance / opaque depth), 0, the two
    /// densities). Every level pass reads them, skies too; a particle
    /// system out of the planar fog's clusters takes c15.w 0.
    #[test]
    fn the_vertex_fog_takes_the_windows_constants() {
        use blam_sim::scenario::scenario_fog_halo2::{FogLayer, PlanarView};
        use blam_tags::math::RealPlane3d;
        let fog = Halo2RenderFog {
            atmospheric: FogLayer { color: [1.0; 3], max_density: 0.5, start: 2.0, opaque: 12.0 },
            planar: PlanarView { plane: RealPlane3d { i: 0.0, j: 0.0, k: 1.0, d: -2.0 }, max_density: 1.0, max_depth: 18.0, max_distance: 0.0, eye_distance: -0.9, ..PlanarView::default() },
            ..Halo2RenderFog::default()
        };
        let (camera, forward) = ([0.0, 0.0, -2.9], [0.0, 0.0, -1.0]);
        let rows = particle_fog(&fog, camera, forward).rows;
        let at = |row: [f32; 4], p: [f32; 3]| row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
        // c12: 12 ahead is the atmospheric's opaque distance (start 2).
        assert!((at(rows[0], [0.0, 0.0, -14.9]) - 1.0).abs() < 1e-4);
        // c13: 9 below the plane (z = −11) is half the opaque depth.
        assert!((at(rows[1], [0.0, 0.0, -11.0]) - 0.5).abs() < 1e-4);
        // c14: opaque distance 0 is floored at 1e-4, past 1 a unit ahead.
        assert!(at(rows[2], [0.0, 0.0, -3.9]) > 1.0);
        assert!((rows[3][0] - 0.05).abs() < 1e-6 && rows[3][1..] == [0.0, 0.5, 1.0], "c15 {:?}", rows[3]);
        let view = H2FogView { vertex: rows, ..H2FogView::default() };
        assert_eq!(vertex_fog(&view), rows.as_flattened().to_vec());
        // A particle system out of the planar fog's clusters: c15.w 0, the
        // rest kept; in it (control), unchanged.
        let fog = crate::app::model_preview::next::effects::shader::H2ParticleFog { rows };
        assert_eq!(particle_fog_in_cluster(fog, true), fog);
        let out = particle_fog_in_cluster(fog, false);
        assert_eq!(out.rows[3], [rows[3][0], 0.0, 0.5, 0.0]);
        assert_eq!(out.rows[..3], rows[..3]);
        // Below the plane, out of the fog's clusters: no planar term.
        assert!(out.transmission([0.0, 0.0, -11.0]) > fog.transmission([0.0, 0.0, -11.0]));
    }

    /// `transparent_generic_default`, `_reflection` and `_offset` (and the
    /// skies' copies) write the vertex fog to `oD1`; the stages' text does
    /// too, and a lightmap stage (control) does not.
    #[test]
    fn transparent_generic_stages_write_the_vertex_fog() {
        use crate::app::model_preview::dx9::stage::Dx9VertexStage;
        for stage in [Dx9VertexStage::Default, Dx9VertexStage::Reflection, Dx9VertexStage::Offset] {
            assert!(stage.source("#version 330 core").contains("v_color1 = vec4(h2_vertex_fog(position));"), "{stage:?}");
        }
        assert!(!Dx9VertexStage::Lightmap.source("#version 330 core").contains("v_color1 = vec4(h2_vertex_fog"), "control");
        for path in ["transparent_generic_default_sky", "transparent_generic_reflection", "transparent_generic_offset"] {
            assert!(Dx9VertexStage::from_path(path).is_some_and(|s| matches!(s, Dx9VertexStage::Default | Dx9VertexStage::Reflection | Dx9VertexStage::Offset)));
        }
    }

    /// The layout's offsets are the records' and the stride is what the
    /// records take; every location is its semantic's and below 16 (WebGPU's
    /// default attribute limit).
    #[test]
    fn records_follow_the_level_layout() {
        let layout = h2_level_layout();
        assert_eq!(layout.attributes.last().map(|a| a.offset + 12), Some(H2_LEVEL_STRIDE));
        assert!(layout.attributes.iter().all(|a| a.location < 16));
        let mesh = LevelMesh {
            vertices: vec![LevelVertex {
                position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 },
                lightmap_texcoord: RealPoint2d { x: 0.25, y: 0.75 },
                color: RealVector3d { i: 0.0, j: 0.6, k: 0.8 },
                ..LevelVertex::default()
            }],
            ..LevelMesh::default()
        };
        let bytes = structure_vertex_bytes(&mesh, None);
        assert_eq!(bytes.len(), H2_LEVEL_STRIDE as usize);
        assert_eq!((float(&bytes, 0), float(&bytes, 8)), (1.0, 3.0));
        assert_eq!((float(&bytes, 56), float(&bytes, 72), float(&bytes, 76)), (0.0, 1.0, 0.0), "node 0, weight 1");
        assert_eq!((float(&bytes, 88), float(&bytes, 92)), (0.25, 0.75), "the lightmap UV at TEXCOORD1");
        assert_eq!((float(&bytes, 100), float(&bytes, 104)), (0.6, 0.8), "the incident direction at TEXCOORD2");
        assert_eq!(float(&bytes, 108), 0.0, "no bucket, no colour");
    }

    /// A bucket's words decode low word first, its colour and direction
    /// replace the section's; past its end the section's stand (the
    /// control).
    #[test]
    fn bucket_vertices_decode_and_replace_the_sections() {
        let floats = [0.5f32, 0.25, 0.125, 0.0, 0.0, 1.0];
        let halves: Vec<u16> = floats.iter().flat_map(|f| [f.to_bits() as u16, (f.to_bits() >> 16) as u16]).collect();
        let block = PerVertexBlock { halves, stride: 12, has_color: true, has_incident_direction: true, ..PerVertexBlock::default() };
        assert_eq!(bucket_vertex(&block, 0), Some(([0.5, 0.25, 0.125], [0.0, 0.0, 1.0])));
        assert_eq!(bucket_vertex(&block, 1), None);
        let mesh = LevelMesh { vertices: vec![LevelVertex { color: RealVector3d { i: 1.0, j: 0.0, k: 0.0 }, ..LevelVertex::default() }], ..LevelMesh::default() };
        let bytes = structure_vertex_bytes(&mesh, Some((&block, 0)));
        assert_eq!((float(&bytes, 96), float(&bytes, 104), float(&bytes, 108)), (0.0, 1.0, 0.5));
        let past = structure_vertex_bytes(&mesh, Some((&block, 1)));
        assert_eq!((float(&past, 96), float(&past, 108)), (1.0, 0.0));
    }

    /// Bone 0's rows place a point as the instance's transform does; the
    /// sky follows the camera at movement 1 and stays put at 0.
    #[test]
    fn placements_are_bone_rows() {
        use blam_sim::math::bounds::transform_point;
        let t = [0.0, 2.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 10.0, 0.0, 3.0];
        let rows = bone_rows(&t);
        let p = [1.0, 1.0, 1.0];
        let by_rows: [f32; 3] = std::array::from_fn(|r| rows[r][0] * p[0] + rows[r][1] * p[1] + rows[r][2] * p[2] + rows[r][3]);
        assert_eq!(by_rows, transform_point(&t, p));
        let camera = [100.0, -50.0, 7.0];
        assert_eq!(&sky_transform(1.0, 0.0, 1.0, camera)[9..], &camera[..]);
        assert_eq!(&sky_transform(1.0, 0.0, 0.0, camera)[9..], &[0.0; 3][..]);
        let turned = sky_transform(2.0, std::f32::consts::FRAC_PI_2, 0.0, camera);
        assert!((turned[1] - 2.0).abs() < 1e-6 && turned[0].abs() < 1e-6, "a quarter turn sends forward to +y");
    }

    /// The NULL record: black colours and vectors, `env brightness` 1. An
    /// object's record fills them (the control: they differ); unknown
    /// externs are not filled.
    /// An object's state (W9b): its chosen colours worked by its function
    /// values (a `darken by` function at 0.5 halves them; the control: with
    /// no value it reads 0, black), white with no change colours; no
    /// functions, no values.
    #[test]
    fn object_state_works_its_change_colors() {
        use blam_sim::objects::object_change_colors_halo2::{ChangeColorDefinition, ChangeColorFunction, Halo2ChangeColors};
        let definition = Halo2ChangeColors {
            colors: vec![ChangeColorDefinition {
                permutations: Vec::new(),
                functions: vec![ChangeColorFunction { darken_by: Some("glow".to_owned()), ..ChangeColorFunction::default() }],
            }],
            ..Halo2ChangeColors::default()
        };
        let chosen = [[0.8, 0.4, 0.2], [1.0; 3], [1.0; 3], [1.0; 3]];
        let state = H2ObjectState::new(Some((Arc::new(definition), chosen)), None, 7);
        let values: blam_sim::objects::object_functions::FunctionValues = [("glow".to_owned(), 0.5)].into_iter().collect();
        assert_eq!(state.change_colors(Some(&values))[0], [0.4, 0.2, 0.1]);
        assert_eq!(state.change_colors(None)[0], [0.0; 3]);
        assert_eq!(state.change_colors(None)[1], [1.0; 3], "a colour without functions keeps its choice");
        assert!(state.values(0.0, &["glow"]).is_none(), "no functions, no values");
        assert_eq!(H2ObjectState::new(None, None, 0).change_colors(Some(&values)), [[1.0; 3]; 4]);
    }

    #[test]
    fn object_externs_follow_the_record() {
        assert_eq!(object_extern_value("LIGHTMAP object direct color", None, 1.0), Some([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(object_extern_value("LIGHTMAP object env brightness", None, 1.0), Some([1.0; 4]));
        let record = Halo2RenderLighting::render_default();
        assert_eq!(object_extern_value("LIGHTMAP object direct color", Some(&record), 1.0), Some([0.12, 0.12, 0.12, 1.0]));
        let half = object_extern_value("LIGHTMAP object specular color times one half", Some(&record), 2.0).unwrap();
        assert!((half[0] - 0.12).abs() < 1e-6);
        let env = object_extern_value("LIGHTMAP object env brightness", Some(&record), 1.0).unwrap();
        assert!((env[0] - 0.21).abs() < 1e-5, "{env:?}");
        assert_eq!(object_extern_value("OBJECT change color primary", Some(&record), 1.0), None);
    }

    /// The bank's view-projection rows put a point where the view does,
    /// the node rows are the placement's, the texture rows sit at c18 (the
    /// control: an empty bank puts every point at the origin).
    #[test]
    fn the_engine_bank_projects_as_the_view() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { yaw: 0.3, pitch: -0.2, ..FlyingCamera::default() }.view([64, 64]);
        let bones = bone_rows(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0]);
        let mut rows = [[0.0; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS];
        rows[2] = [9.0; 4];
        let bank = engine_bank(&view, &bones, &rows, [0.0, 0.0, 1.0]);
        let p = [10.0, 2.0, 3.0, 1.0];
        let by_bank: [f32; 4] = std::array::from_fn(|r| (0..4).map(|k| bank[r][k] * p[k]).sum());
        let by_view = view.clip([10.0, 2.0, 3.0]);
        assert!(by_bank.iter().zip(by_view).all(|(a, b)| (a - b).abs() < 1e-4), "{by_bank:?} {by_view:?}");
        assert_eq!((bank[50][3], bank[52][3], bank[20]), (5.0, 7.0, [9.0; 4]));
        assert_eq!(bank.len(), 208);
        assert_ne!(engine_bank(&View::default(), &bones, &rows, [0.0; 3])[0], bank[0]);
        // F16 H2-MAT: c4/c5 the view's right and up (w 1 and ½), c6.w 2,
        // c7.w 768, as M 0x9108A0 uploads them.
        let (right, up, _) = view_axes(&view);
        assert_eq!(bank[4], [right[0], right[1], right[2], 1.0]);
        assert_eq!(bank[5], [up[0], up[1], up[2], 0.5]);
        assert_eq!((bank[6][3], bank[7][3]), (2.0, 768.0));
    }

    /// The back axis faces the viewer; right is forward × up.
    #[test]
    fn view_axes_face_the_viewer() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { yaw: 0.0, pitch: 0.0, ..FlyingCamera::default() }.view([64, 64]);
        let (right, up, back) = view_axes(&view);
        let f = view.forward;
        assert!((back[0] + f[0]).abs() < 1e-6);
        assert!(right[1] < -0.99 && up[2] > 0.99, "{right:?} {up:?} for forward {f:?}");
    }
}
