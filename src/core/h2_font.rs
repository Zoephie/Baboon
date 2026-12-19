//! Halo 2's fonts: one file per font in the kit's `h2_fonts` folder, listed
//! by engine font slot in `font_table.txt`.
//!
//! A file has a header at 0x200 (`0xF0000001`, ascent and descent, the
//! glyph count, then the font's kerning pairs), a table at 0x400 giving
//! each UTF-16 character its glyph, then 16-byte glyph records at 0x40400:
//! advance, compressed length, width, height, left and top origin, and
//! where its pixels start. The pixels are run-length coded 4-bit ARGB, top
//! row first, runs crossing rows. The format was learned from Lord Zedd's
//! FontPackager, not copied.

use std::path::Path;

use super::font_package::{FontInfo, Glyph};

const VERSION: u32 = 0xF000_0001;
const HEADER: usize = 0x200;
const CHARACTERS: usize = 0x400;
const RECORDS: usize = 0x40400;

/// One Halo 2 font file.
pub(crate) struct H2Font {
    data: Vec<u8>,
    pub(crate) info: FontInfo,
    count: usize,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

impl H2Font {
    /// The font in engine slot `slot`: the file `font_table.txt`'s line of
    /// that number names, in `h2_fonts` under `kit_root`.
    pub(crate) fn load(kit_root: &Path, slot: usize) -> Option<Self> {
        let folder = crate::core::folder_merge::matching_path_under(kit_root, &["h2_fonts"]).ok()??;
        let table = crate::core::folder_merge::matching_path(&folder.join("font_table.txt")).ok()??;
        let table = std::fs::read_to_string(table).ok()?;
        let name = table.lines().nth(slot)?.trim();
        if name.is_empty() {
            return None;
        }
        let path = crate::core::folder_merge::matching_path(&folder.join(name)).ok()??;
        Self::read(name, std::fs::read(path).ok()?)
    }

    /// The font in `data`, called `name`, or `None` where it is not one.
    pub(crate) fn read(name: &str, data: Vec<u8>) -> Option<Self> {
        if u32_at(&data, HEADER)? != VERSION {
            return None;
        }
        let ascent = i32::from(u16_at(&data, HEADER + 4)? as i16);
        let descent = i32::from(u16_at(&data, HEADER + 6)? as i16);
        let count = usize::try_from(u32_at(&data, HEADER + 0xC)?).ok()?;
        Some(Self { info: FontInfo { name: name.to_owned(), ascent, descent, scale: 1 }, count, data })
    }

    /// `character`'s glyph, decoded; `None` where the font hasn't one.
    pub(crate) fn glyph(&self, character: char) -> Option<Glyph> {
        let code = usize::from(u16::try_from(u32::from(character)).ok()?);
        let index = usize::try_from(u32_at(&self.data, CHARACTERS + code * 4)?).ok()?;
        // Characters the font lacks share the glyph of character 0.
        if index >= self.count || (code != 0 && Some(index) == self.glyph_index(0)) {
            return None;
        }
        let at = RECORDS + index * 16;
        let field = |offset| u16_at(&self.data, at + offset);
        let (advance, length, width, height) = (field(0)?, field(2)?, usize::from(field(4)?), usize::from(field(6)?));
        let (left, top) = (field(8)? as i16, field(10)? as i16);
        let start = usize::try_from(u32_at(&self.data, at + 12)?).ok()?;
        let pixels = decode(self.data.get(start..start + usize::from(length))?, width * height);
        let rgba = pixels
            .iter()
            .flat_map(|&pixel| {
                let channel = |shift: u16| (((pixel >> shift) & 0xF) * 17) as u8;
                [channel(8), channel(4), channel(0), channel(12)]
            })
            .collect();
        Some(Glyph { advance: i32::from(advance), width, height, origin: [i32::from(left), i32::from(top)], rgba })
    }

    fn glyph_index(&self, code: usize) -> Option<usize> {
        usize::try_from(u32_at(&self.data, CHARACTERS + code * 4)?).ok()
    }
}

/// A 3-bit alpha as a 4-bit one.
fn widen(alpha: u8) -> u16 {
    u16::from((alpha << 1) | (alpha & 1))
}

/// A glyph's `pixels` 4-bit ARGB pixels from its coded bytes. Each byte's
/// top two bits say what it is: a run of clear (0) or solid (1) pixels as
/// long as its other six bits, where a zero byte instead brings in one
/// whole pixel (big-endian) whose colour the rest then take; or (2, 3) a
/// pixel with the 3-bit alpha in bits 3 to 5, then for 3 a second pixel
/// with the alpha in bits 0 to 2, or for 2 (unless they're 0) a clear
/// (bit 2) or solid run of 5 less bits 0 and 1.
fn decode(data: &[u8], pixels: usize) -> Vec<u16> {
    let mut out = Vec::with_capacity(pixels);
    let mut colour: u16 = 0x0FFF;
    let mut bytes = data.iter().copied();
    while let Some(code) = bytes.next() {
        let low = code & 0x3F;
        match code >> 6 {
            0 if code == 0 => {
                let (Some(high), Some(low)) = (bytes.next(), bytes.next()) else {
                    break;
                };
                let pixel = u16::from_be_bytes([high, low]);
                out.push(pixel);
                colour = pixel & 0x0FFF;
            }
            0 => out.extend(std::iter::repeat_n(colour, usize::from(low))),
            1 => out.extend(std::iter::repeat_n(colour | 0xF000, usize::from(low))),
            kind => {
                out.push(colour | widen((code >> 3) & 7) << 12);
                let tail = code & 7;
                if kind == 3 {
                    out.push(colour | widen(tail) << 12);
                } else if tail != 0 {
                    let solid = if tail & 4 == 0 { 0xF000 } else { 0 };
                    out.extend(std::iter::repeat_n(colour | solid, usize::from(5 - (tail & 3))));
                }
            }
        }
    }
    out.resize(pixels, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clear and solid runs, a two-pixel code and a whole pixel that sets
    /// the colour the rest take.
    #[test]
    fn coded_pixels_decode() {
        // 3 clear, 2 solid, alphas 7 and 3 (15 and 7), then red, then a
        // clear red pixel and a solid run of 2 (5 less 3) in red.
        let pixels = decode(&[0x03, 0x42, 0xFB, 0x00, 0xFF, 0x00, 0x83], 11);
        assert_eq!(
            pixels,
            [0x0FFF, 0x0FFF, 0x0FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0xFF00, 0x0F00, 0xFF00, 0xFF00]
        );
    }
}
