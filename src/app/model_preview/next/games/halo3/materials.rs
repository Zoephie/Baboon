//! Halo 3's object materials on the wgpu renderer (B-5,
//! docs/scenario-preview-build.md section 5): a render method's passes
//! translated by S-2's [`Halo3Shaders`] with the emitter's wgpu back end, and
//! everything they read, resolved as the GL preview resolves it for the same
//! material, so the GL preview stays the pixel oracle.
//!
//! What a material draws is the GL preview's rule (`gen3::materials::prepare`,
//! `compile_passes`): an opaque method with an `albedo` entry draws it into the
//! albedo targets, then its lit entry (the first of `static_sh`,
//! `static_per_vertex`, `default`, else `albedo`; `default` for a decal) into
//! the accumulation; a blended one draws only its lit entry, with its own
//! albedo (`maybe_calc_albedo`, S-2). Objects draw on the skinned vertex type,
//! as the GL preview draws every object part (`Gen3Sources::pass`,
//! `VERTEX_SKINNED`); the pose and the object's placement reach the vertex
//! stage through `Nodes`, never through the renderer's instance records.
//!
//! Three things the executor does not do for a translated pass are done here,
//! in the pass's own text and data, so nothing shared changes:
//!
//! - **The per-draw header.** The executor puts its 96-byte header
//!   ([`HEADER_BYTES`]) before a material's uniforms in one block. The
//!   translated block (`hlsl_Params`) is re-declared with three header
//!   members first ([`patch_stage`]); 96 is a multiple of 16, so every std140
//!   member moves by exactly 96 and [`Halo3Material::uniforms`] writes the
//!   block at the offsets the interface reports.
//! - **Clip space.** The translated stage writes Direct3D clip space from
//!   `View_Projection`. Every stage of the renderer turns y over (FrontFace
//!   `Cw`, finding 7), and depth is reversed; the fix-ups follow each write
//!   of `gl_Position`, so varyings computed from the clip position stay as
//!   the GL preview's (whose matrix the object view uploads unchanged).
//!
//! The lit passes read the albedo pass's targets (`albedo_texture`,
//! `normal_texture`) as the frame's targets 0 and 1
//! ([`MaterialTexture::frame`]). Every answer is per draw
//! ([`MaterialPasses::draw_uniforms`], [`MaterialPasses::draw_textures`]),
//! so one material serves every object drawing its render method: the
//! object view sets the GL preview's exact values once a frame
//! ([`Halo3Material::set_object`]); a level draw takes the view, the
//! instance's placement and its probe ([`Halo3Material::set_lights`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::objects::Halo3ObjectLight;

use blam_tags::bitmap::SubresourceOrder;
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode, RenderMethod};

use super::shaders::{Halo3Shaders, Halo3Vertex};
use crate::app::model_preview::common::image::{Image, ImageTexels, Sampler};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::shaders::{Gen3Animated, Gen3Blend, Gen3Definition, Gen3Material, Gen3Texture, Gen3Value};
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, TextureKind};
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::scene::{DrawContext, EntryName, InstanceLighting, MaterialPasses, PassRef, VertexKind};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::executor::HEADER_BYTES;
use crate::core::hlsl::emit::Stage;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, UniformBlock, UniformMember, ValueType, WgpuInterface};

/// The albedo pass: into the albedo and normal targets, laying depth.
pub const ALBEDO: EntryName = EntryName("albedo");
/// The material's lit pass, whichever entry lights it (see the module doc):
/// opaque parts into the accumulation after the albedo pass, blended parts
/// among the transparents.
pub const LIT: EntryName = EntryName("halo3_object_lit");

/// The frame target the lit passes read as `albedo_texture` (the object
/// frame's and the level frame's target 0).
pub const ALBEDO_TARGET: TargetRef = TargetRef::Frame(0);
/// The frame target they read as `normal_texture` (target 1).
pub const NORMAL_TARGET: TargetRef = TargetRef::Frame(1);

/// The header members put first in a translated block: the executor's
/// view-projection, eye and params (`stages/executor.rs`, `header`).
const HEADER_MEMBERS: &str = "    mat4 baboon_draw_view_projection;\n    vec4 baboon_draw_eye;\n    vec4 baboon_draw_params;\n";
const _: () = assert!(HEADER_BYTES == 64 + 16 + 16, "HEADER_MEMBERS must cover the executor's header exactly");

/// The line that opens a translated block (`core::hlsl::wgpu`, `declare`).
const BLOCK_OPENING: &str = "layout(std140, set = 0, binding = 0) uniform hlsl_Params {";

/// `stage` (a linked wgpu stage's GLSL) as the renderer draws it: the header
/// members first in its block, and in a vertex stage each write of
/// `gl_Position` followed by the y turn and, under `GlFixup`, the reversed
/// depth fix-up (`z = (w - z) / 2`: the GL preview's matrix puts near at
/// `-w`). A vertex stage with no `gl_Position` write is refused.
pub fn patch_stage(stage: &str, kind: Stage, depth: DepthConvention) -> Result<String, String> {
    let mut out = String::with_capacity(stage.len() + 256);
    let mut positions = 0;
    let mut blocks = 0;
    for line in stage.split_inclusive('\n') {
        out.push_str(line);
        let trimmed = line.trim();
        if trimmed == BLOCK_OPENING {
            out.push_str(HEADER_MEMBERS);
            blocks += 1;
        } else if kind == Stage::Vertex && trimmed.starts_with("gl_Position = ") && trimmed.ends_with(';') {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("    gl_Position.y = -gl_Position.y;\n");
            if depth == DepthConvention::GlFixup {
                out.push_str("    gl_Position.z = (gl_Position.w - gl_Position.z) * 0.5;\n");
            }
            positions += 1;
        }
    }
    if blocks > 1 {
        return Err(format!("{blocks} uniform blocks in one stage"));
    }
    if kind == Stage::Vertex && positions == 0 {
        return Err("a vertex stage that never writes gl_Position".to_owned());
    }
    Ok(out)
}

/// The skinned vertex every object part is drawn from, at the attribute
/// locations of `core::hlsl::wgpu` (by semantic): position, texcoord,
/// normal, tangent, binormal, node indices and weights, all floats: the
/// preview's own vertex. `s_skinned_vertex` declares `float4 node_indices`
/// unless `DX_VERSION == 11`, and the translated stages read it as `vec4`
/// (round 1's gate: every pass refused a `uint4` stream). 88 bytes.
pub fn skinned_layout() -> VertexLayout {
    let at = |semantic: &str| crate::core::hlsl::wgpu::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: SKINNED_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 12),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 24),
            attribute("TANGENT0", VertexFormat::Float32x3, 32),
            attribute("BINORMAL0", VertexFormat::Float32x3, 44),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 56),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 72),
        ],
    }
}

/// Bytes of one [`skinned_layout`] vertex.
pub const SKINNED_STRIDE: u32 = 88;

/// The semantics [`skinned_layout`] feeds, with the types a stage may read
/// them as.
const SKINNED_SEMANTICS: [(&str, &[ValueType]); 7] = [
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BINORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BLENDINDICES0", &[ValueType::Vec4]),
    ("BLENDWEIGHT0", &[ValueType::Vec4]),
];

/// Why a pass's attributes cannot be fed from [`skinned_layout`], if they
/// cannot.
fn attributes_fed(interface: &WgpuInterface) -> Result<(), String> {
    for attribute in &interface.attributes {
        let Some((_, types)) = SKINNED_SEMANTICS.iter().find(|(semantic, _)| *semantic == attribute.semantic) else {
            return Err(format!("it reads {}, which the skinned vertex has not", attribute.semantic));
        };
        if !types.contains(&attribute.ty) {
            return Err(format!("it reads {} as {:?}", attribute.semantic, attribute.ty));
        }
    }
    Ok(())
}

/// `gen3_blend_state` (`gen3/pipeline/blend.rs`), as `set_alpha_blend_mode_no_cache`
/// sets it: colour and alpha components.
fn blend_state(blend: Gen3Blend) -> Option<wgpu::BlendState> {
    use wgpu::BlendFactor as F;
    let component = |src, dst| wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add };
    let pair = |color: wgpu::BlendComponent, alpha: wgpu::BlendComponent| Some(wgpu::BlendState { color, alpha });
    match blend {
        Gen3Blend::Opaque | Gen3Blend::MotionBlurStatic | Gen3Blend::MotionBlurInhibit => None,
        Gen3Blend::Additive => pair(component(F::One, F::One), component(F::One, F::One)),
        Gen3Blend::Multiply => pair(component(F::Dst, F::Zero), component(F::DstAlpha, F::Zero)),
        Gen3Blend::AlphaBlend => pair(component(F::SrcAlpha, F::OneMinusSrcAlpha), component(F::SrcAlpha, F::OneMinusSrcAlpha)),
        Gen3Blend::InvAlphaBlend => pair(component(F::OneMinusSrcAlpha, F::SrcAlpha), component(F::OneMinusSrcAlpha, F::SrcAlpha)),
        Gen3Blend::DoubleMultiply => pair(component(F::Dst, F::Src), component(F::DstAlpha, F::SrcAlpha)),
        Gen3Blend::PreMultiplied | Gen3Blend::MultiplyAdd => {
            pair(component(F::One, F::OneMinusSrcAlpha), component(F::One, F::OneMinusSrcAlpha))
        }
        Gen3Blend::Maximum => {
            let max = wgpu::BlendComponent { src_factor: F::One, dst_factor: F::One, operation: wgpu::BlendOperation::Max };
            pair(max, max)
        }
        Gen3Blend::AddSrcTimesDstAlpha => pair(component(F::DstAlpha, F::One), component(F::DstAlpha, F::One)),
        Gen3Blend::AddSrcTimesSrcAlpha | Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha => {
            pair(component(F::SrcAlpha, F::One), component(F::SrcAlpha, F::One))
        }
    }
}

/// `gen3_adds_light`: modes that only add keep the target's alpha
/// (`gen3_set_blend` masks it).
fn adds_light(blend: Gen3Blend) -> bool {
    matches!(
        blend,
        Gen3Blend::Additive
            | Gen3Blend::Maximum
            | Gen3Blend::AddSrcTimesDstAlpha
            | Gen3Blend::AddSrcTimesSrcAlpha
            | Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha
    )
}

/// The state a material's pass draws under: the albedo and the opaque lit
/// pass as `albedo_pass` and `static_lighting` set GL (no blend, depth
/// tested `LEQUAL`, reversed here, and written, every channel); a blended lit
/// pass as `blended_material_state` with its mode (depth tested, not
/// written). Back faces are culled unless `two_sided` (`gen3_set_cull`).
pub fn pass_state(entry: EntryName, blend: Gen3Blend, two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    let all = wgpu::ColorWrites::ALL.bits() as u8;
    if entry == ALBEDO || blend == Gen3Blend::Opaque {
        return PassState { cull, ..PassState::opaque() };
    }
    let mask = if adds_light(blend) { wgpu::ColorWrites::COLOR.bits() as u8 } else { all };
    PassState { cull, write_mask: [mask; 4], ..PassState::blended(BlendKey::new(blend_state(blend))) }
}

/// The GL preview's sampler for a texture (`gen3_apply_sampler`, and
/// `upload_image_linear` where the bake names none: a flat map wraps as its
/// image says, a cube clamps, a volume repeats, all trilinear).
pub fn sampler_state(texture: &Gen3Texture) -> SamplerState {
    match texture.sampler {
        Some(sampler) => baked_sampler(sampler),
        None => {
            let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
            let address = match &*texture.image {
                Image::Flat(image) => [wrap(image.repeat_x), wrap(image.repeat_y), wgpu::AddressMode::Repeat],
                Image::Cube { .. } => [wgpu::AddressMode::ClampToEdge; 3],
                Image::Volume { .. } => [wgpu::AddressMode::Repeat; 3],
            };
            SamplerState { address, filter: Filter::Trilinear, anisotropy: 1, border: None }
        }
    }
}

/// `gen3_apply_sampler`: the border is transparent black; anisotropic
/// filters are trilinear with a limit; the third axis takes the first's
/// address.
fn baked_sampler(sampler: Sampler) -> SamplerState {
    let address = |mode| match mode {
        BitmapAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        BitmapAddressMode::Mirror => wgpu::AddressMode::MirrorRepeat,
        BitmapAddressMode::BlackBorder => wgpu::AddressMode::ClampToBorder,
        _ => wgpu::AddressMode::Repeat,
    };
    let (filter, anisotropy) = match sampler.filter {
        BitmapFilterMode::Point => (Filter::Point, 1),
        BitmapFilterMode::Bilinear | BitmapFilterMode::LightprobeTextureArray => (Filter::Bilinear, 1),
        BitmapFilterMode::Anisotropic2Expensive => (Filter::Anisotropic, 2),
        BitmapFilterMode::Anisotropic3Expensive => (Filter::Anisotropic, 3),
        BitmapFilterMode::Anisotropic4Expensive => (Filter::Anisotropic, 4),
        _ => (Filter::Trilinear, 1),
    };
    let [u, v] = sampler.address.map(address);
    let border = [u, v].contains(&wgpu::AddressMode::ClampToBorder).then_some([0.0; 4]);
    SamplerState { address: [u, v, u], filter, anisotropy, border }
}

/// sRGB-encoded byte to linear light.
fn srgb_to_linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Linear light to an sRGB-encoded byte.
fn linear_to_srgb(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (encoded * 255.0).round() as u8
}

/// The next level of an RGBA8 image, `width` by `height`: each texel the
/// mean of the up to four it covers, as `glGenerateMipmap` box-filters,
/// sRGB texels in linear light and signed ones (already as two's complement
/// bytes) as signed values.
pub fn next_level(rgba: &[u8], width: usize, height: usize, texels: ImageTexels) -> (Vec<u8>, usize, usize) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
            for channel in 0..4 {
                let samples = ys.iter().flat_map(|&sy| xs.iter().map(move |&sx| rgba[(sy * width + sx) * 4 + channel]));
                let value = match texels {
                    ImageTexels::Srgb if channel < 3 => linear_to_srgb(samples.map(srgb_to_linear).sum::<f32>() / 4.0),
                    ImageTexels::Signed => {
                        let sum: f32 = samples.map(|byte| f32::from(byte as i8)).sum();
                        ((sum / 4.0).round().clamp(-128.0, 127.0) as i8) as u8
                    }
                    _ => {
                        let sum: u32 = samples.map(u32::from).sum();
                        ((sum + 2) / 4) as u8
                    }
                };
                out[(y * w + x) * 4 + channel] = value;
            }
        }
    }
    (out, w, h)
}

/// The engine's signed texels, biased by 128 in the decode, back as two's
/// complement bytes (`gl/texture.rs`, `signed_bytes`).
fn texel_bytes(rgba: &[u8], texels: ImageTexels) -> Vec<u8> {
    match texels {
        ImageTexels::Signed => rgba.iter().map(|byte| byte.wrapping_sub(128)).collect(),
        _ => rgba.to_vec(),
    }
}

/// `image` and its levels as one chain of RGBA8 bytes: the stored levels
/// where every one is whole, else a generated chain to 1×1.
fn chain(rgba: &[u8], width: usize, height: usize, stored: Option<Vec<&[u8]>>, texels: ImageTexels) -> (Vec<u8>, u32) {
    let mut bytes = texel_bytes(rgba, texels);
    let mut mips = 1;
    match stored {
        Some(levels) => {
            for level in levels {
                bytes.extend(texel_bytes(level, texels));
                mips += 1;
            }
        }
        None => {
            let (mut level, mut w, mut h) = (texel_bytes(rgba, texels), width, height);
            while w > 1 || h > 1 {
                let (next, nw, nh) = next_level(&level, w, h, texels);
                bytes.extend_from_slice(&next);
                (level, w, h) = (next, nw, nh);
                mips += 1;
            }
        }
    }
    (bytes, mips)
}

/// The wgpu format a decoded image's texels upload as (`gl_format`).
fn texel_format(texels: ImageTexels) -> wgpu::TextureFormat {
    match texels {
        ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
        ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
        ImageTexels::Signed => wgpu::TextureFormat::Rgba8Snorm,
    }
}

/// Where upload storage puts DirectX cube face `f`: the game's slots
/// (`gpu/texture.rs`, `CUBE_FACE_SLOTS`), so storage holds +X +Y -X -Y +Z -Z.
const CUBE_STORAGE_ORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// A decoded map, uploaded as the GL preview uploads it (`upload_image_linear`).
struct ImageSource {
    image: Arc<Image>,
    texels: ImageTexels,
    mips: Option<Arc<[Image]>>,
}

impl TextureSource for ImageSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        if !self.image.whole() {
            return Err("an image short of its size".to_owned());
        }
        let stored = self.mips.as_deref().filter(|mips| mips.iter().all(Image::whole));
        let format = texel_format(self.texels);
        match &*self.image {
            Image::Flat(image) => {
                let levels = stored.map(|mips| {
                    mips.iter().filter_map(|mip| if let Image::Flat(mip) = mip { Some(mip.rgba.as_slice()) } else { None }).collect()
                });
                let (bytes, mips) = chain(&image.rgba, image.width, image.height, levels, self.texels);
                Ok(OwnedTexture::Raw {
                    format,
                    kind: TextureKind::D2,
                    width: image.width as u32,
                    height: image.height as u32,
                    mips,
                    order: SubresourceOrder::ChainMajor,
                    bytes,
                })
            }
            Image::Cube { size, faces } => {
                let mut bytes = Vec::new();
                let mut mips = 1;
                for face in CUBE_STORAGE_ORDER {
                    let levels = stored.map(|levels| {
                        levels
                            .iter()
                            .filter_map(|mip| if let Image::Cube { faces, .. } = mip { Some(faces[face].as_slice()) } else { None })
                            .collect()
                    });
                    let (face_bytes, face_mips) = chain(&faces[face], *size, *size, levels, self.texels);
                    bytes.extend(face_bytes);
                    mips = face_mips;
                }
                let side = *size as u32;
                Ok(OwnedTexture::Raw { format, kind: TextureKind::Cube, width: side, height: side, mips, order: SubresourceOrder::ChainMajor, bytes })
            }
            // One level: a volume's generated chain is not ported (noise maps
            // drawn near their own size).
            Image::Volume { width, height, depth, rgba } => Ok(OwnedTexture::Raw {
                format,
                kind: TextureKind::D3(*depth as u32),
                width: *width as u32,
                height: *height as u32,
                mips: 1,
                order: SubresourceOrder::ChainMajor,
                bytes: texel_bytes(rgba, self.texels),
            }),
        }
    }
}

/// One texel of `rgba` in every layer of `kind`: what a sampler reads where
/// its map is not drawn (`SamplerFallbacks`: white flat, black cube, volume
/// and array).
struct SolidSource {
    kind: InterfaceTextureKind,
}

impl SolidSource {
    fn rgba(kind: InterfaceTextureKind) -> [u8; 4] {
        match kind {
            InterfaceTextureKind::D2 => [255; 4],
            _ => [0, 0, 0, 255],
        }
    }
}

impl TextureSource for SolidSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let kind = match self.kind {
            InterfaceTextureKind::D2 => TextureKind::D2,
            InterfaceTextureKind::D2Array => TextureKind::D2Array(1),
            InterfaceTextureKind::Cube => TextureKind::Cube,
            InterfaceTextureKind::D3 => TextureKind::D3(1),
        };
        let bytes = Self::rgba(self.kind).repeat(kind.layers() as usize);
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind,
            width: 1,
            height: 1,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes,
        })
    }
}

/// A texture as a pass binds it: its key, where its pixels come from, and
/// the sampler state it asks for.
pub type BoundTexture = (TextureKey, Arc<dyn TextureSource>, SamplerState);

/// The texture a pass's sampler `name` reads, the GL preview's way
/// (`draw_pass`'s texture loop): the albedo pass's targets, the material's
/// own map (the image an animation picks, as `uploaded_key` does), or the
/// fallback for its kind.
pub fn material_texture(gen3: &Gen3Material, name: &str, kind: InterfaceTextureKind, frame: Option<usize>) -> BoundTexture {
    let target = match name {
        "albedo_texture" | "ps_view_albedo" => Some(ALBEDO_TARGET),
        "normal_texture" | "ps_view_normal" => Some(NORMAL_TARGET),
        _ => None,
    };
    if let Some(target) = target {
        let texture = MaterialTexture::frame(target, SamplerState::point_clamp());
        return (texture.key, texture.source, texture.sampler);
    }
    if let Some(texture) = gen3.textures.iter().find(|texture| texture.uniform == name) {
        let index = frame.filter(|at| *at < texture.frames.len());
        let image = index.map_or_else(|| texture.image.clone(), |at| texture.frames[at].clone());
        // A chosen image has no stored levels of its own here.
        let mips = if index.is_some() { None } else { texture.mips.clone() };
        let key = TextureKey::new(
            &format!("<halo3 image {:x}>\\{:?}{}", Arc::as_ptr(&image) as usize, texture.texels, if mips.is_some() { " stored" } else { "" }),
            index.unwrap_or(0) as u32,
        );
        let source: Arc<dyn TextureSource> = Arc::new(ImageSource { image, texels: texture.texels, mips });
        return (key, source, sampler_state(texture));
    }
    let key = TextureKey::new(&format!("<halo3 solid {kind:?}>"), 0);
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None };
    (key, Arc::new(SolidSource { kind }), sampler)
}

/// The sampler states a material's textures share slots by (S-2's
/// `states`): each texture of the material named with the id of its state,
/// the same id for equal states. Textures the material has not (the frame's
/// targets, fallbacks) are left out and get slots of their own.
pub fn sampler_groups(gen3: &Gen3Material) -> Vec<(String, u32)> {
    let mut states: Vec<SamplerState> = Vec::new();
    gen3.textures
        .iter()
        .map(|texture| {
            let state = sampler_state(texture);
            let id = states.iter().position(|known| *known == state).unwrap_or_else(|| {
                states.push(state);
                states.len() - 1
            });
            (texture.uniform.clone(), id as u32)
        })
        .collect()
}

/// A value one member of a block takes.
#[derive(Debug, Clone, PartialEq)]
pub enum MemberValue {
    Value(Gen3Value),
    /// A 4×4 matrix in the GL preview's upload order (`uniform_matrix_4_f32_slice`
    /// with no transpose): column-major, as std140 keeps a `mat4`.
    Matrix([f32; 16]),
}

fn put(bytes: &mut [u8], at: usize, word: [u8; 4]) {
    if let Some(slot) = bytes.get_mut(at..at + 4) {
        slot.copy_from_slice(&word);
    }
}

/// `value` written into `bytes` at `member`'s place, as the GL preview's
/// `set_value` would set it: floats into float members, an integer into a
/// float (converted), int or uint scalar, a float into an int scalar
/// (truncated), rows into an array of `vec4` (or into the `.x` of a widened
/// scalar array). A pairing `set_value` ignores is left zero.
pub fn write_member(bytes: &mut [u8], member: &UniformMember, value: &MemberValue) {
    let at = member.offset as usize;
    let float = |bytes: &mut [u8], at: usize, value: f32| put(bytes, at, value.to_le_bytes());
    match (member.ty, value) {
        (ValueType::Mat4, MemberValue::Matrix(m)) => {
            for (i, v) in m.iter().enumerate() {
                float(bytes, at + i * 4, *v);
            }
        }
        (ty, MemberValue::Value(Gen3Value::FloatArray(rows))) if member.count > 1 || matches!(ty, ValueType::Vec4) => {
            let width = match ty {
                ValueType::Float => 1,
                ValueType::Vec2 => 2,
                ValueType::Vec3 => 3,
                ValueType::Vec4 => 4,
                _ => return,
            };
            let stride = member.stride.max(16) as usize;
            for (i, row) in rows.iter().take(member.count as usize).enumerate() {
                for (c, v) in row.iter().take(width).enumerate() {
                    float(bytes, at + i * stride + c * 4, *v);
                }
            }
        }
        (ValueType::Float, MemberValue::Value(Gen3Value::Floats(v))) => float(bytes, at, v[0]),
        (ValueType::Vec2, MemberValue::Value(Gen3Value::Floats(v))) => (0..2).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Vec3, MemberValue::Value(Gen3Value::Floats(v))) => (0..3).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Vec4, MemberValue::Value(Gen3Value::Floats(v))) => (0..4).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Float, MemberValue::Value(Gen3Value::Integer(v))) => float(bytes, at, *v as f32),
        (ValueType::UInt, MemberValue::Value(Gen3Value::Integer(v))) => put(bytes, at, (*v as u32).to_le_bytes()),
        (ValueType::Int, MemberValue::Value(Gen3Value::Integer(v))) => put(bytes, at, v.to_le_bytes()),
        (ValueType::UInt, MemberValue::Value(Gen3Value::Floats(v))) => put(bytes, at, (v[0] as i32 as u32).to_le_bytes()),
        (ValueType::Int, MemberValue::Value(Gen3Value::Floats(v))) => put(bytes, at, (v[0] as i32).to_le_bytes()),
        _ => {}
    }
}

/// The node rows a block's `Nodes` (`count` rows, three a node) holds: the
/// pose's rows, each node placed by `transform` (the object's, a 4×3
/// column-major matrix; `None` where it stands at the origin), up to the
/// spare node, which stays at `transform` for geometry on no node (the GL
/// preview's `nodes`, and its `STILL_NODE_SLOT` patch).
pub fn node_rows(count: usize, pose: &[[f32; 4]], transform: Option<&[f32; 12]>) -> Vec<[f32; 4]> {
    let nodes = count / 3;
    let mut rows = vec![[0.0f32; 4]; nodes * 3];
    for node in 0..nodes {
        for row in 0..3 {
            rows[node * 3 + row][row] = 1.0;
        }
    }
    let spare = nodes.saturating_sub(1) * 3;
    let length = pose.len().min(spare);
    rows[..length].copy_from_slice(&pose[..length]);
    if let Some(t) = transform {
        // A row of the node's 3×4 matrix maps local to its parent; world =
        // T · node, rows of T from its columns.
        for node in rows.chunks_mut(3) {
            let original = [node[0], node[1], node[2]];
            for (r, out) in node.iter_mut().enumerate() {
                let tr = [t[r], t[3 + r], t[6 + r], t[9 + r]];
                for (c, value) in out.iter_mut().enumerate() {
                    let translation = if c == 3 { tr[3] } else { 0.0 };
                    *value = tr[0] * original[0][c] + tr[1] * original[1][c] + tr[2] * original[2][c] + translation;
                }
            }
        }
    }
    rows
}

/// What one object's passes read this frame: the engine's globals by
/// uniform name, the camera's matrices as the GL preview uploads them, and
/// the object's own state.
#[derive(Debug, Clone, Default)]
pub struct Halo3ObjectValues {
    /// `View_Projection`: the GL preview's `view_projection(camera)`, or a
    /// level view's matrix (whose depth convention the material was built
    /// for).
    pub view_projection: [f32; 16],
    /// `View`: forward, left, up and the eye in its columns (`view_matrix`).
    pub view: [f32; 16],
    pub camera_to_world: [f32; 16],
    /// The pose, three rows a node; empty for the bind pose.
    pub pose: Vec<[f32; 4]>,
    /// The object's placement (4×3, column major); `None` at the origin.
    pub transform: Option<[f32; 12]>,
    pub change_colors: [[f32; 3]; 4],
    /// The engine's globals (`plain_frame_values`) by uniform name, for the
    /// names [`Halo3Material::uniform_names`] gives.
    pub globals: HashMap<String, Gen3Value>,
    /// `bound_sphere`: centre and radius.
    pub bound_sphere: [f32; 4],
    pub time: f32,
    /// The object owning the material (0 the opened one), for animations.
    pub owner: u8,
    /// The owner's function values, which animations read.
    pub functions: Option<FunctionValues>,
}

/// What a level object's draws read beyond the view and the probe (B-7's
/// `Halo3LevelObject`): its change colours (the permutation it was given),
/// its world bounding sphere (`bound_sphere`), and its function values —
/// a device's `position` and `power` at rest, by those names, which the
/// render method's animations read where they name them `[inferred: the
/// object's own function block is not evaluated; a device's exports are
/// taken as its inputs]`.
#[derive(Debug, Clone)]
pub struct Halo3LevelObjectState {
    pub change_colors: [[f32; 3]; 4],
    pub bound_sphere: [f32; 4],
    pub functions: Option<FunctionValues>,
}

impl Halo3LevelObjectState {
    /// Each of `objects`' values, by object index.
    pub fn of(objects: &super::objects::Halo3LevelObjects) -> Arc<[Self]> {
        objects
            .objects
            .iter()
            .map(|o| {
                let c = o.sphere.center;
                Self {
                    change_colors: o.change_colors,
                    bound_sphere: [c[0], c[1], c[2], o.sphere.radius],
                    functions: o.device.map(|d| FunctionValues::from([("position".to_owned(), d.position), ("power".to_owned(), d.power)])),
                }
            })
            .collect()
    }
}

impl Halo3LevelObjectState {
    /// The values of the object `pick` names, else the default (a draw
    /// that is no object's, or past the table).
    pub fn for_pick(objects: &[Self], pick: Option<crate::app::model_preview::next::scene::PickId>) -> Self {
        match pick.map(|p| p.decode()) {
            Some(crate::app::model_preview::next::scene::instance::Picked::Object(index)) => objects.get(index as usize).cloned().unwrap_or_default(),
            _ => Self::default(),
        }
    }
}

impl Default for Halo3LevelObjectState {
    /// White change colours, a unit sphere at the origin, no functions
    /// (what a draw with no object takes).
    fn default() -> Self {
        Self { change_colors: [[1.0; 3]; 4], bound_sphere: [0.0, 0.0, 0.0, 1.0], functions: None }
    }
}

/// `View`: forward, left, up and the eye in its columns, rowed for HLSL
/// (`gen3::pipeline::uniforms::view_matrix`); and `Camera_To_World`: right,
/// up, backward and the eye (`camera_to_world`), from `forward`, `up` and
/// `eye`.
pub fn camera_matrices(forward: [f32; 3], up: [f32; 3], eye: [f32; 3]) -> ([f32; 16], [f32; 16]) {
    // forward × up is right (y × z = x in the preview's frame).
    let right = [forward[1] * up[2] - forward[2] * up[1], forward[2] * up[0] - forward[0] * up[2], forward[0] * up[1] - forward[1] * up[0]];
    let columns = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        let mut matrix = [0.0; 16];
        for row in 0..3 {
            matrix[row * 4] = a[row];
            matrix[row * 4 + 1] = b[row];
            matrix[row * 4 + 2] = c[row];
            matrix[row * 4 + 3] = eye[row];
        }
        matrix[15] = 1.0;
        matrix
    };
    let left = right.map(|x| -x);
    let backward = forward.map(|x| -x);
    (columns(forward, left, up), columns(right, up, backward))
}

/// What the engine's globals hold for an object in a level drawn from
/// `view`, by uniform name: `frame_value`'s constants (`gen3/pipeline/
/// uniforms.rs`, Halo 3's), the eye and target size from the view, and the
/// probe's lighting constants and dominant light (`light`; the GL preview's
/// defaults without one).
pub fn level_global(name: &str, view: &View, light: Option<&Halo3ObjectLight>) -> Option<Gen3Value> {
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    if let Some(index) = name
        .strip_prefix("p_lighting_constant_")
        .or_else(|| name.strip_prefix("v_lighting_constant_"))
        .and_then(|index| index.parse::<usize>().ok())
    {
        return light.and_then(|light| light.constants.get(index).copied()).and_then(floats);
    }
    let [width, height] = view.size.map(|side| side.max(1) as f32);
    let eye = view.position;
    match name {
        "v_always_true" | "p_shader_pc_specular_enabled" | "actually_calc_albedo" | "pixel_kill_enabled" => Some(Gen3Value::Integer(1)),
        "Position_Compression_Scale" | "fade" => floats([1.0; 4]),
        "screenspace_xform" | "UV_Compression_Scale_Offset" | "ps_global_viewport_res_multipliers" => floats([1.0, 1.0, 0.0, 0.0]),
        // `DOMINANT_DIRECTION` and `DOMINANT_INTENSITY` where no probe lights it.
        "k_ps_dominant_light_direction" => {
            floats(light.map_or([0.0, 0.0, -1.0, 1.0], |l| [l.sample.dominant_direction[0], l.sample.dominant_direction[1], l.sample.dominant_direction[2], 1.0]))
        }
        "k_ps_dominant_light_intensity" => {
            floats(light.map_or([1.0; 4], |l| [l.sample.dominant_intensity[0], l.sample.dominant_intensity[1], l.sample.dominant_intensity[2], 1.0]))
        }
        "Camera_Position_PS" => floats([eye[0], eye[1], eye[2], 0.0]),
        "g_exposure" => floats([crate::app::model_preview::gen3::pipeline::H3_RENDER_EXPOSURE, 128.0, 1.0, 1.0]),
        "g_alt_exposure" => floats([1.0, crate::app::model_preview::gen3::pipeline::H3_RENDER_EXPOSURE, 0.0, 0.0]),
        "v_atmosphere_constant_1" => floats([0.0, 0.0, 0.0, -1.0]),
        "dynamic_environment_blend" => floats([1.0, 0.0, 0.0, 0.0]),
        "sprite" => floats([0.0, 0.0, 1.0, 1.0]),
        "simple_light_count" | "dynamic_light_shadowing" => Some(Gen3Value::Integer(0)),
        "ps_global_viewport_res" | "ps_global_render_resolution" | "texture_size" => floats([width, height, 0.0, 0.0]),
        "ps_global_render_pixel_size" => floats([1.0 / width, 1.0 / height, 0.0, 0.0]),
        "ps_global_viewport_bounds_uv" => floats([0.0, 0.0, 1.0, 1.0]),
        "k_ps_active_camo_factor" => floats([1.0, 1.0, -1.0, 0.0]),
        _ => None,
    }
}

/// One entry's pass and what it reads.
#[derive(Debug, Clone)]
struct EntryPass {
    entry: EntryName,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
}


/// A Halo 3 render method drawn on an object, with the GL preview's
/// resolved material (values, maps, change colours, animations).
pub struct Halo3Material {
    gen3: Arc<Gen3Material>,
    passes: Vec<EntryPass>,
    stages: Vec<ShaderStage>,
    /// The object view's values for this frame ([`Self::set_object`]);
    /// `None` in a level, whose draws take their own.
    object: Mutex<Option<Arc<Halo3ObjectValues>>>,
    /// The level's object probes, by `InstanceLighting::Probe` index.
    lights: Mutex<Option<Arc<[Halo3ObjectLight]>>>,
    /// The level's per-object values, by the object index a draw's
    /// instance names (`PickId::object`).
    objects: Mutex<Option<Arc<[Halo3LevelObjectState]>>>,
    /// Translated entries by name, for reports.
    entries: Vec<(EntryName, String)>,
}

impl std::fmt::Debug for Halo3Material {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Halo3Material").field("entries", &self.entries).field("blend", &self.gen3.blend).finish()
    }
}

/// The entry the GL preview lights a method with (`compile_passes`): the
/// first of `static_sh`, `static_per_vertex` and `default` the definition
/// has, else `albedo`; `default` for a decal.
pub fn lit_entry(definition: &Gen3Definition) -> Option<&'static str> {
    if definition.is_decal() {
        return Some("default");
    }
    ["static_sh", "static_per_vertex", "default", "albedo"]
        .into_iter()
        .find(|entry| definition.entry_points.iter().any(|known| known == entry))
}

impl Halo3Material {
    /// `method` (read from the kit) with `gen3`, the GL preview's material
    /// for it: its albedo pass (opaque methods with one) and its lit pass,
    /// translated on the skinned vertex, patched for `depth`, with their
    /// stages kept for [`Self::register`]. `two_sided` draws both faces
    /// (Render Backfaces).
    pub fn new(
        shaders: &mut Halo3Shaders,
        method: &RenderMethod,
        gen3: Arc<Gen3Material>,
        depth: DepthConvention,
        two_sided: bool,
    ) -> Result<Self, String> {
        let definition = shaders
            .definition(&method.definition_path)
            .ok_or_else(|| format!("{} did not read", method.definition_path))?;
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        if definition.name == "screen" {
            return Err("a screen shader draws over the picture, which the object frame does not".to_owned());
        }
        if definition.is_decal() {
            return Err("a decal draws into the albedo target (`render_albedo_decals`), which the object frame does not yet".to_owned());
        }
        let lit = lit_entry(&definition).ok_or_else(|| format!("{} has no lit entry", definition.path))?;
        let opaque = gen3.blend == Gen3Blend::Opaque;
        let mut wanted = vec![(LIT, lit)];
        if opaque && definition.entry_points.iter().any(|known| known == "albedo") {
            wanted.insert(0, (ALBEDO, "albedo"));
        }
        let groups = sampler_groups(&gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let layout = skinned_layout().id();
        let mut passes = Vec::new();
        let mut stages = Vec::new();
        let mut entries = Vec::new();
        for (entry, name) in wanted {
            let translated = shaders.method_pass(&definition, &options, name, Halo3Vertex::Skinned, &states)?;
            let interface = translated.interface.clone().ok_or_else(|| format!("{name}: a pass without an interface"))?;
            attributes_fed(&interface).map_err(|why| format!("{} {name}: {why}", definition.path))?;
            let mut stage_of = |id, kind: Stage| -> Result<_, String> {
                let kept = shaders.stage(id).ok_or_else(|| format!("{name}: a stage S-2 did not keep"))?;
                let text = patch_stage(&kept.source, kind, depth).map_err(|why| format!("{} {name}: {why}", definition.path))?;
                let stage = ShaderStage {
                    label: "halo3 object",
                    source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel },
                    entry: "main".to_owned(),
                };
                let id = stage.id();
                stages.push(stage);
                Ok(id)
            };
            let vertex = stage_of(translated.vertex, Stage::Vertex)?;
            let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
            let pass = PassRef {
                vertex,
                fragment,
                layout,
                interface: Some(interface.clone()),
                state: pass_state(entry, gen3.blend, two_sided),
            };
            passes.push(EntryPass { entry, pass, interface });
            entries.push((entry, name.to_owned()));
        }
        Ok(Self { gen3, passes, stages, object: Mutex::new(None), lights: Mutex::new(None), objects: Mutex::new(None), entries })
    }

    /// The material's stages into `cache`, which must hold them before a
    /// frame draws the material.
    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// Whether its parts draw among the transparents.
    pub fn blended(&self) -> bool {
        self.gen3.blend != Gen3Blend::Opaque
    }

    /// The entries it draws, with the render-method entry each translates.
    pub fn entries(&self) -> &[(EntryName, String)] {
        &self.entries
    }

    /// Every uniform its passes read, by name: what
    /// [`Halo3ObjectValues::globals`] should answer.
    pub fn uniform_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter().map(|member| member.name.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The node slots its passes' `Nodes` hold, if any reads them: the last
    /// is the spare node, for vertices with no weight.
    pub fn node_slots(&self) -> Option<usize> {
        self.passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter())
            .find(|member| member.name == "Nodes")
            .map(|member| member.count as usize / 3)
    }

    /// `name`'s value, in `draw_pass`'s order: the camera's matrices and the
    /// nodes first, then the object's change colour, the engine's globals,
    /// the material's own value, and its animations over whichever won.
    fn value(&self, name: &str, values: &Halo3ObjectValues) -> Option<MemberValue> {
        match name {
            "View_Projection" => return Some(MemberValue::Matrix(values.view_projection)),
            "View" => return Some(MemberValue::Matrix(values.view)),
            "Camera_To_World" => return Some(MemberValue::Matrix(values.camera_to_world)),
            "bound_sphere" => return Some(MemberValue::Value(Gen3Value::Floats(values.bound_sphere))),
            _ => {}
        }
        let change_color = self.gen3.change_colors.iter().find(|(uniform, _)| uniform == name).map(|(_, channel)| {
            let [r, g, b] = values.change_colors.get(*channel).copied().unwrap_or([1.0; 3]);
            Gen3Value::Floats([r, g, b, 1.0])
        });
        let mut value = change_color
            .or_else(|| values.globals.get(name).cloned())
            .or_else(|| self.gen3.values.get(name).cloned());
        for animation in self.gen3.animations.iter().filter(|animation| animation.uniform == name) {
            let mut slot = match value {
                Some(Gen3Value::Floats(slot)) => slot,
                _ => [0.0; 4],
            };
            animation.apply(&mut slot, values.time, values.owner, values.functions.as_ref());
            value = Some(Gen3Value::Floats(slot));
        }
        value.map(MemberValue::Value)
    }

    /// `block` as this material fills it for `values`.
    fn block_bytes(&self, block: &UniformBlock, values: &Halo3ObjectValues) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if member.name == "Nodes" {
                let rows = node_rows(member.count as usize, &values.pose, values.transform.as_ref());
                write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                continue;
            }
            if let Some(value) = self.value(&member.name, values) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    /// The object view's values for this frame: every draw of the material
    /// takes them as they are (the GL preview's matrices, pose, globals and
    /// functions), whatever its view or instance.
    pub fn set_object(&self, values: Halo3ObjectValues) {
        *self.object.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(values));
    }

    /// A level's object probes (B-7's `Halo3LevelObjects::lights`): a draw
    /// whose instance is lit by `InstanceLighting::Probe(i)` reads light `i`.
    pub fn set_lights(&self, lights: Arc<[Halo3ObjectLight]>) {
        *self.lights.lock().unwrap_or_else(PoisonError::into_inner) = Some(lights);
    }

    /// A level's per-object values (by object index, as the draws'
    /// instances name their object through `PickId::object`): each draw of
    /// an object takes its change colours, bounding sphere and function
    /// values.
    pub fn set_objects(&self, objects: Arc<[Halo3LevelObjectState]>) {
        *self.objects.lock().unwrap_or_else(PoisonError::into_inner) = Some(objects);
    }

    /// What one draw reads: the object view's values if set, else the
    /// level's from the draw's view, its instance's placement and probe,
    /// and its object's own values.
    fn draw_values(&self, draw: &DrawContext<'_>) -> Arc<Halo3ObjectValues> {
        if let Some(object) = self.object.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return object;
        }
        let lights = self.lights.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let instance = draw.scene.instances.get(draw.instance as usize);
        let light = match instance.map(|instance| instance.lighting) {
            Some(InstanceLighting::Probe(index)) => lights.as_deref().and_then(|lights| lights.get(index as usize)),
            _ => None,
        };
        let view = draw.view;
        let vp = view.view_projection();
        let view_projection: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
        // World to camera, OpenGL's way: its rows are right, up and backward.
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let globals = self.uniform_names().into_iter().filter_map(|name| level_global(name, view, light).map(|value| (name.to_owned(), value))).collect();
        let objects = self.objects.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let own = Halo3LevelObjectState::for_pick(objects.as_deref().unwrap_or(&[]), instance.map(|i| i.pick));
        Arc::new(Halo3ObjectValues {
            view_projection,
            view: view_matrix,
            camera_to_world,
            pose: Vec::new(),
            transform: instance.map(|instance| instance.transform),
            change_colors: own.change_colors,
            globals,
            bound_sphere: own.bound_sphere,
            time: draw.scene.constants.view.time,
            owner: 0,
            functions: own.functions,
        })
    }

    /// `interface`'s textures in binding order, each with the sampler of the
    /// slot its position names (the executor binds texture `i`'s sampler at
    /// sampler binding `i`, which the shader reads as slot `i`).
    fn pass_textures(&self, interface: &WgpuInterface, values: &Halo3ObjectValues) -> Vec<MaterialTexture> {
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let resolved: Vec<(BoundTexture, u32)> = bindings
            .iter()
            .map(|binding| {
                let frame = self.animated_frame(&binding.name, values);
                (material_texture(&self.gen3, &binding.name, binding.kind, frame), binding.sampler_slot)
            })
            .collect();
        resolved
            .iter()
            .enumerate()
            .map(|(_, ((key, source, own), _))| {
                // Each texture its own state: the executor binds a slot with
                // its first member's, and a slot groups only equal states.
                MaterialTexture { key: key.clone(), sampler: *own, source: source.clone() }
            })
            .collect()
    }

    /// The image a `FrameIndex` animation picks for `uniform` (`uploaded_key`).
    fn animated_frame(&self, uniform: &str, values: &Halo3ObjectValues) -> Option<usize> {
        let count = self.gen3.textures.iter().find(|texture| texture.uniform == uniform).map_or(0, |texture| texture.frames.len());
        if count == 0 {
            return None;
        }
        self.gen3
            .animations
            .iter()
            .find(|animation| animation.writes == Gen3Animated::Frame && animation.uniform == uniform)
            .map(|animation| animation.frame(count, values.time, values.owner, values.functions.as_ref()))
    }

    fn entry_pass(&self, entry: EntryName) -> Option<&EntryPass> {
        self.passes.iter().find(|pass| pass.entry == entry)
    }
}

impl MaterialPasses for Halo3Material {
    /// The entry's pass on the skinned vertex, whatever `vertex` the
    /// executor names: an object's mesh is the skinned vertex.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.entry_pass(entry).map(|pass| pass.pass.clone())
    }

    /// Never: every draw's block holds its own instance's nodes and probe.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let Some(pass) = self.entry_pass(entry) else { return Vec::new() };
        self.pass_textures(&pass.interface, &self.draw_values(draw))
    }

    /// The pass's block after the executor's header (which the patched
    /// block declares first).
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(block) = self.entry_pass(entry).and_then(|pass| pass.interface.block.as_ref()) else { return Vec::new() };
        self.block_bytes(block, &self.draw_values(draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.gen3.sort_layer as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: &str = "#version 450 core\ninvariant gl_Position;\n// wgpu bindings\nlayout(std140, set = 0, binding = 0) uniform hlsl_Params {\n    mat4 View_Projection;\n};\n// end of wgpu bindings\nvoid main() {\n    gl_Position = hlsl_result.p;\n}\n";

    /// The header goes first in the block, and every `gl_Position` write is
    /// followed by the y turn, and the depth fix-up only under `GlFixup`; a
    /// pixel stage keeps its position writes (it has none) and a vertex stage
    /// without one is refused.
    #[test]
    fn a_stage_gains_the_header_and_its_clip_fixups() {
        let object = patch_stage(STAGE, Stage::Vertex, DepthConvention::GlFixup).unwrap();
        let block = object.find(BLOCK_OPENING).unwrap();
        let header = object.find("mat4 baboon_draw_view_projection;").unwrap();
        let first = object.find("mat4 View_Projection;").unwrap();
        assert!(block < header && header < first, "{object}");
        let write = object.find("gl_Position = hlsl_result.p;").unwrap();
        let flip = object.find("gl_Position.y = -gl_Position.y;").unwrap();
        let depth = object.find("gl_Position.z = (gl_Position.w - gl_Position.z) * 0.5;").unwrap();
        assert!(write < flip && flip < depth);
        let level = patch_stage(STAGE, Stage::Vertex, DepthConvention::Direct).unwrap();
        assert!(level.contains("gl_Position.y = -gl_Position.y;") && !level.contains("gl_Position.z ="));
        let pixel = patch_stage(STAGE, Stage::Pixel, DepthConvention::GlFixup).unwrap();
        assert!(pixel.contains(HEADER_MEMBERS) && !pixel.contains("gl_Position.y"));
        let without = STAGE.replace("gl_Position = hlsl_result.p;", "hlsl_result.p = vec4(0.0);");
        assert!(patch_stage(&without, Stage::Vertex, DepthConvention::GlFixup).is_err(), "no position write, no stage");
    }

    /// A reversed GL-form point maps into wgpu's 0..1 with near at 1, as the
    /// fix-up the patch appends computes it.
    #[test]
    fn the_fixup_reverses_gl_depth() {
        let fix = |z: f32, w: f32| (w - z) * 0.5 / w;
        assert_eq!(fix(-2.0, 2.0), 1.0, "near (z = -w) is 1");
        assert_eq!(fix(2.0, 2.0), 0.0, "far (z = w) is 0");
        assert!(fix(0.0, 2.0) > fix(1.0, 2.0), "nearer is greater");
    }

    /// Each level object's values come from its own entry: a device's
    /// position and power by name, its change colours and world sphere; a
    /// draw naming another kind (a structure instance) or an object past
    /// the table takes the default.
    #[test]
    fn a_level_draw_takes_its_own_objects_values() {
        use super::super::objects::{DeviceRest, Halo3LevelObject, Halo3LevelObjects};
        use crate::app::model_preview::next::scene::PickId;
        use crate::app::model_preview::next::scene::bounds::BoundingSphere;
        let object = |colour: f32, device: Option<DeviceRest>| Halo3LevelObject {
            created: 0,
            placement: 0,
            kind: blam_sim::objects::object_placement::ObjectType::Machine,
            definition: None,
            model: None,
            name: None,
            variant: String::new(),
            regions: Default::default(),
            change_colors: [[colour, 0.0, 0.0], [1.0; 3], [1.0; 3], [1.0; 3]],
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            sphere: BoundingSphere { center: [colour, 2.0, 3.0], radius: 4.0 },
            parent: None,
            root: 0,
            bsps: blam_sim::scenario::scenario_constants::BspMask::EMPTY,
            cluster: None,
            device,
            light: 0,
            casts_shadow: false,
            cubemap: None,
            fade: Default::default(),
            instance: None,
        };
        let objects = Halo3LevelObjects {
            objects: vec![object(0.25, None), object(0.5, Some(DeviceRest { position: 0.75, power: 1.0, reversed: false }))],
            ..Default::default()
        };
        let states = Halo3LevelObjectState::of(&objects);
        let second = Halo3LevelObjectState::for_pick(&states, Some(PickId::object(1)));
        assert_eq!(second.change_colors[0], [0.5, 0.0, 0.0]);
        assert_eq!(second.bound_sphere, [0.5, 2.0, 3.0, 4.0]);
        let functions = second.functions.expect("a device's values");
        assert_eq!((functions["position"], functions["power"]), (0.75, 1.0));
        assert!(Halo3LevelObjectState::for_pick(&states, Some(PickId::object(0))).functions.is_none(), "no device, no functions");
        let structure = Halo3LevelObjectState::for_pick(&states, Some(PickId::instance(1)));
        assert_eq!(structure.change_colors, [[1.0; 3]; 4], "a structure instance 1 is not object 1");
        assert_eq!(Halo3LevelObjectState::for_pick(&states, Some(PickId::object(7))).bound_sphere, [0.0, 0.0, 0.0, 1.0]);
    }

    fn member(name: &str, ty: ValueType, offset: u32, count: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride: if count > 1 { 16 } else { 0 }, count }
    }

    fn word(bytes: &[u8], at: usize) -> [u8; 4] {
        bytes[at..at + 4].try_into().unwrap()
    }

    /// Members land at their offsets in their types, as `set_value` sets
    /// them; a pairing it ignores stays zero.
    #[test]
    fn members_are_written_as_set_value_sets_them() {
        let mut bytes = vec![0u8; 256];
        write_member(&mut bytes, &member("a", ValueType::Vec3, 16, 1), &MemberValue::Value(Gen3Value::Floats([1.0, 2.0, 3.0, 4.0])));
        assert_eq!(f32::from_le_bytes(word(&bytes, 24)), 3.0);
        assert_eq!(word(&bytes, 28), [0; 4], "a vec3 writes three floats");
        write_member(&mut bytes, &member("b", ValueType::UInt, 0, 1), &MemberValue::Value(Gen3Value::Integer(1)));
        assert_eq!(u32::from_le_bytes(word(&bytes, 0)), 1);
        write_member(&mut bytes, &member("c", ValueType::Float, 4, 1), &MemberValue::Value(Gen3Value::Integer(3)));
        assert_eq!(f32::from_le_bytes(word(&bytes, 4)), 3.0);
        let matrix: [f32; 16] = std::array::from_fn(|i| i as f32);
        write_member(&mut bytes, &member("m", ValueType::Mat4, 64, 1), &MemberValue::Matrix(matrix));
        assert_eq!(f32::from_le_bytes(word(&bytes, 64 + 4 * 13)), 13.0, "column-major, in upload order");
        let rows = vec![[1.0; 4], [2.0; 4], [3.0; 4]];
        write_member(&mut bytes, &member("r", ValueType::Float, 128, 2), &MemberValue::Value(Gen3Value::FloatArray(rows)));
        assert_eq!(f32::from_le_bytes(word(&bytes, 144)), 2.0, "a widened scalar array: each element's x at stride 16");
        assert_eq!(word(&bytes, 148), [0; 4]);
        assert_eq!(word(&bytes, 160), [0; 4], "only `count` elements");
        let before = bytes.clone();
        write_member(&mut bytes, &member("v", ValueType::Vec4, 192, 1), &MemberValue::Value(Gen3Value::Integer(7)));
        assert_eq!(bytes, before, "an integer into a vec4 is ignored, as set_value ignores it");
    }

    /// Node rows: identity everywhere, the pose up to the spare, the spare
    /// kept identity; a placement moves every node and the spare with it.
    #[test]
    fn node_rows_keep_a_still_spare_and_take_the_placement() {
        let pose = vec![[2.0, 0.0, 0.0, 5.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]];
        let rows = node_rows(9, &pose, None);
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[0], [2.0, 0.0, 0.0, 5.0]);
        assert_eq!(rows[6], [1.0, 0.0, 0.0, 0.0], "the spare node is still");
        let long: Vec<[f32; 4]> = vec![[9.0; 4]; 30];
        assert_eq!(node_rows(9, &long, None)[6], [1.0, 0.0, 0.0, 0.0], "a pose past the spare does not reach it");
        let mut moved = [0.0f32; 12];
        moved[0] = 1.0;
        moved[4] = 1.0;
        moved[8] = 1.0;
        moved[9] = 10.0;
        let placed = node_rows(9, &pose, Some(&moved));
        assert_eq!(placed[0], [2.0, 0.0, 0.0, 15.0], "translated by the placement");
        assert_eq!(placed[6], [1.0, 0.0, 0.0, 10.0], "the spare goes with the object");
    }

    /// A level averages its four texels; sRGB texels in linear light (two
    /// texels of 0 and 255 average to 188, not 128) and signed texels as
    /// signed values.
    #[test]
    fn levels_average_in_the_texels_space() {
        let rgba = [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255];
        let (linear, w, h) = next_level(&rgba, 2, 2, ImageTexels::Linear);
        assert_eq!((w, h), (1, 1));
        assert_eq!(linear[0], 128);
        let (srgb, ..) = next_level(&rgba, 2, 2, ImageTexels::Srgb);
        assert_eq!(srgb[0], 188);
        assert_eq!(srgb[3], 255, "alpha is linear");
        let signed = [0x80, 0x7f, 0, 0, 0x80, 0x7f, 0, 0, 0x7f, 0x7f, 0, 0, 0x7f, 0x7f, 0, 0];
        let (out, ..) = next_level(&signed, 2, 2, ImageTexels::Signed);
        // -128, -128, 127, 127: -0.5, rounded half away from zero as
        // `f32::round` does (GL leaves a signed level's rounding to the driver).
        assert_eq!(out[0] as i8, -1);
        assert_eq!(out[1] as i8, 127);
        let (odd, w, h) = next_level(&[10; 12], 3, 1, ImageTexels::Linear);
        assert_eq!((w, h, odd.len()), (1, 1, 4));
    }

    /// The bake's sampler, as `gen3_apply_sampler` sets GL.
    #[test]
    fn baked_samplers_follow_gen3_apply_sampler() {
        let state = baked_sampler(Sampler { address: [BitmapAddressMode::BlackBorder, BitmapAddressMode::Mirror], filter: BitmapFilterMode::Anisotropic4Expensive });
        assert_eq!(state.address, [wgpu::AddressMode::ClampToBorder, wgpu::AddressMode::MirrorRepeat, wgpu::AddressMode::ClampToBorder]);
        assert_eq!((state.filter, state.anisotropy, state.border), (Filter::Anisotropic, 4, Some([0.0; 4])));
        let point = baked_sampler(Sampler { address: [BitmapAddressMode::Clamp; 2], filter: BitmapFilterMode::Point });
        assert_eq!((point.filter, point.border), (Filter::Point, None));
    }

    /// Storage order of a cube's faces is the game's slots: face f at slot
    /// `CUBE_FACE_SLOTS[f]`.
    #[test]
    fn cube_faces_are_stored_in_the_games_slots() {
        let slots = [0usize, 2, 1, 3, 4, 5];
        for (slot, face) in CUBE_STORAGE_ORDER.iter().enumerate() {
            assert_eq!(slots[*face], slot);
        }
    }

    /// A mode that only adds keeps the target's alpha, an alpha blend writes
    /// it; opaque and albedo passes blend nothing and write depth.
    #[test]
    fn pass_states_follow_the_gl_blend() {
        let additive = pass_state(LIT, Gen3Blend::Additive, false);
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert!(!additive.depth_write && additive.blend[0] != BlendKey::NONE);
        let alpha = pass_state(LIT, Gen3Blend::AlphaBlend, true);
        assert_eq!((alpha.write_mask[0], alpha.cull), (wgpu::ColorWrites::ALL.bits() as u8, CullKey::NONE));
        let opaque = pass_state(LIT, Gen3Blend::Opaque, false);
        assert!(opaque.depth_write && opaque.blend[0] == BlendKey::NONE && opaque.cull == CullKey::BACK);
        assert_eq!(pass_state(ALBEDO, Gen3Blend::Opaque, false), opaque);
    }

    /// `View` and `Camera_To_World` from a camera looking down +y with +z up:
    /// left is -x (as `view_matrix` unrotates it), right +x, backward -y.
    #[test]
    fn camera_matrices_follow_the_gl_preview() {
        let (view, to_world) = camera_matrices([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);
        let column = |m: &[f32; 16], c: usize| [m[c], m[4 + c], m[8 + c]];
        assert_eq!(column(&view, 1), [-1.0, 0.0, 0.0], "left");
        assert_eq!(column(&view, 3), [1.0, 2.0, 3.0], "the eye");
        assert_eq!(column(&to_world, 0), [1.0, 0.0, 0.0], "right");
        assert_eq!(column(&to_world, 2), [0.0, -1.0, 0.0], "backward");
    }

    /// A level draw's globals: a probe's lighting constants and dominant
    /// light where the instance has one; the GL preview's default dominant
    /// light and no constants where it has none; the frame's constants either way.
    #[test]
    fn level_globals_take_the_probe() {
        let light = Halo3ObjectLight::new(blam_sim::geometry::geometry_sampling::Sh9Light::default_sample());
        let view = View { size: [800, 600], position: [1.0, 2.0, 3.0], ..View::default() };
        assert_eq!(level_global("p_lighting_constant_3", &view, Some(&light)), Some(Gen3Value::Floats(light.constants[3])));
        assert_eq!(level_global("p_lighting_constant_3", &view, None), None);
        let d = light.sample.dominant_direction;
        assert_eq!(level_global("k_ps_dominant_light_direction", &view, Some(&light)), Some(Gen3Value::Floats([d[0], d[1], d[2], 1.0])));
        assert_eq!(level_global("k_ps_dominant_light_direction", &view, None), Some(Gen3Value::Floats([0.0, 0.0, -1.0, 1.0])));
        assert_eq!(level_global("v_always_true", &view, None), Some(Gen3Value::Integer(1)));
        assert_eq!(level_global("ps_global_viewport_res", &view, None), Some(Gen3Value::Floats([800.0, 600.0, 0.0, 0.0])));
        assert_eq!(level_global("Camera_Position_PS", &view, None), Some(Gen3Value::Floats([1.0, 2.0, 3.0, 0.0])));
    }

    /// The skinned layout packs its seven attributes in 88 bytes at the fixed
    /// locations, and a pass reading an attribute it lacks is refused.
    #[test]
    fn the_skinned_layout_feeds_the_skinned_vertex_only() {
        let layout = skinned_layout();
        let sum: u32 = layout.attributes.iter().map(|a| a.format.size()).sum();
        assert_eq!(sum, layout.stride);
        assert_eq!(layout.attributes[0].location, 0, "POSITION0 is location 0");
        let attribute = |semantic: &str, ty| crate::core::shader_interface::Attribute { semantic: semantic.to_owned(), location: 0, ty };
        let fed = WgpuInterface { attributes: vec![attribute("POSITION0", ValueType::Vec3), attribute("BLENDINDICES0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&fed).is_ok());
        let colour = WgpuInterface { attributes: vec![attribute("COLOR0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&colour).is_err());
        let uint_indices = WgpuInterface { attributes: vec![attribute("BLENDINDICES0", ValueType::UVec4)], ..Default::default() };
        assert!(attributes_fed(&uint_indices).is_err(), "integer indices would need an integer stream");
    }
}
