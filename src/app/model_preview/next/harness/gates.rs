//! Pixel comparisons for the gates. Owned by B-1.

/// Fail unless at most `max_diff_px` pixels of `a` and `b` differ by more
/// than `tol`.
pub fn assert_close(a: &[u8], b: &[u8], tol: f32, max_diff_px: usize) {
    let _ = (a, b, tol, max_diff_px);
    todo!("B-1")
}
