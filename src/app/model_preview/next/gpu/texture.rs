//! Texture uploads: BC1 to BC7 natively, odd BC sizes padded or decoded on
//! the CPU (finding 12), formats with no GPU twin decoded to RGBA8. Owned by
//! B-1.
//!
//! What goes up as stored, with no CPU decode:
//! - `dxt1`/`dxt3`/`dxt5`/`bc7` as BC1/BC2/BC3/BC7, sRGB views when asked;
//!   `dxn` as BC5 unorm and the PC's `dxn` (`DxnSnorm`) as BC5 snorm, as MCC
//!   uploads them (Ares `c_rasterizer::bitmap_format_to_hardware_format_pc_unchecked`,
//!   cited at `blam_tags::bitmap::decode::bc4_texels`). The hardware decode of
//!   BC1–BC5 differs from `bcdec_rs` by up to 2/255 (research 3 section 3d).
//! - `a8r8g8b8` as BGRA8; `abgrfp16`, `abgrfp32`, `a16b16g16r16`,
//!   `signedr16g16b16a16`, `r16g16` and `16f_red` as their DXGI twins.
//!
//! Everything else is decoded to RGBA8 by `blam_tags`' decoder first: the
//! Halo-only block formats whose channels the decoder routes (`dxt5a_mono`
//! replicates, `ctx1` and `dxt5nm` rebuild Z, …), since wgpu has no view
//! swizzle to say that on the GPU; packed formats with no twin (`x8r8g8b8`,
//! `r5g6b5`, `a2r10g10b10`, …); and any BC texture whose base is not a
//! multiple of 4, which wgpu refuses at creation
//! (`wgpu-core-30.0.0/src/device/resource.rs:1436-1457`; padding works only
//! for an unmipped clamped texture). [`upload_raw`] takes a wgpu format
//! directly, for block formats the tags never name (BC4, BC6H).
//!
//! Storage order: arrays and 2D chains follow `order` through
//! `blam_tags::bitmap::subresource_offset`; a cube's faces are stored in the
//! game's slots (`+X +Y -X -Y +Z -Z`, `bitmap_cube_map_address`) and land in
//! wgpu's `+X -X +Y -Y +Z -Z` layers; a volume is level-major with
//! `max(depth >> level, 1)` slices a level (Ares
//! `bitmap_mipmap_calculate_pixel_count`).

use blam_tags::bitmap::format::mip_extent;
use blam_tags::bitmap::{BitmapFormat, P8Palette, SubresourceOrder};

use super::device::Gpu;
use super::errors::{UploadError, with_error_scope};

/// A texture and its default view.
pub struct GpuTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    /// Width, height, and depth or layers.
    pub size: [u32; 3],
    pub mips: u32,
}

/// A texture's dimensionality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureKind {
    D2,
    /// Layers.
    D2Array(u32),
    Cube,
    /// Depth.
    D3(u32),
}

impl TextureKind {
    /// Layers (or depth slices of the base level).
    pub fn layers(self) -> u32 {
        match self {
            Self::D2 => 1,
            Self::D2Array(layers) => layers.max(1),
            Self::Cube => 6,
            Self::D3(depth) => depth.max(1),
        }
    }

    fn dimension(self) -> wgpu::TextureDimension {
        match self {
            Self::D3(_) => wgpu::TextureDimension::D3,
            _ => wgpu::TextureDimension::D2,
        }
    }

    fn view_dimension(self) -> wgpu::TextureViewDimension {
        match self {
            Self::D2 => wgpu::TextureViewDimension::D2,
            Self::D2Array(_) => wgpu::TextureViewDimension::D2Array,
            Self::Cube => wgpu::TextureViewDimension::Cube,
            Self::D3(_) => wgpu::TextureViewDimension::D3,
        }
    }
}

/// A bitmap image as stored, to upload.
pub struct TextureUpload<'a> {
    pub format: BitmapFormat,
    pub kind: TextureKind,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub srgb: bool,
    pub order: SubresourceOrder,
    pub bytes: &'a [u8],
}

/// Where DirectX face `f` (wgpu layer `f`) is stored in a cube's level:
/// the game keeps `+X +Y -X -Y +Z -Z` (`blam_tags::bitmap`'s
/// `CUBE_FACE_SLOTS`, after `bitmap_cube_map_address`).
const CUBE_FACE_SLOTS: [u32; 6] = [0, 2, 1, 3, 4, 5];

/// How a bitmap format reaches the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// The stored bytes, as this wgpu format.
    Native(wgpu::TextureFormat),
    /// Decoded to RGBA8 on the CPU.
    Decode,
}

/// The wgpu format a bitmap format uploads as without decoding, if this
/// device has one for this kind and size.
fn plan(gpu: &Gpu, up: &TextureUpload<'_>) -> Result<Plan, UploadError> {
    use BitmapFormat::*;
    use wgpu::TextureFormat as F;
    let srgb = up.srgb;
    let pick = |linear: F, srgb_twin: F| if srgb { srgb_twin } else { linear };
    let native = match up.format {
        Dxt1 => Some(pick(F::Bc1RgbaUnorm, F::Bc1RgbaUnormSrgb)),
        Dxt3 => Some(pick(F::Bc2RgbaUnorm, F::Bc2RgbaUnormSrgb)),
        Dxt5 => Some(pick(F::Bc3RgbaUnorm, F::Bc3RgbaUnormSrgb)),
        Bc7 => Some(pick(F::Bc7RgbaUnorm, F::Bc7RgbaUnormSrgb)),
        Dxn => Some(F::Bc5RgUnorm),
        DxnSnorm => Some(F::Bc5RgSnorm),
        A8r8g8b8 => Some(pick(F::Bgra8Unorm, F::Bgra8UnormSrgb)),
        Abgrfp16 => Some(F::Rgba16Float),
        Abgrfp32 => Some(F::Rgba32Float),
        F16Red => Some(F::R16Float),
        A16b16g16r16 if gpu.has(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) => Some(F::Rgba16Unorm),
        Signedr16g16b16a16 if gpu.has(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) => Some(F::Rgba16Snorm),
        R16g16 if gpu.has(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) => Some(F::Rg16Unorm),
        P8 | P8Bump => {
            return Err(UploadError::Unsupported(format!(
                "{:?} needs its game's palette: decode it with `decode_to_rgba8` first",
                up.format
            )));
        }
        SoftwareRgbfp32 | Depth24 | Unused2 | Unused3 | Unused4 | Unused7 | Unused8 | Unused9 => {
            return Err(UploadError::Unsupported(format!("{:?} has no decoder", up.format)));
        }
        _ => None,
    };
    let Some(native) = native else { return Ok(Plan::Decode) };
    if native.is_compressed() && !block_ok(gpu, native, up.kind, up.width, up.height) {
        return Ok(Plan::Decode);
    }
    Ok(Plan::Native(native))
}

/// Whether a block format can be made at this kind and base size.
fn block_ok(gpu: &Gpu, format: wgpu::TextureFormat, kind: TextureKind, width: u32, height: u32) -> bool {
    let (bw, bh) = format.block_dimensions();
    let feature = match (format, kind) {
        (_, TextureKind::D3(_)) => wgpu::Features::TEXTURE_COMPRESSION_BC_SLICED_3D | format.required_features(),
        _ => format.required_features(),
    };
    gpu.has(feature) && width.is_multiple_of(bw) && height.is_multiple_of(bh)
}

/// The most mip levels a texture of this size has.
fn max_mips(kind: TextureKind, width: u32, height: u32) -> u32 {
    let largest = match kind {
        TextureKind::D3(depth) => width.max(height).max(depth),
        _ => width.max(height),
    };
    32 - largest.max(1).leading_zeros()
}

/// Upload `up` as a texture.
pub fn upload_texture(gpu: &Gpu, up: &TextureUpload<'_>) -> Result<GpuTexture, UploadError> {
    check_size(gpu, up.kind, up.width, up.height)?;
    match plan(gpu, up)? {
        Plan::Native(format) => {
            let shape = Shape::new(up.kind, up.width, up.height, up.mips, up.order);
            upload_subresources(gpu, format, &shape, |level, width, height, slices, offset| {
                let size = up.format.level_bytes(width, height) as usize * slices as usize;
                slice(up.bytes, offset, size, level).map(<[u8]>::to_vec)
            }, |w, h| up.format.level_bytes(w, h))
        }
        Plan::Decode => {
            // The signed BC5 decodes biased by 128 (`decode_bc5`): back to
            // two's complement under an SNORM view, so a device without BC
            // reads the values BC5_SNORM would (H4-WARTHOG).
            let signed = up.format == BitmapFormat::DxnSnorm;
            let format = if signed {
                wgpu::TextureFormat::Rgba8Snorm
            } else if up.srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let shape = Shape::new(up.kind, up.width, up.height, up.mips, up.order);
            upload_subresources(gpu, format, &shape, |level, width, height, slices, offset| {
                let one = up.format.level_bytes(width, height) as usize;
                let mut out = Vec::with_capacity(width as usize * height as usize * 4 * slices as usize);
                for slice_index in 0..slices as usize {
                    let input = slice(up.bytes, offset + slice_index * one, one, level)?;
                    let rgba = blam_tags::bitmap::decode::decode_to_rgba8(up.format, width, height, input, P8Palette::Halo2)
                        .map_err(|error| UploadError::Unsupported(format!("{:?}: {error}", up.format)))?;
                    if signed {
                        out.extend(rgba.iter().map(|byte| byte.wrapping_sub(128)));
                    } else {
                        out.extend_from_slice(&rgba);
                    }
                }
                Ok(out)
            }, |w, h| up.format.level_bytes(w, h))
        }
    }
}

/// Upload bytes already in `format`'s layout (block rows for a block format),
/// stored as [`upload_texture`] reads a bitmap: chains or levels by `order`,
/// a cube's faces in the game's slots, a volume level-major. For formats the
/// tags never name (BC4, BC6H) and for tests.
#[allow(clippy::too_many_arguments, reason = "the fields of a TextureUpload, with a wgpu format in place of a bitmap format")]
pub fn upload_raw(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    kind: TextureKind,
    width: u32,
    height: u32,
    mips: u32,
    order: SubresourceOrder,
    bytes: &[u8],
) -> Result<GpuTexture, UploadError> {
    check_size(gpu, kind, width, height)?;
    if format.is_compressed() && !block_ok(gpu, format, kind, width, height) {
        return Err(UploadError::Unsupported(format!(
            "{format:?} at {width}×{height} ({kind:?}) on this device"
        )));
    }
    let Some(level_bytes) = raw_level_bytes(format) else {
        return Err(UploadError::Unsupported(format!("{format:?} has no single texel size")));
    };
    let shape = Shape::new(kind, width, height, mips, order);
    upload_subresources(gpu, format, &shape, |level, w, h, slices, offset| {
        slice(bytes, offset, level_bytes(w, h) as usize * slices as usize, level).map(<[u8]>::to_vec)
    }, &level_bytes)
}

/// A level's byte count in a raw wgpu format.
fn raw_level_bytes(format: wgpu::TextureFormat) -> Option<impl Fn(u32, u32) -> u64> {
    let (bw, bh) = format.block_dimensions();
    let block = u64::from(format.block_copy_size(None)?);
    Some(move |w: u32, h: u32| u64::from(w.div_ceil(bw).max(1)) * u64::from(h.div_ceil(bh).max(1)) * block)
}

fn check_size(gpu: &Gpu, kind: TextureKind, width: u32, height: u32) -> Result<(), UploadError> {
    if width == 0 || height == 0 {
        return Err(UploadError::Size(format!("{width}×{height}")));
    }
    let (limit, layers_limit) = match kind {
        TextureKind::D3(_) => (gpu.limits.max_texture_dimension_3d, gpu.limits.max_texture_dimension_3d),
        _ => (gpu.limits.max_texture_dimension_2d, gpu.limits.max_texture_array_layers),
    };
    if width > limit || height > limit || kind.layers() > layers_limit {
        return Err(UploadError::Size(format!("{width}×{height}×{} over the device's {limit}", kind.layers())));
    }
    if kind == TextureKind::Cube && width != height {
        return Err(UploadError::Size(format!("a cube of {width}×{height}")));
    }
    Ok(())
}

/// `bytes[offset..offset + size]`, or a size error naming the level.
fn slice(bytes: &[u8], offset: usize, size: usize, level: u32) -> Result<&[u8], UploadError> {
    offset.checked_add(size).and_then(|end| bytes.get(offset..end)).ok_or_else(|| {
        UploadError::Size(format!("level {level} wants bytes {offset}..{} of {}", offset + size, bytes.len()))
    })
}

/// A texture's dimensions and storage order.
struct Shape {
    kind: TextureKind,
    width: u32,
    height: u32,
    /// Levels the storage holds (for offsets).
    stored_mips: u32,
    /// Levels made: no more than the size allows.
    mips: u32,
    order: SubresourceOrder,
}

impl Shape {
    fn new(kind: TextureKind, width: u32, height: u32, mips: u32, order: SubresourceOrder) -> Self {
        let stored_mips = mips.max(1);
        Self { kind, width, height, stored_mips, mips: stored_mips.min(max_mips(kind, width, height)), order }
    }
}

/// Make the texture and write every subresource. `read(level, width,
/// height, slices, offset)` returns the bytes of `slices` consecutive
/// subresources of `level` at storage `offset`, in the texture's format;
/// `level_bytes(width, height)` is one stored subresource's size.
fn upload_subresources(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    shape: &Shape,
    read: impl Fn(u32, u32, u32, u32, usize) -> Result<Vec<u8>, UploadError>,
    level_bytes: impl Fn(u32, u32) -> u64,
) -> Result<GpuTexture, UploadError> {
    let layers = shape.kind.layers();
    let made = with_error_scope(gpu, || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitmap"),
            size: wgpu::Extent3d { width: shape.width, height: shape.height, depth_or_array_layers: layers },
            mip_level_count: shape.mips,
            sample_count: 1,
            dimension: shape.kind.dimension(),
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    });
    let texture = made.map_err(|error| UploadError::Device(error.to_string()))?;
    let (bw, bh) = format.block_dimensions();
    let block = format.block_copy_size(None).ok_or_else(|| UploadError::Unsupported(format!("{format:?}")))?;

    let written = with_error_scope(gpu, || -> Result<(), UploadError> {
        for level in 0..shape.mips {
            let (w, h) = (mip_extent(shape.width, level), mip_extent(shape.height, level));
            // A block format's small levels are written at their physical,
            // block-rounded size (research 3 section 3d).
            let (pw, ph) = (w.next_multiple_of(bw), h.next_multiple_of(bh));
            let bytes_per_row = pw / bw * block;
            let rows = ph / bh;
            let write = |data: &[u8], z: u32, depth: u32| {
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: level,
                        origin: wgpu::Origin3d { x: 0, y: 0, z },
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(rows) },
                    wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: depth },
                );
            };
            match shape.kind {
                TextureKind::D3(depth) => {
                    let offset: u64 = (0..level)
                        .map(|at| {
                            level_bytes(mip_extent(shape.width, at), mip_extent(shape.height, at))
                                * u64::from(mip_extent(depth, at))
                        })
                        .sum();
                    let slices = mip_extent(depth, level);
                    let data = read(level, w, h, slices, offset as usize)?;
                    write(&data, 0, slices);
                }
                _ => {
                    for layer in 0..layers {
                        let slot = if shape.kind == TextureKind::Cube { CUBE_FACE_SLOTS[layer as usize] } else { layer };
                        let offset = stored_offset(shape, layers, slot, level, &level_bytes);
                        let data = read(level, w, h, 1, offset as usize)?;
                        write(&data, layer, 1);
                    }
                }
            }
        }
        Ok(())
    });
    written.map_err(|error| UploadError::Device(error.to_string()))??;

    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("bitmap"),
        dimension: Some(shape.kind.view_dimension()),
        ..Default::default()
    });
    Ok(GpuTexture { texture, view, format, size: [shape.width, shape.height, layers], mips: shape.mips })
}

/// Where `(slot, level)` starts in storage. For bitmap formats this is
/// `subresource_offset`; the same arithmetic over `level_bytes` serves raw
/// formats, so both agree by construction for the formats both know.
fn stored_offset(shape: &Shape, layers: u32, slot: u32, level: u32, level_bytes: &impl Fn(u32, u32) -> u64) -> u64 {
    let size = |at: u32| level_bytes(mip_extent(shape.width, at), mip_extent(shape.height, at));
    match shape.order {
        SubresourceOrder::LevelMajor => (0..level).map(|at| size(at) * u64::from(layers)).sum::<u64>() + u64::from(slot) * size(level),
        SubresourceOrder::ChainMajor => {
            let chain: u64 = (0..shape.stored_mips).map(size).sum();
            u64::from(slot) * chain + (0..level).map(size).sum::<u64>()
        }
    }
}

/// The engine's own offsets, to keep [`stored_offset`] honest in tests.
#[cfg(test)]
fn engine_offset(format: BitmapFormat, shape: &Shape, layers: u32, slot: u32, level: u32) -> u64 {
    blam_tags::bitmap::subresource_offset(format, shape.width, shape.height, shape.stored_mips, layers, shape.order, slot, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The toolkit's storage offsets equal the engine's for every order,
    /// slot and level, compressed and not, odd sizes included.
    #[test]
    fn stored_offsets_match_the_engines() {
        let mut compared = 0;
        for format in [BitmapFormat::Dxt1, BitmapFormat::Bc7, BitmapFormat::A8r8g8b8, BitmapFormat::Abgrfp16] {
            for (width, height) in [(64, 64), (20, 12), (1, 8)] {
                for order in [SubresourceOrder::ChainMajor, SubresourceOrder::LevelMajor] {
                    let shape = Shape::new(TextureKind::D2Array(3), width, height, 5, order);
                    for slot in 0..3 {
                        for level in 0..shape.mips {
                            let ours = stored_offset(&shape, 3, slot, level, &|w, h| format.level_bytes(w, h));
                            assert_eq!(ours, engine_offset(format, &shape, 3, slot, level), "{format:?} {width}×{height} {order:?} {slot} {level}");
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert!(compared > 100);
    }

    /// Mip counts stop at 1×1, whatever the tag declares.
    #[test]
    fn mip_counts_stop_at_one_texel() {
        assert_eq!(max_mips(TextureKind::D2, 64, 16), 7);
        assert_eq!(max_mips(TextureKind::D2, 1, 1), 1);
        assert_eq!(max_mips(TextureKind::D3(128), 4, 4), 8);
        assert_eq!(Shape::new(TextureKind::D2, 4, 4, 40, SubresourceOrder::ChainMajor).mips, 3);
    }
}
