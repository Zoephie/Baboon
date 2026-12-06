//! Colour values without the UI: the `"r,g,b,a"` text a colour cell holds, and
//! the packed RGB and ARGB integers tags store.
//!
//! Hex text lives with the colour picker (`parse_hex_channels`); contrast and
//! luminance live in `ui_kit::themes::color_math`, beside the `Color32` they read.

/// How a packed ARGB value's alpha byte reads. Halo function colours store 0
/// there for "unset", so a swatch of one reads it as opaque; a colour field's
/// alpha is what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlphaRule {
    /// The alpha byte as stored: 0 is transparent.
    AsStored,
    /// An alpha byte of 0 reads as opaque.
    ZeroIsOpaque,
}

/// A packed `0x00RRGGBB` (or `0xAARRGGBB`, alpha ignored) as three bytes.
pub(crate) fn unpack_rgb_bytes(raw: u32) -> [u8; 3] {
    [((raw >> 16) & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8, (raw & 0xFF) as u8]
}

/// A packed `0x00RRGGBB` as unit floats, each byte over 255.
pub(crate) fn unpack_rgb(raw: u32) -> [f32; 3] {
    unpack_rgb_bytes(raw).map(|byte| byte as f32 / 255.0)
}

/// A packed `0xAARRGGBB` as unit floats in `[r, g, b, a]` order, its alpha read
/// by `alpha`.
pub(crate) fn unpack_argb(raw: u32, alpha: AlphaRule) -> [f32; 4] {
    let [r, g, b] = unpack_rgb(raw);
    let a = ((raw >> 24) & 0xFF) as f32 / 255.0;
    let a = match alpha {
        AlphaRule::ZeroIsOpaque if a == 0.0 => 1.0,
        _ => a,
    };
    [r, g, b, a]
}

/// A colour cell's `"r,g,b"` or `"r,g,b,a"` text as unit floats; a missing
/// alpha is 1. Every part must be a number, and there must be three or four.
pub(crate) fn parse_rgba_text(text: &str) -> Result<[f32; 4], String> {
    let values = text
        .split(',')
        .map(str::trim)
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("\"{text}\" is not a colour: every part must be a number"))?;
    match values.as_slice() {
        [r, g, b] => Ok([*r, *g, *b, 1.0]),
        [r, g, b, a] => Ok([*r, *g, *b, *a]),
        _ => Err(format!(
            "\"{text}\" is not a colour: it needs three or four parts, not {}",
            values.len()
        )),
    }
}

/// A colour as the `"r,g,b,a"` text a colour cell holds: each part as `f32`'s
/// `Display` writes it (`1`, not `1.0`), no spaces.
pub(crate) fn format_rgba_text([r, g, b, a]: [f32; 4]) -> String {
    format!("{r},{g},{b},{a}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Today's accepted and rejected inputs, pinned before the shader editor's
    /// copies were folded into this one parser.
    #[test]
    fn colour_text_takes_three_or_four_numbers_and_refuses_anything_else() {
        let accepted: [(&str, [f32; 4]); 5] = [
            ("1,0.5,0,0.25", [1.0, 0.5, 0.0, 0.25]),
            (" 1 , 0.5 , 0 ", [1.0, 0.5, 0.0, 1.0]),
            ("0.2, 0.4, 0.6, 1", [0.2, 0.4, 0.6, 1.0]),
            ("2,-1,0", [2.0, -1.0, 0.0, 1.0]),
            ("1e0,0,0,0", [1.0, 0.0, 0.0, 0.0]),
        ];
        for (text, rgba) in accepted {
            assert_eq!(parse_rgba_text(text), Ok(rgba), "{text}");
        }
        for text in ["", "1", "1,2", "1,2,3,4,5", "1,x,3", "1,,3,4", "r,g,b,a"] {
            assert!(parse_rgba_text(text).is_err(), "{text} parsed");
        }
    }

    #[test]
    fn colour_text_round_trips_through_its_format() {
        assert_eq!(format_rgba_text([1.0, 0.5, 0.0, 1.0]), "1,0.5,0,1");
        let rgba = [0.2, 0.4, 0.6, 0.8];
        assert_eq!(parse_rgba_text(&format_rgba_text(rgba)), Ok(rgba));
    }

    #[test]
    fn packed_colours_unpack_in_rgba_order_with_the_chosen_alpha_rule() {
        assert_eq!(unpack_rgb_bytes(0xFF33_6699), [0x33, 0x66, 0x99]);
        assert_eq!(unpack_rgb(0x00FF_0000), [1.0, 0.0, 0.0]);
        assert_eq!(unpack_argb(0x80FF_00FF, AlphaRule::AsStored), [1.0, 0.0, 1.0, 128.0 / 255.0]);
        assert_eq!(unpack_argb(0x00FF_FFFF, AlphaRule::AsStored)[3], 0.0);
        assert_eq!(unpack_argb(0x00FF_FFFF, AlphaRule::ZeroIsOpaque)[3], 1.0);
        assert_eq!(unpack_argb(0x40FF_FFFF, AlphaRule::ZeroIsOpaque)[3], 64.0 / 255.0);
    }
}
