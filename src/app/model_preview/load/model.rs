//! Model tags: the render model a `.model` names, found in the kit, loaded by
//! the engine (`models::model_definitions::model_object`) with its variants,
//! instance groups and overlay shaders; what its variants attach.

use blam_sim::models::models::LoadedRenderModel;
use crate::app::{
    model_preview::data::ModelPreviewData, TagEntry,
    TagEntryLocation, TagNameIndex, file_entry_key, read_entry,
};
use blam_tags::{TagFile, paths::{group_tag_to_extension, resolve_tag_path}};
use super::{TagReader, feature_into};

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
    let rules = reader.map_or(&blam_sim::game::game_rules::LoadRules::DEFAULT, |reader| &reader.rules().load);
    let object = blam_sim::models::model_definitions::model_object(
        model_tag,
        &render_tag,
        &normalized,
        reader.map(|reader| &**reader),
        rules,
        detail_level,
    )?;
    let mut data = ModelPreviewData::of(render_entry.key, object);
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
