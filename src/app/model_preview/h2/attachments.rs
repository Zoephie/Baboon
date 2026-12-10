//! Halo 2's `object_attachment`s, read the one way its game reads them, and
//! where `object_get_markers_by_string_id` (halo2symbols.xbe 0x974A0) puts
//! each: the contrails, lights, lens flares and light volumes hung on an
//! object, and a liquid's marker.

use blam_tags::TagFile;

use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::common::attached::attachment_refs;
use crate::app::model_preview::common::fields::function_slot_of;
use crate::app::model_preview::common::marker::markers_named;
use crate::app::model_preview::effects::marker_name;

/// How many markers of a name `contrail_new` (0x1C0020) follows.
pub(super) const CONTRAIL_MARKERS: usize = 4;
/// How many markers of a name `light_reconnect_to_map` (0x144E7F) takes.
pub(super) const LIGHT_MARKERS: usize = 1;
/// How many markers of a name the lens flares' submit (MCC Sapien 0x8208A0; 8 in the 2003 build) takes.
pub(super) const LENS_FLARE_MARKERS: usize = 65;

/// One entry of a Halo 2 object's `attachments` block that names a tag.
pub(super) struct H2Attachment {
    pub(super) group: u32,
    pub(super) path: String,
    /// `marker`, as stored: `object_get_attachment_marker_name` (0x97420)
    /// has no default, so an empty one stays empty.
    pub(super) marker: String,
    pub(super) scale_by: String,
    /// The tag's first option is none; the change colour channels follow.
    pub(super) change_color: Option<usize>,
}

/// Each entry of `object`'s `attachments` block that names a tag.
pub(super) fn h2_attachments(object: &TagFile) -> impl Iterator<Item = H2Attachment> + '_ {
    attachment_refs(object).map(|(group, path, entry)| H2Attachment {
        group,
        path,
        marker: marker_name(entry, "marker"),
        scale_by: entry.read_string_id("primary scale").unwrap_or_default(),
        change_color: function_slot_of(entry, "change color"),
    })
}

/// [`h2_attachments`] of one `group`.
pub(super) fn h2_attachments_of(
    object: &TagFile,
    group: [u8; 4],
) -> impl Iterator<Item = H2Attachment> + '_ {
    let group = u32::from_be_bytes(group);
    h2_attachments(object).filter(move |attachment| attachment.group == group)
}

/// `object_get_markers_by_string_id`: the first `most` markers called `name`,
/// letter case aside; with none, one at the object's origin (node 0, no turn)
/// when the name is empty, and nothing for a name the model lacks.
pub(super) fn h2_markers(
    markers: &[RenderModelPreviewMarker],
    name: &str,
    most: usize,
) -> Vec<RenderModelPreviewMarker> {
    let named: Vec<RenderModelPreviewMarker> =
        markers_named(markers, name).take(most).cloned().collect();
    if !named.is_empty() || !name.is_empty() || most == 0 {
        return named;
    }
    vec![RenderModelPreviewMarker {
        name: String::new(),
        node_index: 0,
        position: [0.0; 3],
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        scale: 1.0,
        only_under: None,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(name: &str, x: f32) -> RenderModelPreviewMarker {
        RenderModelPreviewMarker {
            name: name.to_owned(),
            node_index: 2,
            position: [x, 0.0, 0.0],
            axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 2.0,
            only_under: None,
        }
    }

    /// WP15-15: an attachment with no marker sits at the object's origin;
    /// one naming a marker the model lacks gets nothing; one naming markers
    /// it has gets them, no more than the caller's cap.
    #[test]
    fn an_empty_marker_is_the_origin_and_a_missing_one_is_nothing() {
        let markers = [marker("exhaust", 1.0), marker("Exhaust", 2.0), marker("exhaust", 3.0)];
        let origin = h2_markers(&markers, "", CONTRAIL_MARKERS);
        assert_eq!(origin.len(), 1);
        assert_eq!(origin[0].node_index, 0);
        assert_eq!(origin[0].position, [0.0; 3]);
        assert_eq!(origin[0].axes, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert_eq!(origin[0].scale, 1.0);
        assert!(h2_markers(&markers, "barrel", CONTRAIL_MARKERS).is_empty());
        assert_eq!(h2_markers(&markers, "exhaust", CONTRAIL_MARKERS).len(), 3);
        let light = h2_markers(&markers, "exhaust", LIGHT_MARKERS);
        assert_eq!(light.len(), 1);
        assert_eq!(light[0].position, [1.0, 0.0, 0.0]);
        let many: Vec<_> = (0..10).map(|at| marker("x", at as f32)).collect();
        assert_eq!(h2_markers(&many, "x", LENS_FLARE_MARKERS).len(), 10);
        assert_eq!(h2_markers(&many, "x", CONTRAIL_MARKERS).len(), 4);
    }
}
