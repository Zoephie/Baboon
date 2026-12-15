//! Halo 2's PRT clusters and weights as a vertex stream: uploaded for the GL
//! passes, and kept parallel to the vertices as attachments add to them.

use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::common::streams::{VertexStream};
use blam_sim::models::render_models::VertexStreamKind;

/// Halo 2's PRT clusters and weights, beside the model's vertices.
pub(in crate::app::model_preview) struct H2PrtStream;

impl VertexStream for H2PrtStream {
    fn kind(&self) -> VertexStreamKind {
        VertexStreamKind::Dx9Prt
    }

    fn present(&self, preview: &RenderModelPreview) -> bool {
        preview.h2.prt.is_some()
    }

    /// Halo 2 lights its PRT clusters model-wide: what is added has none.
    fn pad(&self, preview: &mut RenderModelPreview, count: usize) {
        if let Some(prt) = preview.h2.prt.as_mut() {
            prt.pad(count);
        }
    }
}
