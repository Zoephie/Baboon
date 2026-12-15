//! Halo 4's colour grading lookup, as the final composite reads it.

/// `SetColorGradingParameters` (X360 0x829B78E0): a lookup of `size` texels
/// a side is read at `x (size - 1) / size + 0.5 / size`, its texel centres.
pub(in crate::app::model_preview) fn h4_grading_scale_offset(
    size: [usize; 3],
) -> ([f32; 3], [f32; 3]) {
    let scale = size.map(|side| (side.max(1) as f32 - 1.0) / side.max(1) as f32);
    let offset = size.map(|side| 0.5 / side.max(1) as f32);
    (scale, offset)
}
