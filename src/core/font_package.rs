//! A kit's compiled fonts, `maps\fonts\font_package*.bin`: the glyphs the
//! game draws its UI and HUD text with, icons (a weapon's outline, a
//! button) among them as private-use characters.
//!
//! A package is a header naming up to 16 (Halo 3) or 64 (Reach and later)
//! fonts, then fixed-size pages of glyphs, each page a table of
//! (font << 16 | character, offset) and the glyphs' packed pixels.

use std::collections::HashMap;
use std::path::Path;

/// One font's metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontInfo {
    pub(crate) name: String,
    pub(crate) ascent: i32,
    pub(crate) descent: i32,
    /// How many texels make one unit of the screen it was drawn for: 3 in
    /// the `_x3` packages, made for high resolutions.
    pub(crate) scale: i32,
}

/// One decoded glyph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Glyph {
    /// How far the pen moves after it, in texels.
    pub(crate) advance: i32,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Its image's left edge from the pen, and its top above the
    /// baseline, in texels.
    pub(crate) origin: [i32; 2],
    /// `width` × `height` RGBA texels, straight alpha.
    pub(crate) rgba: Vec<u8>,
}

/// The layout constants of one package version.
#[derive(Clone, Copy)]
struct Layout {
    max_fonts: usize,
    page_size: usize,
    /// Glyph offsets are 32-bit (else 16-bit and padded).
    wide: bool,
}

/// A read package: its fonts and where each glyph's data starts.
pub(crate) struct FontPackage {
    data: Vec<u8>,
    layout: Layout,
    fonts: Vec<FontInfo>,
    /// The engine's font id to the package's font index.
    ids: Vec<Option<usize>>,
    glyphs: HashMap<u32, usize>,
}

pub(super) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn i16_at(data: &[u8], at: usize) -> Option<i32> {
    u16_at(data, at).map(|value| i32::from(value as i16))
}

pub(super) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn index_at(data: &[u8], at: usize) -> Option<usize> {
    u32_at(data, at).and_then(|value| usize::try_from(value).ok())
}

impl FontPackage {
    /// The kit's main (or, `high_resolution`, its `_x3`) package, from
    /// `maps\fonts` under `kit_root`.
    pub(crate) fn load(kit_root: &Path, high_resolution: bool) -> Option<Self> {
        let name = if high_resolution { "font_package_x3.bin" } else { "font_package.bin" };
        let path = crate::core::folder_merge::matching_path_under(kit_root, &["maps", "fonts", name]).ok()??;
        Self::read(std::fs::read(path).ok()?)
    }

    /// The package in `data`, or `None` where it is not one.
    pub(crate) fn read(data: Vec<u8>) -> Option<Self> {
        let layout = match u32_at(&data, 0)? {
            0xC000_0003 => Layout { max_fonts: 16, page_size: 0x8000, wide: false },
            0xC000_0004 => Layout { max_fonts: 64, page_size: 0xC000, wide: true },
            _ => return None,
        };
        let count = usize::try_from(u32_at(&data, 4)?).ok()?.min(layout.max_fonts);
        let entries = 8;
        let ids_at = entries + layout.max_fonts * 12;
        let tables_at = ids_at + layout.max_fonts * 4;
        let fonts = (0..count)
            .map(|index| {
                let at = index_at(&data, entries + index * 12)?;
                let name = data.get(at + 4..at + 36)?;
                let name = &name[..name.iter().position(|byte| *byte == 0).unwrap_or(name.len())];
                Some(FontInfo {
                    name: String::from_utf8_lossy(name).into_owned(),
                    ascent: i16_at(&data, at + 36)?,
                    descent: i16_at(&data, at + 38)?,
                    // Reach's (MCC) headers end with the scale.
                    scale: if layout.wide { i32::try_from(u32_at(&data, at + 0x160)?).ok()?.max(1) } else { 1 },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let ids = (0..layout.max_fonts)
            .map(|id| {
                let index = u32_at(&data, ids_at + id * 4)? as i32;
                usize::try_from(index).ok().filter(|index| *index < count)
            })
            .collect();
        let pages = usize::try_from(u32_at(&data, tables_at + 12)?).ok()?;
        let mut glyphs = HashMap::new();
        for page in 1..=pages {
            let base = page * layout.page_size;
            let (Some(table), Some(entries)) = (u16_at(&data, base), u16_at(&data, base + 2)) else {
                break;
            };
            for entry in 0..usize::from(entries) {
                let at = base + usize::from(table) + entry * 8;
                let (Some(key), Some(offset)) = (u32_at(&data, at), u32_at(&data, at + 4)) else {
                    break;
                };
                let offset = if layout.wide { offset } else { offset & 0xFFFF };
                glyphs.insert(key, base + offset as usize);
            }
        }
        Some(Self { data, layout, fonts, ids, glyphs })
    }

    /// The package's font for the engine's font `id`, with its index.
    pub(crate) fn font(&self, id: usize) -> Option<(usize, &FontInfo)> {
        let index = (*self.ids.get(id)?)?;
        Some((index, self.fonts.get(index)?))
    }

    /// `character` in the font at `index`, decoded.
    pub(crate) fn glyph(&self, index: usize, character: char) -> Option<Glyph> {
        let code = u16::try_from(u32::from(character)).ok()?;
        let key = (u32::try_from(index).ok()? << 16) | u32::from(code);
        let at = *self.glyphs.get(&key)?;
        let data = &self.data;
        let advance = i16_at(data, at)?;
        let (packed, header) = if self.layout.wide {
            (index_at(data, at + 4)?, at + 8)
        } else {
            (usize::from(u16_at(data, at + 2)?), at + 4)
        };
        let width = usize::try_from(i16_at(data, header)?).ok()?;
        let height = usize::try_from(i16_at(data, header + 2)?).ok()?;
        let origin = [i16_at(data, header + 4)?, i16_at(data, header + 6)?];
        let start = header + 8;
        let rgba = glyph_rgba(data.get(start..start.checked_add(packed)?)?, width, height)?;
        Some(Glyph { advance, width, height, origin, rgba })
    }
}

/// The most texels a glyph has on a side: the largest fonts' are a few
/// hundred, so past this the file is damaged.
const MOST_GLYPH_SIDE: usize = 2048;

/// A glyph's `width` × `height` RGBA texels from its packed bytes, any the
/// bytes fall short of clear; `None` at a size no glyph has.
pub(super) fn glyph_rgba(packed: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    if width > MOST_GLYPH_SIDE || height > MOST_GLYPH_SIDE {
        return None;
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for pixel in unpack(packed, width * height) {
        let nibble = |shift: u16| ((pixel >> shift) & 0xF) as u8 * 17;
        rgba.extend_from_slice(&[nibble(8), nibble(4), nibble(0), nibble(12)]);
    }
    rgba.resize(width * height * 4, 0);
    Some(rgba)
}

/// A glyph's A4R4G4B4 texels from their packed bytes, as Halo 2's font
/// files and the later games' packages both store them, runs crossing rows. Every texel shares
/// the colour last given in full; alpha is stored in three bits. Each byte
/// is one of:
/// - `00nnnnnn`: `n` clear texels, or with `n` 0, a full texel in the
///   next two bytes (big-endian) that sets the colour;
/// - `01nnnnnn`: `n` solid texels;
/// - `10aaaccc`: one texel of alpha `a`, then a short run that `c` names;
/// - `11aaabbb`: two texels, of alpha `a` then `b`.
fn unpack(packed: &[u8], limit: usize) -> Vec<u16> {
    let mut texels = Vec::with_capacity(limit);
    let mut color: u16 = 0xFFF;
    let with = |color: u16, alpha: u8| (u16::from(alpha) << 13) | (u16::from(alpha & 1) << 12) | color;
    let mut at = 0;
    while at < packed.len() && texels.len() < limit {
        let code = packed[at];
        let count = usize::from(code & 0x3F);
        match code >> 6 {
            0 if count == 0 => {
                let (Some(high), Some(low)) = (packed.get(at + 1), packed.get(at + 2)) else {
                    break;
                };
                let texel = (u16::from(*high) << 8) | u16::from(*low);
                texels.push(texel);
                color = texel & 0xFFF;
                at += 3;
                continue;
            }
            0 => texels.extend(std::iter::repeat_n(with(color, 0), count)),
            1 => texels.extend(std::iter::repeat_n(with(color, 7), count)),
            2 => {
                texels.push(with(color, (code >> 3) & 7));
                let (run, alpha) = match code & 7 {
                    0 => (0, 0),
                    1 => (4, 7),
                    2 => (3, 7),
                    3 => (2, 7),
                    4 => (5, 0),
                    5 => (4, 0),
                    6 => (3, 0),
                    _ => (2, 0),
                };
                texels.extend(std::iter::repeat_n(with(color, alpha), run));
            }
            _ => {
                texels.push(with(color, (code >> 3) & 7));
                texels.push(with(color, code & 7));
            }
        }
        at += 1;
    }
    texels.truncate(limit);
    texels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_and_single_texels_unpack_in_the_last_full_colour() {
        // A full red texel, two clear, three solid, one at alpha 3 then
        // two solid, and a pair at alpha 7 then 0.
        let packed = [0x00, 0xFF, 0x00, 0x02, 0x43, 0x9B, 0xF8];
        let texels = unpack(&packed, 16);
        let red = 0xF00;
        assert_eq!(texels[0], 0xFF00);
        assert_eq!(&texels[1..3], &[red, red]);
        assert_eq!(&texels[3..6], &[0xF000 | red; 3]);
        assert_eq!(texels[6], (3 << 13) | (1 << 12) | red);
        assert_eq!(&texels[7..9], &[0xF000 | red; 2]);
        assert_eq!(&texels[9..], &[0xF000 | red, red]);
    }

    #[test]
    fn unpacking_stops_at_the_glyph_size() {
        assert_eq!(unpack(&[0x7F], 4).len(), 4);
    }

    /// A glyph short of bytes is clear where they end, and one of a size a
    /// damaged file gives isn't made room for.
    #[test]
    fn a_glyph_is_its_size_or_none() {
        assert_eq!(glyph_rgba(&[0x41], 2, 1), Some(vec![255, 255, 255, 255, 0, 0, 0, 0]));
        assert_eq!(glyph_rgba(&[0x41], 60_000, 60_000), None);
    }
}
