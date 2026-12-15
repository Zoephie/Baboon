//! An object held or carried by another, folded into its preview: its own
//! features by its game's readers, then its geometry, functions and change colors.

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::objects::object_functions::change_colors_for;
use blam_sim::objects::object_functions::read_change_colors;
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::load::{
    AttachedVariant, merge_attached, read_attached_features, read_extension_weapon_features,
};
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::load::TagReader;
use blam_sim::animations::animation_ik::weapon::attached_marker_frame;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_tags::TagFile;

/// The tags of an object attached to another: the object's own, its
/// model's (built into the attached preview), the variant it is made as, and
/// the name its features take.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct AttachedTags<'a> {
    pub(in crate::app::model_preview) object: &'a TagFile,
    pub(in crate::app::model_preview) model: &'a TagFile,
    pub(in crate::app::model_preview) variant: &'a str,
    pub(in crate::app::model_preview) name: &'a str,
}

/// An attached object's lights and flares, then its geometry, into `preview`.
/// `tags.model` is the object's, built into `attached`, made as
/// `tags.variant`.
pub(in crate::app::model_preview) fn fold_attached(
    reader: &TagReader,
    tags: AttachedTags<'_>,
    attached: RenderModelPreview,
    parent: MarkerFrame,
    child: MarkerFrame,
    owner: u8,
    preview: &mut RenderModelPreview,
) -> Option<AttachedObject> {
    let AttachedTags {
        object,
        model,
        variant,
        name,
    } = tags;
    let frame = |marker: &RenderModelPreviewMarker| {
        (
            attached_marker_frame(marker, &parent, &child),
            parent.node.max(0) as usize,
        )
    };
    let cx = LoadCx {
        reader,
        object,
        owner,
        markers: &attached.markers,
        frame: &frame,
        name: Some(name),
    };
    read_attached_features(&cx, &attached, preview);
    let takes_all = reader.rules().none_instance_takes_all;
    let chosen = AttachedVariant::read(model, variant, &attached.instances.names, takes_all);
    merge_attached(preview, attached, parent, child, owner, name, Some(&chosen));
    // Its functions and change colors are Game Shaders' alone
    // (`TagReader::game_shaders`): without, it has none, as the opened
    // object has none.
    if !reader.game_shaders() {
        return Some(AttachedObject {
            owner,
            functions: Default::default(),
            change_colors: change_colors_for(&Default::default(), variant),
        });
    }
    // Its geometry is already merged and drawn, so functions that do not
    // read leave it with none rather than calling it unattached.
    let functions =
        blam_sim::objects::object_functions::read_object_functions(object, Some(model)).unwrap_or_default();
    // `object_set_initial_change_colors`: each object its own, from its own tag.
    let change_colors = change_colors_for(&read_change_colors(object), variant);
    Some(AttachedObject {
        owner,
        functions,
        change_colors,
    })
}

/// A unit's own `weapons` that are an `extension of parent` (vehicle and
/// turret guns): they have no model, and the marker lookup (H2 `sub_86F5B0`,
/// H3 `sub_180343CCC`, ODST `sub_140ABC7F0`) hands theirs to the unit, so
/// their effects play at the unit's markers. On a child object they take its
/// name, as its own effects do.
pub(in crate::app::model_preview) fn read_extension_weapons<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
) {
    let LoadCx { reader, object, .. } = *cx;
    let Some(holder) = blam_sim::tag_files::tag_fields::object_block(object, "weapons") else {
        return;
    };
    for entry in elements(holder, "weapons") {
        let Some(path) = entry
            .read_tag_ref_path("weapon")
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        let Ok(weapon) = reader.load(&path, "weapon", *b"weap") else {
            continue;
        };
        let object = blam_sim::tag_files::tag_fields::object_block(&weapon, "bounding radius");
        if !object.is_some_and(|object| has_flag(object, "flags", "extension of parent")) {
            continue;
        }
        let weapon_cx = LoadCx {
            object: &weapon,
            ..*cx
        };
        read_extension_weapon_features(&weapon_cx, preview);
    }
}

/// An object attached to the opened one, in any game from Halo 2 on: a held
/// weapon, or what one of its variants attaches.
#[derive(Debug, Clone)]
pub(crate) struct AttachedObject {
    /// What its materials carry as `object`.
    pub(crate) owner: u8,
    pub(crate) functions: blam_sim::objects::object_functions::ObjectFunctions,
    pub(crate) change_colors: [[f32; 3]; 4],
}
