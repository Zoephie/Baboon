//! The gen3 shaders' baked PRT coefficients as a vertex stream: uploaded for
//! the GL passes, and kept parallel to the vertices as attachments add to them.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::render_models::{VertexStream};
use blam_sim::models::render_models::VertexStreamKind;

/// The gen3 shaders' baked PRT coefficients, beside the model's vertices.
pub(in crate::app::model_preview) struct Gen3PrtStream;

impl VertexStream for Gen3PrtStream {
    fn kind(&self) -> VertexStreamKind {
        VertexStreamKind::Gen3Prt
    }

    fn present(&self, preview: &LoadedRenderModel) -> bool {
        preview.gen3.prt.is_some()
    }

    fn pad(&self, preview: &mut LoadedRenderModel, count: usize) {
        if let Some(prt) = preview.gen3.prt.as_mut() {
            prt.pad(count);
        }
    }

    /// An attached object's own coefficients where it has them for every
    /// vertex; else padding.
    fn append_attached(
        &self,
        preview: &mut LoadedRenderModel,
        attached: &LoadedRenderModel,
        count: usize,
    ) {
        if let Some(prt) = preview.gen3.prt.as_mut() {
            match attached
                .gen3
                .prt
                .as_ref()
                .filter(|own| own.vertices.len() == count)
            {
                Some(own) => prt.append(own),
                None => prt.pad(count),
            }
        }
    }
}
