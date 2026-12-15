//! Preview geometry derived from non-render tags is the engine's
//! (`geometry::derived_geometry`: collision models, physics models,
//! structure BSPs and ASS scenes); loading a collision or physics tag as a
//! preview of its own stays here.

use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::data::model_preview_data;
use crate::app::TagEntry;
use crate::app::export::owning_model_skeleton;
use blam_tags::TagFile;
use super::TagReader;

pub(in crate::app) use blam_sim::geometry::derived_geometry::*;
pub(in crate::app::model_preview) use blam_sim::geometry::derived_geometry::{
    collision_model_geometry as build_collision_preview, physics_model_geometry as build_physics_preview,
    structure_bsp_geometry as build_sbsp_preview,
};

/// Collision and physics tags carry no render geometry of their own —
/// their preview is derived: collision BSPs walked into triangles, physics
/// primitives tessellated. Posed on the owning `.model`'s skeleton when
/// one is beside them, unposed otherwise.
pub(super) fn load_collision_or_physics(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
) -> Result<ModelPreviewData, String> {
    let group = model_tag.header.group_tag.to_be_bytes();
    let skeleton = reader.and_then(|reader| owning_model_skeleton(&reader.reread(), reader.source(), entry));
    let nodes = skeleton.as_ref().map(|skeleton| skeleton.nodes());
    let preview = if &group == b"coll" {
        build_collision_preview(model_tag, nodes)?
    } else {
        build_physics_preview(model_tag, nodes)?
    };
    Ok(model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests;
