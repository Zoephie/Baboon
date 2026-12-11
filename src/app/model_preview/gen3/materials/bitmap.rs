//! Decoding a gen3 bitmap tag into an image, with its stored mips.

use blam_tags::TagFile;
use crate::app::model_preview::{load::TagReader, materials::{TextureImage, decode_image_up_to, slots::MAX_TEXTURE_EDGE}};
use super::{Image, ImageTexels, SamplerKind, elements};
use blam_tags::bitmap::BitmapCurve;
use std::sync::Arc;

/// One image of a bitmap, what its texels mean, and its stored mips: none
/// for a bitmap built without them, `None` where the levels it stores would
/// not continue the image as decoded, so they are generated.
pub(in crate::app::model_preview) type Gen3Bitmap = (Arc<Image>, ImageTexels, Option<Arc<[Image]>>);

/// Levels past the top, as the tag stores them. None when `image` was not
/// decoded at the tag's own size, since these would not continue it.
fn gen3_stored_mips(tag: &TagFile, index: usize, image: &Image) -> Option<Vec<Image>> {
    let bitmap = blam_tags::bitmap::Bitmap::new(tag).ok()?;
    let stored = bitmap.image(index)?;
    let (width, height) = (stored.width(), stored.height());
    let side = |size: u32, level: u32| (size >> level).max(1) as usize;
    let levels = 1..stored.mipmap_levels();
    match image {
        Image::Flat(top) if top.width == width as usize && top.height == height as usize => levels
            .map(|level| {
                let data =
                    crate::app::editor::build_bitmap_preview(tag, index, level as usize).ok()?;
                let (width, height) = (side(width, level), side(height, level));
                (data.width as usize == width && data.height as usize == height).then_some(
                    Image::Flat(TextureImage {
                        rgba: data.rgba.into(),
                        width,
                        height,
                        repeat_x: top.repeat_x,
                        repeat_y: top.repeat_y,
                        scale: top.scale,
                    }),
                )
            })
            .collect(),
        Image::Cube { size, .. } if *size == width as usize => {
            let format = stored.format().ok()?;
            levels
                .map(|level| {
                    let edge = side(width, level);
                    let face = |face: u32| {
                        let data = stored.cube_face_level_bytes(level, face).ok()?;
                        let palette = bitmap.p8_palette();
                        blam_tags::bitmap::decode::decode_to_rgba8(
                            format,
                            edge as u32,
                            edge as u32,
                            data,
                            palette,
                        )
                        .ok()
                    };
                    let faces = [face(0)?, face(1)?, face(2)?, face(3)?, face(4)?, face(5)?];
                    Some(Image::Cube { size: edge, faces })
                })
                .collect()
        }
        _ => None,
    }
}

/// What an `a8` texel samples as: MCC's Halo 3 (`halo3.dll` 0x180801D30) and
/// Reach (`haloreach.dll` 0x180A32D70) upload it as `DXGI_FORMAT_A8_UNORM`,
/// which reads black with its alpha. Reach's `color_black` change-color map is
/// one, and two_change_color reads its red and green.
fn alpha_only(image: &mut Image) {
    let blacken = |rgba: &mut Vec<u8>| {
        rgba.as_chunks_mut::<4>().0.iter_mut()
            .for_each(|texel| texel[..3].fill(0))
    };
    match image {
        Image::Flat(flat) => blacken(std::sync::Arc::make_mut(&mut flat.rgba)),
        Image::Cube { faces, .. } => faces.iter_mut().for_each(blacken),
        Image::Volume { rgba, .. } => blacken(rgba),
    }
}

/// What an R8_UNORM texel samples as: (r, 0, 0, 1).
fn red_only(image: &mut Image) {
    let keep_red = |rgba: &mut Vec<u8>| {
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|texel| {
            texel[1] = 0;
            texel[2] = 0;
            texel[3] = 255;
        })
    };
    match image {
        Image::Flat(flat) => keep_red(std::sync::Arc::make_mut(&mut flat.rgba)),
        Image::Cube { faces, .. } => faces.iter_mut().for_each(keep_red),
        Image::Volume { rgba, .. } => keep_red(rgba),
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
        let mut mips = tag
            .as_ref()
            .and_then(|tag| gen3_stored_mips(tag, index.max(0) as usize, &image));
        if format == Some(blam_tags::bitmap::BitmapFormat::A8) {
            std::iter::once(&mut image)
                .chain(mips.iter_mut().flatten())
                .for_each(alpha_only);
        }
        if reader.rules().gen3.luminance_as_red
            && matches!(
                format,
                Some(blam_tags::bitmap::BitmapFormat::Y8 | blam_tags::bitmap::BitmapFormat::Ay8)
            )
        {
            std::iter::once(&mut image)
                .chain(mips.iter_mut().flatten())
                .for_each(red_only);
        }
        (Arc::new(image), texels, mips.map(Arc::from))
    })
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
