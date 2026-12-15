//! Per-vertex streams beside the model's vertices, such as a game's PRT
//! coefficients: kept parallel to the vertices as overlays, cloth and
//! attached objects add to them. The games' streams are listed in
//! `load::games`; the GL preview's upload of them is `stream_upload`'s.

use crate::app::model_preview::data::RenderModelPreview;

pub(in crate::app::model_preview) use super::stream_kind::VertexStreamKind;

/// A stream a game's models carry beside their vertices.
pub(in crate::app::model_preview) trait VertexStream: Sync {
    fn kind(&self) -> VertexStreamKind;

    /// Whether `preview` carries it.
    fn present(&self, preview: &RenderModelPreview) -> bool;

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
