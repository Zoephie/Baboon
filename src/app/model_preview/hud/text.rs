//! Text widgets: the string each shows, written in the kit's own fonts.
//!
//! A text widget names a HUD message (`assault_rifle`, whose text is the
//! private-use character the weapon's outline is drawn as), or shows a
//! number the game gives it. The glyphs come from the kit's compiled font
//! package, `maps\fonts\font_package_x3.bin`, or for Halo 2 its font
//! files, `h2_fonts`, drawn a texel to a HUD unit (its screen is 960 high).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use super::read::{HudDefinition, HudGlobals, TextFormat, WidgetKind};
use super::scene::WidgetImage;
use blam_sim::bitmaps::bitmap_images::{Image, ImageTexels};
use crate::app::model_preview::load::TagReader;
use blam_sim::bitmaps::bitmap_texels::TextureImage;
use crate::core::font_package::{FontInfo, FontPackage, Glyph};

/// What stands in for a string the game fills in as it plays, which the
/// HUD's messages have no text for: the zone the player is in.
fn stand_in(input: &str) -> Option<&'static str> {
    match input {
        "chud_location_name" => Some("Location"),
        _ => None,
    }
}

/// What a number can be written with.
const NUMBER_CHARACTERS: &str = "0123456789+-.:mx[]";

/// One font's metrics and the glyphs the HUD's strings use.
struct HudFont {
    info: FontInfo,
    glyphs: HashMap<char, Glyph>,
    /// How many HUD units a texel covers.
    units_per_texel: f32,
}

/// The fonts and HUD messages a HUD's text widgets read, by font id.
#[derive(Default)]
pub(crate) struct HudText {
    fonts: HashMap<usize, HudFont>,
    /// The HUD messages the widgets name, by name.
    messages: HashMap<String, String>,
}

impl HudText {
    /// The messages `hud`'s text widgets name, from the globals' list, and
    /// the glyphs they and its numbers need.
    pub(crate) fn read(reader: &TagReader, hud: &HudDefinition, globals: &HudGlobals) -> Self {
        let widgets = || {
            hud.collections.iter().flat_map(|collection| &collection.widgets).filter_map(|widget| match &widget.kind {
                WidgetKind::Text { font, input, format } => Some((*font, input.as_str(), *format)),
                WidgetKind::Bitmap { .. } => None,
            })
        };
        let list = globals
            .text
            .as_deref()
            .and_then(|path| reader.load(path, "multilingual_unicode_string_list", *b"unic").ok())
            .and_then(|tag| blam_tags::string_list::read_string_list(&tag));
        let named: BTreeSet<&str> = widgets().filter(|(_, _, format)| !format.number).map(|(_, input, _)| input).collect();
        let mut messages: HashMap<String, String> = list
            .into_iter()
            .flat_map(|list| list.entries)
            .filter_map(|entry| {
                let id = entry.id?;
                if !named.contains(id.as_str()) {
                    return None;
                }
                Some((id, entry.texts.into_iter().next()??))
            })
            .collect();
        for input in named {
            if !messages.contains_key(input)
                && let Some(text) = stand_in(input)
            {
                messages.insert(input.to_owned(), text.to_owned());
            }
        }
        let mut wanted: HashMap<usize, BTreeSet<char>> = HashMap::new();
        for (font, input, format) in widgets() {
            let characters = wanted.entry(font).or_default();
            if format.number {
                characters.extend(NUMBER_CHARACTERS.chars());
            } else if let Some(message) = messages.get(input) {
                characters.extend(message.chars());
            }
        }
        // Halo CE writes its numbers in the game globals' digit sprites.
        if reader.source().game() == Some(crate::core::game::GameId::HaloCe) {
            let fonts = ce_digits(reader).map(|font| (0, font)).into_iter().collect();
            return Self { fonts, messages };
        }
        if reader.source().game() == Some(crate::core::game::GameId::Halo2) {
            let fonts = reader.kit_root().map_or_else(HashMap::new, |root| {
                wanted
                    .into_iter()
                    .filter_map(|(slot, characters)| {
                        let font = h2_font(&root, slot)?;
                        let glyphs = characters
                            .into_iter()
                            .filter_map(|character| Some((character, font.glyph(character)?)))
                            .collect();
                        Some((slot, HudFont { info: font.info.clone(), glyphs, units_per_texel: 1.0 }))
                    })
                    .collect()
            });
            return Self { fonts, messages };
        }
        let Some(package) = reader.kit_root().and_then(|root| font_package(&root)) else {
            return Self { fonts: HashMap::new(), messages };
        };
        let fonts = wanted
            .into_iter()
            .filter_map(|(id, characters)| {
                let (index, info) = package.font(id)?;
                let glyphs = characters
                    .into_iter()
                    .filter_map(|character| Some((character, package.glyph(index, character)?)))
                    .collect();
                let units_per_texel = 1.0 / info.scale.max(1) as f32;
                Some((id, HudFont { info: info.clone(), glyphs, units_per_texel }))
            })
            .collect();
        Self { fonts, messages }
    }

    /// Writes every font `by` times the size.
    pub(crate) fn scale(&mut self, by: f32) {
        for font in self.fonts.values_mut() {
            font.units_per_texel *= by;
        }
    }

    /// What a text widget shows: its message, or for a number, `value`
    /// (its scalar output), written as `format` says.
    pub(crate) fn string(&self, input: &str, format: TextFormat, value: f32) -> String {
        if format.number {
            // A count (rounds, grenades) is written as it is; any other
            // value runs 0 to 1, and reads better as a fraction of 100.
            let value = if super::layout::is_count(input) { value } else { value * NUMBER_AT_FULL };
            number_text(value, format)
        } else {
            self.messages.get(input).cloned().unwrap_or_default()
        }
    }

    /// `text` in font `font`, as an image a quad can draw; `None` where
    /// the font or every glyph is missing.
    pub(crate) fn image(&self, font: usize, text: &str) -> Option<WidgetImage> {
        let font_data = self.fonts.get(&font)?;
        let glyphs: Vec<&Glyph> = text.chars().filter_map(|character| font_data.glyphs.get(&character)).collect();
        if glyphs.is_empty() {
            return None;
        }
        let FontInfo { ascent, descent, .. } = font_data.info;
        // The line, grown to take in glyphs that reach past it (an icon
        // can be twice the line's height).
        let mut pen = 0;
        let (mut right, mut top, mut bottom) = (0, 0, ascent + descent);
        for glyph in &glyphs {
            right = right.max(pen + glyph.origin[0] + glyph.width as i32);
            top = top.min(ascent - glyph.origin[1]);
            bottom = bottom.max(ascent - glyph.origin[1] + glyph.height as i32);
            pen += glyph.advance;
        }
        let width = usize::try_from(right.max(pen)).ok()?.max(1);
        let height = usize::try_from(bottom - top).ok()?.max(1);
        let mut rgba = vec![0u8; width * height * 4];
        let mut pen = 0;
        for glyph in glyphs {
            let left = pen + glyph.origin[0];
            let top = ascent - glyph.origin[1] - top;
            for row in 0..glyph.height {
                let Ok(y) = usize::try_from(top + row as i32) else { continue };
                if y >= height {
                    break;
                }
                for column in 0..glyph.width {
                    let Ok(x) = usize::try_from(left + column as i32) else { continue };
                    if x >= width {
                        break;
                    }
                    let source = &glyph.rgba[(row * glyph.width + column) * 4..][..4];
                    blend_over(&mut rgba[(y * width + x) * 4..][..4], source);
                }
            }
            pen += glyph.advance;
        }
        let units = font_data.units_per_texel;
        let image = Image::Flat(TextureImage {
            rgba: Arc::new(rgba.into()),
            width,
            height,
            repeat_x: false,
            repeat_y: false,
            scale: [1.0, 1.0],
        });
        Some(WidgetImage {
            bitmap: (Arc::new(image), ImageTexels::Linear, None),
            uv: [1.0, 1.0, 0.0, 0.0],
            size: [width as f32 * units, height as f32 * units],
            reach: [width as f32 * units, height as f32 * units],
            meter_rounds: None,
        })
    }
}

/// Each kit's compiled font package, read once a session (by kit
/// folder): a HUD's edits never change it, and it's several megabytes.
static FONT_PACKAGES: std::sync::LazyLock<std::sync::Mutex<HashMap<std::path::PathBuf, Option<Arc<FontPackage>>>>> =
    std::sync::LazyLock::new(Default::default);

/// Halo 2's fonts, by kit folder and slot, read once a session.
type H2Fonts = HashMap<(std::path::PathBuf, usize), Option<Arc<crate::core::h2_font::H2Font>>>;
static H2_FONTS: std::sync::LazyLock<std::sync::Mutex<H2Fonts>> = std::sync::LazyLock::new(Default::default);

/// The kit's font package, the high-resolution one where it has both.
fn font_package(root: &std::path::Path) -> Option<Arc<FontPackage>> {
    let mut packages = FONT_PACKAGES.lock().ok()?;
    packages
        .entry(root.to_path_buf())
        .or_insert_with(|| FontPackage::load(root, true).or_else(|| FontPackage::load(root, false)).map(Arc::new))
        .clone()
}

/// The Halo 2 kit's font in `slot`.
fn h2_font(root: &std::path::Path, slot: usize) -> Option<Arc<crate::core::h2_font::H2Font>> {
    let mut fonts = H2_FONTS.lock().ok()?;
    fonts
        .entry((root.to_path_buf(), slot))
        .or_insert_with(|| crate::core::h2_font::H2Font::load(root, slot).map(Arc::new))
        .clone()
}

/// What each of Halo CE's digit sprites writes, in the sheet's order.
const CE_DIGITS: [char; 15] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '.', ':', '-', 'm', ' '];

/// Halo CE's numbers as a font: the sprites of the game globals' `hud
/// digits definition` (a `hud_number`), each set `screen digit width`
/// after the last, nudged by its `x offset` and `y offset`.
fn ce_digits(reader: &TagReader) -> Option<HudFont> {
    use blam_sim::tag_files::tag_fields::ref_path;
    let (path, digits) = super::read_ce::hud_digits(reader)?;
    let root = digits.root();
    let bitmap_path = ref_path(root, "digits bitmap")?;
    let bitmap = reader.load(&bitmap_path, "bitmap", *b"bitm").ok()?;
    // MCC's HUD art is made at twice the size.
    let texels = if super::read::has_flag(bitmap.root(), "flags", "hud scale 0.5") { 2 } else { 1 };
    let definition = blam_tags::bitmap::BitmapDefinition::from_tag(&bitmap);
    let sprites = &definition.sequences.first()?.sprites;
    // Each sprite's own image of the bitmap, read once each.
    let mut images: HashMap<i16, Option<Arc<Image>>> = HashMap::new();
    let int = |name: &str| root.read_int_any(name).and_then(|value| i32::try_from(value).ok()).unwrap_or(0);
    // A point and a colon are narrower than a digit.
    let digit = int("screen digit width");
    let advance_of = |character| {
        let width = match character {
            '.' => int("decimal point width"),
            ':' => int("colon width"),
            _ => digit,
        };
        if width == 0 { digit * texels } else { width * texels }
    };
    let nudge = [int("x offset") * texels, int("y offset") * texels];
    let mut glyphs = HashMap::new();
    let mut ascent = 0;
    for (character, sprite) in CE_DIGITS.into_iter().zip(sprites) {
        let index = sprite.bitmap_index.max(0);
        let image = images
            .entry(index)
            .or_insert_with(|| super::scene::read_hud_bitmap(reader, &bitmap_path, index).map(|(image, _, _)| image));
        let Some(Image::Flat(image)) = image.as_deref() else { continue };
        // Clamped to the image both ways, so a sprite with its edges
        // crossed or outside it (edited by hand) crops nothing.
        let [left, right, top, bottom] = sprite.pixel_rect(image.width as u32, image.height as u32);
        let clamp = |edge: f32, size: usize| (edge.round().max(0.0) as usize).min(size);
        let (x0, x1) = (clamp(left, image.width), clamp(right, image.width));
        let (y0, y1) = (clamp(top, image.height), clamp(bottom, image.height));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (width, height) = (x1 - x0, y1 - y0);
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in y0..y1 {
            rgba.extend_from_slice(&image.rgba[(y * image.width + x0) * 4..(y * image.width + x1) * 4]);
        }
        let height_texels = i32::try_from(height).unwrap_or(0);
        ascent = ascent.max(height_texels);
        glyphs.insert(
            character,
            Glyph { advance: advance_of(character), width, height, origin: [nudge[0], height_texels - nudge[1]], rgba },
        );
    }
    glyphs.remove(&' ');
    let info = FontInfo { name: path, ascent, descent: 0, scale: texels };
    Some(HudFont { info, glyphs, units_per_texel: 1.0 / texels as f32 })
}

/// `source` laid over `target`, both straight-alpha RGBA.
fn blend_over(target: &mut [u8], source: &[u8]) {
    let alpha = f32::from(source[3]) / 255.0;
    if alpha <= 0.0 {
        return;
    }
    let under = f32::from(target[3]) / 255.0 * (1.0 - alpha);
    let out = alpha + under;
    for channel in 0..3 {
        let mixed = (f32::from(source[channel]) * alpha + f32::from(target[channel]) * under) / out;
        target[channel] = mixed.round() as u8;
    }
    target[3] = (out * 255.0).round() as u8;
}

/// How many a number shows for a game value of 1: the preview's values
/// run 0 to 1, and a count reads better than a fraction.
const NUMBER_AT_FULL: f32 = 100.0;

/// `value` written as a text widget's `format` says.
pub(crate) fn number_text(value: f32, format: TextFormat) -> String {
    let mut text = if format.time {
        let seconds = value.max(0.0).round() as u32;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else if format.decimals > 0 {
        format!("{value:.*}", format.decimals)
    } else {
        format!("{:0width$}", value.round() as i64, width = format.digits)
    };
    if format.kudos && value >= 0.0 {
        text.insert(0, '+');
    }
    if format.meters {
        text.push('m');
    }
    if format.times {
        text.push('x');
    }
    if format.brackets {
        text = format!("[{text}]");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_their_widgets_flags() {
        let plain = TextFormat { number: true, ..TextFormat::default() };
        assert_eq!(number_text(100.0, plain), "100");
        assert_eq!(number_text(1.0, plain), "1", "a count of one is one");
        assert_eq!(number_text(6.0, TextFormat { digits: 3, ..plain }), "006");
        assert_eq!(number_text(50.0, TextFormat { kudos: true, ..plain }), "+50");
        assert_eq!(number_text(25.0, TextFormat { decimals: 1, meters: true, ..plain }), "25.0m");
        assert_eq!(number_text(75.0, TextFormat { time: true, ..plain }), "1:15");
        assert_eq!(number_text(12.0, TextFormat { brackets: true, times: true, ..plain }), "[12x]");
    }

    #[test]
    fn a_glyph_laid_over_clear_keeps_its_colour() {
        let mut target = [0, 0, 0, 0];
        blend_over(&mut target, &[255, 128, 0, 255]);
        assert_eq!(target, [255, 128, 0, 255]);
    }
}
