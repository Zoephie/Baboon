//! Per-vertex streams beside the model's vertices, such as a game's PRT
//! coefficients: uploaded into the slot's own buffer with their attributes,
//! and kept parallel to the vertices as overlays, cloth and attached objects
//! add to them. The games' streams are listed in `load::games`.

use crate::app::model_preview::data::RenderModelPreview;
use eframe::glow;

/// Which stream: what a pipeline asks for when it draws by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum VertexStreamKind {
    /// The dx9 `Prt` layer's clusters and weights.
    Dx9Prt,
    /// The gen3 shaders' baked coefficients.
    Gen3Prt,
    /// Halo 2's decorators' and Halo CE's detail objects' placements, for
    /// their vertex shaders.
    Decorator,
}

/// A stream a game's models carry beside their vertices.
pub(in crate::app::model_preview) trait VertexStream: Sync {
    fn kind(&self) -> VertexStreamKind;

    /// Whether `preview` carries it.
    fn present(&self, preview: &RenderModelPreview) -> bool;

    /// Upload `preview`'s into `buffer` and point the stream's attributes at
    /// it, or turn them off where `preview` has none.
    ///
    /// # Safety
    ///
    /// The slot's vertex array must be bound, in the current context.
    unsafe fn upload(
        &self,
        gl: &glow::Context,
        preview: &RenderModelPreview,
        buffer: glow::NativeBuffer,
    );

    /// Stay parallel to `count` added vertices that have none of it.
    fn pad(&self, preview: &mut RenderModelPreview, count: usize);

    /// Take on an attached object's own for its `count` vertices, or pad.
    fn append_attached(
        &self,
        preview: &mut RenderModelPreview,
        _attached: &RenderModelPreview,
        count: usize,
    ) {
        self.pad(preview, count);
    }
}

/// Uploads `data` into `buffer` and points each of `attributes` (location,
/// float count, byte offset) into it at `stride`, or turns them all off when
/// there is no data.
///
/// # Safety
///
/// `gl` must be current on this thread, `buffer` made in it and alive, and
/// the vertex array the attributes belong to bound.
pub(in crate::app::model_preview) unsafe fn upload_float_stream<T: crate::app::model_preview::gl::buffer::GpuBytes>(
    gl: &glow::Context,
    buffer: glow::NativeBuffer,
    data: Option<&[T]>,
    stride: i32,
    attributes: &[(u32, i32, i32)],
) {
    use glow::HasContext as _;
    unsafe {
        match data {
            Some(data) => {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
                gl.buffer_data_u8_slice(
                    glow::ARRAY_BUFFER,
                    crate::app::model_preview::gl::buffer::slice_bytes(data),
                    glow::STATIC_DRAW,
                );
                for &(attribute, size, offset) in attributes {
                    gl.enable_vertex_attrib_array(attribute);
                    gl.vertex_attrib_pointer_f32(attribute, size, glow::FLOAT, false, stride, offset);
                }
            }
            None => {
                for &(attribute, ..) in attributes {
                    gl.disable_vertex_attrib_array(attribute);
                }
            }
        }
    }
}
