//! What Halo CE's gbxmodels add to a render model as it is built.

use crate::app::model_preview::data::RenderModelPreview;
use blam_tags::TagFile;

/// A gbxmodel's `shaders` run parallel to its materials.
pub(in crate::app::model_preview) fn read_shader_permutations(
    render_tag: &TagFile,
    preview: &mut RenderModelPreview,
) {
    let Some(shaders) = render_tag
        .root()
        .field("shaders")
        .and_then(|field| field.as_block())
    else {
        return;
    };
    for (index, material) in preview.materials.iter_mut().enumerate() {
        let permutation = shaders
            .element(index)
            .and_then(|shader| shader.read_int_any("permutation"));
        material.ce.permutation = usize::try_from(permutation.unwrap_or(0)).unwrap_or(0);
    }
}
