//! Halo CE's passes as wgpu materials: one [`CePassMaterial`] per dx9 pass
//! the GL preview's resolve made (`ce::shaders`, `Dx9DrawPass`), its
//! stages linked by [`super::stages`], its state, textures and uniforms
//! as `dx9/draw.rs` binds them (`dx9_pass_state`, `bind_dx9_uniforms`, the
//! texture loop of `draw_dx9_layer`, and Halo CE's own binds in
//! `ce/lights/point.rs`).
//!
//! A material is one pass: a CE shader's passes draw one after another
//! over the same triangles (a two-sided shader's two faces, a transparent
//! shader's extra layers), so each pass is a part of its own in the mesh,
//! in pass order, and the stages that draw them keep that order (opaque
//! passes by state, the blended passes of the opaque layer after them, the
//! transparents back to front with ties in part order).

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use blam_tags::bitmap::SubresourceOrder;

use super::stages::{LinkedStages, PIXEL_VARYINGS, link, object_vertex_stage};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_render::render_methods::render_method_submit_dx9::DX9_REFLECTION_SCALE;
use blam_sim::render_methods::render_state_dx9::Dx9Address;
use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use blam_sim::render::pass_animation_dx9::Dx9Clock;
use blam_sim::render_methods::render_state_dx9::Dx9Compare;
use blam_sim::render_methods::render_state_dx9::Dx9Cull;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawTexture;
use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
use blam_render::render_methods::render_method_submit_dx9::normalization_face;
use blam_sim::render::render_globals_dx9::CE_POINT_LIGHT_ROWS;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use blam_sim::objects::object_functions::FunctionValues;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::DepthConvention;
use blam_render::render_methods::render_method_submit::next_level;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
use blam_render::rasterizer::rasterizer_states::PolygonKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::normalize;
use blam_render::render::render_picking::Picked;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, UniformBlock};
use blam_shade::translate::wgpu_pixel_stage;

/// The opaque passes of an object's shader (`Dx9Layer::Lightmap`, the
/// layer a CE model shader's passes are in).
pub const OPAQUE: EntryName = EntryName("ce opaque");
/// The blended passes of that layer (an `alpha-blended decal`
/// `shader_model`), drawn after every opaque pass as the GL preview's
/// batch order draws them after the surface they lie on.
pub const DECAL: EntryName = EntryName("ce decal");
/// The transparent shaders' passes (`Dx9Layer::Transparent`).
pub const TRANSPARENT: EntryName = EntryName("ce transparent");

/// The frame target an object frame copies the scene into before its
/// passes draw, which `Dx9TextureSource::FrameCopy` reads (`copy_dx9_frame`).
pub const FRAME_COPY: TargetRef = TargetRef::Frame(0);

/// Where wgpu cube layer `f` reads its face from storage (B-1's
/// `CUBE_FACE_SLOTS`): storage holds the faces in this order of the GL
/// face order `+X -X +Y -Y +Z -Z` (as Halo 3's `ImageSource`).
const CUBE_STORAGE_ORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// The side of the normalization cube, as the GL preview's
/// (`upload_normalization_cube`).
const NORMALIZATION_SIZE: usize = 64;

/// What one object's draws read beyond the pass: what `bind_dx9_uniforms`
/// takes from the frame for the material's owner.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct CeObjectValues {
    /// Three rows a bone, bind-relative (`ModelGpuFrame::bones`); `None`
    /// draws the bind pose.
    pub bones: Option<Arc<Vec<[f32; 4]>>>,
    /// The owner's `A out` to `D out`.
    pub outputs: [f32; 4],
    pub change_colors: [[f32; 3]; 4],
    pub functions: Option<FunctionValues>,
    /// The clock the passes animate by; `None` is the scene's time.
    pub time: Option<f32>,
    pub active_camo: bool,
    /// The direct light of the lit model stages when it is not the pass's
    /// own (the camera's light: `light_follows_camera`), already negated
    /// as `bind_dx9_uniforms` hands it over.
    pub light_direct: Option<[f32; 3]>,
    /// The owner's two point lights (`CeFrame::points`).
    pub points: [[f32; 4]; CE_POINT_LIGHT_ROWS],
    /// The owner's `render_lighting` for the lit model stages (rows 4–7
    /// and the direct light); `None` keeps the pass's own rig (the GL
    /// preview's defaults, which are `default_object_lighting`).
    pub lighting: Option<CeLighting>,
    /// A sky: placed each view at the camera, scaled by 1/1024
    /// (`render_sky` MCC `0x831FC0`, 1-ce §4.3), instead of by its
    /// instance's transform.
    pub sky: bool,
    /// A level object's functions: with them, `A out`…`D out` are worked
    /// out each draw at the draw's time ([`CeObjectFunctionState`]) in place
    /// of [`Self::outputs`].
    pub object_functions: Option<Arc<CeObjectFunctionState>>,
    /// An animated sky's overlays (`render_sky` MCC `0x831FC0`) or a level
    /// scenery's looping animation (`scenery_new`): with them, the bones
    /// are worked out each draw at the draw's time in place of
    /// [`Self::bones`] (`sky_animation`).
    pub animation: Option<Arc<super::sky_animation::CeSkyAnimation>>,
}

/// A level object's functions at rest (`object_compute_function_values`,
/// the GL preview's `CeObjectFunctions`): its inputs as the type's
/// `*_export_function_values` leave them (a device's power and position as
/// the scenario places it), and its clock offset (57 ticks per object, as
/// the game offsets each datum).
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct CeObjectFunctionState {
    pub functions: blam_sim::objects::object_functions::object_functions_halo1::CeObjectFunctions,
    pub inputs: [f32; 4],
    pub clock_offset: f32,
}

impl CeObjectFunctionState {
    /// `A out`…`D out` at scene time `time`.
    pub fn outputs(&self, time: f32) -> [f32; 4] {
        self.functions.outputs(&self.inputs, time + self.clock_offset)
    }
}

/// What `render_lighting` hands the lit model stages (`model.vsh`'s
/// c21–c25 as the GL preview's rows hold them, `ce::shaders::model`):
/// row 4 the ambient colour, row 5 the first distant light's colour (its
/// direction is the direct light), row 6 the second's direction, row 7 its
/// colour. A light past `distant light count` is black.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CeLighting {
    pub ambient: [f32; 3],
    pub first_direction: [f32; 3],
    pub first_color: [f32; 3],
    pub second_direction: [f32; 3],
    pub second_color: [f32; 3],
}

impl CeLighting {
    /// An object's lighting as the engine computed it
    /// (`lights_prepare_for_object_static`, CE-E's assembly).
    pub fn of(lighting: &blam_sim::render::render_objects_static_lighting_halo1::RenderLighting) -> Self {
        let count = usize::from(lighting.distant_light_count);
        let color = |k: usize| if k < count { lighting.distant[k].color } else { [0.0; 3] };
        Self {
            ambient: lighting.ambient,
            first_direction: lighting.distant[0].direction,
            first_color: color(0),
            second_direction: lighting.distant[1].direction,
            second_color: color(1),
        }
    }

    /// `rows` with rows 4–7 replaced (the GL preview's `vector`: w 0).
    pub fn apply(&self, rows: &mut [[f32; 4]]) {
        let vector = |[x, y, z]: [f32; 3]| [x, y, z, 0.0];
        for (row, value) in [(4, self.ambient), (5, self.first_color), (6, self.second_direction), (7, self.second_color)] {
            if let Some(slot) = rows.get_mut(row) {
                *slot = vector(value);
            }
        }
    }
}

/// The sky's placement for an eye at `eye`: `p' = eye + (p − eye) / 1024`,
/// a uniform scale of 1/1024 and a translation of `eye × 0.99902344`
/// (`render_sky`, 1-ce §4.3).
pub fn sky_transform(eye: [f32; 3]) -> [f32; 12] {
    let s = 1.0 / 1024.0;
    let k = 1.0 - s;
    [s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, s, eye[0] * k, eye[1] * k, eye[2] * k]
}

impl Default for CeObjectValues {
    fn default() -> Self {
        Self {
            bones: None,
            outputs: [0.0; 4],
            change_colors: [[1.0; 3]; 4],
            functions: None,
            time: None,
            active_camo: false,
            light_direct: None,
            points: [[0.0; 4]; CE_POINT_LIGHT_ROWS],
            lighting: None,
            sky: false,
            object_functions: None,
            animation: None,
        }
    }
}

/// Whether `stage` is lit through Halo CE's model stages (`is_ce_lit`).
fn is_ce_lit(stage: Dx9VertexStage) -> bool {
    matches!(stage, Dx9VertexStage::CeModel | Dx9VertexStage::CeGlassLit)
}

fn factor(factor: Dx9BlendFactor) -> wgpu::BlendFactor {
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
        // wgpu has no constant-alpha factor: the constant is (a, a, a, a)
        // instead (B-1's finding 11), which `blend_constant` gives.
        Dx9BlendFactor::ConstantColor | Dx9BlendFactor::ConstantAlpha => wgpu::BlendFactor::Constant,
        Dx9BlendFactor::OneMinusConstantColor | Dx9BlendFactor::OneMinusConstantAlpha => wgpu::BlendFactor::OneMinusConstant,
    }
}

/// `blend` as wgpu's state: `glBlendFunc` sets colour and alpha alike; a
/// minimum or maximum ignores its factors in GL and wants them one in wgpu.
pub fn blend_state(blend: Dx9Blend) -> wgpu::BlendState {
    let operation = match blend.equation {
        Dx9BlendEquation::Add => wgpu::BlendOperation::Add,
        Dx9BlendEquation::Subtract => wgpu::BlendOperation::Subtract,
        Dx9BlendEquation::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
        Dx9BlendEquation::Min => wgpu::BlendOperation::Min,
        Dx9BlendEquation::Max => wgpu::BlendOperation::Max,
    };
    let (src_factor, dst_factor) = match operation {
        wgpu::BlendOperation::Min | wgpu::BlendOperation::Max => (wgpu::BlendFactor::One, wgpu::BlendFactor::One),
        _ => (factor(blend.source), factor(blend.destination)),
    };
    let component = wgpu::BlendComponent { src_factor, dst_factor, operation };
    wgpu::BlendState { color: component, alpha: component }
}

/// The blend constant `blend` reads: its ARGB as RGBA, or its alpha in
/// every channel where a factor is a constant alpha.
pub fn blend_constant(blend: Dx9Blend) -> [f64; 4] {
    let [alpha, red, green, blue] = blend.constant.map(|byte| f64::from(byte) / 255.0);
    let constant_alpha = [blend.source, blend.destination]
        .iter()
        .any(|f| matches!(f, Dx9BlendFactor::ConstantAlpha | Dx9BlendFactor::OneMinusConstantAlpha));
    if constant_alpha { [alpha; 4] } else { [red, green, blue, alpha] }
}

/// A GL depth compare under the renderer's reversed depth.
pub fn reversed(compare: Dx9Compare) -> wgpu::CompareFunction {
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

/// `pass`'s state as `dx9_pass_state` sets it: blend, depth (a test turned
/// off writes nothing either, as in GL), depth bias, channels and culling
/// (`Frame` is the frame's: back faces culled unless `show_backfaces`).
/// The bias is `polygon_offset(0, bias · DEPTH_UNITS)` in GL's units,
/// negated for reversed depth; one wgpu step is one float step at the
/// fragment's depth, so it is the GL bias in steps, not in depth.
pub fn pass_state(pass: &Dx9DrawPass, show_backfaces: bool) -> PassState {
    let blend = pass.blend.map_or(BlendKey::NONE, |blend| BlendKey::new(Some(blend_state(blend))));
    let (depth_compare, depth_write) = match pass.depth.compare {
        Some(compare) => (CompareKey::new(reversed(compare)), pass.depth.write),
        None => (CompareKey::new(wgpu::CompareFunction::Always), false),
    };
    let bias = if pass.depth_bias != 0.0 {
        let units = pass.depth_bias * crate::app::model_preview::common::camera::DEPTH_UNITS;
        DepthBiasKey::new((-units).round() as i32, 0.0)
    } else {
        DepthBiasKey::NONE
    };
    let cull = match pass.cull {
        Dx9Cull::Frame if show_backfaces => CullKey::NONE,
        Dx9Cull::Frame | Dx9Cull::Back => CullKey::BACK,
        Dx9Cull::Front => CullKey::FRONT,
        Dx9Cull::None => CullKey::NONE,
    };
    let channels = [wgpu::ColorWrites::RED, wgpu::ColorWrites::GREEN, wgpu::ColorWrites::BLUE, wgpu::ColorWrites::ALPHA];
    let mask = channels.iter().zip(pass.channels).filter(|(_, on)| *on).fold(0u8, |mask, (bit, _)| mask | bit.bits() as u8);
    PassState {
        blend: [blend; 4],
        depth_write,
        depth_compare,
        stencil: StencilKey::NONE,
        cull,
        bias,
        polygon: PolygonKey::FILL,
        write_mask: [mask; 4],
    }
}

/// `rgba` and its chain to 1 × 1, as `generate_mipmap` makes it (a box
/// filter: Halo 3's `next_level`), for an image no bitmap stores.
fn chain(rgba: &[u8], width: usize, height: usize) -> (Vec<u8>, u32) {
    let mut bytes = rgba.to_vec();
    let mut mips = 1;
    let (mut level, mut w, mut h) = (rgba.to_vec(), width, height);
    while w > 1 || h > 1 {
        let (next, nw, nh) = next_level(&level, w, h, ImageTexels::Linear);
        bytes.extend_from_slice(&next);
        (level, w, h) = (next, nw, nh);
        mips += 1;
    }
    (bytes, mips)
}

/// `top` (`texels` bytes of it) and the bytes of each stored level after it.
fn stored_chain<'a>(top: &[u8], texels: usize, levels: impl Iterator<Item = &'a [u8]>) -> (Vec<u8>, u32) {
    let mut bytes = top[..texels].to_vec();
    let mut mips = 1;
    for level in levels {
        bytes.extend_from_slice(level);
        mips += 1;
    }
    (bytes, mips)
}

/// A decoded map as the GL preview uploads a dx9 pass's
/// (`upload_dx9_image`: linear texels). MIP-RULE: a bitmap's decode goes
/// up with the levels its bitmap stores (`materials::stored_levels`, one
/// level for `mipmap count` 0), as Halo CE's classic upload creates it
/// (`hcex_tex_2d_copytohw` 0x823F0478: `pctCreate(.., mipmap count + 1)`);
/// only an image no bitmap stores gets a generated chain (a volume's by
/// `volume_chain`).
pub(in crate::app::model_preview) struct CeImageSource {
    pub image: Arc<Image>,
}

impl TextureSource for CeImageSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        if !self.image.whole() {
            return Err("an image short of its size".to_owned());
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let order = SubresourceOrder::ChainMajor;
        let levels = blam_render::rasterizer::rasterizer_textures::upload_levels(&self.image, None);
        let stored = levels.as_deref();
        match &*self.image {
            Image::Flat(flat) => {
                let texels = flat.width * flat.height * 4;
                let (bytes, mips) = match stored {
                    Some(levels) => stored_chain(&flat.rgba, texels, levels.iter().filter_map(|level| match level {
                        Image::Flat(level) => Some(&level.rgba[..level.width * level.height * 4]),
                        _ => None,
                    })),
                    None => chain(&flat.rgba, flat.width, flat.height),
                };
                Ok(OwnedTexture::Raw { format, kind: TextureKind::D2, width: flat.width as u32, height: flat.height as u32, mips, order, bytes })
            }
            Image::Cube { size, faces } => {
                let mut bytes = Vec::new();
                let mut mips = 1;
                for face in CUBE_STORAGE_ORDER {
                    let (face_bytes, face_mips) = match stored {
                        Some(levels) => stored_chain(&faces[face], size * size * 4, levels.iter().filter_map(|level| match level {
                            Image::Cube { size, faces } => Some(&faces[face][..size * size * 4]),
                            _ => None,
                        })),
                        None => chain(&faces[face], *size, *size),
                    };
                    bytes.extend(face_bytes);
                    mips = face_mips;
                }
                let side = *size as u32;
                Ok(OwnedTexture::Raw { format, kind: TextureKind::Cube, width: side, height: side, mips, order, bytes })
            }
            Image::Volume { width, height, depth, rgba } => {
                // `upload_dx9_image`: a volume's stored levels; GL generates
                // the levels only of a volume no bitmap stores (SW-H2CE).
                let (bytes, mips) = match stored {
                    Some(levels) => stored_chain(rgba, width * height * depth * 4, levels.iter().filter_map(|level| match level {
                        Image::Volume { width, height, depth, rgba } => Some(&rgba[..width * height * depth * 4]),
                        _ => None,
                    })),
                    None => crate::app::model_preview::next::games::halo2::materials::volume_chain(rgba, *width, *height, *depth),
                };
                Ok(OwnedTexture::Raw { format, kind: TextureKind::D3(*depth as u32), width: *width as u32, height: *height as u32, mips, order, bytes })
            }
        }
    }
}

/// A 1 × 1 texture of one colour, of an interface kind.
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
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind,
            width: 1,
            height: 1,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes: self.rgba.repeat(kind.layers() as usize),
        })
    }
}

/// The cube that normalizes a vector by sampling it (`normalization_face`).
struct NormalizationSource;

impl TextureSource for NormalizationSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let faces: Vec<Vec<u8>> = (0..6).map(|face| normalization_face(face, NORMALIZATION_SIZE)).collect();
        let bytes = CUBE_STORAGE_ORDER.iter().flat_map(|&face| faces[face].iter().copied()).collect();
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

pub(super) fn clamp_bilinear() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// A solid of `kind`: white for a 2D map (the GL preview's placeholder),
/// black for a cube or volume (`black_cube`, `black_volume`), unless `rgba`.
pub(super) fn solid(kind: InterfaceTextureKind, rgba: Option<[u8; 4]>) -> MaterialTexture {
    let rgba = rgba.unwrap_or(if kind == InterfaceTextureKind::D2 { [255; 4] } else { [0, 0, 0, 255] });
    let key = TextureKey::new(&format!("<ce solid {kind:?} {rgba:?}>"), 0);
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] };
    MaterialTexture { key, sampler, source: Arc::new(SolidSource { kind, rgba }) }
}

/// A decoded map as a pass binds it: its own texture, wrapped as the image
/// says (a cube clamped, a volume wrapped as GL's default), trilinear.
pub(in crate::app::model_preview) fn image_texture(image: &Arc<Image>) -> MaterialTexture {
    let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
    let address = match &**image {
        Image::Flat(flat) => [wrap(flat.repeat_x), wrap(flat.repeat_y), wgpu::AddressMode::Repeat],
        Image::Cube { .. } => [wgpu::AddressMode::ClampToEdge; 3],
        Image::Volume { .. } => [wgpu::AddressMode::Repeat; 3],
    };
    let sampler = SamplerState { address, filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
    // A game bitmap goes up as its stored levels at its own size, as
    // `hcex_tex_2d_copytohw` creates it (H4-WARTHOG); the capped decode only
    // for what has none.
    if let Some((key, source)) =
        blam_render::render_methods::render_method_submit::stored_blocks_texture(image, blam_sim::bitmaps::bitmap_images::ImageTexels::Linear, true)
    {
        return MaterialTexture { key, sampler, source };
    }
    let key = TextureKey::new(&format!("<ce image {:x}>", Arc::as_ptr(image) as usize), 0);
    MaterialTexture { key, sampler, source: Arc::new(CeImageSource { image: image.clone() }) }
}

/// Whether `image` has the shape `kind` binds.
fn fits(image: &Image, kind: InterfaceTextureKind) -> bool {
    matches!(
        (image, kind),
        (Image::Flat(_), InterfaceTextureKind::D2) | (Image::Cube { .. }, InterfaceTextureKind::Cube) | (Image::Volume { .. }, InterfaceTextureKind::D3)
    )
}

/// What a pass's texture unit binds, as `draw_dx9_layer`'s loop binds it:
/// its image, the normalization cube, the white falloff volume, the frame
/// copy, or the unit's placeholder (also for an image of another shape
/// than the shader samples, and for a unit the pass leaves empty).
pub(in crate::app::model_preview) fn unit_texture(texture: Option<&Dx9DrawTexture>, kind: InterfaceTextureKind) -> MaterialTexture {
    let Some(texture) = texture else { return solid(kind, None) };
    match &texture.source {
        // A stage whose pass sets its address (water's clamped base map, its
        // wrapped ripple map) samples so, whatever the bitmap's own.
        Dx9TextureSource::Image(Some(image)) if fits(image, kind) => {
            let mut bound = image_texture(image);
            if let Some(modes) = texture.address {
                bound.sampler.address = modes.map(address_mode);
            }
            bound
        }
        Dx9TextureSource::Normalization if kind == InterfaceTextureKind::Cube => MaterialTexture {
            key: TextureKey::new("<ce normalization cube>", 0),
            sampler: clamp_bilinear(),
            source: Arc::new(NormalizationSource),
        },
        Dx9TextureSource::Falloff if kind == InterfaceTextureKind::D3 => solid(kind, Some([255; 4])),
        Dx9TextureSource::FrameCopy if kind == InterfaceTextureKind::D2 => MaterialTexture::frame(FRAME_COPY, clamp_bilinear()),
        _ => solid(kind, None),
    }
}

/// A dx9 stage's address mode as wgpu's.
fn address_mode(mode: Dx9Address) -> wgpu::AddressMode {
    match mode {
        Dx9Address::Wrap => wgpu::AddressMode::Repeat,
        Dx9Address::Mirror => wgpu::AddressMode::MirrorRepeat,
        Dx9Address::Clamp => wgpu::AddressMode::ClampToEdge,
    }
}

/// `values` written into `bytes` at member `name`'s element `element`.
pub(super) fn put(bytes: &mut [u8], block: &UniformBlock, name: &str, element: u32, values: &[f32]) -> bool {
    let Some(member) = block.members.iter().find(|member| member.name == name) else { return false };
    if element >= member.count.max(1) {
        return false;
    }
    let at = (member.offset + element * member.stride) as usize;
    for (k, value) in values.iter().enumerate() {
        if let Some(slot) = bytes.get_mut(at + 4 * k..at + 4 * k + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }
    true
}

/// A pixel constant: `c{register}` where the stage has it (a `cbuffer`
/// member), else `ce_registers[register]` (`own_register_location`).
pub(super) fn put_register(bytes: &mut [u8], block: &UniformBlock, register: u32, value: [f32; 4]) {
    if !put(bytes, block, &format!("c{register}"), 0, &value) {
        put(bytes, block, blam_shade::translate::translate_halo1::REGISTER_ARRAY, register, &value);
    }
}

/// The view's right, up and back axes, world space: right is the first
/// row of the view matrix (scaled under the GL preview's camera), back the
/// opposite of where it looks, up their cross product (both conventions'
/// views give the GL preview's `unrotate_view_vector` axes).
pub fn view_axes(view: &blam_sim::render::render_view::View) -> [[f32; 3]; 3] {
    let m = view.view;
    let right = normalize([m[0][0], m[1][0], m[2][0]]);
    let forward = normalize(view.forward);
    let up = cross(right, forward);
    [right, up, forward.map(|x| -x)]
}

/// The rows `u_object` takes from a scene transform (three columns then
/// the translation).
pub fn object_rows(t: &[f32; 12]) -> [[f32; 4]; 3] {
    std::array::from_fn(|r| [t[r], t[3 + r], t[6 + r], t[9 + r]])
}

/// One dx9 pass as a wgpu material.
pub struct CePassMaterial {
    entry: EntryName,
    pass: PassRef,
    vertex: ShaderStage,
    fragment: ShaderStage,
    block: UniformBlock,
    textures: Vec<MaterialTexture>,
    draw: Dx9DrawPass,
    values: Mutex<Arc<CeObjectValues>>,
    /// Per level object (`PickId::object(i)` → entry `i`): one material
    /// serves every object that shares the pass; an instance with no entry
    /// draws with [`Self::set_object`]'s values.
    objects: Mutex<Option<Arc<Vec<Arc<CeObjectValues>>>>>,
    layer: SortLayer,
    /// The registers of `c_fog_color_correction_0`, `_E`, `_1` and
    /// `c_fog_color` in the pixel stage (a `shader_model` pass), read from
    /// its `#define`s.
    fog_registers: Option<[u32; 4]>,
    /// A transparent stage whose vertex fog (`ce_transparent_fog!`) the
    /// level's c6–c9 turn on.
    vertex_fog: bool,
    /// Water with its `atmospheric fog` flag: the pixel stage's flag
    /// register (opacity c2.x, reflection c1.x; `rasterizer_water_draw_pp`
    /// MCC `0x8615B0`, 3-ce §A.2.4) set while the level feeds the fog.
    water_fog: bool,
    /// Water's reflection tint on a coplanar structure surface (see
    /// [`CeWaterTint`]); `None` keeps the pass's own white.
    water_tint: Option<CeWaterTint>,
    /// Water's reflection reading ripples (`ce::shaders::water`): its own
    /// ripples (registers c2–c7 as its animation gives them, the ripple map
    /// at its binding), and the level's [`CeWaterFrame`] that says whose
    /// ripples a draw reads.
    ripples: Option<(Arc<CeRippleSource>, usize)>,
    ripple_frame: Option<Arc<CeWaterFrame>>,
    /// A level's view fog: with it, the fog registers take the object's
    /// constants each draw (3-ce §A.2.5).
    fog: OnceLock<Arc<super::level_view::CeLevelView>>,
}

/// The tint `rasterizer_water_draw` (MCC `sub_623200`) puts in the reflection
/// pass's c0 when its transparent group carries a plane (a structure
/// material's `plane` where its `coplanar` flag is set, `sub_6715A0` → group
/// `+0x8C`): `v = saturate(−normal · camera forward)`, c0 = `perpendicular ×
/// v + parallel × (1 − v)`, alpha 0. A group with no plane (a zero normal)
/// keeps `(1, 1, 1, 0)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CeWaterTint {
    pub normal: [f32; 3],
    pub perpendicular: [f32; 3],
    pub parallel: [f32; 3],
}

impl CeWaterTint {
    /// c0 seen along `forward`.
    pub fn constant(&self, forward: [f32; 3]) -> [f32; 4] {
        let [n, f] = [self.normal, forward];
        if n[0] * n[0] + n[1] * n[1] + n[2] * n[2] <= 0.0 {
            return [1.0, 1.0, 1.0, 0.0];
        }
        let v = (-(n[0] * f[0] + n[1] * f[1] + n[2] * f[2])).clamp(0.0, 1.0);
        let [p, q] = [self.perpendicular, self.parallel];
        [p[0] * v + q[0] * (1.0 - v), p[1] * v + q[1] * (1.0 - v), p[2] * v + q[2] * (1.0 - v), 0.0]
    }
}

/// One water's ripples as any water's reflection reads them: the animation
/// that gives its ripple registers (c2–c6, c7's fade and map size) and its
/// ripple map.
pub struct CeRippleSource {
    animation: Arc<dyn blam_sim::render::pass_animation_dx9::PassAnimation>,
    texture: MaterialTexture,
}

impl std::fmt::Debug for CeRippleSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CeRippleSource").field("texture", &self.texture.key).finish()
    }
}

/// The ripple target of a level's frame. `rasterizer_water_build_bumpmap`
/// (MCC `sub_622740`) builds target 8 once a frame, from the shader of the
/// first water group `rasterizer_water_draw` (`sub_623200`) draws that frame
/// (`byte_5278AE5`, set at the frame's start by `sub_4C0AE0`, cleared by
/// that build), and every water drawn after it samples that target. Its
/// draw's own MaxLOD and bias (its levels, its detail bias) still apply.
///
/// The executor prepares a frame's draws in draw order, each draw's
/// textures before its block, so the first water draw of a frame names the
/// source. A frame is known by its view, its time and its scene: two frames
/// alike in all three draw their water in the same order, so the source
/// carried over between them is the one each would pick.
#[derive(Debug, Default)]
pub struct CeWaterFrame {
    first: Mutex<Option<(Vec<u64>, Arc<CeRippleSource>)>>,
}

impl CeWaterFrame {
    /// The source of the frame `key`: the one already named, else `own`.
    fn source(&self, key: Vec<u64>, own: &Arc<CeRippleSource>) -> Arc<CeRippleSource> {
        let mut first = self.first.lock().unwrap_or_else(PoisonError::into_inner);
        match &*first {
            Some((known, source)) if *known == key => Arc::clone(source),
            _ => {
                *first = Some((key, Arc::clone(own)));
                Arc::clone(own)
            }
        }
    }

    /// What tells one frame from another: the view, the time, the scene.
    fn key(draw: &DrawContext<'_>) -> Vec<u64> {
        let view = draw.view;
        let mut key: Vec<u64> = view.view.as_flattened().iter().chain(view.projection.as_flattened()).map(|x| u64::from(x.to_bits())).collect();
        key.extend([u64::from(view.size[0]), u64::from(view.size[1]), u64::from(draw.scene.constants.view.time.to_bits()), std::ptr::from_ref(draw.scene) as usize as u64]);
        key
    }
}

/// The four object fog constants' registers in a translated pixel stage
/// (the translator writes `#define {name} c{register}`); `None` unless
/// all four are there.
pub fn fog_registers(fragment: &str) -> Option<[u32; 4]> {
    let register = |name: &str| -> Option<u32> {
        let prefix = format!("#define {name} c");
        fragment.lines().find_map(|line| line.trim().strip_prefix(prefix.as_str())?.trim().parse().ok())
    };
    Some([
        register("c_fog_color_correction_0")?,
        register("c_fog_color_correction_E")?,
        register("c_fog_color_correction_1")?,
        register("c_fog_color")?,
    ])
}

/// Whether `stage` is one of the stages carrying the vertex fog block
/// (`transparent_generic*.vsh`, `transparent_glass_*.vsh`).
pub fn takes_vertex_fog(stage: Dx9VertexStage) -> bool {
    matches!(
        stage,
        Dx9VertexStage::CeTransparent
            | Dx9VertexStage::CeTransparentScreen
            | Dx9VertexStage::CeTransparentReflection
            | Dx9VertexStage::CeTransparentObject
            | Dx9VertexStage::CeTransparentViewer
            | Dx9VertexStage::CeGlassLit
            | Dx9VertexStage::CeGlassFlat
            | Dx9VertexStage::CePlasma
            | Dx9VertexStage::CeWaterOpacity
            | Dx9VertexStage::Bumped
    )
}

/// A `shader_model` pass's fragment with the "ComplexFog" technique: the
/// engine draws objects with it whenever the shader lacks `true
/// atmospheric fog`, which no kit shader sets (3-ce §A.2.5,
/// `rasterizer_model_setup_model_shader` MCC `0x854090`); the GL preview
/// calls `ShaderModel(…, false)`. With the no-fog constants the two agree.
/// `None` when the text holds no such call.
pub fn complex_fog(fragment: &str) -> Option<String> {
    let call = fragment.rfind("ShaderModel(i,")?;
    let close = call + fragment[call..].find(')')?;
    let arguments = &fragment[call..close];
    let last = arguments.rfind(", false")?;
    if call + last + ", false".len() != close {
        return None;
    }
    let mut out = String::with_capacity(fragment.len() + 1);
    out.push_str(&fragment[..call + last]);
    out.push_str(", true");
    out.push_str(&fragment[close..]);
    Some(out)
}

impl std::fmt::Debug for CePassMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CePassMaterial").field("entry", &self.entry).field("stage", &self.draw.stage).finish()
    }
}

impl CePassMaterial {
    /// `draw` as the material for `entry`, drawn on meshes of layout
    /// `layout` (the preview's 88-byte vertex,
    /// `halo3::materials::skinned_layout`): its GL stage and fragment
    /// linked for wgpu, its textures and state. A stage carrying its own
    /// source, or a pair that does not link, is refused with why.
    pub(in crate::app::model_preview) fn new(draw: Dx9DrawPass, entry: EntryName, layout: VertexLayoutId, show_backfaces: bool) -> Result<Self, String> {
        if draw.vertex_source.is_some() {
            return Err(format!("{:?} carries its own vertex source", draw.stage));
        }
        let vertex = object_vertex_stage(draw.stage)?;
        let fog_registers = fog_registers(&draw.fragment);
        let vertex_fog = takes_vertex_fog(draw.stage);
        let (pixel, pixel_interface) = wgpu_pixel_stage(&draw.fragment, &PIXEL_VARYINGS)?;
        let LinkedStages { vertex, pixel, block, interface } = link(&vertex, &pixel, &pixel_interface)?;
        let textures: Vec<MaterialTexture> = interface
            .textures
            .iter()
            .map(|binding| {
                let slot = binding.name.strip_prefix('s').and_then(|n| n.parse::<u32>().ok());
                let unit = slot.and_then(|slot| draw.textures.iter().find(|texture| texture.slot == slot));
                unit_texture(unit, binding.kind)
            })
            .collect();
        // Water's reflection reading its ripples (`ce::shaders::water`):
        // the ripple map at `s0`.
        let ripples = draw
            .own_animation
            .as_ref()
            .filter(|_| draw.stage == Dx9VertexStage::Bumped && draw.fragment.contains("ce_water_bump("))
            .and_then(|animation| {
                let binding = interface.textures.iter().position(|binding| binding.name == "s0")?;
                let texture: &MaterialTexture = textures.get(binding)?;
                Some((Arc::new(CeRippleSource { animation: Arc::clone(animation), texture: texture.clone() }), binding))
            });
        let vertex = ShaderStage { label: "ce object vertex", source: StageSource::Glsl { source: Arc::from(vertex), fragment: false }, entry: "main".to_owned() };
        let fragment = ShaderStage { label: "ce object pixel", source: StageSource::Glsl { source: Arc::from(pixel), fragment: true }, entry: "main".to_owned() };
        let pass = PassRef {
            vertex: vertex.id(),
            fragment: Some(fragment.id()),
            layout,
            interface: Some(Arc::new(interface)),
            state: pass_state(&draw, show_backfaces),
        };
        Ok(Self {
            entry,
            pass,
            vertex,
            fragment,
            block,
            textures,
            draw,
            values: Mutex::new(Arc::new(CeObjectValues::default())),
            objects: Mutex::new(None),
            layer: SortLayer::NORMAL,
            fog_registers,
            vertex_fog,
            water_fog: false,
            water_tint: None,
            ripples,
            ripple_frame: None,
            fog: OnceLock::new(),
        })
    }

    /// Fog this pass by the level's view fog, when it is a `shader_model`
    /// pass with the four fog constants; set once.
    pub(in crate::app::model_preview) fn set_fog(&self, view: Arc<super::level_view::CeLevelView>) {
        if self.fog_registers.is_some() || self.vertex_fog {
            let _ = self.fog.set(view);
        }
    }

    /// The same pass with its state changed by `change` (a sky part's
    /// depth test turned off).
    pub fn with_state(mut self, change: impl FnOnce(&mut PassState)) -> Self {
        change(&mut self.pass.state);
        self
    }

    /// The same pass as a water pass of a shader with `atmospheric fog`.
    pub fn with_water_fog(mut self, on: bool) -> Self {
        self.water_fog = on;
        self
    }

    /// The same pass as water's reflection tinted by `tint` (only the
    /// reflection pass, on the `Bumped` stage, reads it).
    pub fn with_water_tint(mut self, tint: Option<CeWaterTint>) -> Self {
        self.water_tint = tint.filter(|_| self.draw.stage == Dx9VertexStage::Bumped);
        self
    }

    /// The same pass reading its ripples from `frame`'s source: the first
    /// water drawn each frame (see [`CeWaterFrame`]). A pass that reads no
    /// ripples ignores it.
    pub fn with_ripple_frame(mut self, frame: &Arc<CeWaterFrame>) -> Self {
        if self.ripples.is_some() {
            self.ripple_frame = Some(Arc::clone(frame));
        }
        self
    }

    /// Whose ripples `draw` reads, and the binding of its ripple map: the
    /// frame's source, else its own.
    fn ripple_source(&self, draw: &DrawContext<'_>) -> Option<(Arc<CeRippleSource>, usize)> {
        let (own, binding) = self.ripples.as_ref()?;
        let source = match &self.ripple_frame {
            Some(frame) => frame.source(CeWaterFrame::key(draw), own),
            None => Arc::clone(own),
        };
        Some((source, *binding))
    }

    /// The same pass sorting its transparent parts in `layer` (Halo CE's
    /// `draw before water` and water groups sort ahead of the rest).
    pub fn with_sort_layer(mut self, layer: SortLayer) -> Self {
        self.layer = layer;
        self
    }

    /// The level objects' values, by object index; replaced by a patch.
    pub(in crate::app::model_preview) fn set_objects(&self, objects: Arc<Vec<Arc<CeObjectValues>>>) {
        *self.objects.lock().unwrap_or_else(PoisonError::into_inner) = Some(objects);
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn entry(&self) -> EntryName {
        self.entry
    }

    /// The pass's blend (the glass tint's is `ZERO, SRCCOLOR`).
    pub(in crate::app::model_preview) fn blend(&self) -> Option<blam_sim::render::render_blend_dx9::Dx9Blend> {
        self.draw.blend
    }

    /// The pass's two stages, registered.
    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.vertex.clone());
        cache.register(self.fragment.clone());
    }

    /// The object values its draws read from now on.
    pub(in crate::app::model_preview) fn set_object(&self, values: CeObjectValues) {
        *self.values.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(values);
    }

    fn values(&self) -> Arc<CeObjectValues> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The values `draw` reads: its level object's, else the material's own.
    fn values_for(&self, draw: &DrawContext<'_>) -> Arc<CeObjectValues> {
        self.values_of(draw.scene, draw.instance)
    }

    /// The values a draw of scene instance `instance` reads (see
    /// [`Self::values_for`]).
    fn values_of(&self, scene: &blam_render::render::render_scene::Scene, instance: u32) -> Arc<CeObjectValues> {
        let table = self.objects.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(table) = table.as_ref()
            && let Some(instance) = scene.instances.get(instance as usize)
            && let Picked::Object(index) = instance.pick.decode()
            && let Some(values) = table.get(index as usize)
        {
            return values.clone();
        }
        self.values()
    }

    /// The block one draw writes (see the module doc): the view, the
    /// instance's placement, the pose, the pass's rows, tints and
    /// constants as `bind_dx9_uniforms` animates them.
    pub fn block_for(&self, draw: &DrawContext<'_>) -> Vec<u8> {
        let values = self.values_for(draw);
        let block = &self.block;
        let mut bytes = vec![0u8; block.size as usize];
        let view = draw.view;
        let vp = view.view_projection();
        put(&mut bytes, block, "u_view_projection", 0, vp.as_flattened());
        put(&mut bytes, block, "u_depth_fixup", 0, &[if view.depth == DepthConvention::GlFixup { 1.0 } else { 0.0 }]);
        let transform = if values.sky {
            sky_transform(view.position)
        } else {
            draw.scene.placed(draw.instance).unwrap_or(blam_sim::math::bounds::IDENTITY_TRANSFORM)
        };
        for (row, values) in object_rows(&transform).iter().enumerate() {
            put(&mut bytes, block, "u_object", row as u32, values);
        }
        let time = values.time.unwrap_or(draw.scene.constants.view.time);
        // An animated sky's or scenery's pose at this draw's time (the
        // scene clock: a still view holds one moment), else the fixed bones.
        let animated = values.animation.as_ref().map(|animation| animation.bones_at(time));
        if let Some(bones) = animated.as_ref().or(values.bones.as_ref()) {
            put(&mut bytes, block, "u_animated", 0, &[1.0]);
            for (row, value) in bones.iter().enumerate().take(super::stages::OBJECT_BONES * 3) {
                put(&mut bytes, block, "u_bones", row as u32, value);
            }
        }
        put(&mut bytes, block, "u_eye", 0, &view.position);
        put(&mut bytes, block, "u_view_size", 0, &[view.size[0] as f32, view.size[1] as f32]);
        let [right, up, back] = view_axes(view);
        put(&mut bytes, block, "u_view_right", 0, &right);
        put(&mut bytes, block, "u_view_up", 0, &up);
        put(&mut bytes, block, "u_view_back", 0, &back);
        put(&mut bytes, block, "u_reflection_scale", 0, &[DX9_REFLECTION_SCALE]);
        let lit = is_ce_lit(self.draw.stage);
        let lighting = values.lighting.filter(|_| lit);
        let direct = match lighting {
            Some(lighting) => lighting.first_direction,
            None => values.light_direct.filter(|_| lit).unwrap_or(self.draw.light_direct),
        };
        put(&mut bytes, block, "u_light_direct", 0, &direct);
        put(&mut bytes, block, "u_light_indirect", 0, &self.draw.light_indirect);
        if lit {
            for (row, value) in values.points.iter().enumerate() {
                put(&mut bytes, block, "u_ce_point", row as u32, value);
            }
        }
        let clock = Dx9Clock { time, values: values.functions.as_ref() };
        // The object's outputs at this draw's time (its functions run on the
        // scene clock), else the fixed ones.
        let outputs = values.object_functions.as_ref().map_or(values.outputs, |state| state.outputs(time));
        let mut rows = self.draw.texture_rows_at(clock, &outputs);
        if let Some(lighting) = &lighting {
            lighting.apply(&mut rows);
        }
        for (row, value) in rows.iter().enumerate() {
            put(&mut bytes, block, "u_texture_rows", row as u32, value);
        }
        let (facing, glancing) = self.draw.tints_at(clock);
        put(&mut bytes, block, "u_tint_facing", 0, &facing);
        put(&mut bytes, block, "u_tint_glancing", 0, &glancing);
        for (register, value) in &self.draw.constants {
            let mut value = *value;
            self.draw.animate_constant(*register, &mut value, clock);
            if let Some(animation) = &self.draw.own_animation {
                animation.constant(*register, &mut value, time, &values.change_colors, &outputs);
                if animation.eye_register() == Some(*register) {
                    value = [back[0], back[1], back[2], 1.0];
                }
            }
            for (changed, component, channel) in &self.draw.change_colors {
                if changed == register {
                    value[*component] = values.change_colors[*channel][*component];
                }
            }
            for (changed, component) in &self.draw.camo_amounts {
                if changed == register {
                    value[*component] = if values.active_camo { 1.0 } else { 0.0 };
                }
            }
            put_register(&mut bytes, block, *register, value);
        }
        if let Some(tint) = &self.water_tint {
            put_register(&mut bytes, block, 0, tint.constant(view.forward));
        }
        // Another water's ripples (the frame's first): its c2–c6 and c7's
        // fade and map size; this water's own detail bias and levels.
        if let (Some((source, _)), Some((own, _))) = (self.ripple_source(draw), self.ripples.as_ref())
            && !Arc::ptr_eq(&source, own)
        {
            for register in blam_sim::render::render_water_halo1::water_ripple_registers() {
                let mut value = [0.0; 4];
                source.animation.constant(register, &mut value, time, &values.change_colors, &outputs);
                if register == blam_sim::render::render_water_halo1::water_ripple_registers().end - 1 {
                    let mut mine = [0.0; 4];
                    own.animation.constant(register, &mut mine, time, &values.change_colors, &outputs);
                    // Its levels past the source's were never built: read
                    // the source's last.
                    value = [value[0], mine[1], value[2], mine[3].min(value[3])];
                }
                put_register(&mut bytes, block, register, value);
            }
        }
        // The object's fog (3-ce §A.2.5): from its bounding sphere's centre
        // (here its mesh's bounds' centre, placed), after the pass's own
        // no-fog values above. The sky takes none (geometry flag bit 2).
        if let (Some(registers), Some(source)) = (self.fog_registers, self.fog.get())
            && !values.sky
            && source.object_fog_on()
        {
            let center = draw
                .scene
                .instances
                .get(draw.instance as usize)
                .and_then(|instance| draw.scene.meshes.get(instance.mesh.0 as usize))
                .map_or(view.position, |mesh| blam_sim::math::bounds::transform_point(&transform, mesh.desc.bounds.center()));
            let constants = source.fog(view).object_fog_constants(center);
            for (register, value) in registers.iter().zip(constants) {
                put_register(&mut bytes, block, *register, value);
            }
        }
        // A transparent stage's vertex fog: c6–c8 into `u_gel_rows`, c9 (its
        // w 3 turns the block on) into texture row 9.
        if self.vertex_fog
            && !values.sky
            && let Some(source) = self.fog.get()
            && source.object_fog_on()
        {
            let constants = source.fog(view).vertex_constants();
            for (row, value) in [constants.c6, constants.c7, constants.c8].iter().enumerate() {
                put(&mut bytes, block, "u_gel_rows", row as u32, value);
            }
            put(&mut bytes, block, "u_texture_rows", 9, &constants.c9);
            if self.water_fog {
                let register = if self.draw.stage == Dx9VertexStage::CeWaterOpacity { 2 } else { 1 };
                put_register(&mut bytes, block, register, [1.0, 0.0, 0.0, 0.0]);
            }
        }
        put(&mut bytes, block, "zwriteout", 0, &[1.0; 4]);
        bytes
    }
}

impl MaterialPasses for CePassMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == self.entry).then(|| self.pass.clone())
    }

    /// The bones [`Self::block_for`] skins the instance by at the scene's
    /// time: its animation's (a sky's or a scenery's loop), else the fixed
    /// bones.
    fn pose(&self, scene: &blam_render::render::render_scene::Scene, instance: u32) -> Option<Arc<Vec<[f32; 4]>>> {
        let values = self.values_of(scene, instance);
        let time = values.time.unwrap_or(scene.constants.view.time);
        values.animation.as_ref().map(|animation| animation.bones_at(time)).or_else(|| values.bones.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// The block holds the instance's placement.
    fn merges_instances(&self, _entry: EntryName) -> bool {
        false
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == self.entry).then(|| self.block_for(draw))
    }

    /// Water's reflection binds the ripple map of the frame's first water.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let mut textures = self.textures(entry);
        if entry == self.entry
            && let Some((source, binding)) = self.ripple_source(draw)
            && let Some(slot) = textures.get_mut(binding)
        {
            *slot = source.texture.clone();
        }
        textures
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        (entry == self.entry).then_some(self.draw.blend).flatten().map(blend_constant)
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render_methods::render_state_dx9::Dx9Depth;

    fn pass() -> Dx9DrawPass {
        Dx9DrawPass::new(Dx9VertexStage::CeModel, String::new(), Dx9Depth { compare: Some(Dx9Compare::LessOrEqual), write: true })
    }

    /// MIP-RULE: a Halo CE map decoded from a bitmap loads exactly the
    /// levels the bitmap stores (`hcex_tex_2d_copytohw` 0x823F0478:
    /// `mipmap count + 1`), as the GL preview's `upload_dx9_image` does:
    /// one for a bitmap built without mips, top plus its stored level for
    /// one with it; a cube's each face. The control: an image no bitmap
    /// stores (none registered) loads the generated chain to 1×1.
    #[test]
    fn a_halo_ce_map_loads_its_stored_levels_only() {
        use blam_sim::bitmaps::bitmap_texels::TextureImage;
        use blam_sim::bitmaps::bitmap_stored::register_flat_levels;
        use crate::app::model_preview::materials::register_whole_levels;
        let flat = |rgba: Arc<blam_sim::bitmaps::bitmap_texels::Texels>, side: usize| Image::Flat(TextureImage { rgba, width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] });
        let load = |image: Arc<Image>| match (CeImageSource { image }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes, .. } => (mips, bytes),
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        };
        let bare = Arc::new(vec![40u8; 4 * 4 * 4].into());
        register_flat_levels(&bare, Arc::from(Vec::new()));
        assert_eq!(load(Arc::new(flat(Arc::clone(&bare), 4))), (1, bare.to_vec()), "built without mips: one level");
        let mipped = Arc::new(vec![40u8; 4 * 4 * 4].into());
        register_flat_levels(&mipped, Arc::from(vec![flat(Arc::new(vec![9u8; 2 * 2 * 4].into()), 2)]));
        let (mips, bytes) = load(Arc::new(flat(Arc::clone(&mipped), 4)));
        assert_eq!((mips, &bytes[64..]), (2, &[9u8; 16][..]), "its one stored level, not the means (40)");
        let cube = Arc::new(Image::cube_of(2, std::array::from_fn(|_| vec![50u8; 16])));
        register_whole_levels(&cube, Arc::from(Vec::new()));
        assert_eq!(load(Arc::clone(&cube)).0, 1, "a cube built without mips");
        // The control.
        let (mips, _) = load(Arc::new(flat(Arc::new(vec![40u8; 4 * 4 * 4].into()), 4)));
        assert_eq!(mips, 3, "no bitmap stores it: generated to 1×1");
    }

    /// A model pass tests GE under reversed depth, writes depth and three
    /// channels, culls back faces by the frame's rule; a blended decal pass
    /// biases toward the camera (positive) and writes no depth.
    #[test]
    fn dx9_state_maps_to_reversed_depth() {
        let mut draw = pass();
        draw.channels = [true, true, true, false];
        let state = pass_state(&draw, false);
        assert_eq!(state.depth_compare.function(), wgpu::CompareFunction::GreaterEqual);
        assert!(state.depth_write);
        assert_eq!(state.write_mask[0], 7);
        assert_eq!(state.cull, CullKey::BACK);
        assert_eq!(pass_state(&draw, true).cull, CullKey::NONE, "Render Backfaces draws both");
        draw.cull = Dx9Cull::Front;
        assert_eq!(pass_state(&draw, true).cull, CullKey::FRONT, "a pass's own culling holds");
        draw.depth = Dx9Depth { compare: None, write: true };
        let off = pass_state(&draw, false);
        assert!(!off.depth_write && off.depth_compare.function() == wgpu::CompareFunction::Always, "no test, no write");
        draw.depth_bias = -5.5e-5;
        assert!(pass_state(&draw, false).bias.state().constant > 0, "toward the camera under reversed depth");
    }

    /// GL's constant alpha is a constant of the alpha in every channel; a
    /// constant colour keeps its RGB; max ignores its factors.
    #[test]
    fn blends_follow_gl() {
        let blend = Dx9Blend { equation: Dx9BlendEquation::Add, source: Dx9BlendFactor::ConstantAlpha, destination: Dx9BlendFactor::One, constant: [51, 255, 0, 0] };
        assert_eq!(blend_constant(blend), [0.2; 4]);
        let colour = Dx9Blend { source: Dx9BlendFactor::ConstantColor, ..blend };
        assert_eq!(blend_constant(colour), [1.0, 0.0, 0.0, 0.2]);
        let max = Dx9Blend { equation: Dx9BlendEquation::Max, source: Dx9BlendFactor::Zero, ..blend };
        assert_eq!(blend_state(max).color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(blend_state(blend).color.src_factor, wgpu::BlendFactor::Constant);
    }

    /// A unit's image binds when its shape fits; otherwise, and for no
    /// unit, the placeholder of the kind the shader samples.
    #[test]
    fn units_bind_their_image_or_the_placeholder() {
        let flat = Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
            rgba: Arc::new(vec![9; 16].into()),
            width: 2,
            height: 2,
            repeat_x: false,
            repeat_y: true,
            scale: [1.0; 2],
        }));
        let unit = Dx9DrawTexture::image(0, blam_tags::bitmap::SamplerKind::Texture2D, Some(flat));
        let bound = unit_texture(Some(&unit), InterfaceTextureKind::D2);
        assert!(bound.key.tag.starts_with("<ce image"));
        assert_eq!(bound.sampler.address[0], wgpu::AddressMode::ClampToEdge);
        let Ok(OwnedTexture::Raw { mips, bytes, .. }) = bound.source.load() else { panic!("a raw texture") };
        assert_eq!((mips, bytes.len()), (2, 16 + 4), "the chain to 1 × 1");
        let wrong = unit_texture(Some(&unit), InterfaceTextureKind::Cube);
        assert!(wrong.key.tag.starts_with("<ce solid"), "a flat image in a cube unit is the placeholder");
        let normal = Dx9DrawTexture { slot: 3, kind: blam_tags::bitmap::SamplerKind::Cube, source: Dx9TextureSource::Normalization, mips: None, address: None };
        let Ok(OwnedTexture::Raw { kind, bytes, .. }) = unit_texture(Some(&normal), InterfaceTextureKind::Cube).source.load() else { panic!() };
        assert_eq!((kind, bytes.len()), (TextureKind::Cube, 6 * 64 * 64 * 4));
    }

    /// The model call switches to the "ComplexFog" technique and the four
    /// fog registers are read from the defines; text without the call, or
    /// without every define, gives none (the control).
    #[test]
    fn object_fog_reads_the_complex_technique_and_its_registers() {
        let text = "#define c_fog_color_correction_0 c1\n#define c_fog_color_correction_E c2\n#define c_fog_color_correction_1 c3\n#define c_fog_color c6\n\
            vec4 ShaderModel(PS_INPUT i, float a, float b, float c, const bool x, const bool y) { return vec4(0.0); }\n\
            void main() { out_color = ShaderModel(i, m, n, o, true, false); }\n";
        let fogged = complex_fog(text).expect("the call is there");
        assert!(fogged.contains("ShaderModel(i, m, n, o, true, true);"), "{fogged}");
        assert!(fogged.contains("const bool y)"), "the definition is left alone");
        assert_eq!(fog_registers(text), Some([1, 2, 3, 6]));
        assert_eq!(complex_fog("void main() { out_color = vec4(1.0); }"), None);
        assert_eq!(fog_registers("#define c_fog_color c6\n"), None);
    }

    /// With `BLAM_TEST_HCEEK`: the reflection pass of water shader `path`,
    /// as a structure material sharing `frame`, or with none.
    fn water_reflection(path: &str, frame: Option<&Arc<CeWaterFrame>>) -> Option<CePassMaterial> {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::core::game::GameId;
        let root = kit_root(GameId::HaloCe)?;
        let source = kit_source_at(root, GameId::HaloCe);
        let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "shader_transparent_water", *b"swat").expect("the water loads");
        let ripple_map = |side: usize| {
            Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
                rgba: Arc::new(vec![128; side * side * 4].into()),
                width: side,
                height: side,
                repeat_x: true,
                repeat_y: true,
                scale: [1.0, 1.0],
            }))
        };
        let passes = crate::app::model_preview::ce::shaders::ce_transparent_passes(
            &crate::app::model_preview::load::TagReader::new(&source),
            tag.root(),
            *b"swat",
            &mut |_, kind| match kind {
                blam_tags::bitmap::SamplerKind::Cube => Some(Arc::new(Image::cube_of(1, std::array::from_fn(|_| vec![0; 4])))),
                blam_tags::bitmap::SamplerKind::Volume => None,
                blam_tags::bitmap::SamplerKind::Texture2D => Some(ripple_map(256)),
            },
            &mut crate::app::model_preview::ce::shaders::CeTranslated::default(),
            &mut Vec::new(),
        )
        .expect("the water resolves");
        let reflection = passes.into_iter().find(|pass| pass.stage == Dx9VertexStage::Bumped).expect("a reflection pass");
        let layout = blam_render::render_methods::render_method_submit::skinned_layout().id();
        let made = CePassMaterial::new(reflection, crate::app::model_preview::next::games::halo_ce::structure::TRANSPARENT_WATER, layout, false).expect("a wgpu pass");
        Some(match frame {
            Some(frame) => made.with_ripple_frame(frame),
            None => made,
        })
    }

    /// Register `register` of `material`'s block for a draw from `view` at `time`.
    fn ripple_register(material: &CePassMaterial, view: &blam_sim::render::render_view::View, scene: &blam_render::render::render_scene::Scene, register: u32) -> [f32; 4] {
        let pass = material.pass(material.entry, VertexKind::World).expect("its pass");
        let instances = [0];
        let draw = DrawContext { stage: "transparent water", view, scene, instance: 0, instances: &instances, mesh: blam_render::render::render_mesh::MeshId(0), part: 0, pass: &pass };
        // As the executor prepares a draw: its textures, then its block.
        let _ = material.draw_textures(material.entry, &draw);
        let block = material.block_for(&draw);
        let member = material.block.members.iter().find(|m| m.name == format!("c{register}")).expect("the register");
        let at = member.offset as usize;
        std::array::from_fn(|k| f32::from_le_bytes(block[at + 4 * k..at + 4 * k + 4].try_into().unwrap()))
    }

    /// Every water reads the ripples of the first water drawn in its frame
    /// (`rasterizer_water_build_bumpmap` runs once a frame, from the first
    /// water `rasterizer_water_draw` draws). b30's ocean and c10's swamp: in
    /// a frame b30 draws first, the swamp reads b30's ripple registers; in
    /// the next frame (another view) the swamp draws first and b30 reads
    /// the swamp's; the drawing water keeps its own detail bias. Control: a
    /// water with no frame reads its own.
    #[test]
    fn every_water_reads_the_first_waters_ripples() {
        use blam_sim::render::render_view::{look_along, reversed_infinite_projection};
        let frame = Arc::new(CeWaterFrame::default());
        let (Some(ocean), Some(swamp), Some(alone)) = (
            water_reflection("levels\\b30\\shaders\\water", Some(&frame)),
            water_reflection("levels\\c10\\shaders\\swamp_a_water", Some(&frame)),
            water_reflection("levels\\c10\\shaders\\swamp_a_water", None),
        ) else {
            return;
        };
        let mut scene = blam_render::render::render_scene::Scene::default();
        scene.constants.view.time = 7.0;
        let view = |forward: [f32; 3]| blam_sim::render::render_view::View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 16.0 / 9.0, 0.05),
            size: [1280, 720],
            forward,
            depth: DepthConvention::Direct,
        };
        let (first, second) = (view([1.0, 0.0, 0.0]), view([0.0, 1.0, 0.0]));
        let own_ocean = ripple_register(&ocean, &first, &scene, 2);
        let own_swamp = ripple_register(&alone, &first, &scene, 2);
        assert_ne!(own_ocean, own_swamp, "the two waters' ripples differ");
        assert_eq!(ripple_register(&alone, &second, &scene, 2), own_swamp, "control: no frame, its own");
        // Frame 1: the ocean first.
        assert_eq!(ripple_register(&ocean, &first, &scene, 2), own_ocean);
        assert_eq!(ripple_register(&swamp, &first, &scene, 2), own_ocean, "the swamp reads the ocean's ripples");
        let swamp_c7 = ripple_register(&swamp, &first, &scene, 7);
        let alone_c7 = ripple_register(&alone, &first, &scene, 7);
        assert_eq!(swamp_c7[1], alone_c7[1], "its own detail bias");
        // Frame 2: the swamp first.
        assert_eq!(ripple_register(&swamp, &second, &scene, 2), own_swamp);
        assert_eq!(ripple_register(&ocean, &second, &scene, 2), own_swamp, "the ocean reads the swamp's ripples");
    }

    #[test]
    fn object_rows_take_columns_then_translation() {
        let t = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0];
        assert_eq!(object_rows(&t)[0], [1.0, 4.0, 7.0, 10.0]);
        assert_eq!(object_rows(&t)[2], [3.0, 6.0, 9.0, 12.0]);
    }
}
