//! Views of vertex and index data as the bytes GL takes, and a slot's draw
//! range.

pub(in crate::app::model_preview) fn model_draw_range(
    index_start: u32,
    index_count: u32,
    total_indices: usize,
) -> Option<(i32, i32)> {
    let start = index_start as usize;
    let available = total_indices.checked_sub(start)?;
    let count = (index_count as usize).min(available);
    let count = count - count % 3;
    if count == 0 || count > i32::MAX as usize {
        return None;
    }
    let byte_offset = start.checked_mul(std::mem::size_of::<u32>())?;
    Some((i32::try_from(byte_offset).ok()?, count as i32))
}

/// A type whose values GL can take as raw bytes: every byte of it is
/// initialized, so it has no padding (between fields or after the last),
/// and every field is plain data (no pointers, references or niches).
///
/// # Safety
///
/// Implement it only for a `Copy` type with no padding bytes: a primitive
/// number, an array of such, or a `#[repr(C)]` struct of such whose fields
/// sum to its size with every field at its natural alignment. Each impl
/// says why its type has none.
pub(in crate::app::model_preview) unsafe trait GpuBytes: Copy {}

// SAFETY: primitive numbers: every bit pattern a value, every byte part of it.
unsafe impl GpuBytes for f32 {}
// SAFETY: as above.
unsafe impl GpuBytes for u32 {}
// SAFETY: as above.
unsafe impl GpuBytes for u16 {}
// SAFETY: as above.
unsafe impl GpuBytes for u8 {}
// SAFETY: as above.
unsafe impl GpuBytes for i32 {}
// SAFETY: an array lays its elements end to end with no padding between
// them, and an element with none of its own leaves none.
unsafe impl<T: GpuBytes, const N: usize> GpuBytes for [T; N] {}

// SAFETY: epaint's vertex is `repr(C)`: a position and a texture
// coordinate of two `f32`s each, then four colour bytes, 20 bytes at an
// alignment of 4, nothing between or after (the size is checked below).
unsafe impl GpuBytes for eframe::egui::epaint::Vertex {}
const _: () = assert!(std::mem::size_of::<eframe::egui::epaint::Vertex>() == 2 * 8 + 4);

/// `slice`'s elements as the bytes GL takes.
pub(in crate::app::model_preview) fn slice_bytes<T: GpuBytes>(slice: &[T]) -> &[u8] {
    // SAFETY: the slice's own `size_of_val(slice)` bytes, borrowed as long as
    // it is, and u8 has no alignment; `T: GpuBytes` has no padding, so every
    // byte is initialized.
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

/// A vertex array and the buffer it streams from, for a pass whose
/// `program` has just linked. When either cannot be made, what was made is
/// deleted, the program with it, so a failed setup leaks nothing.
///
/// # Safety
///
/// `gl` must be current, and `program` one of its programs that nothing else
/// holds yet.
pub(in crate::app::model_preview) unsafe fn stream_objects(
    gl: &eframe::glow::Context,
    program: eframe::glow::NativeProgram,
) -> Option<(eframe::glow::NativeVertexArray, eframe::glow::NativeBuffer)> {
    use eframe::glow::HasContext as _;
    // SAFETY: the caller has `gl` current and hands over `program`.
    unsafe {
        let Ok(vertex_array) = gl.create_vertex_array() else {
            gl.delete_program(program);
            return None;
        };
        let Ok(buffer) = gl.create_buffer() else {
            gl.delete_vertex_array(vertex_array);
            gl.delete_program(program);
            return None;
        };
        Some((vertex_array, buffer))
    }
}

/// A vertex array streaming from one buffer of packed floats, attribute `i`
/// of the pass's program reading `sizes[i]` of them in turn.
pub(in crate::app::model_preview) struct FloatStream {
    pub(in crate::app::model_preview) vertex_array: eframe::glow::NativeVertexArray,
    pub(in crate::app::model_preview) buffer: eframe::glow::NativeBuffer,
}

impl FloatStream {
    /// The vertex array and buffer for a pass whose `program` has just
    /// linked, laid out as `sizes` and left bound. When either cannot be
    /// made, what was made is deleted, the program with it
    /// ([`stream_objects`]).
    ///
    /// # Safety
    ///
    /// `gl` must be current, and `program` one of its programs that nothing
    /// else holds yet.
    pub(in crate::app::model_preview) unsafe fn new(
        gl: &eframe::glow::Context,
        program: eframe::glow::NativeProgram,
        sizes: &[i32],
    ) -> Option<Self> {
        // SAFETY: the caller has `gl` current and hands over `program`.
        unsafe {
            let (vertex_array, buffer) = stream_objects(gl, program)?;
            Self::lay_out(gl, vertex_array, buffer, sizes);
            Some(Self {
                vertex_array,
                buffer,
            })
        }
    }

    /// Binds `vertex_array` and `buffer`, attribute `i` reading `sizes[i]`
    /// floats, packed one after another, and leaves them bound.
    ///
    /// # Safety
    ///
    /// `gl` must be current, and the two objects its own.
    pub(in crate::app::model_preview) unsafe fn lay_out(
        gl: &eframe::glow::Context,
        vertex_array: eframe::glow::NativeVertexArray,
        buffer: eframe::glow::NativeBuffer,
        sizes: &[i32],
    ) {
        use eframe::glow::{self, HasContext as _};
        let float = std::mem::size_of::<f32>() as i32;
        let stride = sizes.iter().sum::<i32>() * float;
        // SAFETY: the caller has `gl` current.
        unsafe {
            gl.bind_vertex_array(Some(vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let mut offset = 0;
            for (attribute, &size) in sizes.iter().enumerate() {
                gl.enable_vertex_attrib_array(attribute as u32);
                gl.vertex_attrib_pointer_f32(
                    attribute as u32,
                    size,
                    glow::FLOAT,
                    false,
                    stride,
                    offset,
                );
                offset += size * float;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_indices_use_full_u32_offsets_and_counts() {
        let start = 70_002_u32;
        let count = 120_003_u32;
        assert_eq!(
            model_draw_range(start, count, 250_000),
            Some(((start * 4) as i32, count as i32))
        );
    }

    #[test]
    fn draw_range_clamps_to_complete_valid_triangles() {
        assert_eq!(model_draw_range(6, 10, 14), Some((24, 6)));
        assert_eq!(model_draw_range(20, 3, 14), None);
    }
}
