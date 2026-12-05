//! Test-only Halo 2 range helpers: the range checks the editing and h2 tests read function bytes with.

use super::*;
use blam_tags::tag_function::h2::flags as h2_flags;

/// The range control a row offers, for a scalar function only: a color
/// function's bytes 4-19 hold its colors, not a range, so a range written there
/// overwrote color slot 1 (the engine's `set_clamp_range` refuses the same).
pub(super) fn h2_range_control_for_row(row: &ShaderGridRow) -> Option<H2RangeControl> {
    h2_range_control_candidate(row).filter(|control| match control {
        H2RangeControl::Existing { data, .. } => !h2_is_color_function(data),
        H2RangeControl::Create { data, .. } => !h2_is_color_function(data),
    })
}

pub(in crate::app::editor::shader) fn h2_function_range_enabled(data: &[u8]) -> bool {
    data.get(1)
        .copied()
        .is_some_and(|flags| flags & h2_flags::RANGE != 0)
}

pub(in crate::app::editor::shader) fn h2_function_range_value(data: &[u8]) -> Option<f32> {
    Some(f32::from_le_bytes(data.get(8..12)?.try_into().ok()?))
}


/// Whether H2 function bytes describe a color function: the flags' high nibble
/// is its color count, zero for a scalar.
pub(super) fn h2_is_color_function(data: &[u8]) -> bool {
    data.get(1)
        .is_some_and(|flags| flags >> h2_flags::COLOR_GRAPH_TYPE_SHIFT != 0)
}

/// `data` with its range turned on or off and its range value set. A color
/// function is returned unchanged: it has no range.
pub(in crate::app::editor::shader) fn h2_function_data_with_range(
    data: &[u8],
    enabled: bool,
    value: Option<f32>,
) -> Vec<u8> {
    if h2_is_color_function(data) {
        return data.to_vec();
    }
    let mut next = data.to_vec();
    if next.len() < 12 {
        next.resize(12, 0);
    }
    if enabled {
        next[1] |= h2_flags::RANGE;
    } else {
        next[1] &= !h2_flags::RANGE;
    }
    if let Some(value) = value {
        next[8..12].copy_from_slice(&value.to_le_bytes());
    }
    next
}
