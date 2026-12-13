//! Which mip levels a map goes up with: the levels its bitmap stores, cut
//! at the first that cannot go up, or, for an image no bitmap stores, a
//! chain built on the CPU.

use std::borrow::Cow;

use crate::app::model_preview::common::image::Image;
use super::stored_levels;

/// The stored levels of `top` that can go up: those up to the first that is
/// cut short of its size or not of `top`'s shape. MIP-RULE: a level that
/// cannot go up ends the levels; a generated chain never stands in for a
/// game bitmap's.
pub(in crate::app::model_preview) fn whole_levels<'a>(top: &Image, levels: &'a [Image]) -> &'a [Image] {
    let same_shape = |level: &Image| {
        matches!(
            (top, level),
            (Image::Flat(_), Image::Flat(_)) | (Image::Cube { .. }, Image::Cube { .. }) | (Image::Volume { .. }, Image::Volume { .. })
        )
    };
    let whole = levels.iter().take_while(|level| level.whole() && same_shape(level)).count();
    &levels[..whole]
}

/// The levels past `image` that go up: `mips` (its loader's), else those its
/// bitmap decode registered ([`stored_levels`]), cut to [`whole_levels`];
/// `None` only for an image no game bitmap stores.
pub(in crate::app::model_preview) fn upload_levels<'a>(image: &Image, mips: Option<&'a [Image]>) -> Option<Cow<'a, [Image]>> {
    match mips {
        Some(mips) => Some(Cow::Borrowed(whole_levels(image, mips))),
        None => stored_levels(image).map(|levels| Cow::Owned(whole_levels(image, &levels).to_vec())),
    }
}

/// The level below `rgba` (`width` × `height` RGBA8): each texel the mean
/// of its 2×2 block, an odd edge's last texel repeated, a ½ rounded up —
/// `(sum + 2) / 4`, Halo 3's `next_level` for linear texels. The one rule
/// both Halo 2 paths build a chain by where a bitmap stores none.
pub(in crate::app::model_preview) fn mip_below(rgba: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            for channel in 0..4 {
                let sum: u32 = ys
                    .iter()
                    .flat_map(|&sy| xs.iter().map(move |&sx| u32::from(rgba[(sy * width + sx) * 4 + channel])))
                    .sum();
                out[(y * w + x) * 4 + channel] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (out, w, h)
}

/// The levels past `image` to 1×1 by [`mip_below`], for an image no game
/// bitmap stores (MIP-RULE: a bitmap's own are always its stored levels);
/// `None` for a volume (or an image short of its size), which keeps its
/// upload's own chain.
#[cfg(test)]
pub(in crate::app::model_preview) fn generated_mips(image: &Image) -> Option<Vec<Image>> {
    if !image.whole() {
        return None;
    }
    match image {
        Image::Flat(top) => {
            let mut levels = Vec::new();
            let (mut rgba, mut width, mut height) = (top.rgba.to_vec(), top.width, top.height);
            while width > 1 || height > 1 {
                (rgba, width, height) = mip_below(&rgba, width, height);
                levels.push(Image::Flat(crate::app::model_preview::materials::TextureImage {
                    rgba: std::sync::Arc::new(rgba.clone().into()),
                    width,
                    height,
                    repeat_x: top.repeat_x,
                    repeat_y: top.repeat_y,
                    scale: top.scale,
                }));
            }
            Some(levels)
        }
        Image::Cube { size, faces } => {
            let mut levels = Vec::new();
            let (mut faces, mut size): ([Vec<u8>; 6], usize) = (faces.each_ref().map(|face| face.to_vec()), *size);
            while size > 1 {
                faces = faces.map(|face| mip_below(&face, size, size).0);
                size /= 2;
                levels.push(Image::cube_of(size, faces.clone()));
            }
            Some(levels)
        }
        Image::Volume { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_of(rgba: Vec<u8>, side: usize) -> Image {
        Image::Flat(crate::app::model_preview::materials::TextureImage {
            rgba: std::sync::Arc::new(rgba.into()),
            width: side,
            height: side,
            repeat_x: true,
            repeat_y: false,
            scale: [2.0, 3.0],
        })
    }

    /// A ½ rounds up, an odd edge repeats its last texel; and the control:
    /// a sum that is no tie rounds to nearest (5/4 down, 7/4 up).
    #[test]
    fn a_level_below_rounds_halves_up() {
        // Channels: sums 6 (1.5), 10 (2.5), 5 (1.25), 7 (1.75).
        let level = [1, 2, 1, 1, 2, 3, 1, 2, 1, 2, 2, 2, 2, 3, 1, 2];
        assert_eq!(mip_below(&level, 2, 2), (vec![2, 3, 1, 2], 1, 1));
        // 3 × 1: the last column pairs with itself.
        let row = [0, 0, 0, 0, 4, 4, 4, 4, 9, 9, 9, 9];
        assert_eq!(mip_below(&row, 3, 1), (vec![2, 2, 2, 2], 1, 1));
    }

    /// A chain to 1×1, each level `mip_below` the one above, keeping the
    /// top's addressing; a cube's six faces each; a volume none (its upload
    /// keeps its own), nor an image short of its size.
    #[test]
    fn a_generated_chain_halves_to_one_texel() {
        let top: Vec<u8> = (0..4 * 4 * 4).map(|at| (at * 7 % 256) as u8).collect();
        let levels = generated_mips(&flat_of(top.clone(), 4)).unwrap();
        let sides: Vec<usize> = levels.iter().map(|level| match level {
            Image::Flat(flat) => {
                assert!(flat.repeat_x && !flat.repeat_y && flat.scale == [2.0, 3.0]);
                flat.width
            }
            _ => panic!("flat"),
        }).collect();
        assert_eq!(sides, [2, 1]);
        let Image::Flat(first) = &levels[0] else { unreachable!() };
        assert_eq!(*first.rgba, mip_below(&top, 4, 4).0);
        let cube = Image::cube_of(2, std::array::from_fn(|face| vec![face as u8 * 10; 16]));
        let levels = generated_mips(&cube).unwrap();
        assert_eq!(levels.len(), 1, "2 to 1: one level past the top");
        let Image::Cube { size, faces } = &levels[0] else { panic!("a cube level") };
        assert_eq!((*size, faces[3].as_slice()), (1, &vec![30u8; 4][..]));
        let volume = Image::volume_of(2, 2, 2, vec![0; 32]);
        assert!(generated_mips(&volume).is_none());
        assert!(generated_mips(&flat_of(vec![0; 4], 4)).is_none(), "short of its size");
    }

    /// MIP-RULE: a bitmap's levels go up to the first cut short or of
    /// another shape, never a generated chain for the rest; a decode's
    /// registered levels stand in for none given, and only an image no
    /// bitmap stores has none (the control).
    #[test]
    fn a_bitmaps_levels_stop_at_one_cut_short() {
        let top = flat_of(vec![1; 4 * 4 * 4], 4);
        let levels = [flat_of(vec![2; 16], 2), flat_of(vec![3; 2], 1), flat_of(vec![4; 4], 1)];
        assert_eq!(whole_levels(&top, &levels).len(), 1, "the second is cut short");
        let cube = Image::cube_of(1, std::array::from_fn(|_| vec![0; 4]));
        assert_eq!(whole_levels(&top, &[cube]).len(), 0, "a cube level past a flat");
        assert_eq!(upload_levels(&top, Some(&levels)).map(|levels| levels.len()), Some(1));
        assert!(upload_levels(&top, None).is_none(), "the control: no bitmap stores it");
        let Image::Flat(decoded) = flat_of(vec![5; 4 * 4 * 4], 4) else { unreachable!() };
        crate::app::model_preview::materials::register_flat_levels(&decoded.rgba, std::sync::Arc::from(Vec::new()));
        assert_eq!(upload_levels(&Image::Flat(decoded), None).map(|levels| levels.len()), Some(0), "built without mips: one level");
    }
}
