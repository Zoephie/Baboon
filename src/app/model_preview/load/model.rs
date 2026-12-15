//! Model tags: the render model a `.model` names, its variants and instance groups, and its overlay shaders.

use blam_sim::models::models::LoadedRenderModel;
use crate::app::{
    model_preview::data::{ModelPreviewData, model_preview_data}, TagEntry,
    TagEntryLocation, TagNameIndex, file_entry_key, read_entry,
};
use blam_tags::{TagFile, paths::{group_tag_to_extension, resolve_tag_path}};
use super::render_model::build_render_preview_at;
use blam_sim::models::models::{read_model_variants, read_variant_instances};
use super::{TagReader, add_overlay_shaders, feature_into};

/// A `.model`: the render model it names, the hologram and shield shaders it
/// lays over that, its variants' instances, and, when the `.model` itself is
/// open, what its variants attach.
pub(super) fn load_model(
    model_tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    reader: Option<&TagReader>,
    detail_level: Option<usize>,
) -> Result<ModelPreviewData, String> {
    let (render_entry, normalized, render_tag) = read_model_render(model_tag, names, reader)?;
    let game = reader.and_then(|reader| reader.source().game());
    let mut preview = build_render_preview_at(&render_tag, game, detail_level)?;
    if preview.batches.is_empty() {
        return Err("Referenced render_model has no previewable draw batches.".to_owned());
    }
    preview.lod_model = super::stand_in::append_lod_model(model_tag, reader.map(|reader| &**reader), &mut preview);
    preview.imposter = super::imposter::append_imposter(model_tag, reader.map(|reader| &**reader), &mut preview);
    add_overlay_shaders(model_tag, &mut preview);
    // The collision/physics overlays are not built here: walking the
    // collision BSP and tessellating the physics shapes is slow, and a
    // toggle would rebuild the merge each time. `maybe_request_model_overlays`
    // builds them once on a worker after this load lands, and the toggles are
    // draw-time filters from then on.
    let takes_all = reader.is_some_and(|reader| reader.rules().none_instance_takes_all);
    preview.instances.variants =
        read_variant_instances(model_tag, &preview.instances.names, takes_all);
    let mut data = model_preview_data(
        render_entry.key,
        normalized,
        preview,
        read_model_variants(model_tag),
    );
    // The `.model` opened itself lists what its variants attach. An object
    // reaches here for its `.model` and attaches them once it has read its own.
    let opened = entry.group_tag == u32::from_be_bytes(*b"hlmt");
    let reader = reader.filter(|reader| reader.rules().unit_weapons);
    if let Some(reader) = reader.filter(|_| opened) {
        let preview = std::sync::Arc::make_mut(&mut data.object.model);
        let variants = &mut data.object.variants;
        let attach = |preview: &mut LoadedRenderModel| {
            crate::app::model_preview::weapons::variants::attach_variant_objects(
                reader, model_tag, variants, preview, None,
            )
        };
        data.attached.extend(feature_into(
            &mut data.object.notes,
            "the variants' children",
            preview,
            attach,
        ));
    }
    Ok(data)
}

/// The render model a `.model` names, found in the loose-folder kit: its
/// entry, its path without the extension, and the tag read.
pub(super) fn read_model_render(
    model_tag: &TagFile,
    names: &TagNameIndex,
    reader: Option<&TagReader>,
) -> Result<(TagEntry, String, TagFile), String> {
    let Some((group_tag, rel_path)) = model_tag.root().read_tag_ref_with_group("render model")
    else {
        return Err("This model tag has no render model reference.".to_owned());
    };
    if rel_path.trim().is_empty() {
        return Err("This model tag has an empty render model reference.".to_owned());
    }
    let Some((reader, root)) =
        reader.and_then(|reader| Some((reader, reader.source().loose_root()?)))
    else {
        return Err("Render model preview requires a loaded loose-folder editing kit.".to_owned());
    };
    let extension = names
        .name_for(group_tag)
        .or_else(|| group_tag_to_extension(group_tag))
        .unwrap_or("render_model");
    let mut normalized = rel_path;
    if let Some(stripped) = normalized.strip_suffix(&format!(".{extension}")) {
        normalized = stripped.to_owned();
    }
    let path = resolve_tag_path(root, &normalized, extension);
    if !path.exists() {
        return Err(format!(
            "Referenced render_model was not found: {}",
            path.display()
        ));
    }
    let render_entry = TagEntry {
        key: file_entry_key(&path),
        display_path: format!("{normalized}.{extension}"),
        group_tag,
        group_name: crate::core::source::indexed_group_name(names, group_tag),
        location: TagEntryLocation::LooseFile(path),
    };
    let render_tag =
        read_entry(reader.source(), &render_entry).map_err(|error| error.to_string())?;
    Ok((render_entry, normalized, render_tag))
}
