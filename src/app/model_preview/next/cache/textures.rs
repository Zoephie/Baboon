//! Textures by tag and image, under the budget. A texture evicted and then
//! needed again is loaded again from its source. Owned by B-2.

use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::bitmap::{BitmapFormat, SubresourceOrder};

use super::budget::LruStore;
use crate::app::model_preview::next::gpu::{Gpu, GpuTexture, TextureKind, TextureUpload, upload_texture};
use crate::app::model_preview::next::gpu::texture::upload_raw;
use crate::app::model_preview::next::scene::material::MaterialTexture;

/// A texture: a bitmap tag and its image index.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextureKey {
    pub tag: Arc<str>,
    pub image: u32,
}

impl TextureKey {
    pub fn new(tag: &str, image: u32) -> Self {
        Self { tag: Arc::from(tag), image }
    }
}

/// A texture's pixels as loaded.
pub enum OwnedTexture {
    /// A bitmap image as stored ([`upload_texture`]).
    Bitmap {
        format: BitmapFormat,
        kind: TextureKind,
        width: u32,
        height: u32,
        mips: u32,
        srgb: bool,
        order: SubresourceOrder,
        bytes: Vec<u8>,
    },
    /// Bytes already in a wgpu format (`upload_raw`).
    Raw {
        format: wgpu::TextureFormat,
        kind: TextureKind,
        width: u32,
        height: u32,
        mips: u32,
        order: SubresourceOrder,
        bytes: Vec<u8>,
    },
}

/// Where a texture's pixels come from, whenever the cache needs them.
pub trait TextureSource: Send + Sync {
    fn load(&self) -> Result<OwnedTexture, String>;
}

/// A texture's bytes on the GPU: every level of every layer.
pub fn texture_bytes(texture: &GpuTexture) -> u64 {
    let format = texture.format;
    let (bw, bh) = format.block_dimensions();
    let block = u64::from(format.block_copy_size(None).unwrap_or(4));
    let [width, height, layers] = texture.size;
    (0..texture.mips.max(1))
        .map(|level| {
            let w = (width >> level).max(1).div_ceil(bw);
            let h = (height >> level).max(1).div_ceil(bh);
            u64::from(w) * u64::from(h) * block
        })
        .sum::<u64>()
        * u64::from(layers.max(1))
}

/// A texture on the GPU, with its shape and the source it was loaded from.
///
/// The source is held while the texture is cached: many keys name a
/// decoded image by its address (`<halo2 image {address}>`, `<ce image
/// ..>`, `<fx image ..>`), and once that image is freed (a level or BSP
/// unloaded) another image can be made at the same address. Holding the
/// source keeps the address taken, so a key never names two images while
/// it is cached; evicted, the source goes with it.
pub struct CachedTexture {
    pub texture: Arc<GpuTexture>,
    pub kind: TextureKind,
    _source: Arc<dyn TextureSource>,
}

/// Why [`TextureCache::get_or_upload_as`] gives no texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It could not be made (the reason is in [`TextureCache::failed`]).
    Failed,
    /// It was made, but a binding of this kind cannot hold it (its shape or
    /// its format's sample type is another): why.
    Mismatch(String),
}

/// Whether a texture of shape `kind` binds where `declared` is declared.
pub fn fits(kind: TextureKind, declared: crate::core::shader_interface::TextureKind) -> bool {
    use crate::core::shader_interface::TextureKind as Declared;
    matches!(
        (kind, declared),
        (TextureKind::D2, Declared::D2) | (TextureKind::D2Array(_), Declared::D2Array) | (TextureKind::Cube, Declared::Cube) | (TextureKind::D3(_), Declared::D3)
    )
}

/// Textures on the GPU.
#[derive(Default)]
pub struct TextureCache {
    pub store: LruStore<TextureKey, CachedTexture>,
    /// Why a texture could not be made; not tried again.
    pub failed: HashMap<TextureKey, String>,
    /// The sources of [`Self::failed`], held for the reason
    /// [`CachedTexture`] holds its own (a failure must not outlive its
    /// image's address and refuse another image made there).
    failed_sources: HashMap<TextureKey, Arc<dyn TextureSource>>,
    /// Uploads made, re-uploads after an eviction included.
    pub uploads: u64,
    white: Option<Arc<GpuTexture>>,
    /// 1×1 white stand-ins of the other kinds: array, cube, volume.
    whites: HashMap<crate::core::shader_interface::TextureKind, Arc<GpuTexture>>,
}

impl TextureCache {
    /// `texture` on the GPU, loaded and uploaded if it is not; `None` when
    /// it cannot be (the reason is in [`Self::failed`]).
    pub fn get_or_upload(&mut self, gpu: &Gpu, texture: &MaterialTexture) -> Option<Arc<GpuTexture>> {
        self.get_or_upload_shaped(gpu, texture).map(|(texture, _)| texture)
    }

    /// [`Self::get_or_upload`] with the texture's shape.
    fn get_or_upload_shaped(&mut self, gpu: &Gpu, texture: &MaterialTexture) -> Option<(Arc<GpuTexture>, TextureKind)> {
        if let Some(found) = self.store.get(&texture.key) {
            return Some((found.texture.clone(), found.kind));
        }
        if self.failed.contains_key(&texture.key) {
            return None;
        }
        let made = texture.source.load().and_then(|owned| {
            let kind = match &owned {
                OwnedTexture::Bitmap { kind, .. } | OwnedTexture::Raw { kind, .. } => *kind,
            };
            upload(gpu, &owned).map(|made| (made, kind)).map_err(|error| error.to_string())
        });
        match made {
            Ok((made, kind)) => {
                self.uploads += 1;
                let bytes = texture_bytes(&made);
                let cached = CachedTexture { texture: Arc::new(made), kind, _source: texture.source.clone() };
                Some((self.store.insert(texture.key.clone(), cached, bytes).texture.clone(), kind))
            }
            Err(why) => {
                self.failed.insert(texture.key.clone(), why);
                self.failed_sources.insert(texture.key.clone(), texture.source.clone());
                None
            }
        }
    }

    /// `texture` on the GPU for a binding declared `declared`, and whether
    /// it can be filtered: refused where it cannot be made, or where its
    /// shape (a cube on a 2D binding, ...) or its format's sample type (an
    /// integer or depth format) is not what a float binding of that kind
    /// holds. A bind group made with it would be invalid.
    pub fn get_or_upload_as(
        &mut self,
        gpu: &Gpu,
        texture: &MaterialTexture,
        declared: crate::core::shader_interface::TextureKind,
    ) -> Result<(Arc<GpuTexture>, bool), Refusal> {
        let (made, kind) = self.get_or_upload_shaped(gpu, texture).ok_or(Refusal::Failed)?;
        let name = || format!("texture {} #{}", texture.key.tag, texture.key.image);
        if !fits(kind, declared) {
            return Err(Refusal::Mismatch(format!("{} is a {kind:?} texture; its binding samples a {declared:?}", name())));
        }
        let features = if gpu.has(wgpu::Features::FLOAT32_FILTERABLE) { wgpu::Features::FLOAT32_FILTERABLE } else { wgpu::Features::empty() };
        match made.format.sample_type(None, Some(features)) {
            Some(wgpu::TextureSampleType::Float { filterable }) => Ok((made, filterable)),
            other => Err(Refusal::Mismatch(format!("{} is {:?} (samples as {other:?}); its binding samples floats", name(), made.format))),
        }
    }

    /// A 1×1 opaque white texture: what a missing texture samples. Outside
    /// the budget.
    pub fn white(&mut self, gpu: &Gpu) -> Option<Arc<GpuTexture>> {
        if self.white.is_none() {
            self.white = upload_raw(
                gpu,
                wgpu::TextureFormat::Rgba8Unorm,
                TextureKind::D2,
                1,
                1,
                1,
                SubresourceOrder::ChainMajor,
                &[255; 4],
            )
            .ok()
            .map(Arc::new);
        }
        self.white.clone()
    }

    /// A 1×1 opaque white texture of the kind a binding declares: what a
    /// missing texture samples (a 2D stand-in on a cube, array or volume
    /// binding fails bind group validation). Outside the budget.
    pub fn white_of(&mut self, gpu: &Gpu, kind: crate::core::shader_interface::TextureKind) -> Option<Arc<GpuTexture>> {
        use crate::core::shader_interface::TextureKind as Declared;
        let shape = match kind {
            Declared::D2 => return self.white(gpu),
            Declared::D2Array => TextureKind::D2Array(1),
            Declared::Cube => TextureKind::Cube,
            Declared::D3 => TextureKind::D3(1),
        };
        if let Some(found) = self.whites.get(&kind) {
            return Some(found.clone());
        }
        let bytes = vec![255; 4 * shape.layers() as usize];
        let made = upload_raw(gpu, wgpu::TextureFormat::Rgba8Unorm, shape, 1, 1, 1, SubresourceOrder::ChainMajor, &bytes).ok().map(Arc::new)?;
        self.whites.insert(kind, made.clone());
        Some(made)
    }
}

fn upload(gpu: &Gpu, owned: &OwnedTexture) -> Result<GpuTexture, crate::app::model_preview::next::gpu::UploadError> {
    match owned {
        OwnedTexture::Bitmap { format, kind, width, height, mips, srgb, order, bytes } => upload_texture(
            gpu,
            &TextureUpload {
                format: *format,
                kind: *kind,
                width: *width,
                height: *height,
                mips: *mips,
                srgb: *srgb,
                order: *order,
                bytes,
            },
        ),
        OwnedTexture::Raw { format, kind, width, height, mips, order, bytes } => {
            upload_raw(gpu, *format, *kind, *width, *height, *mips, *order, bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::gpu::SamplerState;
    use crate::core::shader_interface::TextureKind as Declared;

    /// A 4 × 4 texture of one shape from shared pixels, as a decoded image
    /// is shared: its key names the pixels by their address.
    struct Shared {
        pixels: Arc<Vec<u8>>,
        kind: TextureKind,
    }

    impl TextureSource for Shared {
        fn load(&self) -> Result<OwnedTexture, String> {
            let bytes = self.pixels.repeat(self.kind.layers() as usize);
            Ok(OwnedTexture::Raw { format: wgpu::TextureFormat::Rgba8Unorm, kind: self.kind, width: 4, height: 4, mips: 1, order: SubresourceOrder::ChainMajor, bytes })
        }
    }

    fn by_address(pixels: &Arc<Vec<u8>>, kind: TextureKind) -> MaterialTexture {
        MaterialTexture {
            key: TextureKey::new(&format!("<test image {:x}>", Arc::as_ptr(pixels) as usize), 0),
            sampler: SamplerState::wrap(),
            source: Arc::new(Shared { pixels: pixels.clone(), kind }),
        }
    }

    /// A texture keyed by its pixels' address keeps them alive while it is
    /// cached, so no other image can be made at that address and take its
    /// key (a BSP switch did, binding a cube where a 2D image was declared);
    /// evicted, it lets them go. The control: the pixels go with their last
    /// holder outside the cache once the entry is evicted.
    #[test]
    fn a_cached_texture_holds_the_address_its_key_names() {
        let Ok(gpu) = Gpu::windowless() else {
            println!("SKIPPED: no windowless adapter");
            return;
        };
        let mut cache = TextureCache::default();
        let pixels = Arc::new(vec![200u8; 4 * 4 * 4]);
        let texture = by_address(&pixels, TextureKind::D2);
        let weak = Arc::downgrade(&pixels);
        assert!(cache.get_or_upload_as(&gpu, &texture, Declared::D2).is_ok());
        drop((texture, pixels));
        assert!(weak.upgrade().is_some(), "cached: the address stays taken");
        cache.store.begin_frame();
        assert_eq!(cache.store.trim(0), 1, "unused this frame: evicted");
        assert!(weak.upgrade().is_none(), "evicted: the pixels are freed");
    }

    /// A texture of another shape than its binding, or of a format a float
    /// binding cannot sample, is refused with why (a bind group made with
    /// it is invalid); the control, the same texture on its own kind, binds.
    #[test]
    fn a_texture_of_another_shape_than_its_binding_is_refused() {
        let Ok(gpu) = Gpu::windowless() else {
            println!("SKIPPED: no windowless adapter");
            return;
        };
        let mut cache = TextureCache::default();
        let pixels = Arc::new(vec![255u8; 4 * 4 * 4]);
        let cube = by_address(&pixels, TextureKind::Cube);
        assert!(matches!(cache.get_or_upload_as(&gpu, &cube, Declared::Cube), Ok((_, true))), "control: a cube on a cube binding");
        match cache.get_or_upload_as(&gpu, &cube, Declared::D2) {
            Err(Refusal::Mismatch(why)) => assert!(why.contains("Cube") && why.contains("D2"), "{why}"),
            other => panic!("a cube on a 2D binding: {:?}", other.map(|(_, f)| f)),
        }
        assert!(fits(TextureKind::D2Array(1), Declared::D2Array) && !fits(TextureKind::D2Array(1), Declared::D2));
        assert!(fits(TextureKind::D3(4), Declared::D3) && !fits(TextureKind::D3(4), Declared::Cube));
    }
}
