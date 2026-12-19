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

use super::font_package::{FontInfo, Glyph, glyph_rgba, u16_at, u32_at};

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
        let rgba = glyph_rgba(self.data.get(start..start.checked_add(usize::from(length))?)?, width, height)?;
        Some(Glyph { advance: i32::from(advance), width, height, origin: [i32::from(left), i32::from(top)], rgba })
    }

    fn glyph_index(&self, code: usize) -> Option<usize> {
        usize::try_from(u32_at(&self.data, CHARACTERS + code * 4)?).ok()
    }
}
