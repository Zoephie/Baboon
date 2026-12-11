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
    /// `force always on`. In Reach and Halo 4 it decides only whether the
    /// attachment's light or effect is created while its primary scale is
    /// off (`attachments_update`); a forced effect still stops
    /// (`effect_update_object`) and a forced light still goes dark
    /// (`light_update_state`, `light_update_active_status`) at scale 0. No
    /// still preview draws differently for it, so only tests read it.
    #[cfg(test)]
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
    use crate::app::model_preview::common::fields::function_slot_of;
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
                #[cfg(test)]
                force_on: crate::app::model_preview::common::fields::has_flag(attachment, "flags", "force always on"),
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
    markers: &[crate::app::model_preview::data::RenderModelPreviewMarker],
    name: &str,
    frame: &impl Fn(&crate::app::model_preview::data::RenderModelPreviewMarker) -> (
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

/// How a game reads its attached lights: a `light` tag (none when it cannot
/// be read), whether that tag is first-person only, a `cheap_light` tag, and
/// each placed at one marker of its attachment.
pub(in crate::app::model_preview) struct AttachedLightReaders<ReadLight, FirstPerson, ReadCheap, PlaceLight, PlaceCheap> {
    pub(in crate::app::model_preview) read_light: ReadLight,
    pub(in crate::app::model_preview) first_person_only: FirstPerson,
    pub(in crate::app::model_preview) read_cheap: ReadCheap,
    pub(in crate::app::model_preview) place_light: PlaceLight,
    pub(in crate::app::model_preview) place_cheap: PlaceCheap,
}

/// An object's attached `light`s and `cheap_light`s, as Reach and Halo 4
/// read them (`light_new_attached`): each tag read once by path, every
/// marker of its attachment's name given one, and a first-person-only light
/// left out of a third-person view.
pub(in crate::app::model_preview) fn read_attached_lights<Tag, Light, Cheap: Clone>(
    object: &blam_tags::TagFile,
    markers: &[crate::app::model_preview::data::RenderModelPreviewMarker],
    frame: &impl Fn(&crate::app::model_preview::data::RenderModelPreviewMarker) -> (
        crate::app::model_preview::common::marker::MarkerFrame,
        usize,
    ),
    readers: AttachedLightReaders<
        impl Fn(&str) -> Option<Tag>,
        impl Fn(&Tag) -> bool,
        impl Fn(&str) -> Option<Cheap>,
        impl FnMut(&ObjectAttachment, Placement, &std::sync::Arc<Tag>) -> Light,
        impl FnMut(&ObjectAttachment, Placement, &Cheap) -> Cheap,
    >,
) -> (Vec<Light>, Vec<Cheap>) {
    let AttachedLightReaders {
        read_light,
        first_person_only,
        read_cheap,
        mut place_light,
        mut place_cheap,
    } = readers;
    let (mut lights, mut cheap) = (Vec::new(), Vec::new());
    let light_group = u32::from_be_bytes(*b"ligh");
    let cheap_group = u32::from_be_bytes(*b"gldf");
    let mut light_tags: MemoByPath<Option<std::sync::Arc<Tag>>> = MemoByPath::default();
    let mut cheap_lights: MemoByPath<Option<Cheap>> = MemoByPath::default();
    for attachment in object_attachments(object, &[light_group, cheap_group]) {
        if attachment.group == light_group {
            let tag = light_tags.get_or_read(&attachment.path, |path| read_light(path).map(std::sync::Arc::new));
            let Some(tag) = tag.filter(|tag| !first_person_only(tag)) else {
                continue;
            };
            for placement in placed_at_markers(markers, &attachment.marker, frame) {
                lights.push(place_light(&attachment, placement, &tag));
            }
        } else if let Some(read) = cheap_lights.get_or_read(&attachment.path, &read_cheap) {
            for placement in placed_at_markers(markers, &attachment.marker, frame) {
                cheap.push(place_cheap(&attachment, placement, &read));
            }
        }
    }
    (lights, cheap)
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
