//! Decoding a gen3 bitmap tag into an image, with its stored mips.

use blam_tags::TagFile;
use crate::app::model_preview::{load::TagReader, materials::{decode_image_up_to, slots::MAX_TEXTURE_EDGE}};
use super::{Image, ImageTexels, SamplerKind, elements};
use blam_tags::bitmap::BitmapCurve;
use std::sync::Arc;

/// One image of a bitmap, what its texels mean, and its stored mips: none
/// for a bitmap built without them (MIP-RULE: uploaded as one level, as the
/// game creates it). `None` only where the tag did not load.
pub(in crate::app::model_preview) use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;

/// Levels past the top, as the tag stores them (MIP-RULE: the game uploads
/// these and generates none, `materials::bitmap_stored_levels`): the ones
/// `decode_image` registered for a flat, read here for a cube or volume.
/// Always known: none for a bitmap built without mips, and a flat decoded
/// below its tag's size (above `MAX_TEXTURE_EDGE`) continues from its level
/// where before it fell back to a generated chain, as a volume did.
fn gen3_stored_mips(source: &crate::core::source::TagSource, path: &str, tag: &TagFile, index: usize, image: &Image) -> Arc<[Image]> {
    crate::app::model_preview::materials::stored_levels(image)
        .unwrap_or_else(|| crate::app::model_preview::materials::bitmap_stored_levels_lazy(source, path, tag, index, image))
}

/// What an `a8` texel samples as: MCC's Halo 3 (`halo3.dll` 0x180801D30) and
/// Reach (`haloreach.dll` 0x180A32D70) upload it as `DXGI_FORMAT_A8_UNORM`,
/// which reads black with its alpha. Reach's `color_black` change-color map is
/// one, and two_change_color reads its red and green.
#[allow(clippy::explicit_auto_deref, reason = "`Arc::make_mut` is generic: the `**` reaches the `Vec` inside the `Texels`, which auto-deref does not")]
fn alpha_only(image: &mut Image) {
    let blacken = |rgba: &mut Vec<u8>| {
        rgba.as_chunks_mut::<4>().0.iter_mut()
            .for_each(|texel| texel[..3].fill(0))
    };
    match image {
        Image::Flat(flat) => blacken(&mut **std::sync::Arc::make_mut(&mut flat.rgba)),
        Image::Cube { faces, .. } => faces.iter_mut().for_each(|face| blacken(&mut **std::sync::Arc::make_mut(face))),
        Image::Volume { rgba, .. } => blacken(&mut **std::sync::Arc::make_mut(rgba)),
    }
}

/// What an R8_UNORM texel samples as: (r, 0, 0, 1).
#[allow(clippy::explicit_auto_deref, reason = "`Arc::make_mut` is generic: the `**` reaches the `Vec` inside the `Texels`, which auto-deref does not")]
fn red_only(image: &mut Image) {
    let keep_red = |rgba: &mut Vec<u8>| {
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|texel| {
            texel[1] = 0;
            texel[2] = 0;
            texel[3] = 255;
        })
    };
    match image {
        Image::Flat(flat) => keep_red(&mut **std::sync::Arc::make_mut(&mut flat.rgba)),
        Image::Cube { faces, .. } => faces.iter_mut().for_each(|face| keep_red(&mut **std::sync::Arc::make_mut(face))),
        Image::Volume { rgba, .. } => keep_red(&mut **std::sync::Arc::make_mut(rgba)),
    }
}

/// Image `index` of the bitmap at `path` for a pass, what its texels mean,
/// and its stored mips: decoded once per load, however many materials,
/// flares or volumes ask for it (`TagReader::gen3_bitmap`).
pub(in crate::app::model_preview) fn read_gen3_bitmap(
    reader: &TagReader,
    path: &str,
    index: i16,
    kind: SamplerKind,
) -> Option<Gen3Bitmap> {
    reader.gen3_bitmap(path, index, kind as usize, || {
        decode_gen3_bitmap(reader, path, index, kind, MAX_TEXTURE_EDGE)
    })
}

/// The longest side a HUD bitmap decodes to: a HUD draws its bitmaps near
/// their size on a whole screen, so they keep every texel (Reach's compass
/// strip is 3072 wide, and a model texture's cap drew it at a third).
const MAX_HUD_TEXTURE_EDGE: u32 = 8192;

/// [`read_gen3_bitmap`] for a HUD widget: a flat image, decoded whole.
pub(in crate::app::model_preview) fn read_hud_bitmap(reader: &TagReader, path: &str, index: i16) -> Option<Gen3Bitmap> {
    // Kept apart from the capped decodes of the same image.
    reader.gen3_bitmap(path, index, usize::MAX, || {
        decode_gen3_bitmap(reader, path, index, SamplerKind::Texture2D, MAX_HUD_TEXTURE_EDGE)
    })
}

fn decode_gen3_bitmap(
    reader: &TagReader,
    path: &str,
    index: i16,
    kind: SamplerKind,
    max_edge: u32,
) -> Option<Gen3Bitmap> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok();
    // `render_method_submit`: an index past the last image takes the last.
    let images = tag
        .as_ref()
        .map_or(1, |tag| elements(tag.root(), "bitmaps*").len());
    let index = (index.max(0) as usize).min(images.saturating_sub(1)) as i16;
    let image = decode_image_up_to(reader, path, kind, index as usize, max_edge);
    image.map(|mut image| {
        // `c_rasterizer_texture_ref::allocate`: xRGB and sRGB curves.
        let stored = tag.as_ref().and_then(|tag| {
            let bitmap = blam_tags::bitmap::Bitmap::new(tag).ok()?;
            let image = bitmap.image(index.max(0) as usize)?;
            Some((image.curve(), image.format().ok()))
        });
        let curve = stored.map_or(BitmapCurve::Unknown, |(curve, _)| curve);
        let format = stored.and_then(|(_, format)| format);
        let own_texels = reader.rules().gen3.texels;
        let texels = format.map_or(ImageTexels::Linear, |format| {
            if let Some(texels) = own_texels {
                return texels(format, curve);
            }
            let srgb = match curve {
                BitmapCurve::Unknown => format.is_default_srgb(),
                curve => matches!(curve, BitmapCurve::XrgbGamma2 | BitmapCurve::Srgb),
            };
            ImageTexels::of(format, srgb)
        });
        let mut mips: Option<Vec<Image>> = tag
            .as_ref()
            .map(|tag| gen3_stored_mips(&reader.source, path, tag, index.max(0) as usize, &image).to_vec());
        let alpha = format == Some(blam_tags::bitmap::BitmapFormat::A8);
        let red = reader.rules().gen3.luminance_as_red
            && matches!(
                format,
                Some(blam_tags::bitmap::BitmapFormat::Y8 | blam_tags::bitmap::BitmapFormat::Ay8)
            );
        if alpha {
            std::iter::once(&mut image)
                .chain(mips.iter_mut().flatten())
                .for_each(alpha_only);
        }
        if red {
            std::iter::once(&mut image)
                .chain(mips.iter_mut().flatten())
                .for_each(red_only);
        }
        let mips: Option<Arc<[Image]>> = mips.map(Arc::from);
        let image = Arc::new(image);
        // The bitmap's blocks as stored, at its own size with every level,
        // for a renderer that uploads them as the game does (H4-WARTHOG). A
        // recolored decode has no stored twin.
        // `decode_image` registered the classic (linear) reading of a flat;
        // this decode's texels replace it, or drop it where recolored.
        match tag.as_ref().filter(|_| !alpha && !red).and_then(|tag| stored_blocks_of(&reader.source, path, tag, index.max(0) as usize, texels)) {
            Some(blocks) => register_stored_blocks(&image, Arc::new(blocks)),
            None => forget_stored_blocks(&image),
        }
        // Recolored texels are a new decode, and a cube's or volume's levels
        // `decode_image` could not register: its own levels go with it, for
        // a path that takes the image without them (`stored_levels`).
        if (alpha || red || !matches!(*image, Image::Flat(_)))
            && let Some(mips) = &mips
        {
            match &*image {
                Image::Flat(flat) => crate::app::model_preview::materials::register_flat_levels(&flat.rgba, Arc::clone(mips)),
                _ => crate::app::model_preview::materials::register_whole_levels(&image, Arc::clone(mips)),
            }
        }
        (image, texels, mips)
    })
}

/// A game bitmap's image as the tag stores it, at its own size with every
/// stored level, and how it goes up. Every engine creates its textures from
/// these levels as they are (`c_rasterizer_texture_ref::allocate`; Halo 4
/// MCC `0x1408D93B0`; Halo 2 MCC 0x90AEE0; Halo CE `hcex_tex_2d_copytohw`
/// 0x823F0478), at full size: the decode a preview keeps is cut to
/// `MAX_TEXTURE_EDGE`, half the game's resolution on a 2048 map
/// (H4-WARTHOG: the storm warthog's normal map drawn blurred under its
/// sharp ×20 detail normal). Only where it is found and the shape is read
/// here; the bytes are read again from the tags when the texture is made,
/// so no copy stays in memory.
pub(in crate::app::model_preview) struct StoredBlocks {
    pub(in crate::app::model_preview) source: crate::core::source::TagSource,
    pub(in crate::app::model_preview) path: String,
    pub(in crate::app::model_preview) index: usize,
    /// As the bitmap resolves it: the PC's signed `dxn` is `DxnSnorm`.
    pub(in crate::app::model_preview) format: blam_tags::bitmap::BitmapFormat,
    pub(in crate::app::model_preview) cube: bool,
    /// A volume's slices at its top; `None` for a flat or a cube.
    pub(in crate::app::model_preview) depth: Option<u32>,
    /// A texture array's layers; `None` for any other shape.
    pub(in crate::app::model_preview) array: Option<u32>,
    pub(in crate::app::model_preview) width: u32,
    pub(in crate::app::model_preview) height: u32,
    /// Levels including the top.
    pub(in crate::app::model_preview) mips: u32,
    pub(in crate::app::model_preview) order: blam_tags::bitmap::SubresourceOrder,
    pub(in crate::app::model_preview) view: BlocksView,
}

impl std::fmt::Debug for StoredBlocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredBlocks")
            .field("path", &self.path)
            .field("index", &self.index)
            .field("format", &self.format)
            .field("size", &[self.width, self.height])
            .field("mips", &self.mips)
            .field("view", &self.view)
            .finish()
    }
}

impl PartialEq for StoredBlocks {
    /// The same image of the same bitmap, read the same way.
    fn eq(&self, other: &Self) -> bool {
        (&self.path, self.index, self.format, self.view) == (&other.path, other.index, other.format, other.view)
    }
}

/// How [`StoredBlocks`] reach the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum BlocksView {
    /// The blocks as stored (`upload_texture`, which decodes them itself on
    /// a device that cannot sample the format), sRGB through the twin.
    Native { srgb: bool },
    /// A format no GPU reads as the decode means it (palettized with its
    /// game's palette, packed, recolor-free single channels, signed packed
    /// texels): each stored level decoded on the CPU when the texture is
    /// made, to texels as the decode's.
    Decoded(ImageTexels),
}


impl StoredBlocks {
    /// These blocks read as `texels` mean them, as a binding asks: natively
    /// where the GPU reads them so ([`reads_as_stored`]), else decoded to
    /// those texels when made. A decode bound under its own texels meant
    /// the same thing of the same bitmap, at its capped size.
    pub(in crate::app::model_preview) fn viewed_as(&self, texels: ImageTexels) -> Self {
        // `BABOON_STORED_BLOCKS=decoded`: the same levels decoded on the
        // CPU, to tell the hardware's BC rounding (up to 2/255 against
        // `bcdec_rs`) from anything else a gate sees.
        static DECODED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("BABOON_STORED_BLOCKS").is_ok_and(|v| v == "decoded"));
        let view = match reads_as_stored(self.format, texels) {
            Some(srgb) if !*DECODED => BlocksView::Native { srgb },
            _ => BlocksView::Decoded(texels),
        };
        Self {
            source: self.source.clone(),
            path: self.path.clone(),
            index: self.index,
            format: self.format,
            cube: self.cube,
            depth: self.depth,
            array: self.array,
            width: self.width,
            height: self.height,
            mips: self.mips,
            order: self.order,
            view,
        }
    }
}

/// Whether the GPU reads `format`'s blocks as the decode's `texels` mean
/// them: the BC formats, the signed `dxn` as BC5 SNORM and the unsigned one
/// as BC5 UNORM, sRGB only through a twin.
fn reads_as_stored(format: blam_tags::bitmap::BitmapFormat, texels: ImageTexels) -> Option<bool> {
    use blam_tags::bitmap::BitmapFormat as F;
    match (format, texels) {
        // `a8r8g8b8` too: its BGRA8 twin reads the decode's texels.
        (F::Dxt1 | F::Dxt3 | F::Dxt5 | F::Bc7 | F::A8r8g8b8, ImageTexels::Srgb) => Some(true),
        (F::Dxt1 | F::Dxt3 | F::Dxt5 | F::Bc7 | F::Dxn | F::A8r8g8b8, ImageTexels::Linear) => Some(false),
        (F::DxnSnorm, ImageTexels::Signed) => Some(false),
        _ => None,
    }
}

/// Image `index` of the bitmap `tag` at `path` in `source` as
/// [`StoredBlocks`] read as `texels` mean it: a flat or a cube whose stored
/// chain is whole.
pub(in crate::app::model_preview) fn stored_blocks_of(
    source: &crate::core::source::TagSource,
    path: &str,
    tag: &TagFile,
    index: usize,
    texels: ImageTexels,
) -> Option<StoredBlocks> {
    use blam_tags::bitmap::BitmapType;
    let bitmap = blam_tags::bitmap::Bitmap::new(tag).ok()?;
    let image = bitmap.image(index)?;
    let format = image.format().ok()?;
    let (cube, depth, array) = match image.texture_type().unwrap_or_default() {
        BitmapType::TwoDimensional => (false, None, None),
        BitmapType::CubeMap => (true, None, None),
        BitmapType::ThreeDimensional => (false, Some(image.depth().max(1)), None),
        BitmapType::Array => (false, None, Some(image.depth().max(1))),
    };
    let view = match reads_as_stored(format, texels) {
        Some(srgb) => BlocksView::Native { srgb },
        None => BlocksView::Decoded(texels),
    };
    let (width, height, mips) = (image.width(), image.height(), image.mipmap_levels().max(1));
    let stored = match depth {
        // Level-major, `max(depth >> level, 1)` slices a level.
        Some(depth) => (0..mips).map(|level| format.level_bytes((width >> level).max(1), (height >> level).max(1)) * u64::from((depth >> level).max(1))).sum(),
        None => format.surface_bytes(width, height, mips) * u64::from(if cube { 6 } else { array.unwrap_or(1) }),
    };
    // A tag short of its own chain keeps the decode.
    if (image.pixel_bytes().ok()?.len() as u64) < stored {
        return None;
    }
    Some(StoredBlocks { source: source.clone(), path: path.to_owned(), index, format, cube, depth, array, width, height, mips, order: image.subresource_order(), view })
}

impl StoredBlocks {
    /// The texture, read again from the tags.
    pub(in crate::app::model_preview) fn load(&self) -> Result<crate::app::model_preview::next::cache::textures::OwnedTexture, String> {
        use crate::app::model_preview::next::cache::textures::OwnedTexture;
        use crate::app::model_preview::next::gpu::TextureKind;
        let tag = crate::app::export::load_referenced_tag_from_source(&self.source, &self.path, "bitmap", *b"bitm").map_err(|e| format!("{}: {e:#}", self.path))?;
        let bitmap = blam_tags::bitmap::Bitmap::new(&tag).map_err(|e| format!("{}: {e}", self.path))?;
        let image = bitmap.image(self.index).ok_or_else(|| format!("{}: no image {}", self.path, self.index))?;
        let bytes = image.pixel_bytes().map_err(|e| format!("{}: {e}", self.path))?;
        let kind = match (self.cube, self.depth, self.array) {
            (true, ..) => TextureKind::Cube,
            (false, Some(depth), _) => TextureKind::D3(depth),
            (false, None, Some(layers)) => TextureKind::D2Array(layers),
            (false, None, None) => TextureKind::D2,
        };
        match self.view {
            BlocksView::Native { srgb } => Ok(OwnedTexture::Bitmap {
                format: self.format,
                kind,
                width: self.width,
                height: self.height,
                mips: self.mips,
                srgb,
                order: self.order,
                bytes: bytes.to_vec(),
            }),
            BlocksView::Decoded(texels) => {
                // Storage slots in order (a cube's are the game's, as
                // `OwnedTexture::Raw` takes them), each its chain.
                let mut out = Vec::new();
                let unsign = |rgba: Vec<u8>, out: &mut Vec<u8>| match texels {
                    ImageTexels::Signed => out.extend(rgba.iter().map(|byte| byte.wrapping_sub(128))),
                    _ => out.extend_from_slice(&rgba),
                };
                if let Some(depth) = self.depth {
                    // A volume level-major, each level's slices together.
                    for level in 0..self.mips {
                        let (w, h) = ((self.width >> level).max(1), (self.height >> level).max(1));
                        for slice in 0..(depth >> level).max(1) {
                            let input = image.volume_level_bytes(level, slice).map_err(|e| format!("{}: {e}", self.path))?;
                            unsign(blam_tags::bitmap::decode::decode_to_rgba8(self.format, w, h, input, bitmap.p8_palette()).map_err(|e| format!("{}: {e}", self.path))?, &mut out);
                        }
                    }
                }
                let layers = if self.cube { 6 } else if self.depth.is_some() { 0 } else { self.array.unwrap_or(1) };
                for slot in 0..layers {
                    for level in 0..self.mips {
                        let (w, h) = ((self.width >> level).max(1), (self.height >> level).max(1));
                        let at = blam_tags::bitmap::subresource_offset(self.format, self.width, self.height, self.mips, layers, self.order, slot, level) as usize;
                        let size = self.format.level_bytes(w, h) as usize;
                        let input = bytes.get(at..at + size).ok_or_else(|| format!("{}: level {level} past the stored bytes", self.path))?;
                        let rgba = blam_tags::bitmap::decode::decode_to_rgba8(self.format, w, h, input, bitmap.p8_palette()).map_err(|e| format!("{}: {e}", self.path))?;
                        match texels {
                            ImageTexels::Signed => out.extend(rgba.iter().map(|byte| byte.wrapping_sub(128))),
                            _ => out.extend_from_slice(&rgba),
                        }
                    }
                }
                let format = match texels {
                    ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
                    ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
                    ImageTexels::Signed => wgpu::TextureFormat::Rgba8Snorm,
                };
                // A volume's levels one after another, as `ImageSource` puts
                // a decode's.
                Ok(OwnedTexture::Raw { format, kind, width: self.width, height: self.height, mips: self.mips, order: blam_tags::bitmap::SubresourceOrder::ChainMajor, bytes: out })
            }
        }
    }
}

/// What a decode's [`StoredBlocks`] are keyed by: its first texels (a
/// flat's, a cube's first face, a volume's), which every clone of the
/// decode shares, with a `Weak` that keeps the address from naming other
/// texels while the entry lives.
struct BlocksHolder(std::sync::Weak<crate::app::model_preview::materials::Texels>);

impl BlocksHolder {
    fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

#[cfg(test)]
thread_local! {
    /// A control's switch: this thread binds the capped decodes, as before
    /// the stored blocks.
    pub(in crate::app::model_preview) static BLOCKS_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

type BlocksTable =(std::collections::HashMap<usize, (BlocksHolder, Arc<StoredBlocks>)>, usize);

static STORED_BLOCKS: std::sync::LazyLock<std::sync::Mutex<BlocksTable>> = std::sync::LazyLock::new(Default::default);

/// Bumped whenever the table changes (an image's blocks registered or
/// forgotten): what a binding made from [`stored_blocks`] was made at.
static STORED_BLOCKS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The stored blocks' generation: a binding made from [`stored_blocks`] at
/// another generation may name other blocks, or none, and is made again
/// (`H4Material`'s bound textures). Under test, the thread's
/// [`BLOCKS_OFF`] switch is part of it.
pub(in crate::app::model_preview) fn stored_blocks_generation() -> u64 {
    let generation = STORED_BLOCKS_GENERATION.load(std::sync::atomic::Ordering::Acquire) * 2;
    #[cfg(test)]
    let generation = generation + u64::from(BLOCKS_OFF.with(std::cell::Cell::get));
    generation
}

/// An image's first texels, which every clone of it shares: what its
/// blocks are keyed by.
fn first_texels(image: &Image) -> &Arc<crate::app::model_preview::materials::Texels> {
    match image {
        Image::Flat(flat) => &flat.rgba,
        Image::Cube { faces, .. } => &faces[0],
        Image::Volume { rgba, .. } => rgba,
    }
}

fn blocks_key(image: &Image) -> usize {
    Arc::as_ptr(first_texels(image)) as usize
}

fn register(key: usize, holder: BlocksHolder, blocks: Arc<StoredBlocks>) {
    let Ok(mut table) = STORED_BLOCKS.lock() else { return };
    let (entries, pruned) = &mut *table;
    if entries.len() >= (*pruned * 2).max(256) {
        entries.retain(|_, (holder, _)| holder.alive());
        *pruned = entries.len();
    }
    entries.insert(key, (holder, blocks));
    STORED_BLOCKS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Register `blocks` as what the decode `image` was made from.
pub(in crate::app::model_preview) fn register_stored_blocks(image: &Arc<Image>, blocks: Arc<StoredBlocks>) {
    register_flat_blocks(first_texels(image), blocks);
}

/// Register `blocks` as what the flat decode whose texels are `rgba` was
/// made from (`decode_image`, before it is wrapped).
pub(in crate::app::model_preview) fn register_flat_blocks(rgba: &Arc<crate::app::model_preview::materials::Texels>, blocks: Arc<StoredBlocks>) {
    register(Arc::as_ptr(rgba) as usize, BlocksHolder(Arc::downgrade(rgba)), blocks);
}

/// Drop what `image` was registered with: its texels no longer read as its
/// blocks (a recolored decode, or texels no upload of them can match).
pub(in crate::app::model_preview) fn forget_stored_blocks(image: &Image) {
    if let Ok(mut table) = STORED_BLOCKS.lock()
        && table.0.remove(&blocks_key(image)).is_some()
    {
        STORED_BLOCKS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// The stored blocks the game bitmap decode `image` came from; `None` for
/// any other image (the engine's own, a recolored or generated one, a
/// format the GPU cannot read as the decode means it).
pub(in crate::app::model_preview) fn stored_blocks(image: &Image) -> Option<Arc<StoredBlocks>> {
    #[cfg(test)]
    if BLOCKS_OFF.with(std::cell::Cell::get) {
        return None;
    }
    // `BABOON_STORED_BLOCKS=off`: every binding takes its decode, as before
    // the stored blocks, for a gate to tell the blocks' share of a change.
    static OFF: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("BABOON_STORED_BLOCKS").is_ok_and(|v| v == "off"));
    if *OFF {
        return None;
    }
    let table = STORED_BLOCKS.lock().ok()?;
    let (holder, blocks) = table.0.get(&blocks_key(image))?;
    // Of the decode's own shape.
    let matches = match image {
        Image::Flat(_) => !blocks.cube && blocks.depth.is_none(),
        Image::Cube { .. } => blocks.cube,
        Image::Volume { .. } => blocks.depth.is_some(),
    };
    (matches && holder.alive()).then(|| Arc::clone(blocks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// With `BLAM_TEST_H3EK`: the elite's head diffuse, built with `max
    /// mipmap level` 1, stores no mips and reads back with none, so the
    /// game's one level is all the preview samples too (its eyes, which a
    /// generated chain blurred to their orange surround far off); the
    /// helmet's stores its eight.
    #[test]
    fn a_bitmap_built_without_mips_reads_back_with_none() {
        let Some(source) = kit_source(GameId::Halo3) else {
            return;
        };
        let reader = TagReader::with_game_shaders(&source, true);
        let stored = |path: &str| {
            let (_, _, mips) = read_gen3_bitmap(&reader, path, 0, SamplerKind::Texture2D).unwrap();
            mips.map(|mips| mips.len())
        };
        assert_eq!(stored("objects\\characters\\elite\\bitmaps\\newelitehead_diffuse"), Some(0));
        assert_eq!(stored("objects\\characters\\elite\\bitmaps\\elite_helmet_diffuse"), Some(8));
    }

    /// With `BLAM_TEST_H3EK`: two asks for one map, as a vehicle's headlight
    /// flares make, hand back the one decode, which uploads as one texture.
    #[test]
    fn a_bitmap_read_twice_in_one_load_is_the_same_image() {
        let Some(source) = kit_source(GameId::Halo3) else {
            return;
        };
        let reader = TagReader::with_game_shaders(&source, true);
        let path = "objects\\characters\\elite\\bitmaps\\newelitehead_diffuse";
        let first = read_gen3_bitmap(&reader, path, 0, SamplerKind::Texture2D);
        let second = read_gen3_bitmap(&reader, path, 0, SamplerKind::Texture2D);
        let (Some((first, ..)), Some((second, ..))) = (first, second) else {
            panic!("the elite's head diffuse reads");
        };
        assert!(Arc::ptr_eq(&first, &second));
    }
}
