//! Halo 2's decorators' and Halo CE's detail objects' placements beside the
//! model's vertices: what their vertex shaders read that the preview's own
//! vertex does not carry.
//!
//! Halo 2's cache builder writes a quad's corners at its placement, each with
//! its offset from it and its axis (`sub_6B1770`: `va_billboard_offset` and
//! `va_billboard_axis`), and the vertex shader turns them to the eye. Halo
//! CE's detail objects keep their place, colour, and frame, type and corner
//! as a second colour (`d3dve_detail_object`). The preview's own vertices
//! hold the corners baked for Solid and Textured; the shaders' `POSITION0`
//! reads the placement from here instead.

use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::common::streams::{VertexStream};
use blam_sim::models::render_models::VertexStreamKind;
use blam_sim::models::render_models_dx9::DecoratorStreamVertex;


/// The stream, on a Halo 2 decorator set's or Halo CE detail object
/// collection's preview.
pub(in crate::app::model_preview) struct DecoratorStream;

impl VertexStream for DecoratorStream {
    fn kind(&self) -> VertexStreamKind {
        VertexStreamKind::Decorator
    }

    fn present(&self, preview: &RenderModelPreview) -> bool {
        !preview.decorator_stream.is_empty()
    }

    fn pad(&self, preview: &mut RenderModelPreview, count: usize) {
        if !preview.decorator_stream.is_empty() {
            let padded = preview.decorator_stream.len() + count;
            preview
                .decorator_stream
                .resize(padded, DecoratorStreamVertex::default());
        }
    }
}
