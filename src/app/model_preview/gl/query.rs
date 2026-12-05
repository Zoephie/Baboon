//! Reading GL query objects back.

use eframe::glow::{self, HasContext as _};

/// How many samples passed during `query`, a `SAMPLES_PASSED` query already
/// ended. It waits for the result.
///
/// glow's plain reads take the EXT entry point below GL 4.5, which panics on
/// a Mac, so this asks the core entry point, whose last argument is a byte
/// offset into the buffer bound to `GL_QUERY_BUFFER`, or the address the
/// result is written to when none is bound.
///
/// # Safety
///
/// The context must be current on this thread, and no buffer may be bound to
/// `GL_QUERY_BUFFER`.
pub(in crate::app::model_preview) unsafe fn samples_passed(
    gl: &glow::Context,
    query: glow::NativeQuery,
) -> u64 {
    let mut passed = 0_u64;
    // SAFETY: nothing in the preview binds a query buffer, egui_glow never
    // does, and a Mac's GL 4.1 has no query buffer objects at all, so the
    // offset is the address of `passed`, which outlives the call and holds a
    // u64, the width QUERY_RESULT is read at.
    unsafe {
        gl.get_query_parameter_u64_with_offset(query, glow::QUERY_RESULT, &raw mut passed as usize);
    }
    passed
}
