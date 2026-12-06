//! The `Model` side of a kit's project: what is stashed and where a project
//! entry lives.

use super::*;

impl Model {
    /// The payload the container entry at `key` is served from, or `None` for
    /// an entry that is not in a mounted container or cannot be read.
    pub(super) fn container_payload_for_key(&self, kit: usize, key: &str) -> Option<Vec<u8>> {
        let entry = self.entry_for_key_in(kit, key)?;
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return None;
        };
        let source = self.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        containers.get(*container)?.archive.read(rel_path).ok()
    }
}

/// What adopting one stashed new tag came to.
pub(super) enum OverlayAdoption {
    Ready(TagEntry, Box<TagFile>),
    /// The source it is read against has not loaded yet.
    NotYet,
    /// It cannot be placed, and trying again will not change that.
    Failed(String),
}

/// This kit's Campaign Evolved recovery/project database, and project contents
/// staged until its source finishes mounting.
#[derive(Default)]
pub(in crate::app) struct KitProject {
    /// This kit's Campaign Evolved recovery/project database, if its source
    /// has one. Per kit because a project belongs to a source — two Campaign
    /// Evolved kits are two projects, and one application-wide slot would let
    /// either checkpoint over the other's tags.
    pub(in crate::app) active: Option<ActiveCampaignProject>,
    /// Project contents staged until this kit's source finishes mounting.
    pub(in crate::app) pending: Option<PendingCampaignProject>,
    /// A project open waiting on the user, because the recovery file holds
    /// stashed edits the project lacks.
    pub(in crate::app) held_open: Option<HeldProjectOpen>,
}

impl Model {
    pub(in crate::app) fn current_source_is_campaign_project_capable(&self, kit: usize) -> bool {
        self.kits[kit]
            .source
            .as_ref()
            .is_some_and(|source| source.source.is_container_set())
    }

    /// Whether this kit's project has bytes stashed for `key` — that is, whether
    /// discarding the document would also delete something from disk.
    /// Where else a Campaign Evolved install might be, for a project whose
    /// recorded source is not on this machine: the configured kit and every
    /// Campaign Evolved profile (the configured paths alone are empty after a
    /// restart, since only profiles are saved), then the root of any Campaign
    /// Evolved workspace already open.
    pub(in crate::app) fn campaign_source_candidates(&self) -> Vec<PathBuf> {
        let game = GameId::CampaignEvolved;
        let mut candidates: Vec<PathBuf> = crate::app::kits::configured_kit_roots(&self.prefs)
            .into_iter()
            .filter(|(kit_game, _)| *kit_game == game)
            .map(|(_, root)| root)
            .collect();
        candidates.extend(
            self.prefs
                .custom_editing_kit_profiles
                .iter()
                .filter(|profile| profile.game == game)
                .map(|profile| profile.root.clone()),
        );
        candidates.extend(self.kits.iter().filter_map(|kit| {
            let source = kit.source.as_ref()?;
            source.source.is_container_set()
                .then(|| source.source.root_path().to_path_buf())
        }));
        candidates.dedup();
        candidates
    }

    pub(in crate::app) fn tag_has_stashed_overlay(&self, kit: usize, key: &str) -> bool {
        let Some(entry) = self.entry_for_key_in(kit, key) else {
            return false;
        };
        let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
            return false;
        };
        self.kits[kit]
            .project.active
            .as_ref()
            .is_some_and(|project| project.overlays.contains_key(&identity))
    }

    /// Whether this kit has stashed tags, and how many of its documents are
    /// unsaved: what decides whether "Clear All Unsaved Modifications" is
    /// offered. Allocates nothing, since the toolbar asks every frame; the
    /// sorted list itself ([`Self::stashed_campaign_tags`]) is built only when
    /// the button is clicked.
    pub(in crate::app) fn clearable_modifications(&self, kit: usize) -> (bool, usize) {
        let stashed = self.kits[kit]
            .project
            .active
            .as_ref()
            .is_some_and(|project| !project.overlays.is_empty());
        let unsaved = self.kits[kit]
            .parsed_tags
            .values()
            .filter(|document| document.dirty.is_set())
            .count();
        (stashed, unsaved)
    }

    /// The tags this kit currently has stashed, as logical paths (tag paths
    /// without an extension), sorted.
    pub(in crate::app) fn stashed_campaign_tags(&self, kit: usize) -> Vec<String> {
        let Some(project) = self.kits[kit].project.active.as_ref() else {
            return Vec::new();
        };
        let mut paths: Vec<String> = project
            .overlays
            .values()
            .map(|overlay| overlay.logical_path.clone())
            .collect();
        paths.sort();
        paths
    }

    pub(in crate::app) fn campaign_entry_for_identity(
        &self,
        kit: usize,
        identity: &str,
    ) -> Option<TagEntry> {
        let source = self.kits[kit].source.as_ref()?;
        // The identity is `<group as 8 hex digits>:<logical path>`. Parsed once,
        // so the scan skips every tag of another group before it builds a
        // string for it: this runs once per overlay, over the whole entry set.
        let (group, path) = identity.split_once(':')?;
        let group = u32::from_str_radix(group, 16).ok()?;
        let entries = || {
            source
                .entries
                .iter()
                .chain(source.all_entries.iter())
                .filter(move |entry| entry.group_tag == group)
        };
        if let Some(entry) = entries().find(|entry| {
            matches!(
                entry.location,
                TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. }
            ) && logical_path_from_display(&entry.display_path) == path
        }) {
            return Some(entry.clone());
        }
        // An identity recorded before dotted names were displayed whole. Taken
        // only when exactly one tag had it, since the old form could collide.
        let mut legacy = entries()
            .filter(|entry| legacy_campaign_identity(entry).as_deref() == Some(identity));
        let entry = legacy.next()?;
        legacy
            .all(|other| other.key == entry.key)
            .then(|| entry.clone())
    }

    /// Rebuild the browser entry for a stashed new tag, and parse its bytes.
    ///
    /// `NotYet` while the source it is read against has not loaded, so the tag
    /// stays queued and is tried again; `Failed` with the reason when the group
    /// name, the template container or the parse fails for good, which takes it
    /// out of the retry queue. Shared by both restore paths -- the
    /// recovery file adopted at mount and `File > Open Baboon Project` -- because
    /// the entry a new tag is registered under decides whether it resolves at
    /// export, and two copies of that derivation is how one path came to build it
    /// and the other not to.
    pub(super) fn new_overlay_entry(&self, kit: usize, overlay: &CampaignProjectOverlay) -> OverlayAdoption {
        // The names and the template come off the source: before it has
        // loaded, this is a "not yet" rather than a "no".
        if self.kits[kit].source.is_none() {
            return OverlayAdoption::NotYet;
        }
        let Some(group_name) = self.kits[kit]
            .names
            .name_for(overlay.group_tag)
            .map(str::to_owned)
        else {
            return OverlayAdoption::Failed(format!(
                "its group {} is not one this game's definitions know",
                format_group_tag(overlay.group_tag)
            ));
        };
        // A stashed tag of a group the game ships none of has no donor to point
        // back at, and recovering it must not depend on finding one — otherwise
        // the tag survives the save and vanishes on reopen.
        let template = match &overlay.copied_from {
            // A copy is wrapped in its source's own `.uasset`, wherever this
            // mount put it. Without the source there is no wrapper that is
            // right for it, so it is not restored (`Failed`) rather than take
            // on a donor's bindings.
            Some(source) => match self
                .campaign_entry_for_identity(kit, source)
                .map(|entry| entry.location)
            {
                Some(TagEntryLocation::Container {
                    container,
                    rel_path,
                }) => match self.kits[kit].source.as_ref().and_then(|loaded| {
                    crate::app::tag_ops::new_tag::container_wrapper_path(
                        &loaded.source,
                        container,
                        &rel_path,
                    )
                }) {
                    Some((container, rel_path)) => NewContainerTemplate::Copy {
                        container,
                        rel_path,
                        source: source.clone(),
                    },
                    None => {
                        return OverlayAdoption::Failed(format!(
                            "{source}, the tag it was copied from, is not stored as a .ubulk"
                        ));
                    }
                },
                _ => {
                    return OverlayAdoption::Failed(format!(
                        "{source}, the tag it was copied from, is not in the mounted paks"
                    ));
                }
            },
            None => match crate::app::tag_ops::new_tag::new_container_template_for(
                self.find_container_template_in(kit, overlay.group_tag),
                &group_name,
            ) {
                Ok(template) => template,
                Err(error) => return OverlayAdoption::Failed(error),
            },
        };
        let tag = match TagFile::read_from_bytes(&overlay.bytes) {
            Ok(tag) => tag,
            Err(error) => {
                return OverlayAdoption::Failed(format!("its stashed bytes do not parse: {error}"));
            }
        };
        let extension = group_tag_to_extension(overlay.group_tag)
            .unwrap_or(group_name.as_str())
            .to_owned();
        let package = overlay
            .package
            .clone()
            .unwrap_or_else(|| crate::app::tag_ops::new_container_package(&overlay.logical_path, &group_name));
        OverlayAdoption::Ready(
            TagEntry {
                key: crate::core::tag_key::new_tag_entry_key(&package),
                display_path: format!("{}.{}", overlay.logical_path, extension),
                group_tag: overlay.group_tag,
                group_name: Some(crate::core::source::intern_group_name(&group_name)),
                location: TagEntryLocation::NewContainer {
                    template,
                    package,
                    group_tag: overlay.group_tag,
                },
            },
            Box::new(tag),
        )
    }
}

/// What [`Baboon::refresh_modified_tags`] compares between frames: the dirty
/// keys and stashed identities, in either order, and the generation.
pub(super) fn modified_signature<'a>(
    dirty: impl Iterator<Item = &'a str>,
    stashed: impl Iterator<Item = &'a str>,
    generation: u64,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut keys: Vec<&str> = dirty.chain(stashed).collect();
    keys.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut hasher);
    generation.hash(&mut hasher);
    hasher.finish()
}
