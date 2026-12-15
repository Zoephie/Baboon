//! The collision and physics overlays a model or object names.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::model_definitions::model_skeleton;
use blam_tags::{TagFile, paths::tag_ref_path};
use super::{TagReader, build_collision_preview, build_physics_preview};
use crate::app::export::geometry::ModelSkeleton;

/// The model's skeleton, worked out by the first overlay that needs it and
/// shared with the other: each read parses the whole render model, which the
/// load's reader cache does not cover.
pub(in crate::app::model_preview) type OverlaySkeleton = std::cell::OnceCell<Option<ModelSkeleton>>;

/// The `.model`'s collision layer, posed on its own skeleton, ready to merge
/// over the render preview. `Ok(None)` when the model names no collision
/// model; `Err` saying why when the one it names will not load or build,
/// which the overlay worker shows as a note.
pub(in crate::app::model_preview) fn hlmt_collision_overlay(
    model_tag: &TagFile,
    reader: &TagReader,
    skeleton: &OverlaySkeleton,
) -> Overlay {
    let Some(reference) = tag_ref_path(&model_tag.root(), "collision model") else {
        return Ok(None);
    };
    let collision = reader
        .load(&reference, "collision_model", *b"coll")
        .map_err(|error| format!("Could not load {reference}.collision_model: {error}"))?;
    let skeleton = skeleton.get_or_init(|| model_skeleton(&reader.reread(), model_tag));
    let built = build_collision_preview(&collision, skeleton.as_ref().map(|s| s.nodes()));
    built
        .map(Some)
        .map_err(|error| format!("{reference}.collision_model: {error}"))
}

/// An overlay built off a model: none when the model names nothing to draw,
/// and why when it names something that would not build.
pub(in crate::app::model_preview) type Overlay = Result<Option<LoadedRenderModel>, String>;

/// The `.model`'s physics layer, likewise. Reads both spellings the H2-era
/// definitions used (`physics_model` and `physics model`); the legacy H2
/// `physics` (`phys`) reference is deliberately not resolved — it is not a
/// `phmo` and has no shapes to draw.
pub(in crate::app::model_preview) fn hlmt_physics_overlay(
    model_tag: &TagFile,
    reader: &TagReader,
    skeleton: &OverlaySkeleton,
) -> Overlay {
    let root = model_tag.root();
    let Some(reference) =
        tag_ref_path(&root, "physics_model").or_else(|| tag_ref_path(&root, "physics model"))
    else {
        return Ok(None);
    };
    let physics = reader
        .load(&reference, "physics_model", *b"phmo")
        .map_err(|error| format!("Could not load {reference}.physics_model: {error}"))?;
    let skeleton = skeleton.get_or_init(|| model_skeleton(&reader.reread(), model_tag));
    let built = build_physics_preview(&physics, skeleton.as_ref().map(|s| s.nodes()));
    built
        .map(|mut preview| {
            preview.joint_limits = crate::app::model_preview::pose::read_joint_limits(&physics, reader.source().game());
            Some(preview)
        })
        .map_err(|error| format!("{reference}.physics_model: {error}"))
}
