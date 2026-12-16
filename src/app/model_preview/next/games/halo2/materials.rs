//! Halo 2's object materials on the wgpu renderer (H2-B): one
//! [`H2PassMaterial`] per resolved dx9 pass (`Dx9DrawPass`, what the GL
//! preview's worker resolved for the material), so the GL preview is the
//! pixel oracle of every value.
//!
//! A Halo 2 shader draws several passes on each of its layers, and the
//! executor asks a material for one pass per entry; so each pass is its own
//! material, answering only its layer's entry, and the object scene gives
//! each (batch, layer, pass) its own part, in the GL preview's order
//! ([`object_frame`](super::object_frame)).
//!
//! What each pass binds is `RenderCore::bind_dx9_uniforms`'s and
//! `draw_dx9_layer`'s, value for value:
//!
//! - the vertex stage's camera (`u_center`, `u_scale`, `u_angles`,
//!   `u_clip_*`, `u_depth_*`, `u_perspective`), pose (`u_animated`,
//!   `u_bones`), eye, view axes, texture rows and tints at the frame's clock,
//!   the reflection scale, the lightmap vectors (`u_light_direct` is the
//!   pass's own unless an object path's lightmap stage lights by the
//!   object's light), and a drawing light's place and falloff;
//! - each pixel constant `c<n>` as the pass holds it, animated, with the
//!   owner's change colours, the camo amount and the light's colour put in,
//!   and `zwriteout` = 1;
//! - its blend (a constant-alpha factor becomes the constant colour with
//!   alpha in every channel: wgpu has no constant-alpha factor), depth test
//!   (reversed: `Less` is `Greater`), depth write, decal bias (in the vertex
//!   stage, [`DEPTH_BIAS_MEMBER`]), channels and culling (`Frame` is the
//!   view's: back faces unless Render Backfaces);
//! - its textures: the material's decoded maps (the levels the bitmap
//!   stores, else one CPU-generated chain, trilinear, repeating per the
//!   image's flags, a cube clamped, as `upload_dx9_image` uploads them), the
//!   64-texel normalization cube, the
//!   texaccum target and the frame copy as the frame's own targets, and the
//!   GL placeholders where a unit has nothing (white flat, black cube and
//!   volume, a white volume for the falloff, white for a gel);
//! - a PRT pass's clusters (`u_prt`) and their light (`u_prt_light`),
//!   `H2Binds::bind_own_vertex_lighting`'s, through the GL preview's own
//!   PRT stage (its inputs are rows of `shaders::H2_ATTRIBUTES`, SW-H2b)
//!   and the model's [`h2_prt_stream`] bound beside the vertex (SW-H2);
//! - a self-shadow pass's light matrix (`u_shadow_matrix`,
//!   `dx9::shadow::shadow_matrix` toward `ShadowStyle::dx9`'s light) and the
//!   mask's map ([`SHADOW_MAP_TARGET`], point and clamped as `make_shadow_map`
//!   samples it); its stencil (`draw_dx9_shadow`'s marking, the shadowed
//!   layers' tests) by [`H2PassMaterial::with_stencil`] (SW-H2b);
//! - a gel light's rows (`u_gel_rows`, `H2GelRows::rows`) and its gel on the
//!   `Gel` unit and the mask's `u_gel_map` (SW-H2b).
//!
//! A light layer's pass keeps its light (and a gel light's its rows) behind
//! a lock: an object's own light moves it each frame
//! ([`H2PassMaterial::set_light`], [`H2PassMaterial::set_gel_rows`]) before
//! the pass bakes (SW-H2).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::bitmap::SubresourceOrder;

use super::shaders::{DEPTH_BIAS_MEMBER, H2_ATTRIBUTES, H2Stages, pass_stages};
use crate::app::model_preview::common::camera::{eye_position, unrotate_view_vector};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::models::models::RenderModelVertex;
use blam_render::render_methods::render_method_submit_dx9::DX9_REFLECTION_SCALE;
use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use blam_sim::render::pass_animation_dx9::Dx9Clock;
use blam_sim::render_methods::render_state_dx9::Dx9Compare;
use blam_sim::render_methods::render_state_dx9::Dx9Cull;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_lights_dx9::Dx9Light;
use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
use blam_render::render_methods::render_method_submit_dx9::normalization_face;
use blam_render::render::render_lightmap_shadows_dx9::dx9_shadow_toward;
use blam_render::render::render_lightmap_shadows_dx9::shadow_matrix;
#[cfg(test)]
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_render::rasterizer::rasterizer_textures::mip_below;
use blam_render::render_methods::render_method_submit::SKINNED_STRIDE;
use blam_render::render_methods::render_method_submit::skinned_layout;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::StreamDesc;
use blam_render::render::render_mesh::StreamKind;
use blam_render::render::render_mesh::StreamStep;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render::HEADER_BYTES;
use blam_shade::hlsl::wgpu_layout::attribute_location;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, UniformMember, ValueType, WgpuInterface};

/// The texaccum target (`target_t`): the object and level frames' target 0.
pub const TEXACCUM_TARGET: TargetRef = TargetRef::Frame(0);
/// The copy of the frame behind the model (`sub_6BD480`, what
/// `GLOBAL active camo` and the water refraction read): target 1.
pub const FRAME_COPY_TARGET: TargetRef = TargetRef::Frame(1);
/// The self shadow's map (`make_shadow_map`'s, SW-H2b): the object frame's
/// target 2, depth only, [`SHADOW_MAP_SIDE`] square. The level frame's
/// target 2 is its own (`target_z`); no level pass reads this one.
pub const SHADOW_MAP_TARGET: TargetRef = TargetRef::Frame(2);
/// `SHADOW_MAP_SIZE`, the GL preview's map side.
pub const SHADOW_MAP_SIDE: u32 = blam_render::render::render_lightmap_shadows_dx9::SHADOW_MAP_SIZE as u32;
/// The map's format: depth, sampled as an unfilterable float.
pub const SHADOW_MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// `draw_dx9_shadow`'s marking (`ALWAYS`, ref 1, `KEEP KEEP REPLACE`):
/// every pixel the mask draws takes the stage's reference.
pub fn stencil_mark() -> StencilKey {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0xff })
}

/// The shadowed layers' test (`EQUAL`, `KEEP` everything): a pass draws
/// only where the stencil holds the stage's reference.
pub fn stencil_equal() -> StencilKey {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0 })
}

/// Both targets' format: the GL preview's `RGBA8` scene texels, and the
/// game's `R8G8B8A8_UNORM` (3-h2-carryover §3.4).
pub const H2_TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The preview's vertex at the fixed locations: Halo 3's skinned layout
/// (position, normal, texcoord, tangent, binormal, node indices and
/// weights, all floats), which is the GL preview's own vertex.
pub fn h2_skinned_layout() -> VertexLayout {
    skinned_layout()
}

/// The preview's vertices as [`h2_skinned_layout`] records, as the GL
/// preview uploads them (a weightless vertex stays where the tag put it:
/// `skinned_pose` skips it).
pub fn h2_vertices(vertices: &[RenderModelVertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * SKINNED_STRIDE as usize);
    for vertex in vertices {
        let floats = vertex
            .position
            .iter()
            .chain(&vertex.normal)
            .chain(&vertex.texcoord)
            .chain(&vertex.tangent)
            .chain(&vertex.binormal)
            .chain(&vertex.node_indices)
            .chain(&vertex.node_weights);
        for value in floats {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// The PRT stages' two inputs (`dx9/stage/shaders/prt.glsl`: the cluster,
/// then the four PCA weights, the GL preview's attributes 14 and 15, fed by
/// `H2PrtStream`): rows of [`H2_ATTRIBUTES`] (SW-H2b) at the level's
/// world-lightmap locations, which no object stage reads, so they are free
/// beside the object vertex for the mesh's [`h2_prt_stream`].
pub const PRT_INPUTS: [&str; 2] = ["a_prt_cluster", "a_prt_weights"];

/// The fixed location [`H2_ATTRIBUTES`] gives input `name`.
fn h2_input_location(name: &str) -> u32 {
    let semantic = H2_ATTRIBUTES.iter().find(|(known, _)| *known == name).map(|(_, semantic)| *semantic).expect("an H2 attribute");
    attribute_location(semantic).expect("a fixed location")
}

/// The PRT stream's layout: the cluster (one float) and the weights (four),
/// 20 bytes a vertex, as `H2PrtStream` uploads them, at [`PRT_INPUTS`]'
/// locations.
pub fn h2_prt_layout() -> VertexLayout {
    VertexLayout {
        stride: 20,
        attributes: vec![
            VertexAttribute { location: h2_input_location(PRT_INPUTS[0]), format: VertexFormat::Float32, offset: 0 },
            VertexAttribute { location: h2_input_location(PRT_INPUTS[1]), format: VertexFormat::Float32x4, offset: 4 },
        ],
    }
}

/// The model's PRT stream, bound per vertex beside [`h2_vertices`]: each
/// vertex's cluster and weights, a vertex with none (past the PRT's own,
/// as `H2Prt::pad` pads) zero, as the GL preview's stream.
pub fn h2_prt_stream(prt: &[[f32; 5]], vertices: usize) -> StreamDesc {
    let mut bytes = Vec::with_capacity(vertices * 20);
    for at in 0..vertices {
        for value in prt.get(at).copied().unwrap_or([0.0; 5]) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    StreamDesc { kind: Some(StreamKind::Prt), layout: h2_prt_layout(), bytes: Some(Arc::from(bytes)), step: Some(StreamStep::Vertex) }
}

/// An object pass's stages: [`pass_stages`], which links PRT stages
/// itself since SW-H2b (their inputs are [`H2_ATTRIBUTES`] rows, fed by the
/// mesh's [`h2_prt_stream`]).
pub fn object_pass_stages(pass: &Dx9DrawPass) -> Result<H2Stages, String> {
    pass_stages(pass)
}

fn blend_factor(factor: Dx9BlendFactor) -> wgpu::BlendFactor {
    match factor {
        Dx9BlendFactor::Zero => wgpu::BlendFactor::Zero,
        Dx9BlendFactor::One => wgpu::BlendFactor::One,
        Dx9BlendFactor::SrcColor => wgpu::BlendFactor::Src,
        Dx9BlendFactor::OneMinusSrcColor => wgpu::BlendFactor::OneMinusSrc,
        Dx9BlendFactor::SrcAlpha => wgpu::BlendFactor::SrcAlpha,
        Dx9BlendFactor::OneMinusSrcAlpha => wgpu::BlendFactor::OneMinusSrcAlpha,
        Dx9BlendFactor::DstColor => wgpu::BlendFactor::Dst,
        Dx9BlendFactor::OneMinusDstColor => wgpu::BlendFactor::OneMinusDst,
        Dx9BlendFactor::DstAlpha => wgpu::BlendFactor::DstAlpha,
        Dx9BlendFactor::OneMinusDstAlpha => wgpu::BlendFactor::OneMinusDstAlpha,
        Dx9BlendFactor::SrcAlphaSaturate => wgpu::BlendFactor::SrcAlphaSaturated,
        Dx9BlendFactor::ConstantColor | Dx9BlendFactor::ConstantAlpha => wgpu::BlendFactor::Constant,
        Dx9BlendFactor::OneMinusConstantColor | Dx9BlendFactor::OneMinusConstantAlpha => wgpu::BlendFactor::OneMinusConstant,
    }
}

/// `blend` as wgpu's state (the same function on colour and alpha, as
/// `glBlendFunc` sets it; min and max take factors one), and the blend
/// constant it reads: the stored ARGB as RGBA, or its alpha in every
/// channel where a factor is a constant-alpha one.
pub fn h2_blend(blend: Option<Dx9Blend>) -> (BlendKey, Option<[f64; 4]>) {
    let Some(blend) = blend else { return (BlendKey::NONE, None) };
    let operation = match blend.equation {
        Dx9BlendEquation::Add => wgpu::BlendOperation::Add,
        Dx9BlendEquation::Subtract => wgpu::BlendOperation::Subtract,
        Dx9BlendEquation::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
        Dx9BlendEquation::Min => wgpu::BlendOperation::Min,
        Dx9BlendEquation::Max => wgpu::BlendOperation::Max,
    };
    let extreme = matches!(operation, wgpu::BlendOperation::Min | wgpu::BlendOperation::Max);
    let (src_factor, dst_factor) =
        if extreme { (wgpu::BlendFactor::One, wgpu::BlendFactor::One) } else { (blend_factor(blend.source), blend_factor(blend.destination)) };
    let component = wgpu::BlendComponent { src_factor, dst_factor, operation };
    let [alpha, red, green, blue] = blend.constant.map(|value| f64::from(value) / 255.0);
    let constant_alpha = |factor| matches!(factor, Dx9BlendFactor::ConstantAlpha | Dx9BlendFactor::OneMinusConstantAlpha);
    let constant = if constant_alpha(blend.source) || constant_alpha(blend.destination) { [alpha; 4] } else { [red, green, blue, alpha] };
    let reads_constant = !extreme && [src_factor, dst_factor].iter().any(|f| matches!(f, wgpu::BlendFactor::Constant | wgpu::BlendFactor::OneMinusConstant));
    (BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component })), reads_constant.then_some(constant))
}

/// A GL depth compare under reversed depth.
pub fn reversed_compare(compare: Dx9Compare) -> wgpu::CompareFunction {
    match compare {
        Dx9Compare::Never => wgpu::CompareFunction::Never,
        Dx9Compare::Less => wgpu::CompareFunction::Greater,
        Dx9Compare::Equal => wgpu::CompareFunction::Equal,
        Dx9Compare::LessOrEqual => wgpu::CompareFunction::GreaterEqual,
        Dx9Compare::Greater => wgpu::CompareFunction::Less,
        Dx9Compare::NotEqual => wgpu::CompareFunction::NotEqual,
        Dx9Compare::GreaterOrEqual => wgpu::CompareFunction::LessEqual,
        Dx9Compare::Always => wgpu::CompareFunction::Always,
    }
}

/// `pass`'s own state, as `dx9_pass_state` sets it: GL writes no depth
/// with its test off, so neither does this.
pub fn h2_pass_state(pass: &Dx9DrawPass, show_backfaces: bool) -> (PassState, Option<[f64; 4]>) {
    let (blend, constant) = h2_blend(pass.blend);
    let (depth_compare, depth_write) = match pass.depth.compare {
        Some(compare) => (CompareKey::new(reversed_compare(compare)), pass.depth.write),
        None => (CompareKey::new(wgpu::CompareFunction::Always), false),
    };
    let mut mask = 0u8;
    for (on, bit) in pass.channels.iter().zip([wgpu::ColorWrites::RED, wgpu::ColorWrites::GREEN, wgpu::ColorWrites::BLUE, wgpu::ColorWrites::ALPHA]) {
        if *on {
            mask |= bit.bits() as u8;
        }
    }
    let cull = match pass.cull {
        Dx9Cull::Frame if show_backfaces => CullKey::NONE,
        Dx9Cull::Frame | Dx9Cull::Back => CullKey::BACK,
        Dx9Cull::Front => CullKey::FRONT,
        Dx9Cull::None => CullKey::NONE,
    };
    let state = PassState { blend: [blend; 4], depth_write, depth_compare, cull, write_mask: [mask, 0, 0, 0], ..PassState::default() };
    (state, constant)
}

/// Where upload storage puts cube face `f` (`+X -X +Y -Y +Z -Z` in the
/// image): the game's slots, `+X +Y -X -Y +Z -Z` (as B-5's uploads).
const CUBE_STORAGE_ORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// How a generated level rounds a box sum that falls exactly on a half
/// (`sum % 4 == 2`). Only a map whose bitmap's levels are not known has a
/// generated chain (both paths upload a bitmap's stored levels), and the GL
/// preview builds it by [`MipTies::Up`] too (`materials::mip_below`): the
/// gate draws with `Up` and, below its bar, again with the other two, to
/// show how much of the difference such chains carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MipTies {
    /// `(sum + 2) / 4`, `materials::mip_below`: what both paths draw.
    Up,
    /// `(sum + 1) / 4`.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Down,
    /// To the even result.
    Even,
}

/// `level` (`width` × `height` RGBA8) box-filtered to the next level,
/// breaking ties by `ties`.
fn next_level_tied(level: &[u8], width: usize, height: usize, ties: MipTies) -> (Vec<u8>, usize, usize) {
    if ties == MipTies::Up {
        return mip_below(level, width, height);
    }
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
            for channel in 0..4 {
                let sum: u32 = ys.iter().flat_map(|&sy| xs.iter().map(move |&sx| u32::from(level[(sy * width + sx) * 4 + channel]))).sum();
                let (quotient, rest) = (sum / 4, sum % 4);
                let up = rest > 2 || (rest == 2 && ties == MipTies::Even && quotient % 2 == 1);
                out[(y * w + x) * 4 + channel] = (quotient + u32::from(up)) as u8;
            }
        }
    }
    (out, w, h)
}

/// `rgba` and a generated chain to 1×1, as `materials::generated_mips`
/// builds the GL preview's (with [`MipTies::Up`]).
fn chain(rgba: &[u8], width: usize, height: usize, ties: MipTies) -> (Vec<u8>, u32) {
    let mut bytes = rgba.to_vec();
    let (mut level, mut w, mut h, mut mips) = (rgba.to_vec(), width, height, 1);
    while w > 1 || h > 1 {
        let (next, nw, nh) = next_level_tied(&level, w, h, ties);
        bytes.extend_from_slice(&next);
        (level, w, h) = (next, nw, nh);
        mips += 1;
    }
    (bytes, mips)
}

/// A volume's levels to 1×1×1 (SW-H2CE), for a volume no bitmap stores
/// (MIP-RULE: a bitmap's volume, Halo 2's or Halo CE's, takes its stored
/// levels), as the GL preview has them:
/// `upload_image_linear` uploads a volume's top alone and asks GL for the
/// rest (`finish(TEXTURE_3D, true)`: `glGenerateMipmap`, sampled
/// `LINEAR_MIPMAP_LINEAR`). Each texel the mean of its 2×2×2 block, an odd
/// edge's last texel repeated, a ½ rounded up (`(sum + 4) / 8`, the volume
/// twin of `mip_below`; the driver's own rounding is not known). Before,
/// the wgpu volume kept one level, so a minified volume (the shields'
/// `plasma_shield_noise`, 32³, read at world-space coordinates that change
/// fastest at the silhouette) read full-contrast noise where GL reads the
/// averaged levels.
pub(in crate::app::model_preview) fn volume_chain(rgba: &[u8], width: usize, height: usize, depth: usize) -> (Vec<u8>, u32) {
    let mut bytes = rgba[..width * height * depth * 4].to_vec();
    let (mut level, mut w, mut h, mut d, mut mips) = (bytes.clone(), width, height, depth, 1);
    while w > 1 || h > 1 || d > 1 {
        let (nw, nh, nd) = ((w / 2).max(1), (h / 2).max(1), (d / 2).max(1));
        let mut next = vec![0u8; nw * nh * nd * 4];
        for z in 0..nd {
            let zs = [(2 * z).min(d - 1), (2 * z + 1).min(d - 1)];
            for y in 0..nh {
                let ys = [(2 * y).min(h - 1), (2 * y + 1).min(h - 1)];
                for x in 0..nw {
                    let xs = [(2 * x).min(w - 1), (2 * x + 1).min(w - 1)];
                    for channel in 0..4 {
                        let mut sum = 0u32;
                        for &sz in &zs {
                            for &sy in &ys {
                                for &sx in &xs {
                                    sum += u32::from(level[((sz * h + sy) * w + sx) * 4 + channel]);
                                }
                            }
                        }
                        next[((z * nh + y) * nw + x) * 4 + channel] = ((sum + 4) / 8) as u8;
                    }
                }
            }
        }
        bytes.extend_from_slice(&next);
        (level, w, h, d) = (next, nw, nh, nd);
        mips += 1;
    }
    (bytes, mips)
}

/// The levels `stored` holds past a flat top, as RGBA8 bytes one after the
/// other, when every one is a whole flat level: `upload_dx9_image`'s test
/// for taking them over a generated chain.
fn stored_flat_levels(stored: &[Image]) -> Option<Vec<&[u8]>> {
    stored
        .iter()
        .map(|level| match level {
            Image::Flat(flat) if flat.whole() => Some(&flat.rgba[..flat.width * flat.height * 4]),
            _ => None,
        })
        .collect()
}

/// The volume levels `stored` holds past the top, as RGBA8 bytes one after
/// the other, when every one is a whole volume level (`upload_image_linear`'s
/// test for taking them over the driver's chain).
fn stored_volume_levels(stored: &[Image]) -> Option<Vec<&[u8]>> {
    stored
        .iter()
        .map(|level| match level {
            Image::Volume { width, height, depth, rgba } if level.whole() => Some(&rgba[..width * height * depth * 4]),
            _ => None,
        })
        .collect()
}

/// Cube face `face`'s levels past the top in `stored`, when every one is a
/// whole cube level.
fn stored_face_levels(stored: &[Image], face: usize) -> Option<Vec<&[u8]>> {
    stored
        .iter()
        .map(|level| match level {
            Image::Cube { size, faces } if level.whole() => Some(&faces[face][..size * size * 4]),
            _ => None,
        })
        .collect()
}

/// `top` and the levels after it: the stored ones, else a generated chain
/// breaking ties by `ties`.
fn top_and_levels(top: &[u8], width: usize, height: usize, stored: Option<Vec<&[u8]>>, ties: MipTies) -> (Vec<u8>, u32) {
    match stored {
        Some(levels) => {
            let mut bytes = top[..width * height * 4].to_vec();
            levels.iter().for_each(|level| bytes.extend_from_slice(level));
            (bytes, levels.len() as u32 + 1)
        }
        None => chain(top, width, height, ties),
    }
}

/// A decoded map, as `upload_dx9_image` uploads it: linear texels, the
/// levels its bitmap stores (`mips`, from `h2_stored_mips`, else the ones
/// its decode registered, `materials::stored_levels`; a volume's too), and
/// only for an image no bitmap stores a generated chain (a volume's by
/// [`volume_chain`], as GL generates it).
struct H2ImageSource {
    image: Arc<Image>,
    mips: Option<Arc<[Image]>>,
    ties: MipTies,
}

impl TextureSource for H2ImageSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        if !self.image.whole() {
            return Err("an image short of its size".to_owned());
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let order = SubresourceOrder::ChainMajor;
        // MIP-RULE: the levels the bitmap stores (`mips`, else its decode's)
        // up to one cut short, as `upload_dx9_image` takes them; a chain only
        // for an image no bitmap stores.
        let levels = blam_render::rasterizer::rasterizer_textures::upload_levels(&self.image, self.mips.as_deref());
        let stored = levels.as_deref();
        Ok(match &*self.image {
            Image::Flat(image) => {
                let levels = stored.and_then(stored_flat_levels);
                let (bytes, mips) = top_and_levels(&image.rgba, image.width, image.height, levels, self.ties);
                OwnedTexture::Raw { format, kind: TextureKind::D2, width: image.width as u32, height: image.height as u32, mips, order, bytes }
            }
            Image::Cube { size, faces } => {
                let (mut bytes, mut mips) = (Vec::new(), 1);
                // Every face's levels, or none (already whole cube levels).
                let whole = stored.is_some_and(|stored| (0..6).all(|face| stored_face_levels(stored, face).is_some()));
                for face in CUBE_STORAGE_ORDER {
                    let levels = stored.filter(|_| whole).and_then(|stored| stored_face_levels(stored, face));
                    let (face_bytes, face_mips) = top_and_levels(&faces[face], *size, *size, levels, self.ties);
                    bytes.extend(face_bytes);
                    mips = face_mips;
                }
                OwnedTexture::Raw { format, kind: TextureKind::Cube, width: *size as u32, height: *size as u32, mips, order, bytes }
            }
            Image::Volume { width, height, depth, rgba } => {
                // SH-GAME: the levels the bitmap stores (`h2_stored_mips`:
                // the shields' 32³ `plasma_shield_noise` keeps 5 past the
                // top, created and sampled as stored, `halo2_tag_test`
                // 0x90AEE0), as the GL preview uploads them; `volume_chain`
                // only where none are known (Halo CE's, GL's
                // `glGenerateMipmap` there).
                let (bytes, mips) = match stored.and_then(stored_volume_levels) {
                    Some(levels) => {
                        let mut bytes = rgba[..width * height * depth * 4].to_vec();
                        levels.iter().for_each(|level| bytes.extend_from_slice(level));
                        (bytes, levels.len() as u32 + 1)
                    }
                    None => volume_chain(rgba, *width, *height, *depth),
                };
                OwnedTexture::Raw { format, kind: TextureKind::D3(*depth as u32), width: *width as u32, height: *height as u32, mips, order, bytes }
            }
        })
    }
}

/// One texel of `rgba` in every layer of `kind`: the GL placeholders.
struct SolidSource {
    kind: InterfaceTextureKind,
    rgba: [u8; 4],
}

impl TextureSource for SolidSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let kind = match self.kind {
            InterfaceTextureKind::D2 => TextureKind::D2,
            InterfaceTextureKind::D2Array => TextureKind::D2Array(1),
            InterfaceTextureKind::Cube => TextureKind::Cube,
            InterfaceTextureKind::D3 => TextureKind::D3(1),
        };
        let bytes = self.rgba.repeat(kind.layers() as usize);
        Ok(OwnedTexture::Raw { format: wgpu::TextureFormat::Rgba8Unorm, kind, width: 1, height: 1, mips: 1, order: SubresourceOrder::ChainMajor, bytes })
    }
}

/// The side of `upload_normalization_cube`'s faces.
const NORMALIZATION_SIZE: usize = 64;

/// The cube that normalizes a vector by sampling it (`normalization_face`).
struct NormalizationSource;

impl TextureSource for NormalizationSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let bytes = CUBE_STORAGE_ORDER.iter().flat_map(|&face| normalization_face(face, NORMALIZATION_SIZE)).collect();
        let side = NORMALIZATION_SIZE as u32;
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: TextureKind::Cube,
            width: side,
            height: side,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes,
        })
    }
}

fn solid(kind: InterfaceTextureKind, rgba: [u8; 4]) -> MaterialTexture {
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] };
    MaterialTexture { key: TextureKey::new(&format!("<halo2 solid {kind:?} {rgba:?}>"), 0), sampler, source: Arc::new(SolidSource { kind, rgba }) }
}

/// What a dx9 unit is bound to in the GL preview, as a material texture:
/// an image with the levels its bitmap stores (`mips`), or a generated
/// chain breaking ties by `ties`.
/// One image (with its stored levels) bound as a pass unit binds a map: a
/// flipbook's image (`level::H2LevelPassMaterial`).
pub(super) fn flipbook_texture(image: &Arc<Image>, mips: Option<&Arc<[Image]>>, kind: InterfaceTextureKind) -> MaterialTexture {
    unit_texture(Some(&Dx9TextureSource::Image(Some(Arc::clone(image)))), mips, kind, MipTies::Up)
}

fn unit_texture(source: Option<&Dx9TextureSource>, mips: Option<&Arc<[Image]>>, kind: InterfaceTextureKind, ties: MipTies) -> MaterialTexture {
    unit_texture_with(source, mips, kind, ties, None)
}

/// [`unit_texture`], a `Gel` unit bound to `gel` where a gel light gives
/// one (`draw_dx9_layer`'s `gel_now`; the white placeholder without).
fn unit_texture_with(source: Option<&Dx9TextureSource>, mips: Option<&Arc<[Image]>>, kind: InterfaceTextureKind, ties: MipTies, gel: Option<&Arc<Image>>) -> MaterialTexture {
    if let (Some(Dx9TextureSource::Gel), Some(gel), InterfaceTextureKind::D2) = (source, gel, kind) {
        return unit_texture(Some(&Dx9TextureSource::Image(Some(Arc::clone(gel)))), None, kind, ties);
    }
    // A unit with nothing: `draw_dx9_layer`'s placeholder of its kind.
    let placeholder = || match kind {
        InterfaceTextureKind::D2 | InterfaceTextureKind::D2Array => solid(kind, [255; 4]),
        _ => solid(kind, [0, 0, 0, 255]),
    };
    match source {
        Some(Dx9TextureSource::Image(Some(image))) => {
            let sampler = match &**image {
                Image::Flat(flat) => {
                    let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
                    SamplerState { address: [wrap(flat.repeat_x), wrap(flat.repeat_y), wgpu::AddressMode::Repeat], ..SamplerState::wrap() }
                }
                Image::Cube { .. } => SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], ..SamplerState::wrap() },
                Image::Volume { .. } => SamplerState::wrap(),
            };
            // A game bitmap goes up as its stored levels at its own size,
            // as `upload_dx9_image`'s texture is created (H4-WARTHOG); the
            // capped decode only for what has none.
            if let Some((key, source)) = blam_render::render_methods::render_method_submit::stored_blocks_texture(image, stored_texels(image), true) {
                return MaterialTexture { key, sampler, source };
            }
            let address = Arc::as_ptr(image) as usize;
            let name = match ties {
                MipTies::Up => format!("<halo2 image {address:x}>"),
                other => format!("<halo2 image {address:x} ties {other:?}>"),
            };
            let key = TextureKey::new(&name, 0);
            MaterialTexture { key, sampler, source: Arc::new(H2ImageSource { image: image.clone(), mips: mips.cloned(), ties }) }
        }
        Some(Dx9TextureSource::Normalization) => MaterialTexture {
            key: TextureKey::new("<halo2 normalization cube>", 0),
            sampler: SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] },
            source: Arc::new(NormalizationSource),
        },
        Some(Dx9TextureSource::Texaccum) => MaterialTexture::frame(TEXACCUM_TARGET, SamplerState::point_clamp()),
        Some(Dx9TextureSource::FrameCopy) => MaterialTexture::frame(FRAME_COPY_TARGET, SamplerState::point_clamp()),
        Some(Dx9TextureSource::Falloff) if kind == InterfaceTextureKind::D3 => solid(kind, [255; 4]),
        Some(Dx9TextureSource::Gel) if kind == InterfaceTextureKind::D2 => solid(kind, [255; 4]),
        _ => placeholder(),
    }
}

/// How a game bitmap's stored texels read: MCC creates the signed formats
/// (`v8u8`, `q8w8v8u8`, `v16u16`) as `_SNORM` textures (the water's
/// [`super::water::SIGNED_FORMATS`]), so a bump map read through a
/// dependent read (`water_pool`'s `bumpenv` texbem) ripples about 0, not
/// about ½ (H2-TUNNEL); everything else is linear.
fn stored_texels(image: &Image) -> blam_sim::bitmaps::bitmap_images::ImageTexels {
    use blam_tags::bitmap::BitmapFormat as F;
    use blam_sim::bitmaps::bitmap_images::ImageTexels;
    match crate::app::model_preview::gen3::materials::stored_blocks(image).map(|blocks| blocks.format) {
        Some(F::V8u8 | F::Q8w8v8u8 | F::V16u16) => ImageTexels::Signed,
        _ => ImageTexels::Linear,
    }
}

/// A decoded image as a material texture sampled by `sampler` (W9d: the
/// level's `LIGHT falloff` volume, `globals.rasterizer data.distance
/// attenuation`).
pub fn image_texture(image: &Arc<Image>, kind: InterfaceTextureKind, sampler: SamplerState) -> MaterialTexture {
    MaterialTexture { sampler, ..unit_texture(Some(&Dx9TextureSource::Image(Some(Arc::clone(image)))), None, kind, MipTies::Up) }
}

/// The textures `interface` binds (`s<slot>` each), in its order, from
/// `pass`'s units.
pub fn pass_textures(pass: &Dx9DrawPass, interface: &WgpuInterface) -> Vec<MaterialTexture> {
    pass_textures_tied(pass, interface, MipTies::Up)
}

/// [`pass_textures`] with generated chains breaking ties by `ties`.
fn pass_textures_tied(pass: &Dx9DrawPass, interface: &WgpuInterface, ties: MipTies) -> Vec<MaterialTexture> {
    pass_textures_with(pass, interface, ties, None)
}

/// [`pass_textures_tied`] with a gel light's `gel`: on the `Gel` unit and
/// the gel mask's `u_gel_map` (`GEL_UNIT`). The self shadow's mask reads
/// the map (`u_shadow_map`, `SHADOW_MAP_UNIT`) as the frame's
/// [`SHADOW_MAP_TARGET`].
fn pass_textures_with(pass: &Dx9DrawPass, interface: &WgpuInterface, ties: MipTies, gel: Option<&Arc<Image>>) -> Vec<MaterialTexture> {
    interface
        .textures
        .iter()
        .map(|binding| {
            match binding.name.as_str() {
                "u_shadow_map" => return MaterialTexture::frame(SHADOW_MAP_TARGET, SamplerState::point_clamp()),
                "u_gel_map" => return unit_texture_with(Some(&Dx9TextureSource::Gel), None, binding.kind, ties, gel),
                _ => {}
            }
            let slot = binding.name.strip_prefix('s').and_then(|slot| slot.parse::<u32>().ok());
            let unit = pass.textures.iter().find(|unit| Some(unit.slot) == slot);
            let mut texture = unit_texture_with(unit.map(|unit| &unit.source), unit.and_then(|unit| unit.mips.as_ref()), binding.kind, ties, gel);
            if let Some(modes) = unit.and_then(unit_address) {
                texture.sampler.address = modes;
            }
            texture
        })
        .collect()
}

/// `unit`'s own address modes from its pass (`Dx9DrawTexture::address`,
/// MCC's `AddressU/V/W` for every stage of every pass, H2-TUNNEL), when it
/// is bound to a flat image: targets, generated maps, cubes and volumes
/// keep their own samplers. `None` keeps the bitmap's own.
pub(in crate::app::model_preview) fn unit_address(unit: &blam_render::render_methods::render_method_submit_dx9::Dx9DrawTexture) -> Option<[wgpu::AddressMode; 3]> {
    use blam_sim::render_methods::render_state_dx9::Dx9Address;
    let Dx9TextureSource::Image(Some(image)) = &unit.source else { return None };
    if !matches!(**image, Image::Flat(_)) {
        return None;
    }
    let mode = |address: Dx9Address| match address {
        Dx9Address::Wrap => wgpu::AddressMode::Repeat,
        Dx9Address::Mirror => wgpu::AddressMode::MirrorRepeat,
        Dx9Address::Clamp => wgpu::AddressMode::ClampToEdge,
    };
    unit.address.map(|modes| modes.map(mode))
}

/// `values` written at `member`'s place in `bytes` (the block past the
/// header): a value's components, or an array's elements on its stride.
pub(super) fn write_member(bytes: &mut [u8], member: &UniformMember, values: &[f32]) {
    let Some(base) = (member.offset as usize).checked_sub(HEADER_BYTES) else { return };
    let width = match member.ty {
        ValueType::Float => 1,
        ValueType::Vec2 => 2,
        ValueType::Vec3 => 3,
        ValueType::Vec4 => 4,
        ValueType::Mat4 => 16,
        _ => return,
    };
    let stride = if member.count > 1 { member.stride.max(16) as usize } else { 0 };
    for (element, chunk) in values.chunks(width).take(member.count.max(1) as usize).enumerate() {
        for (component, value) in chunk.iter().enumerate() {
            let at = base + element * stride + component * 4;
            if let Some(slot) = bytes.get_mut(at..at + 4) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
    }
}

/// One resolved dx9 pass as a material (see the module doc).
pub struct H2PassMaterial {
    entry: EntryName,
    pass: Dx9DrawPass,
    /// The preview material whose pass it is (its owner's values).
    material: usize,
    /// The light a light layer's pass draws under: a default light, or an
    /// object's own light, which [`Self::set_light`] moves every frame.
    light: Mutex<Option<Dx9Light>>,
    /// A gel light's rows (`u_gel_rows`), which [`Self::set_gel_rows`]
    /// moves every frame (SW-H2b).
    gel_rows: Mutex<Option<[[f32; 4]; 4]>>,
    /// The gel its textures bind, a gel light's.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    gel: Option<Arc<Image>>,
    stages: H2Stages,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    blend_constant: Option<[f64; 4]>,
    /// The block past the header, as [`Self::bake`] last wrote it.
    block: Mutex<Vec<u8>>,
}

impl H2PassMaterial {
    /// `pass` of preview material `material`, drawn for `entry` (under
    /// `light`, for a light's layer), or why it cannot draw.
    #[cfg(test)]
    pub fn new(pass: &Dx9DrawPass, material: usize, entry: EntryName, light: Option<Dx9Light>, show_backfaces: bool) -> Result<Self, String> {
        Self::on_layout(pass, material, entry, light, show_backfaces, h2_skinned_layout().id())
    }

    /// [`Self::new`] for a mesh whose layout id is `layout` (the object
    /// vertex with the PRT stream bound beside it, when PRT is on), and a
    /// PRT stage through [`object_pass_stages`].
    #[cfg(test)]
    pub fn on_layout(pass: &Dx9DrawPass, material: usize, entry: EntryName, light: Option<Dx9Light>, show_backfaces: bool, layout: VertexLayoutId) -> Result<Self, String> {
        Self::with_gel(pass, material, entry, light, show_backfaces, layout, None)
    }

    /// [`Self::on_layout`] for a gel light's pass, binding its `gel`
    /// (SW-H2b).
    pub fn with_gel(
        pass: &Dx9DrawPass,
        material: usize,
        entry: EntryName,
        light: Option<Dx9Light>,
        show_backfaces: bool,
        layout: VertexLayoutId,
        gel: Option<&Arc<Image>>,
    ) -> Result<Self, String> {
        let stages = object_pass_stages(pass)?;
        let (state, blend_constant) = h2_pass_state(pass, show_backfaces);
        let pass_ref = PassRef { vertex: stages.vertex.id(), fragment: Some(stages.fragment.id()), layout, interface: Some(stages.interface.clone()), state };
        let textures = pass_textures_with(pass, &stages.interface, MipTies::Up, gel);
        let size = stages.interface.block.as_ref().map_or(0, |block| (block.size as usize).saturating_sub(HEADER_BYTES));
        Ok(Self {
            entry,
            pass: pass.clone(),
            material,
            light: Mutex::new(light),
            gel_rows: Mutex::new(None),
            gel: gel.cloned(),
            stages,
            pass_ref,
            textures,
            blend_constant,
            block: Mutex::new(vec![0; size]),
        })
    }

    /// The light its next [`Self::bake`] draws under (an object light's
    /// place, size and colour this frame).
    pub fn set_light(&self, light: Dx9Light) {
        *self.light.lock().unwrap_or_else(PoisonError::into_inner) = Some(light);
    }

    /// The light it draws under, if a light layer's.
    pub fn light(&self) -> Option<Dx9Light> {
        *self.light.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The gel rows its next [`Self::bake`] draws under (a gel light's
    /// frustum this frame, `H2GelRows::rows`).
    pub fn set_gel_rows(&self, rows: [[f32; 4]; 4]) {
        *self.gel_rows.lock().unwrap_or_else(PoisonError::into_inner) = Some(rows);
    }

    /// The gel rows it draws under, if a gel light's.
    pub fn gel_rows(&self) -> Option<[[f32; 4]; 4]> {
        *self.gel_rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// This pass under `stencil` (the self shadow's marking or test, SW-H2b;
    /// the stage sets the reference).
    pub fn with_stencil(mut self, stencil: StencilKey) -> Self {
        self.pass_ref.state.stencil = stencil;
        self
    }

    /// Its pass state (tests).
    #[cfg(test)]
    pub fn state(&self) -> &PassState {
        &self.pass_ref.state
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn entry(&self) -> EntryName {
        self.entry
    }

    /// This pass with its maps' generated chains breaking ties by `ties`
    /// (the gate's measure of what the chain carries), its block as last
    /// baked.
    #[cfg(test)]
    pub fn retied(&self, ties: MipTies) -> Self {
        Self {
            entry: self.entry,
            pass: self.pass.clone(),
            material: self.material,
            light: Mutex::new(self.light()),
            gel_rows: Mutex::new(self.gel_rows()),
            gel: self.gel.clone(),
            stages: self.stages.clone(),
            pass_ref: self.pass_ref.clone(),
            textures: pass_textures_with(&self.pass, &self.stages.interface, ties, self.gel.as_ref()),
            blend_constant: self.blend_constant,
            block: Mutex::new(self.block_bytes()),
        }
    }

    /// The block's values for `frame` drawn at `size` (see the module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let Some(block) = self.stages.interface.block.as_ref() else { return };
        let light = self.light();
        let mut values = PassValues::of(&self.pass, self.material, light.as_ref(), frame, size);
        values.gel_rows = self.gel_rows();
        let mut bytes = vec![0u8; (block.size as usize).saturating_sub(HEADER_BYTES)];
        for member in &block.members {
            if let Some(found) = values.value(&member.name) {
                write_member(&mut bytes, member, &found);
            }
        }
        *self.block.lock().unwrap_or_else(PoisonError::into_inner) = bytes;
    }

    /// The pass in a line, for a gate's breakdown: its vertex stage, pixel
    /// shader key, blend and depth.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn describe(&self) -> String {
        format!("{:?} psh {:x} blend {:?} depth {:?}", self.pass.stage, self.pass.fragment.key(), self.pass.blend, self.pass.depth)
    }

    /// The block as last baked (tests).
    pub fn block_bytes(&self) -> Vec<u8> {
        self.block.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// What a pass's members take for one frame.
struct PassValues<'a> {
    pass: &'a Dx9DrawPass,
    frame: &'a ModelGpuFrame,
    light: Option<&'a Dx9Light>,
    size: [u32; 2],
    eye: [f32; 3],
    rows: [[f32; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS],
    tints: ([f32; 4], [f32; 4]),
    direct: [f32; 3],
    constants: HashMap<u32, [f32; 4]>,
    /// A gel light's rows, else none (`gel_now` unset: never written).
    gel_rows: Option<[[f32; 4]; 4]>,
}

impl<'a> PassValues<'a> {
    fn of(pass: &'a Dx9DrawPass, material: usize, light: Option<&'a Dx9Light>, frame: &'a ModelGpuFrame, size: [u32; 2]) -> Self {
        let (outputs, change_colors) = (frame.outputs_of(material), frame.change_colors_of(material));
        let clock = Dx9Clock { time: frame.time, values: frame.function_values_of(material) };
        // `light_follows_camera` is Halo 2's default (no override).
        let direct = if frame.default_lights || !pass.stage.is_lightmap() { pass.light_direct } else { frame.dx9_object_light().map(|value| -value) };
        let mut constants = HashMap::new();
        for (register, value) in &pass.constants {
            let mut value = *value;
            pass.animate_constant(*register, &mut value, clock);
            if let Some(animation) = &pass.own_animation {
                animation.constant(*register, &mut value, frame.time, &change_colors, &outputs);
                if animation.eye_register() == Some(*register) {
                    let [x, y, z] = unrotate_view_vector(frame.camera.yaw, frame.camera.pitch, [0.0, -1.0, 0.0]);
                    value = [x, y, z, 1.0];
                }
            }
            for (changed, component, channel) in &pass.change_colors {
                if changed == register {
                    value[*component] = change_colors[*channel][*component];
                }
            }
            for (changed, component) in &pass.camo_amounts {
                if changed == register {
                    value[*component] = if frame.active_camo { 1.0 } else { 0.0 };
                }
            }
            if let Some(light) = light {
                for (changed, component) in &pass.light_colors {
                    if changed == register {
                        value[*component] = light.color[*component];
                    }
                }
            }
            constants.insert(*register, value);
        }
        Self {
            pass,
            frame,
            light,
            size,
            eye: eye_position(&frame.camera),
            rows: pass.texture_rows_at(clock, &outputs),
            tints: pass.tints_at(clock),
            direct,
            constants,
            gel_rows: None,
        }
    }

    /// Member `name`'s floats; `None` leaves it zero, as an unset GL uniform.
    fn value(&self, name: &str) -> Option<Vec<f32>> {
        let camera = &self.frame.camera;
        let axis = |axis: [f32; 3]| unrotate_view_vector(camera.yaw, camera.pitch, axis).to_vec();
        Some(match name {
            "u_center" => camera.center.to_vec(),
            "u_scale" => vec![camera.scale],
            "u_angles" => vec![camera.yaw, camera.pitch],
            "u_clip_scale" => camera.clip_scale.to_vec(),
            "u_clip_offset" => camera.clip_offset.to_vec(),
            "u_depth_scale" => vec![camera.depth_scale],
            "u_depth_map" => camera.depth_map.to_vec(),
            "u_perspective" => vec![camera.perspective],
            "u_animated" => vec![if self.frame.bones.is_some() { 1.0 } else { 0.0 }],
            "u_bones" => self.frame.bones.as_ref()?.as_flattened().to_vec(),
            "u_eye" => self.eye.to_vec(),
            "u_view_size" => vec![self.size[0] as f32, self.size[1] as f32],
            "u_view_right" => axis([1.0, 0.0, 0.0]),
            "u_view_up" => axis([0.0, 0.0, 1.0]),
            "u_view_back" => axis([0.0, -1.0, 0.0]),
            "u_texture_rows" => self.rows.as_flattened().to_vec(),
            "u_tint_facing" => self.tints.0.to_vec(),
            "u_tint_glancing" => self.tints.1.to_vec(),
            "u_reflection_scale" => vec![DX9_REFLECTION_SCALE],
            "u_light_direct" => self.direct.to_vec(),
            "u_light_indirect" => self.pass.light_indirect.to_vec(),
            "u_light_position" => self.light?.position.to_vec(),
            "u_light_falloff" => vec![0.5 / self.light?.radius],
            // `H2Binds::bind_own_vertex_lighting`: the object's clusters
            // lit by the object path's light (shadowed under a light, as
            // the self shadow's second draw), else the model's own; its
            // direction alike.
            "u_prt" => {
                let prt = self.frame.preview.h2.prt.as_ref()?;
                let clusters = match &self.frame.h2.prt_clusters {
                    Some([lit, shadowed]) => {
                        if self.light.is_some() {
                            shadowed
                        } else {
                            lit
                        }
                    }
                    None => &prt.clusters,
                };
                clusters.as_flattened().to_vec()
            }
            "u_prt_light" => {
                let prt = self.frame.preview.h2.prt.as_ref()?;
                if self.frame.h2.prt_clusters.is_some() { self.frame.dx9_object_light().to_vec() } else { prt.light.to_vec() }
            }
            // `bind_dx9_uniforms`: the self shadow's light matrix, toward
            // `ShadowStyle::dx9`'s light (the key light under the default
            // lights, else the object path's).
            "u_shadow_matrix" => shadow_matrix(&self.frame.preview, dx9_shadow_toward(self.frame)).to_vec(),
            "u_gel_rows" => self.gel_rows?.as_flattened().to_vec(),
            "zwriteout" => vec![1.0; 4],
            _ if name == DEPTH_BIAS_MEMBER => vec![self.pass.depth_bias],
            _ => {
                let register = name.strip_prefix('c')?.parse::<u32>().ok()?;
                self.constants.get(&register)?.to_vec()
            }
        })
    }
}

impl MaterialPasses for H2PassMaterial {
    /// The pass for its own entry, on the preview's vertex whatever `vertex`
    /// the executor names.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if entry == self.entry { self.block_bytes() } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if entry == self.entry { self.blend_constant } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::bitmaps::bitmap_images::ImageTexels;
    use blam_render::rasterizer::rasterizer_textures::generated_mips;
    use blam_render::render_methods::render_method_submit::next_level;
    use blam_sim::render_methods::render_state_dx9::Dx9Depth;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;

    fn pass() -> Dx9DrawPass {
        Dx9DrawPass::new(Dx9VertexStage::Default, String::from("#version 330\nvoid main() {}\n"), Dx9Depth::default())
    }

    /// The pass reader's `cull state` (`h2::shader::passes::cull_from_mode`):
    /// `none` draws both sides and `CCW` culls the front faces, whatever
    /// Render Backfaces says; only the ordinary (`Frame`) culling follows it.
    #[test]
    fn a_pass_cull_state_survives_render_backfaces() {
        let mut none = pass();
        none.cull = Dx9Cull::None;
        assert_eq!(h2_pass_state(&none, false).0.cull, CullKey::NONE);
        let mut ccw = pass();
        ccw.cull = Dx9Cull::Front;
        assert_eq!(h2_pass_state(&ccw, false).0.cull, CullKey::FRONT);
        assert_eq!(h2_pass_state(&ccw, true).0.cull, CullKey::FRONT);
        // The control: the default pass culls back faces.
        assert_eq!(h2_pass_state(&pass(), false).0.cull, CullKey::BACK);
    }

    /// GL's depth, reversed: `Less` passes nearer, which is greater here;
    /// equal stays equal; a test that is off writes nothing even with its
    /// mask on (GL's rule), and the channels become the write mask.
    #[test]
    fn pass_state_reverses_depth_and_keeps_gl_rules() {
        let mut lit = pass();
        lit.depth = Dx9Depth { compare: Some(Dx9Compare::LessOrEqual), write: true };
        let (state, constant) = h2_pass_state(&lit, false);
        assert_eq!(state.depth_compare.function(), wgpu::CompareFunction::GreaterEqual);
        assert!(state.depth_write && constant.is_none());
        assert_eq!((state.cull, state.write_mask[0]), (CullKey::BACK, 0xF));
        assert_eq!(h2_pass_state(&lit, true).0.cull, CullKey::NONE, "Render Backfaces draws both sides of a frame-culled pass");
        lit.depth = Dx9Depth { compare: Some(Dx9Compare::Equal), write: false };
        lit.channels = [true, true, true, false];
        let (equal, _) = h2_pass_state(&lit, false);
        assert_eq!((equal.depth_compare.function(), equal.write_mask[0]), (wgpu::CompareFunction::Equal, 0x7));
        lit.depth = Dx9Depth { compare: None, write: true };
        let (off, _) = h2_pass_state(&lit, false);
        assert_eq!(off.depth_compare.function(), wgpu::CompareFunction::Always);
        assert!(!off.depth_write, "no depth test, no depth write");
        // The control: the unreversed function is not what is set.
        assert_ne!(reversed_compare(Dx9Compare::Less), wgpu::CompareFunction::Less);
    }

    /// A constant-colour blend reads the stored ARGB as RGBA; a
    /// constant-alpha one reads alpha in every channel; min and max ignore
    /// their factors; no blend is none.
    #[test]
    fn blends_map_their_factors_and_constants() {
        let blend = |source, destination, equation| Dx9Blend { equation, source, destination, constant: [51, 102, 153, 204] };
        let (key, constant) = h2_blend(Some(blend(Dx9BlendFactor::ConstantColor, Dx9BlendFactor::One, Dx9BlendEquation::Add)));
        let state = key.state().unwrap();
        assert_eq!(state.color.src_factor, wgpu::BlendFactor::Constant);
        assert_eq!(constant, Some([0.4, 0.6, 0.8, 0.2]));
        let (_, alpha) = h2_blend(Some(blend(Dx9BlendFactor::ConstantAlpha, Dx9BlendFactor::OneMinusConstantAlpha, Dx9BlendEquation::Add)));
        assert_eq!(alpha, Some([0.2; 4]));
        let (max, none) = h2_blend(Some(blend(Dx9BlendFactor::DstColor, Dx9BlendFactor::Zero, Dx9BlendEquation::Max)));
        let max = max.state().unwrap();
        assert_eq!((max.color.src_factor, max.color.dst_factor, max.color.operation), (wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendOperation::Max));
        assert!(none.is_none(), "max reads no constant");
        let (multiply, _) = h2_blend(Some(blend(Dx9BlendFactor::DstColor, Dx9BlendFactor::Zero, Dx9BlendEquation::Add)));
        assert_eq!(multiply.state().unwrap().alpha.src_factor, wgpu::BlendFactor::Dst, "alpha blends by the same function");
        assert_eq!(h2_blend(None), (BlendKey::NONE, None));
    }

    /// Units bind what the GL preview binds: the frame's targets for the
    /// texaccum and the copy, placeholders by kind, the normalization cube.
    #[test]
    fn units_bind_the_gl_previews_sources() {
        let texaccum = unit_texture(Some(&Dx9TextureSource::Texaccum), None, InterfaceTextureKind::D2, MipTies::Up);
        assert_eq!(texaccum.frame_target(), Some(TEXACCUM_TARGET));
        let copy = unit_texture(Some(&Dx9TextureSource::FrameCopy), None, InterfaceTextureKind::D2, MipTies::Up);
        assert_eq!(copy.frame_target(), Some(FRAME_COPY_TARGET));
        let load = |texture: &MaterialTexture| match texture.source.load().unwrap() {
            OwnedTexture::Raw { kind, bytes, .. } => (kind, bytes),
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        };
        assert_eq!(load(&unit_texture(Some(&Dx9TextureSource::Image(None)), None, InterfaceTextureKind::D2, MipTies::Up)), (TextureKind::D2, vec![255; 4]));
        let (kind, bytes) = load(&unit_texture(None, None, InterfaceTextureKind::Cube, MipTies::Up));
        assert_eq!((kind, &bytes[..4]), (TextureKind::Cube, &[0, 0, 0, 255][..]), "an unbound cube is black");
        assert_eq!(load(&unit_texture(Some(&Dx9TextureSource::Falloff), None, InterfaceTextureKind::D3, MipTies::Up)).1, vec![255; 4], "the falloff is a white volume");
        let (kind, bytes) = load(&unit_texture(Some(&Dx9TextureSource::Normalization), None, InterfaceTextureKind::Cube, MipTies::Up));
        assert_eq!((kind, bytes.len()), (TextureKind::Cube, 6 * 64 * 64 * 4));
        // Storage face 1 is +Y (GL face 2): its middle texel points up y.
        let texel = 64 * 64 * 4 + (32 * 64 + 32) * 4;
        assert!(bytes[texel + 1] > 250, "{:?}", &bytes[texel..texel + 4]);
    }

    /// The tie rules differ only on a box sum that is an exact half: up is
    /// Halo 3's `next_level`; down and even part from it there alone.
    #[test]
    fn mip_ties_part_only_on_exact_halves() {
        // One 2×2 block per channel: sums 6 (tie, 1.5), 10 (tie, 2.5), 5 and 7.
        let level = [1, 2, 1, 1, 2, 3, 1, 2, 1, 2, 2, 2, 2, 3, 1, 2];
        let first = |ties| next_level_tied(&level, 2, 2, ties).0;
        assert_eq!(first(MipTies::Up), next_level(&level, 2, 2, ImageTexels::Linear).0);
        assert_eq!(first(MipTies::Up), vec![2, 3, 1, 2]);
        assert_eq!(first(MipTies::Down), vec![1, 2, 1, 2]);
        assert_eq!(first(MipTies::Even), vec![2, 2, 1, 2]);
    }

    /// SW-H2CE: a volume loads its whole chain, as GL's `glGenerateMipmap`
    /// of the GL preview's volume: a 2×2×2 block's mean (½ up) per level,
    /// down to 1×1×1, an odd edge repeated; the control: the top alone
    /// (what the volume loaded before) is one level, not four.
    #[test]
    fn a_volume_loads_its_generated_chain() {
        // 4×2×2: levels 4×2×2, 2×1×1, 1×1×1.
        let top: Vec<u8> = (0..16u8).flat_map(|at| [at * 10, 0, 255, 3]).collect();
        let (bytes, mips) = volume_chain(&top, 4, 2, 2);
        assert_eq!(mips, 3);
        assert_eq!(bytes.len(), (16 + 2 + 1) * 4);
        assert_eq!(&bytes[..64], &top[..]);
        // Texel (0,0,0) of level 1: x 0..1, y 0..1, z 0..1 → indices 0,1,4,5,8,9,12,13.
        let mean = |indices: &[u8]| (indices.iter().map(|at| u32::from(*at) * 10).sum::<u32>() + 4) / 8;
        assert_eq!(u32::from(bytes[64]), mean(&[0, 1, 4, 5, 8, 9, 12, 13]));
        assert_eq!(u32::from(bytes[68]), mean(&[2, 3, 6, 7, 10, 11, 14, 15]));
        assert_eq!(&bytes[65..68], &[0, 255, 3], "a constant channel stays");
        // ½ rounds up: eight texels summing to 4 make 1, to 3 make 0.
        let ones: Vec<u8> = (0..8).flat_map(|at| [u8::from(at < 4), 0, 0, 0]).collect();
        assert_eq!(volume_chain(&ones, 2, 2, 2).0[32], 1);
        let fewer: Vec<u8> = (0..8).flat_map(|at| [u8::from(at < 3), 0, 0, 0]).collect();
        assert_eq!(volume_chain(&fewer, 2, 2, 2).0[32], 0);
        let image = Image::volume_of(4, 2, 2, top);
        match (H2ImageSource { image: Arc::new(image), mips: None, ties: MipTies::Up }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes: loaded, kind, .. } => {
                assert_eq!((kind, mips), (TextureKind::D3(2), 3), "the control: the top alone would be one level");
                assert_eq!(loaded, bytes);
            }
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        }
    }

    /// SH-GAME: a volume whose bitmap stores its levels (`h2_stored_mips`:
    /// the shields' `plasma_shield_noise`) loads those, level for level, as
    /// the game creates it and the GL preview uploads it. The control
    /// (MIP-RULE): a stored level cut short ends the levels there, and no
    /// `volume_chain` stands in: the first cut short leaves the top alone.
    #[test]
    fn a_volume_loads_its_stored_levels() {
        let top: Vec<u8> = (0..16u8).flat_map(|at| [at * 10, 0, 255, 3]).collect();
        let image = Arc::new(Image::volume_of(4, 2, 2, top.clone()));
        let level = |width: usize, height: usize, depth: usize, value: u8| Image::volume_of(width, height, depth, vec![value; width * height * depth * 4]);
        let stored: Arc<[Image]> = Arc::from(vec![level(2, 1, 1, 77), level(1, 1, 1, 9)]);
        match (H2ImageSource { image: Arc::clone(&image), mips: Some(stored), ties: MipTies::Up }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes, kind, .. } => {
                assert_eq!((kind, mips), (TextureKind::D3(2), 3));
                assert_eq!(&bytes[..64], &top[..]);
                assert_eq!(&bytes[64..72], &[77; 8], "the stored level 1, not the 2×2×2 means");
                assert_eq!(&bytes[72..], &[9; 4]);
            }
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        }
        // The control.
        let short = Image::volume_of(2, 1, 1, vec![77; 4]);
        let cut: Arc<[Image]> = Arc::from(vec![short, level(1, 1, 1, 9)]);
        match (H2ImageSource { image, mips: Some(cut), ties: MipTies::Up }).load().unwrap() {
            OwnedTexture::Raw { bytes, mips, .. } => {
                assert_eq!((mips, &bytes), (1, &top), "the top alone");
                assert_ne!(bytes, volume_chain(&top, 4, 2, 2).0, "no generated chain");
            }
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        }
    }

    /// A map with stored levels loads them after its top, level for level
    /// (a cube each face's, in storage order); one stored without mips
    /// loads its top alone; an image no bitmap stores (none given, none
    /// registered) the generated chain, which is
    /// `materials::generated_mips`' (the GL preview's). The control: the
    /// stored chain is not the generated one.
    #[test]
    fn a_map_loads_its_stored_levels() {
        let flat = |rgba: Vec<u8>, side: usize| {
            Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage { rgba: Arc::new(rgba.into()), width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] })
        };
        let top: Vec<u8> = (0..4 * 4).flat_map(|at| if at % 2 == 0 { [10, 20, 30, 255] } else { [11, 21, 31, 255] }).collect();
        let stored: Arc<[Image]> = Arc::from(vec![flat([200, 100, 50, 255].repeat(4), 2), flat(vec![7, 8, 9, 255], 1)]);
        let load = |image: Image, mips: Option<Arc<[Image]>>| match (H2ImageSource { image: Arc::new(image), mips, ties: MipTies::Up }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes, .. } => (mips, bytes),
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        };
        let (mips, bytes) = load(flat(top.clone(), 4), Some(stored));
        let mut chained = top.clone();
        chained.extend([200u8, 100, 50, 255].repeat(4));
        chained.extend([7u8, 8, 9, 255]);
        assert_eq!((mips, &bytes), (3, &chained), "top, then the stored levels");
        assert_eq!(load(flat(top.clone(), 4), Some(Arc::from(Vec::new()))), (1, top.clone()), "stored without mips: the top alone");
        let (mips, generated) = load(flat(top.clone(), 4), None);
        let gl_chain: Vec<u8> = std::iter::once(top.clone())
            .chain(generated_mips(&flat(top, 4)).unwrap().into_iter().map(|level| match level {
                Image::Flat(level) => level.rgba.to_vec(),
                _ => unreachable!(),
            }))
            .flatten()
            .collect();
        assert_eq!((mips, &generated), (3, &gl_chain), "none known: the GL preview's CPU chain");
        assert_ne!(generated, chained, "the control: stored is not generated");
        // A cube: each storage face's top and its stored levels together.
        let cube = |size: usize, base: u8| Image::cube_of(size, std::array::from_fn(|face| vec![base + face as u8; size * size * 4]));
        let (mips, bytes) = load(cube(2, 0), Some(Arc::from(vec![cube(1, 100)])));
        assert_eq!(mips, 2);
        let face = |at: usize| bytes[at * 20..at * 20 + 20].to_vec();
        // Storage face 1 is the image's face 2 (+Y).
        assert_eq!(face(1), [vec![2u8; 16], vec![102u8; 4]].concat());
        // MIP-RULE: a stored level of the wrong shape ends the levels; no
        // chain is generated for a bitmap's map.
        let (mips, fallback) = load(cube(2, 0), Some(Arc::from(vec![flat(vec![99; 4], 1)])));
        assert_eq!((mips, fallback.len()), (1, 6 * 16), "each face's top alone");
    }

    /// Members land at their offsets past the header; arrays on their
    /// stride; a member before the header end is never written.
    #[test]
    fn members_write_past_the_header() {
        let mut bytes = vec![0u8; 64];
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        write_member(&mut bytes, &UniformMember { name: "c1".into(), ty: ValueType::Vec4, offset: 96 + 16, stride: 0, count: 1 }, &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!((float(&bytes, 16), float(&bytes, 28)), (1.0, 4.0));
        write_member(&mut bytes, &UniformMember { name: "rows".into(), ty: ValueType::Vec4, offset: 96 + 32, stride: 16, count: 2 }, &[5.0, 0.0, 0.0, 0.0, 6.0]);
        assert_eq!((float(&bytes, 32), float(&bytes, 48)), (5.0, 6.0));
        let before = bytes.clone();
        write_member(&mut bytes, &UniformMember { name: "header".into(), ty: ValueType::Vec4, offset: 80, stride: 0, count: 1 }, &[9.0; 4]);
        assert_eq!(bytes, before, "header members are the executor's");
    }

    /// A translated pixel stage of `shader_translate::h2`'s shape.
    const PIXEL: &str = "#version 330\nin vec4 v_color0;\nin vec4 v_tc0;\nin float v_fog;\nout vec4 out_color;\nuniform vec4 c1;\nuniform sampler2D s0;\nvec4 pixel_main() {\n    return texture(s0, v_tc0.xy) * v_color0 * c1;\n}\nvoid main() { out_color = pixel_main(); }\n";

    /// A PRT stage links (SW-H2, through `H2_ATTRIBUTES` since SW-H2b): its
    /// cluster and weights inputs sit at the locations the PRT stream's
    /// layout feeds, apart from the object vertex's; the stage reads `u_prt`
    /// and `u_prt_light` from the block and validates in naga. The control:
    /// the level's link refuses the same pass (its vertex has no stream).
    #[test]
    fn a_prt_stage_links_beside_its_stream() {
        use blam_render::render::render_mesh::layout_id_with;
        let pass = Dx9DrawPass::new(Dx9VertexStage::Prt, PIXEL.to_owned(), Dx9Depth::default());
        assert!(super::super::shaders::level_pass_stages(&pass).is_err(), "the control: the level's link refuses PRT");
        let stages = object_pass_stages(&pass).unwrap();
        let StageSource::Glsl { source: vertex, .. } = &stages.vertex.source else { panic!("GLSL") };
        let layout = h2_prt_layout();
        let [cluster, weights] = [layout.attributes[0].location, layout.attributes[1].location];
        assert!(vertex.contains(&format!("layout(location = {cluster}) in float a_prt_cluster;")), "{vertex}");
        assert!(vertex.contains(&format!("layout(location = {weights}) in vec4 a_prt_weights;")));
        assert_eq!((cluster, weights), (h2_input_location("a_lightmap_texcoord"), h2_input_location("a_incident_radiosity")), "the world lightmap inputs' places");
        let object: Vec<u32> = h2_skinned_layout().attributes.iter().map(|a| a.location).collect();
        assert!(!object.contains(&cluster) && !object.contains(&weights), "the stream's locations are free beside the object vertex");
        let block = stages.interface.block.as_ref().unwrap();
        let prt = block.members.iter().find(|m| m.name == "u_prt").expect("u_prt in the block");
        assert_eq!(prt.count as usize, blam_sim::geometry::geometry_definitions_halo2::H2_PRT_REGISTERS);
        assert!(block.members.iter().any(|m| m.name == "u_prt_light"));
        blam_shade::hlsl::naga_check::naga_check(vertex, blam_shade::hlsl::emit::Stage::Vertex).unwrap();
        // The stream: 20 bytes a vertex, zero past the PRT's own vertices.
        let stream = h2_prt_stream(&[[2.0, 0.5, 0.25, 0.125, 1.0]], 2);
        let bytes = stream.bytes.as_ref().unwrap();
        assert_eq!(bytes.len(), 40);
        assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 2.0);
        assert_eq!(f32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0.25);
        assert!(bytes[20..].iter().all(|byte| *byte == 0));
        assert_ne!(layout_id_with(&h2_skinned_layout(), [&stream]), h2_skinned_layout().id(), "the mesh with the stream has its own layout id");
        // An ordinary stage still goes through the shared link.
        let plain = Dx9DrawPass::new(Dx9VertexStage::Default, PIXEL.to_owned(), Dx9Depth::default());
        assert!(object_pass_stages(&plain).is_ok());
    }

    /// An object light's material takes its light each frame, and a
    /// re-tied copy keeps it; a pass built with no light has none.
    #[test]
    fn an_object_lights_material_moves_with_its_light() {
        let pass = Dx9DrawPass::new(Dx9VertexStage::Default, PIXEL.to_owned(), Dx9Depth::default());
        let unlit = H2PassMaterial::new(&pass, 0, EntryName("unlit"), None, false).unwrap();
        assert_eq!(unlit.light(), None);
        let built = H2PassMaterial::new(&pass, 0, EntryName("lit"), Some(blam_sim::render::render_lights_dx9::SHADOWED_LIGHT), false).unwrap();
        let moved = Dx9Light { position: [1.0, 2.0, 3.0], color: [0.5; 3], specular: [0.25; 3], radius: 4.0 };
        built.set_light(moved);
        assert_eq!(built.light(), Some(moved));
        assert_eq!(built.retied(MipTies::Down).light(), Some(moved));
    }

    /// The self shadow's and gel lights' bindings (SW-H2b): the mask samples
    /// the frame's shadow map point-clamped; a gel light's pass binds its gel
    /// on the `Gel` unit (else the white placeholder) and takes its rows each
    /// frame; the stencil states mark (always, replace) and test (equal,
    /// keep, no write). The controls: without a gel the unit stays white, and
    /// a pass built without a stencil has none.
    /// H2-TUNNEL: an object pass's image stage is sampled with its pass's own
    /// address modes (MCC sets every stage's `AddressU/V/W`, `sub_B1AB70` →
    /// `sub_B23320`), over the bitmap's own wrap: a clamped stage binds
    /// `ClampToEdge`. The control: the same unit with no address state keeps
    /// the bitmap's wrap; a frame target keeps its own sampler.
    #[test]
    fn kit_signed_bumps_read_signed() {
        use blam_sim::bitmaps::bitmap_images::ImageTexels;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_signed_bumps_read_signed: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let image = |path: &str| crate::app::model_preview::materials::decode_game_image(&reader, path, blam_tags::bitmap::SamplerKind::Texture2D, 0).unwrap_or_else(|| panic!("{path} decodes"));
        // `park_pond`'s bump (`water_mip`, v8u8): signed, as MCC creates it.
        assert_eq!(stored_texels(&image("scenarios\\bitmaps\\water\\water_mip")), ImageTexels::Signed);
        // The control: a colour map stays linear.
        assert_eq!(stored_texels(&image("scenarios\\bitmaps\\multi\\cyclotron\\water_reflection")), ImageTexels::Linear);
    }

    #[test]
    fn object_pass_stages_take_their_address_states() {
        use blam_sim::render_methods::render_state_dx9::Dx9Address;
        use blam_render::render_methods::render_method_submit_dx9::Dx9DrawTexture;
        use blam_tags::bitmap::SamplerKind;
        let image = Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
            rgba: Arc::new(vec![10, 20, 30, 255].into()),
            width: 1,
            height: 1,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0, 1.0],
        }));
        let bound = |address: Option<[Dx9Address; 3]>| {
            let mut pass = Dx9DrawPass::new(Dx9VertexStage::Default, PIXEL.to_owned(), Dx9Depth::default());
            pass.textures = vec![Dx9DrawTexture { address, ..Dx9DrawTexture::image(0, SamplerKind::Texture2D, Some(Arc::clone(&image))) }];
            let built = H2PassMaterial::new(&pass, 0, EntryName("object"), None, false).unwrap_or_else(|why| panic!("{why}"));
            built.textures(EntryName("object"))[0].sampler.address
        };
        assert_eq!(bound(Some([Dx9Address::Clamp; 3])), [wgpu::AddressMode::ClampToEdge; 3]);
        assert_eq!(bound(Some([Dx9Address::Mirror, Dx9Address::Wrap, Dx9Address::Wrap])), [wgpu::AddressMode::MirrorRepeat, wgpu::AddressMode::Repeat, wgpu::AddressMode::Repeat]);
        assert_eq!(bound(None), [wgpu::AddressMode::Repeat; 3], "the control: the bitmap's own wrap");
        let copy = Dx9DrawTexture { slot: 0, kind: SamplerKind::Texture2D, source: Dx9TextureSource::FrameCopy, mips: None, address: Some([Dx9Address::Wrap; 3]) };
        assert_eq!(unit_address(&copy), None, "a target keeps its own sampler");
    }

    #[test]
    fn shadow_and_gel_passes_bind_their_sources() {
        use blam_render::render::render_lightmap_shadows_dx9::dx9_shadow_passes;
        let [_, (_, mask)] = dx9_shadow_passes();
        let built = H2PassMaterial::new(&mask, 0, EntryName("mask"), None, false).unwrap();
        let map = built.textures(EntryName("mask"));
        assert_eq!(map.len(), 1);
        assert_eq!(map[0].frame_target(), Some(SHADOW_MAP_TARGET));
        assert_eq!(built.state().stencil, StencilKey::NONE, "the control: no stencil until asked");
        let marked = built.with_stencil(stencil_mark());
        let mark = marked.state().stencil.state();
        assert_eq!((mark.front.compare, mark.front.pass_op, mark.write_mask), (wgpu::CompareFunction::Always, wgpu::StencilOperation::Replace, 0xff));
        let test = stencil_equal().state();
        assert_eq!((test.front.compare, test.front.pass_op, test.write_mask), (wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep, 0));
        // A gel unit: the gel where given, the white placeholder without.
        let gel = Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
            rgba: Arc::new(vec![10, 20, 30, 255].into()),
            width: 1,
            height: 1,
            repeat_x: false,
            repeat_y: false,
            scale: [1.0, 1.0],
        }));
        let with = unit_texture_with(Some(&Dx9TextureSource::Gel), None, InterfaceTextureKind::D2, MipTies::Up, Some(&gel));
        let without = unit_texture_with(Some(&Dx9TextureSource::Gel), None, InterfaceTextureKind::D2, MipTies::Up, None);
        assert_ne!(with.key, without.key);
        let OwnedTexture::Raw { bytes, .. } = without.source.load().unwrap() else { panic!("raw") };
        assert_eq!(bytes, vec![255u8; 4]);
        let pass = Dx9DrawPass::new(Dx9VertexStage::LightGel, PIXEL.to_owned(), Dx9Depth::default());
        let light = H2PassMaterial::with_gel(&pass, 0, EntryName("gel"), Some(blam_sim::render::render_lights_dx9::SHADOWED_LIGHT), false, h2_skinned_layout().id(), Some(&gel)).unwrap();
        assert_eq!(light.gel_rows(), None);
        let rows = [[1.0, 0.0, 0.0, 0.5], [0.0, 1.0, 0.0, 0.5], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.5, 0.0]];
        light.set_gel_rows(rows);
        assert_eq!(light.retied(MipTies::Down).gel_rows(), Some(rows));
    }
}
