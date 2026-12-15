//! Object tags: the model an object names, its features, its colours and functions, and the weapons a unit holds.

use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::objects::object_functions::read_change_colors;
use crate::app::TagEntry;
use crate::app::TagNameIndex;
use crate::app::editor::object_default_variant;
use blam_tags::TagFile;
use super::jobs::PreviewLoadSettings;
use super::render_model::preview_model_tag;
use super::{TagReader, feature, feature_into, load_tag_preview};

/// Every later object names a `.model`, which previews as itself. The
/// object has the change colors, so nothing needs to go looking for it: its
/// own features, then what its unit holds, then what its variants attach.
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
    object.read_features(&mut data, &mut notes);
    let weapons_family = reader.rules().unit_weapons;
    if weapons_family {
        object.attach_unit_weapons(&mut data, &mut notes, settings);
        // A placed object: its variant's children alone, as the game makes
        // them (`object_create_children`, H2 MCC Sapien 0x9CB360).
        let only = settings.variant_children.as_deref().map(|wanted| {
            crate::app::model_preview::weapons::variants::placed_variant_index(&data.variants, wanted, data.default_variant.as_deref())
        });
        let preview = std::sync::Arc::make_mut(&mut data.object.model);
        let variants = &mut data.object.variants;
        let attach = |preview: &mut LoadedRenderModel| {
            crate::app::model_preview::weapons::variants::attach_variant_objects(
                reader, model, variants, preview, only,
            )
        };
        data.attached.extend(feature_into(
            &mut notes,
            "the variants' children",
            preview,
            attach,
        ));
    }
    data.notes = notes;
    Ok(data)
}

/// A later object being previewed: the kit, the object's own tag, and the
/// `.model` it names.
pub(super) struct ObjectLoad<'a> {
    pub(super) reader: &'a TagReader,
    pub(super) object: &'a TagFile,
    pub(super) model: &'a TagFile,
}

impl ObjectLoad<'_> {
    /// The object's change colors, functions and its game's own features,
    /// each noted if its reader crashes.
    fn read_features(&self, data: &mut ModelPreviewData, notes: &mut Vec<String>) {
        super::games::read_object_features(self, data, notes);
    }

    /// The object's change colors, then its functions.
    pub(super) fn read_colors_and_functions(
        &self,
        data: &mut ModelPreviewData,
        notes: &mut Vec<String>,
    ) {
        let Self {
            reader,
            object: model_tag,
            model,
        } = *self;
        // Game Shaders' alone (`TagReader::game_shaders`).
        if !reader.game_shaders() {
            return;
        }
        data.change_colors = feature(notes, "its change colors", || read_change_colors(model_tag));
        let functions = || blam_sim::objects::object_functions::read_object_functions_for(reader.source().game(), model_tag, Some(model));
        data.object_functions = feature(notes, "its functions", functions);
        // The shield, which a play of its shield effects runs
        // (`functions::shield`, confirmed per game in its MCC binaries).
        data.shield = match reader.source().game() {
            Some(crate::core::game::GameId::Halo3 | crate::core::game::GameId::Halo3Odst) => blam_sim::objects::object_functions::read_halo3_shield_rules(model),
            Some(crate::core::game::GameId::HaloReach | crate::core::game::GameId::Halo4) => blam_sim::objects::object_functions::read_reach_shield_rules(model),
            Some(crate::core::game::GameId::Halo2) => blam_sim::objects::object_functions::read_halo2_shield_rules(model),
            _ => None,
        };
        // Under the names the Effects card lists them by.
        if let Some(rules) = data.shield.as_mut() {
            let effects = blam_sim::effects::effects::object_effects(reader, model_tag);
            let listed: Vec<String> = effects.iter().map(|effect| effect.scale_by.clone()).collect();
            rules.adopt_names(&listed, |path| effects.iter().find(|effect| effect.path.eq_ignore_ascii_case(path)).map(|effect| effect.scale_by.clone()));
        }
    }

    /// What a biped holds: the settings' primary in its right hand and
    /// secondary in its left, each noted if it will not attach.
    fn attach_unit_weapons(
        &self,
        data: &mut ModelPreviewData,
        notes: &mut Vec<String>,
        settings: &PreviewLoadSettings,
    ) {
        let Self {
            reader,
            object: model_tag,
            ..
        } = *self;
        let legacy_weapon_ik = reader.rules().legacy_weapon_ik;
        let known = settings.equippable.as_deref();
        let is_biped = model_tag.header.group_tag == u32::from_be_bytes(*b"bipd");
        let weapons = feature(notes, "the unit's weapons", || {
            is_biped.then(|| crate::app::model_preview::weapons::unit_weapons(reader, model_tag, known))
        });
        if let Some(weapons) = weapons {
            let preview = std::sync::Arc::make_mut(&mut data.object.model);
            let primary = settings.weapon.as_deref();
            let secondary = settings.secondary_weapon.as_deref();
            for (path, left, owner) in [(primary, false, 1), (secondary, true, 2)] {
                let Some(path) = path else {
                    continue;
                };
                // `unit_apply_ik` leaves two weapons in their own hands.
                let ik = (secondary.is_none() && legacy_weapon_ik).then_some(&weapons);
                let attach = |preview: &mut LoadedRenderModel| {
                    crate::app::model_preview::weapons::attach_weapon(
                        reader, model_tag, path, left, owner, ik, preview,
                    )
                };
                // Outer `None` is a crash, which `feature_into` has already
                // noted under the weapon's name: one note per failure.
                let what = format!("the weapon {path}");
                let attached = feature_into(notes, &what, preview, |preview| Some(attach(preview)));
                if let Some(attached) = attached {
                    if attached.is_none() {
                        notes.push(format!("the weapon {path} could not be attached"));
                    }
                    data.attached.extend(attached);
                }
            }
            data.weapons = Some(weapons);
        }
    }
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
