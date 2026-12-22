//! Object tags: the model an object names, its features, its colours and functions, and the weapons a unit holds.

use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::objects::objects::{HeldWeapons, ObjectLoad};
use crate::app::TagEntry;
use crate::app::TagNameIndex;
use crate::app::editor::object_default_variant;
use blam_tags::TagFile;
use super::jobs::PreviewLoadSettings;
use super::render_model::preview_model_tag;
use super::{TagReader, load_tag_preview};

/// Every later object names a `.model`, which previews as itself. The
/// object has the change colors, so nothing needs to go looking for it: its
/// own features, then what its unit holds, then what its variants attach
/// (the engine's: `objects::objects::ObjectLoad`).
pub(super) fn load_object(
    model_tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    let Some(reader) = reader else {
        return Err("Object preview requires a loaded source.".to_owned());
    };
    // Previewing the object itself again would come straight back here.
    let Some(model) = preview_model_tag(reader.source(), model_tag)? else {
        return Err("This object has no model to preview.".to_owned());
    };
    let model = &model;
    // `load_tag_preview`, not `load_model_preview`: the object's own load
    // already adds what that adds (the H4 colour grading, read once).
    let mut data = load_tag_preview(model, entry, names, Some(reader), settings)?;
    data.default_variant = object_default_variant(model_tag);
    let mut notes = std::mem::take(&mut data.notes);
    let object = ObjectLoad {
        reader,
        object: model_tag,
        model,
    };
    super::games::read_object_features(&object, &mut data, &mut notes);
    if reader.game() == Some(crate::core::game::GameId::Halo2) {
        data.halo2_jeep = blam_sim::objects::function_exports_halo2::Halo2JeepEngine::read(model_tag);
    }
    data.gen3_jeep = reader.game().and_then(|game| blam_sim::units::vehicle_type_human_jeep::JeepEngine::read(game, model_tag));
    if reader.rules().unit_weapons {
        let held = HeldWeapons {
            primary: settings.weapon.as_deref(),
            secondary: settings.secondary_weapon.as_deref(),
            equippable: settings.equippable.as_deref(),
        };
        // The variant the unit is made as: the one picked in the panel
        // (`weapon_variant`: a pick after the load asks for this load
        // again), else a placed object's (`variant_children`), else its
        // default (`""`), the preview's first selection; the hand marker is
        // found among that variant's markers, as the sound plan finds it.
        let variant = settings.weapon_variant.as_deref().or(settings.variant_children.as_deref()).unwrap_or_default();
        object.attach_unit_weapons(&mut data.object, &mut notes, &held, variant);
        object.attach_variant_children(&mut data.object, &mut notes, settings.variant_children.as_deref());
    }
    data.notes = notes;
    Ok(data)
}

/// `.weapon` tags of a loose folder, by path without the extension. The
/// extension matches in any letter case, as Windows names files, and linked
/// folders are not followed, so a link back up the tree cannot loop.
pub(in crate::app::model_preview) fn loose_weapon_paths(root: &std::path::Path) -> Vec<String> {
    walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("weapon"))
        })
        .filter_map(|entry| {
            let inner = entry.path().strip_prefix(root).ok()?.with_extension("");
            Some(crate::core::tag_path::relative_tag_path(&inner))
        })
        .collect()
}
