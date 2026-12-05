//! The canonical identity a project files a tag under.

use super::*;

pub(super) fn logical_path_from_display(display_path: &str) -> String {
    tag_path::without_extension(display_path)
        .trim_matches(tag_path::SEPARATOR)
        .to_ascii_lowercase()
}

/// The identity an older build gave a container tag whose name has a dot in
/// it, or `None` where it is the same as today's.
///
/// Container tags are named without an extension, and the display path used
/// to be made by cutting at the name's last dot: `levels/v1.2/bitmaps/rock`
/// displayed as `levels/v1.bitmap`, so its identity was `…:levels/v1`. Project
/// files written then still hold that identity (`…:levels\v1` once upgraded
/// to version 2).
pub(super) fn legacy_campaign_identity(entry: &TagEntry) -> Option<String> {
    if !matches!(entry.location, TagEntryLocation::Container { .. }) {
        return None;
    }
    let (_, logical_path, _, _) = campaign_entry_project_parts(entry)?;
    let (stem, _) = logical_path.rsplit_once('.')?;
    let stem = stem.trim_matches(tag_path::SEPARATOR);
    (!stem.is_empty()).then(|| format!("{:08x}:{stem}", entry.group_tag))
}

pub(in crate::app) fn campaign_entry_project_parts(
    entry: &TagEntry,
) -> Option<(String, String, CampaignProjectTagKind, Option<String>)> {
    campaign_entry_project_parts_with(entry, None)
}

/// Identity, logical path, kind and package for one Campaign Evolved entry.
///
/// `authored_package` is the canonical `/Game/…` path of a copy **Baboon
/// itself** put into a container, taken from the duplicate ledger. Without it
/// a duplicate is indistinguishable from a tag the game shipped — it mounts as
/// an ordinary `TagEntryLocation::Container` and nothing in the container
/// records who wrote it — so it filed as `Existing` and an export built a
/// field override against a package that only exists inside the mod it was
/// copied into. With it, the copy is what it actually is: new content, with
/// its own package identity, that an export writes whole.
pub(in crate::app) fn campaign_entry_project_parts_with(
    entry: &TagEntry,
    authored_package: Option<String>,
) -> Option<(String, String, CampaignProjectTagKind, Option<String>)> {
    let logical_path = logical_path_from_display(&entry.display_path);
    let (kind, package) = match (&entry.location, authored_package) {
        (TagEntryLocation::Container { .. }, Some(package)) => {
            (CampaignProjectTagKind::New, Some(package))
        }
        (TagEntryLocation::Container { .. }, None) => (CampaignProjectTagKind::Existing, None),
        (TagEntryLocation::NewContainer { package, .. }, _) => {
            (CampaignProjectTagKind::New, Some(package.clone()))
        }
        _ => return None,
    };
    let identity = campaign_project_identity(entry.group_tag, &entry.display_path);
    Some((identity, logical_path, kind, package))
}

/// The identity a Campaign Evolved tag's overlay is filed under in its
/// project: its group and logical path. Built from these two alone so a tag
/// no longer in the source (deleted, or its container unmounted) can still
/// be found.
pub(in crate::app) fn campaign_project_identity(group_tag: u32, display_path: &str) -> String {
    format!("{group_tag:08x}:{}", logical_path_from_display(display_path))
}
