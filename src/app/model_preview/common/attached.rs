//! What every kind of thing an object carries shares: the region it shows
//! under, how it is renamed when the object it hangs on is brought into
//! another's preview, and how Reach and Halo 4 read an object's attachments.

/// A light, flare, volume, strip, particle system or the like that hangs on
/// an object.
pub(in crate::app::model_preview) trait Attached: Sized {
    /// The region and permutation it shows only under, if any.
    fn only_under(&self) -> Option<&(String, String)>;

    /// Renamed for the object `name` brings: its region as `merge_attached`
    /// renames it, and, unless the kind keeps its function, an effect event's
    /// function handed to the owner that plays it.
    fn on_attached(self, name: &str) -> Self;
}

/// `only_under`'s region as `merge_attached` renames the regions of what
/// `name` brings.
pub(in crate::app::model_preview) fn rename_region(
    only_under: &mut Option<(String, String)>,
    name: &str,
) {
    if let Some((region, _)) = only_under {
        *region = format!("{name}: {region}");
    }
}

/// One entry of an object's `attachments` block, as Reach and Halo 4 read it.
pub(in crate::app::model_preview) struct ObjectAttachment {
    pub(in crate::app::model_preview) group: u32,
    pub(in crate::app::model_preview) path: String,
    /// The marker it hangs on; none is the object's root.
    pub(in crate::app::model_preview) marker: String,
    pub(in crate::app::model_preview) scale_by: String,
    pub(in crate::app::model_preview) secondary_by: String,
    /// The tag's first option is none; the change colour channels follow.
    pub(in crate::app::model_preview) change_color: Option<usize>,
    /// `force always on`.
    pub(in crate::app::model_preview) force_on: bool,
}

/// Each entry of `object`'s `attachments` block (found where its object
/// definition holds it) that names a tag: the tag's group and path, and the
/// entry, for what else a reader wants of it. An entry with no type or an
/// empty path is skipped, as every reader skips it.
pub(in crate::app::model_preview) fn attachment_refs(
    object: &blam_tags::TagFile,
) -> impl Iterator<Item = (u32, String, blam_tags::TagStruct<'_>)> {
    use crate::app::model_preview::common::fields::{elements, object_block};
    object_block(object, "attachments")
        .map(|block| elements(block, "attachments"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|attachment| {
            let (group, path) = attachment.read_tag_ref_with_group("type")?;
            (!path.is_empty()).then_some((group, path, attachment))
        })
}

/// [`attachment_refs`] of one `group`: each one's path and entry.
pub(in crate::app::model_preview) fn attachments_of(
    object: &blam_tags::TagFile,
    group: u32,
) -> impl Iterator<Item = (String, blam_tags::TagStruct<'_>)> {
    attachment_refs(object)
        .filter(move |(found, ..)| *found == group)
        .map(|(_, path, attachment)| (path, attachment))
}

/// `object`'s attachments whose type is one of `groups`, with a path, as
/// Reach and Halo 4 read them. Halo 3 and earlier read theirs differently
/// (no root default, the change colour as stored) and keep their own scans.
pub(in crate::app::model_preview) fn object_attachments(
    object: &blam_tags::TagFile,
    groups: &[u32],
) -> Vec<ObjectAttachment> {
    use crate::app::model_preview::common::fields::{function_slot_of, has_flag};
    use crate::app::model_preview::effects::marker_name;
    attachment_refs(object)
        .filter_map(|(group, path, attachment)| {
            if !groups.contains(&group) {
                return None;
            }
            let marker = marker_name(attachment, "marker");
            Some(ObjectAttachment {
                group,
                path,
                marker: if marker.is_empty() {
                    "root".to_owned()
                } else {
                    marker
                },
                scale_by: attachment
                    .read_string_id("primary scale")
                    .unwrap_or_default(),
                secondary_by: attachment
                    .read_string_id("secondary scale")
                    .unwrap_or_default(),
                change_color: function_slot_of(attachment, "change color"),
                force_on: has_flag(attachment, "flags", "force always on"),
            })
        })
        .collect()
}

/// Where one attachment hangs: a marker's frame and node, and the region it
/// shows only under.
pub(in crate::app::model_preview) struct Placement {
    pub(in crate::app::model_preview) place: crate::app::model_preview::common::marker::MarkerFrame,
    pub(in crate::app::model_preview) node: usize,
    pub(in crate::app::model_preview) only_under: Option<(String, String)>,
}

/// An attachment on `name`, placed at each of its markers as `part_markers`
/// finds them (`root` the object's origin when it has no marker of the
/// name), each framed by `frame`.
pub(in crate::app::model_preview) fn placed_at_markers(
    markers: &[crate::app::model_preview::RenderModelPreviewMarker],
    name: &str,
    frame: &impl Fn(&crate::app::model_preview::RenderModelPreviewMarker) -> (
        crate::app::model_preview::common::marker::MarkerFrame,
        usize,
    ),
) -> Vec<Placement> {
    crate::app::model_preview::effects::part_markers(markers, name, false)
        .into_iter()
        .map(|marker| {
            let (place, node) = frame(&marker);
            Placement {
                place,
                node,
                only_under: marker.only_under,
            }
        })
        .collect()
}

/// What each attached tag read to, by path, so an object that attaches one
/// tag at several markers (or several times) reads it once: Halo 4's and
/// Reach's lights, cheap lights and lens flares.
pub(in crate::app::model_preview) struct MemoByPath<T>(std::collections::HashMap<String, T>);

impl<T> Default for MemoByPath<T> {
    fn default() -> Self {
        Self(std::collections::HashMap::new())
    }
}

impl<T: Clone> MemoByPath<T> {
    /// What `path` read to, by `read` the first time it is asked for.
    pub(in crate::app::model_preview) fn get_or_read(
        &mut self,
        path: &str,
        read: impl FnOnce(&str) -> T,
    ) -> T {
        if let Some(known) = self.0.get(path) {
            return known.clone();
        }
        let read = read(path);
        self.0.insert(path.to_owned(), read.clone());
        read
    }
}

/// What an attached object brings, renamed after it when it has a name, so
/// its owner's panel can tell its effects apart.
pub(in crate::app::model_preview) fn named<T: Attached>(
    found: impl IntoIterator<Item = T>,
    name: Option<&str>,
) -> impl Iterator<Item = T> {
    found.into_iter().map(move |at| match name {
        Some(name) => at.on_attached(name),
        None => at,
    })
}

/// [`Attached`] for kinds with `only_under`, `scale_by` and `object` fields,
/// written where the fields are visible. `keeps function:` is for kinds whose
/// function stays with the object they are on.
macro_rules! attached {
    (keeps function: $($kind:ty),+ $(,)?) => {
        $(impl $crate::app::model_preview::common::attached::Attached for $kind {
            fn only_under(&self) -> Option<&(String, String)> {
                self.only_under.as_ref()
            }

            fn on_attached(mut self, name: &str) -> Self {
                $crate::app::model_preview::common::attached::rename_region(&mut self.only_under, name);
                self
            }
        })+
    };
    ($($kind:ty),+ $(,)?) => {
        $(impl $crate::app::model_preview::common::attached::Attached for $kind {
            fn only_under(&self) -> Option<&(String, String)> {
                self.only_under.as_ref()
            }

            fn on_attached(mut self, name: &str) -> Self {
                $crate::app::model_preview::effects::adopt_event_function(
                    name,
                    &mut self.scale_by,
                    &mut self.object,
                );
                $crate::app::model_preview::common::attached::rename_region(&mut self.only_under, name);
                self
            }
        })+
    };
}
pub(in crate::app::model_preview) use attached;

#[cfg(test)]
mod tests {
    use super::MemoByPath;

    /// A tag attached at several markers reads once, and another path reads
    /// on its own (WP17a-22).
    #[test]
    fn a_path_asked_for_again_is_not_read_again() {
        let mut memo = MemoByPath::default();
        let mut reads = Vec::new();
        for path in ["objects\\light\\a", "objects\\light\\a", "objects\\light\\b"] {
            let read = memo.get_or_read(path, |path| {
                reads.push(path.to_owned());
                Some(path.len())
            });
            assert_eq!(read, Some(path.len()));
        }
        assert_eq!(reads, ["objects\\light\\a", "objects\\light\\b"]);
    }
}
