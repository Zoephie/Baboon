//! The flat colours a preview draws untextured materials with, which the
//! Model Library's thumbnails share.

/// The flat colour of material `index`, red, green and blue.
pub(in crate::app) fn material_color(index: u16) -> [u8; 3] {
    const COLORS: &[(u8, u8, u8)] = &[
        (132, 168, 188),
        (176, 166, 128),
        (142, 182, 150),
        (180, 136, 134),
        (150, 145, 190),
        (186, 154, 104),
        (126, 174, 176),
    ];
    let (r, g, b) = COLORS[index as usize % COLORS.len()];
    [r, g, b]
}
