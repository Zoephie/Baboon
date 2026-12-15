//! A model variant's child objects, `model_variant_create_children`'s list,
//! attached at their markers.

use crate::app::tag_path;
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::fields::holder_of;
use crate::app::model_preview::load::build_render_preview;
use crate::app::{
    model_preview::{data::{ModelVariantPreview, RenderModelPreview}, load::TagReader},
    editor::object_default_variant,
};
use super::attached::{AttachedObject, AttachedTags, fold_attached};
use crate::app::model_preview::common::marker::MarkerFrame;
use blam_tags::{TagFile, TagStruct};
use std::sync::Arc;

/// The first owner a variant's child object takes, after the two hands.
const FIRST_CHILD_OWNER: u8 = 3;

/// One entry of a variant's `objects`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct VariantObject {
    parent_marker: String,
    child_marker: String,
    child_variant: String,
    group: u32,
    path: String,
}

/// Each variant's `objects`, `model_variant_create_children`'s list.
fn variant_objects(model: &TagFile) -> Vec<Vec<VariantObject>> {
    let name = |entry: TagStruct<'_>, field: &str| entry.read_string_id(field).unwrap_or_default();
    elements(model.root(), "variants")
        .iter()
        .map(|variant| {
            let read = |entry: &TagStruct<'_>| {
                let (group, path) = entry.read_tag_ref_with_group("child object")?;
                (!path.is_empty()).then(|| VariantObject {
                    parent_marker: name(*entry, "parent marker"),
                    child_marker: name(*entry, "child marker"),
                    child_variant: name(*entry, "child variant name"),
                    group,
                    path,
                })
            };
            elements(*variant, "objects")
                .iter()
                .filter_map(read)
                .collect()
        })
        .collect()
}

/// A child object's `.model`, and its variant by name, else its own default.
fn child_model(
    reader: &TagReader,
    entry: &VariantObject,
) -> Option<(Arc<TagFile>, Arc<TagFile>, Option<ModelVariantPreview>)> {
    let extension = blam_tags::paths::group_tag_to_extension(entry.group)?;
    let object = reader
        .load(&entry.path, extension, entry.group.to_be_bytes())
        .ok()?;
    let model = holder_of(object.root(), "model")?.read_tag_ref_path("model")?;
    let model = reader.load(&model, "model", *b"hlmt").ok()?;
    let chosen = object_variant(&object, &model, &entry.child_variant);
    Some((object, model, chosen))
}

/// The variant of `model` an object is made as: `wanted`, or with none the
/// object's default, falling back to `default` and then the first.
pub(in crate::app::model_preview) fn object_variant(
    object: &TagFile,
    model: &TagFile,
    wanted: &str,
) -> Option<ModelVariantPreview> {
    let variants = crate::app::model_preview::load::read_model_variants(model);
    let wanted = match wanted {
        "" => object_default_variant(object).unwrap_or_default(),
        name => name.to_owned(),
    };
    let chosen = variants.iter().find(|variant| variant.name == wanted);
    let chosen = chosen
        .or(variants.iter().find(|variant| variant.name == "default"))
        .or(variants.first());
    chosen.cloned()
}

/// The variant a placed object is made as, by index into `variants`, as
/// Halo 2 MCC Sapien picks it: the placement's name, else the object's
/// `default model variant` (`0x9C76D0`); a name finds its variant or none
/// ("unknown variant name"), and no name at all is the first variant, or
/// none when the model has no variants (`model_find_variant`, `0x61E300`:
/// `(count > 0) - 1`). Letter case is ignored, as names are string ids.
/// Halo 3 is the same (Ares `object_lookup_variant_index_from_name`,
/// `model_find_variant_by_name`); Reach and Halo 4 retry the object's
/// default for an unknown name, which their level objects do themselves
/// (`Halo3ObjectDefinition::variant_index`), not through this.
pub(in crate::app::model_preview) fn placed_variant_index(variants: &[ModelVariantPreview], wanted: &str, object_default: Option<&str>) -> Option<usize> {
    let name = Some(wanted).filter(|name| !name.is_empty()).or(object_default.filter(|name| !name.is_empty()));
    match name {
        Some(name) => variants.iter().position(|variant| variant.name.eq_ignore_ascii_case(name)),
        None => (!variants.is_empty()).then_some(0),
    }
}

/// What a `.model`'s variants attach, such as the warthog's turret. With
/// `only` (a placed object's variant, [`placed_variant_index`]) that
/// variant's alone, as the game creates only the chosen variant's children
/// (`model_variant_create_children`; H2-HOLO: 05a's `holo_gen_static`, made
/// as `default`, gained the `texture_camera` variant's `holo_cam`). With
/// none, every one goes in once, drawn only under the variants that name it
/// (the object view's variant picker).
pub(in crate::app::model_preview) fn attach_variant_objects(
    reader: &TagReader,
    model: &TagFile,
    variants: &mut [ModelVariantPreview],
    preview: &mut RenderModelPreview,
    only: Option<Option<usize>>,
) -> Vec<AttachedObject> {
    let mut per_variant = variant_objects(model);
    if let Some(chosen) = only {
        for (index, listed) in per_variant.iter_mut().enumerate() {
            if Some(index) != chosen {
                listed.clear();
            }
        }
    }
    let mut objects: Vec<VariantObject> = Vec::new();
    for entry in per_variant.iter().flatten() {
        if !objects.contains(entry) {
            objects.push(entry.clone());
        }
    }
    let mut attached_objects = Vec::new();
    let mut names: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (index, entry) in objects.iter().enumerate() {
        let Ok(owner) = u8::try_from(index + usize::from(FIRST_CHILD_OWNER)) else {
            break;
        };
        let Some((object, child_tag, chosen)) = child_model(reader, entry) else {
            continue;
        };
        let render = child_tag.root().read_tag_ref_path("render model");
        let render = render.and_then(|path| reader.load(&path, "render_model", *b"mode").ok());
        let Some(attached) =
            render.and_then(|render| build_render_preview(&render, reader.source.game()).ok())
        else {
            continue;
        };
        let parent = MarkerFrame::find(&preview.markers, &entry.parent_marker);
        let child = MarkerFrame::find(&attached.markers, &entry.child_marker);
        // Two children of one name (a tag on two markers, or two tags in
        // different folders) keep their regions and effects apart.
        let base = tag_path::name(&entry.path);
        let seen = names.entry(base.to_owned()).or_insert(0);
        *seen += 1;
        let name = if *seen == 1 {
            base.to_owned()
        } else {
            format!("{base} {seen}")
        };
        let choices: Vec<(String, String)> = attached
            .regions
            .iter()
            .map(|region| {
                let named = chosen
                    .as_ref()
                    .and_then(|variant| variant.regions.get(&region.name));
                let permutation = named
                    .cloned()
                    .or_else(|| region.permutations.first().cloned());
                (
                    format!("{name}: {}", region.name),
                    permutation.unwrap_or_default(),
                )
            })
            .collect();
        let variant = chosen.as_ref().map_or("", |variant| variant.name.as_str());
        let tags = AttachedTags {
            object: &object,
            model: &child_tag,
            variant,
            name: &name,
        };
        let folded = fold_attached(reader, tags, attached, parent, child, owner, preview);
        attached_objects.extend(folded);
        for (region, permutation) in choices {
            // With no variant chosen, no child shows.
            preview.instances.empty_regions.insert(region.clone());
            for (variant, listed) in variants.iter_mut().zip(&per_variant) {
                if listed.contains(entry) {
                    variant.regions.insert(region.clone(), permutation.clone());
                }
            }
        }
    }
    attached_objects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, try_kit_preview_with};
    use crate::app::model_preview::load::PreviewLoadSettings;
    use crate::core::game::GameId;

    /// H2-HOLO: a placed object takes only its own variant's children
    /// (`object_create_children`, H2 MCC Sapien `0x9CB360`). 05a's projector
    /// (`holo_gen_static`, no variant named: the first, `default`, which has
    /// none) is its render model's 674 vertices alone. The controls: placed
    /// as `texture_camera` it gets that variant's `holo_cam` (21 more); the
    /// Halo 2 warthog placed plainly gets its `default` variant's chaingun
    /// turret, as `troop` nothing; and the object view (no placement) keeps
    /// every variant's.
    #[test]
    fn a_placed_object_takes_only_its_variants_children() {
        let Some(root) = kit_root(GameId::Halo2) else { return };
        let load = |path: &str, extension: &str, group: [u8; 4], variant: Option<&str>| {
            let settings = PreviewLoadSettings { variant_children: variant.map(str::to_owned), ..PreviewLoadSettings::default() };
            try_kit_preview_with(&root, GameId::Halo2, path, extension, group, &settings).unwrap_or_else(|error| panic!("{error}"))
        };
        let projector = |variant| load("objects\\gear\\covenant\\military\\holo_generator\\holo_gen_static\\holo_gen_static", "scenery", *b"scen", variant);
        let placed = projector(Some(""));
        assert_eq!((placed.preview.vertices.len(), placed.attached.len()), (674, 0), "the default variant's object alone");
        let camera = projector(Some("texture_camera"));
        assert_eq!((camera.preview.vertices.len(), camera.attached.len()), (674 + 21, 1), "the control: its variant's holo_cam");
        assert_eq!(projector(None).preview.vertices.len(), 674 + 21, "the object view keeps every variant's children");
        let warthog = |variant| load("objects\\vehicles\\warthog\\warthog", "vehicle", *b"vehi", variant);
        assert_eq!(warthog(Some("")).attached.len(), 1, "the control: the default variant's chaingun");
        assert_eq!(warthog(Some("troop")).attached.len(), 0, "troop names none");
    }

    /// `0x9C76D0` / `0x61E300`: the placement's name, else the object's
    /// default, found by name (case ignored) or none; no name at all, the
    /// first variant. The controls: a name the model lacks is none, not a
    /// fallback; no variants, none.
    #[test]
    fn a_placed_variant_is_found_as_sapien_finds_it() {
        let variant = |name: &str| ModelVariantPreview { name: name.to_owned(), regions: Default::default(), hidden_regions: Default::default(), muted_nodes: Vec::new() };
        let variants = [variant("blue"), variant("default"), variant("texture_camera")];
        assert_eq!(placed_variant_index(&variants, "TEXTURE_CAMERA", None), Some(2));
        assert_eq!(placed_variant_index(&variants, "", None), Some(0), "no name: the first, not `default`");
        assert_eq!(placed_variant_index(&variants, "", Some("default")), Some(1));
        assert_eq!(placed_variant_index(&variants, "texture_camera", Some("default")), Some(2), "the placement's name first");
        assert_eq!(placed_variant_index(&variants, "missing", None), None);
        assert_eq!(placed_variant_index(&variants, "", Some("missing")), None);
        assert_eq!(placed_variant_index(&[], "", None), None);
    }
}
