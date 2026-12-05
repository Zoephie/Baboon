//! A Campaign Evolved preview built from the game's exported meshes, with the tool's JMS conventions.

use super::super::super::{TagEntry, TagSource};
use super::super::{ModelPreviewData, TagReader, model_preview_data, render_model_to_preview};
use super::meshes::{CevModelMeshes, cev_mesh_parts, resolve_ce_model_meshes};
use super::packages::CevMount;
use blam_tags::iostore::container_header::EIoContainerHeaderVersion;
use blam_tags::iostore::ue_types::EIoStoreTocVersion;
use blam_tags::{RenderModel, TagFile};

pub(super) const CEV_CV: EIoStoreTocVersion = EIoStoreTocVersion::ReplaceIoChunkHashWithIoHash;

pub(super) const CEV_HV: EIoContainerHeaderVersion =
    EIoContainerHeaderVersion::SoftPackageReferences;

/// Halo: Campaign Evolved model preview. Returns `None` when this isn't a CE
/// model (caller falls through to the classic render_model path); `Some(_)`
/// once we've recognized a CE `.model` (hlmt with a `skeleton model` ref
/// inside an IoStore container set), whether or not resolution succeeds.
pub(in crate::app::model_preview) fn load_campaign_evolved_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    high_detail: bool,
) -> Option<Result<ModelPreviewData, String>> {
    let reader = reader?;
    let mount = CevMount::of(&reader.source)?;
    if &model_tag.header.group_tag.to_be_bytes() != b"hlmt" {
        return None;
    }
    // Classic hlmt references a `render model`; CE references a `skeleton model`.
    let (_group, skel_ref) = model_tag.root().read_tag_ref_with_group("skeleton model")?;
    if skel_ref.trim().is_empty() {
        return None;
    }
    Some(build_campaign_evolved_preview(
        model_tag,
        entry,
        reader,
        mount,
        &skel_ref,
        high_detail,
    ))
}

fn build_campaign_evolved_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: &TagReader,
    mount: CevMount<'_>,
    skel_ref: &str,
    high_detail: bool,
) -> Result<ModelPreviewData, String> {
    let CevModelMeshes {
        skel,
        variants,
        mut meshes,
        render_path,
    } = resolve_ce_model_meshes(model_tag, entry, reader, mount, skel_ref, high_detail)?;
    let skipped = std::mem::take(&mut meshes.skipped);
    let (parts, static_parts, world_parts) = cev_mesh_parts(&meshes);

    // 5. Reconstruct the cross-game RenderModel and run the standard pipeline.
    let (render_model, render_meshes) =
        RenderModel::from_ue_meshes(&parts, &static_parts, &world_parts, &skel)
            .map_err(|e| e.to_string())?;
    // The reconstruction carries no part types or render-method indices of
    // its own, so every part it built draws.
    let preview = render_model_to_preview(
        &render_model,
        &render_meshes,
        super::super::load::PartRule::Every,
    );
    if preview.batches.is_empty() {
        return Err("Reconstructed CE model has no previewable geometry.".to_owned());
    }
    let mut data = model_preview_data(entry.key.clone(), render_path, preview, variants);
    data.notes.extend(cev_skipped_notes(skipped));
    Ok(data)
}

/// The meshes a Campaign Evolved model could not read, as the notes the
/// preview and the export list beside what they show.
pub(super) fn cev_skipped_notes(skipped: Vec<String>) -> impl Iterator<Item = String> {
    skipped
        .into_iter()
        .map(|why| format!("an Unreal mesh that would not read: {why}"))
}

/// Build a full-resolution JMS for a Campaign Evolved `hlmt` model by fusing
/// its Unreal render geometry (skeletal + **Nanite** static pieces) onto the
/// classic `skeleton_model` rig. Resolves the meshes as the preview does
/// ([`resolve_ce_model_meshes`]) but at full Nanite detail, and emits JMS —
/// the render-geometry half of model extraction (CE keeps render geometry in
/// Unreal, so there's no `render_model` tag to walk). Also returns a note for
/// each mesh that would not read, which the JMS is therefore without.
pub(in crate::app) fn campaign_evolved_render_jms(
    model_tag: &TagFile,
    entry: &TagEntry,
    source: &TagSource,
    skel_ref: &str,
) -> Result<(blam_tags::jms::JmsFile, Vec<String>), String> {
    // An extraction is a load of its own.
    let reader = &TagReader::new(source);
    let Some(mount) = CevMount::of(source) else {
        return Err("CE render extraction requires an IoStore container source.".to_owned());
    };
    let CevModelMeshes {
        skel, mut meshes, ..
    } = resolve_ce_model_meshes(model_tag, entry, reader, mount, skel_ref, true)?;
    let skipped = std::mem::take(&mut meshes.skipped);
    let (parts, static_parts, world_parts) = cev_mesh_parts(&meshes);
    // The composite writes each vertex's texture coordinates as `(u, 1 - v)`,
    // the same convention Chimp's standalone converters use.
    let jms = blam_tags::jms::JmsFile::from_ue_meshes(&parts, &static_parts, &world_parts, &skel)
        .map_err(|e| e.to_string())?;
    Ok((jms, cev_skipped_notes(skipped).collect()))
}

/// A Campaign Evolved `.model`: one that names a skeleton model.
pub(in crate::app::model_preview) fn is_campaign_evolved_model(tag: &TagFile) -> bool {
    tag.header.group_tag.to_be_bytes() == *b"hlmt"
        && tag
            .root()
            .read_tag_ref_with_group("skeleton model")
            .map(|(_, reference)| !reference.trim().is_empty())
            .unwrap_or(false)
}
