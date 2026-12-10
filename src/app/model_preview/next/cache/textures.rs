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

/// Textures on the GPU.
#[derive(Default)]
pub struct TextureCache {
    pub store: LruStore<TextureKey, Arc<GpuTexture>>,
    /// Why a texture could not be made; not tried again.
    pub failed: HashMap<TextureKey, String>,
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
        if let Some(found) = self.store.get(&texture.key) {
            return Some(found.clone());
        }
        if self.failed.contains_key(&texture.key) {
            return None;
        }
        let made = texture.source.load().and_then(|owned| upload(gpu, &owned).map_err(|error| error.to_string()));
        match made {
            Ok(made) => {
                self.uploads += 1;
                let bytes = texture_bytes(&made);
                Some(self.store.insert(texture.key.clone(), Arc::new(made), bytes).clone())
            }
            Err(why) => {
                self.failed.insert(texture.key.clone(), why);
                None
            }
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
