//! Tests of the renderer's synthetic gates (`blam_render::harness::synthetic`)
//! that read a kit through the app's loader.
#![allow(unused_imports)]
#[allow(unused_imports)]
use blam_render::harness::device::gpu_for;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_states::PipelineCache;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_textures::TextureKind;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_textures::TextureUpload;


use blam_render::harness::synthetic::*;
use blam_tags::bitmap::BitmapFormat;

/// H4-WARTHOG, with `BLAM_TEST_H4EK`: the storm warthog's normal map goes up
/// as its stored blocks: the PC's signed `dxn` at its own 2048×1024 with every
/// level, as BC5 SNORM, and each level fetches what the CPU decode of its
/// blocks reads (within Apple's 6-bit BC5 weights, as above). The control:
/// the decode the preview used to bind is cut to 1024 across, half the
/// game's size, and a flipped byte in the blocks is caught.
#[test]
fn the_warthog_normal_map_uploads_as_its_stored_blocks() {
    use blam_sim::bitmaps::bitmap_images::read_gen3_bitmap;
    use blam_sim::bitmaps::bitmap_stored::stored_blocks;
    use blam_render::rasterizer::rasterizer_textures::StoredBlocksTexture as _;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::load::TagReader;
    use blam_tags::game::GameId;
    use blam_tags::bitmap::SamplerKind;
    let Some(source) = kit_source(GameId::Halo4) else { return };
    let Some(gpu) = gpu_for("the_warthog_normal_map_uploads_as_its_stored_blocks") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let reader = TagReader::with_game_shaders(&source, true);
    let path = "objects\\vehicles\\human\\storm_warthog\\bitmaps\\storm_warthog_default\\storm_warthogexterior_normal";
    let (image, texels, _) = read_gen3_bitmap(&reader, path, 0, SamplerKind::Texture2D).expect("the warthog's normal map decodes");
    let blam_sim::bitmaps::bitmap_images::Image::Flat(decoded) = &*image else { panic!("a flat map") };
    assert_eq!((decoded.width, decoded.height), (1024, 512), "the control: the decode is capped at 1024");
    assert_eq!(texels, blam_sim::bitmaps::bitmap_images::ImageTexels::Signed);
    let blocks = stored_blocks(&image).expect("the decode's stored blocks");
    assert_eq!((blocks.format, blocks.width, blocks.height, blocks.cube), (BitmapFormat::DxnSnorm, 2048, 1024, false));
    assert!(blocks.mips > 1, "every stored level");
    let blam_render::cache::texture_cache::OwnedTexture::Bitmap { format, kind, width, height, mips, srgb, order, bytes } = blocks.load().expect("the blocks read again")
    else {
        panic!("BC5 goes up as its blocks, not decoded");
    };
    assert_eq!((format, kind, width, height, mips), (BitmapFormat::DxnSnorm, TextureKind::D2, 2048, 1024, blocks.mips));
    let up = TextureUpload { format, kind, width, height, mips, srgb, order, bytes: &bytes };
    let tol = 3.0 / 127.0 + 1e-4;
    let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, tol);
    eprintln!("warthog normal {}×{}, {} levels as {chosen:?}: {differing} texels beyond {tol}", blocks.width, blocks.height, blocks.mips);
    assert_eq!(chosen, wgpu::TextureFormat::Bc5RgSnorm);
    assert_eq!(differing, 0);
    // The control: the first block's red and green endpoints moved by a
    // quarter of the range (signed endpoints near 0 barely move under a
    // flipped index byte, which the 3/127 tolerance rightly takes).
    let mut flipped = bytes.clone();
    for at in [0, 1, 8, 9] {
        flipped[at] ^= 0x40;
    }
    let (caught, _) = bitmap_differences(gpu, &cache, &TextureUpload { bytes: &flipped, ..up }, &bytes, tol);
    assert!(caught > 0, "a flipped byte went unseen");
}
