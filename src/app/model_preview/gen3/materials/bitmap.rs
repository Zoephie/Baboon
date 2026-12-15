//! The renderer's half of a game bitmap's stored blocks: the texture made
//! from them, read again from the tags. The decode itself, the stored levels
//! and the blocks are the engine's (`blam_sim::bitmaps`).

use super::ImageTexels;

pub(in crate::app::model_preview) use blam_sim::bitmaps::bitmap_images::read_gen3_bitmap;
#[allow(unused_imports)]
pub(in crate::app::model_preview) use blam_sim::bitmaps::bitmap_stored::{
    BLOCKS_OFF, BlocksView, StoredBlocks, forget_stored_blocks, register_flat_blocks, register_stored_blocks, stored_blocks,
    stored_blocks_generation, stored_blocks_of,
};

/// The texture [`StoredBlocks`] make, read again from the tags.
pub(in crate::app::model_preview) trait StoredBlocksTexture {
    /// The texture, read again from the tags.
    fn load(&self) -> Result<crate::app::model_preview::next::cache::textures::OwnedTexture, String>;
}

impl StoredBlocksTexture for StoredBlocks {
    fn load(&self) -> Result<crate::app::model_preview::next::cache::textures::OwnedTexture, String> {
        use crate::app::model_preview::next::cache::textures::OwnedTexture;
        use crate::app::model_preview::next::gpu::TextureKind;
        let tag = self.reread.load(&self.path, "bitmap", *b"bitm").map_err(|e| format!("{}: {e:#}", self.path))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::load::TagReader;
    use std::sync::Arc;
    use super::super::SamplerKind;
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
