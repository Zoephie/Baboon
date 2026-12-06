//! The panic guards around each feature reader: a reader that crashes leaves a note, and the preview loads without it.

use crate::app::model_preview::data::RenderModelPreview;

/// Read one feature of a preview: a broken tag that panics its reader costs
/// that feature, noted as `what`, never the geometry.
pub(in crate::app::model_preview) fn feature<T: Default>(
    notes: &mut Vec<String>,
    what: &str,
    read: impl FnOnce() -> T,
) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|panic| {
        note_crash(notes, what, panic.as_ref());
        T::default()
    })
}

/// [`feature`] for a reader that adds to the preview itself, such as a held
/// weapon's geometry: a panic puts the preview back as it was, so nothing is
/// left half merged.
///
/// The vertices and indices, by far the most of a preview, are not copied to
/// put back: readers only append to them, so a panic cuts them back to their
/// lengths before. Everything else is copied whole, as readers do rewrite it
/// (bounds, regions, a feature list).
pub(in crate::app::model_preview) fn feature_into<T: Default>(
    notes: &mut Vec<String>,
    what: &str,
    preview: &mut RenderModelPreview,
    read: impl FnOnce(&mut RenderModelPreview) -> T,
) -> T {
    let (vertex_count, index_count) = (preview.vertices.len(), preview.indices.len());
    let vertices = std::mem::take(&mut preview.vertices);
    let indices = std::mem::take(&mut preview.indices);
    let before = preview.clone();
    preview.vertices = vertices;
    preview.indices = indices;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(preview))).unwrap_or_else(
        |panic| {
            let mut vertices = std::mem::take(&mut preview.vertices);
            let mut indices = std::mem::take(&mut preview.indices);
            vertices.truncate(vertex_count);
            indices.truncate(index_count);
            *preview = before;
            preview.vertices = vertices;
            preview.indices = indices;
            note_crash(notes, what, panic.as_ref());
            T::default()
        },
    )
}

pub(super) fn note_crash(notes: &mut Vec<String>, what: &str, panic: &(dyn std::any::Any + Send)) {
    let detail = crate::app::shell::worker::panic_detail(panic);
    notes.push(format!("{what}: the reader crashed ({detail})"));
}
