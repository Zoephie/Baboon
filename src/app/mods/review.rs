//! Reviewing a mod before it is written: which tags it changes, how each
//! differs from what ships, and saving a diagnostic.

use super::*;

impl Baboon {
    /// Review what this workspace is carrying, without exporting anything.
    pub(in crate::app) fn review_changes(&mut self) {
        self.open_mod_review(true);
    }

    /// Re-derive an open review's rows from the workspace as it stands now.
    ///
    /// A duplicate that lands while the review is open adds a tag to the stash
    /// the review is describing, and a list that quietly does not include it is
    /// worse than no list — the point of the window is that what is reviewed
    /// and what is written cannot disagree.
    pub(in crate::app) fn refresh_open_mod_review(&mut self, kit: usize) {
        let Some(open) = self.dialogs.get::<ModExportDialog>() else {
            return;
        };
        if self.model.resolve_kit(open.kit) != Some(kit) {
            return;
        }
        let Some((snapshot, rows)) = self.capture_mod_export_rows(kit) else {
            return;
        };
        let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() else {
            return;
        };
        // A diff is kept while its overlay holds the same bytes: refreshing
        // after a duplicate used to throw every open row's diff away, and each
        // costs a container read and two parses to compute again.
        let old_digests: HashMap<String, [u8; 32]> = dialog
            .snapshot
            .overlays
            .iter()
            .map(|(identity, overlay)| (identity.clone(), overlay.digest))
            .collect();
        dialog.diffs.retain(|identity, _| {
            snapshot
                .overlays
                .get(identity)
                .zip(old_digests.get(identity))
                .is_some_and(|(overlay, old)| overlay.digest == *old)
        });
        // Whatever the user had already unticked stays unticked. A row still
        // being checked is unticked by the check, not by the user.
        let excluded: HashSet<String> = dialog
            .rows
            .iter()
            .filter(|row| !row.include && row.kind != ModExportChange::Checking)
            .map(|row| row.identity.clone())
            .collect();
        // Answers for bytes the stash still holds stand; the rest are asked
        // again.
        dialog.shipped.retain(|identity, (digest, _)| {
            snapshot
                .overlays
                .get(identity)
                .is_some_and(|overlay| overlay.digest == *digest)
        });
        let shipped = &dialog.shipped;
        dialog.snapshot = snapshot;
        dialog.rows = rows
            .into_iter()
            .map(|mut row| {
                if row.kind == ModExportChange::Checking
                    && let Some(&(_, matches)) = shipped.get(&row.identity)
                {
                    row.set_kind(classify_overlay(true, CampaignProjectTagKind::Existing, matches));
                }
                if excluded.contains(&row.identity) {
                    row.include = false;
                }
                row
            })
            .collect();
        self.check_mod_export_rows_against_shipped();
    }

    /// Send the review's rows that are still [`ModExportChange::Checking`]
    /// to a worker, which compares each overlay with the game's copy byte for
    /// byte. That read is a container read per tag, and done here it held the
    /// window shut until every stashed tag had been read. Rows already sent
    /// are not sent again until their answer lands.
    pub(in crate::app) fn check_mod_export_rows_against_shipped(&mut self) {
        let Some(dialog) = self.dialogs.get::<ModExportDialog>() else {
            return;
        };
        let kit = dialog.kit;
        let pending: Vec<CampaignProjectOverlay> = dialog
            .rows
            .iter()
            .filter(|row| {
                row.kind == ModExportChange::Checking && !dialog.checking.contains(&row.identity)
            })
            .filter_map(|row| dialog.snapshot.overlays.get(&row.identity).cloned())
            .collect();
        if pending.is_empty() {
            return;
        }
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        let source = self.model.kits[index]
            .source
            .as_ref()
            .map(|source| source.source.clone());
        let jobs: Vec<(CampaignProjectOverlay, Option<TagEntry>)> = pending
            .into_iter()
            .map(|overlay| {
                let entry = self.model.campaign_entry_for_identity(index, &overlay.identity);
                (overlay, entry)
            })
            .collect();
        let sent: Vec<(String, [u8; 32])> = jobs
            .iter()
            .map(|(overlay, _)| (overlay.identity.clone(), overlay.digest))
            .collect();
        if let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() {
            dialog.checking.extend(sent.iter().map(|(identity, _)| identity.clone()));
        }
        self.spawn_job(
            move || WorkerMessage::ModReviewShippedChecked {
                kit,
                results: jobs
                    .iter()
                    .map(|(overlay, entry)| {
                        let matches = overlay_matches_shipped(source.as_ref(), entry.as_ref(), overlay);
                        (overlay.identity.clone(), overlay.digest, matches)
                    })
                    .collect(),
            },
            // A failed read never counted as a match, so a check that panics
            // leaves its rows as edits, offered for export as before.
            move |_| WorkerMessage::ModReviewShippedChecked {
                kit,
                results: sent
                    .into_iter()
                    .map(|(identity, digest)| (identity, digest, false))
                    .collect(),
            },
        );
    }

    /// Put the answers a worker's shipped check gave into the open review:
    /// each row still holding the bytes it was checked for takes its kind,
    /// and the default tick that goes with it. A row whose bytes changed
    /// meanwhile is sent again.
    pub(in crate::app) fn handle_mod_review_shipped_checked(
        &mut self,
        kit: KitId,
        results: Vec<(String, [u8; 32], bool)>,
    ) -> bool {
        let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() else {
            return true;
        };
        if dialog.kit != kit {
            return true;
        }
        let rows: HashMap<String, usize> = dialog
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.identity.clone(), index))
            .collect();
        for (identity, digest, matches) in results {
            dialog.checking.remove(&identity);
            let current = dialog
                .snapshot
                .overlays
                .get(&identity)
                .is_some_and(|overlay| overlay.digest == digest);
            if !current {
                continue;
            }
            if let Some(row) = rows.get(&identity).and_then(|&index| dialog.rows.get_mut(index))
                && row.kind == ModExportChange::Checking
            {
                row.set_kind(classify_overlay(true, CampaignProjectTagKind::Existing, matches));
            }
            dialog.shipped.insert(identity, (digest, matches));
        }
        self.check_mod_export_rows_against_shipped();
        false
    }

    /// Capture the stash and describe every tag in it, for the review window.
    pub(in crate::app) fn capture_mod_export_rows(
        &mut self,
        exporting: usize,
    ) -> Option<(CampaignProjectSnapshot, Vec<ModExportRow>)> {
        let snapshot = match self.capture_campaign_project(exporting, 0.0) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => {
                self.model.warning("Export Mod is only for Campaign Evolved containers");
                return None;
            }
            Err(error) => {
                self.model.error(format!("Could not checkpoint project for export: {error}"));
                return None;
            }
        };
        let mut rows: Vec<ModExportRow> = snapshot
            .overlays
            .values()
            .map(|overlay| {
                // An overlay whose tag no longer resolves cannot be written.
                // That was previously counted into a status line and dropped;
                // it is a row here, so it is at least visible.
                let resolvable = self
                    .model.campaign_entry_for_identity(exporting, &overlay.identity)
                    .is_some();
                // Whether an edit to a shipped tag changes anything is a
                // read of the game's copy, made on a worker (see
                // `check_mod_export_rows_against_shipped`); the row says it is
                // checking until then. Only asked where the answer can matter,
                // so a review does not read shipped payloads it has no use for.
                let kind = if resolvable && overlay.kind == CampaignProjectTagKind::Existing {
                    ModExportChange::Checking
                } else {
                    classify_overlay(resolvable, overlay.kind, false)
                };
                let overridden_by = self.model.mod_serving_tag(exporting, &overlay.identity);
                let mut row = ModExportRow {
                    identity: overlay.identity.clone(),
                    display_path: overlay.logical_path.clone(),
                    group_tag: overlay.group_tag,
                    kind,
                    include: false,
                    bytes: overlay.bytes.len(),
                    reason: None,
                    overridden_by,
                };
                row.set_kind(kind);
                row
            })
            .collect();
        rows.sort_by(|a, b| a.display_path.cmp(&b.display_path));
        Some((snapshot, rows))
    }

    pub(in crate::app) fn open_mod_review(&mut self, review_only: bool) {
        let exporting = self.model.active;
        let Some((snapshot, rows)) = self.capture_mod_export_rows(exporting) else {
            return;
        };
        // The container source's root is already the game's `Paks` directory,
        // so a mod exported into its `~mods` needs no copying at all. The
        // folder is created here as well as at write time: it is what the
        // "Browse..." picker opens into and what the preview claims, and
        // neither can name a directory that does not exist yet. A failure is
        // ignored — the write path reports it properly, with the error.
        let folder = self.model.kits[exporting]
            .source
            .as_ref()
            .map(|source| default_mod_export_folder(source.source.root_path()))
            .unwrap_or_default();
        // Not for a review: looking at what is stashed should not leave a
        // directory behind in the game's install.
        if !review_only && !folder.as_os_str().is_empty() {
            let _ = fs::create_dir_all(&folder);
        }
        self.dialogs.open(ModExportDialog {
            kit: self.model.active_kit_id(),
            review_only,
            snapshot,
            rows,
            // Whatever this session last exported, so a second export replaces
            // that mod instead of quietly making a new one beside it.
            name: self
                .mods.last_mod_export_name
                .clone()
                .unwrap_or_else(|| "mymod".to_owned()),
            folder,
            overwrite_acknowledged: false,
            expanded: HashSet::new(),
            diffs: HashMap::new(),
            diffing: HashSet::new(),
            shipped: HashMap::new(),
            checking: HashSet::new(),
            controls_height: 0.0,
            existing_cache: None,
            export_error: None,
            writing: false,
        });
        self.check_mod_export_rows_against_shipped();
    }

    /// Compute the field differences for one reviewed tag, against the tag as
    /// the game ships it, here and now. The review itself computes them on a
    /// worker (see `diff_expanded_mod_export_rows`); this is for the
    /// diagnostic, which wants every row at once.
    pub(in crate::app) fn diff_reviewed_tag(&self, kit: usize, identity: &str) -> ModRowDiff {
        let Some(dialog) = self.dialogs.get::<ModExportDialog>() else {
            return failed_diff("The review is no longer open".to_owned());
        };
        let Some(overlay) = dialog.snapshot.overlays.get(identity) else {
            return failed_diff("This tag is no longer in the export".to_owned());
        };
        let entry = self.model.campaign_entry_for_identity(kit, identity);
        let source = self.model.kits.get(kit).and_then(|kit| kit.source.as_ref());
        compute_reviewed_diff(
            overlay,
            entry.as_ref(),
            source.map(|source| &source.source),
            &self.model.kits[kit].names,
        )
    }

    /// Put a diff a worker computed into the open review, if it is still the
    /// review it was computed for and still holds the same bytes.
    pub(in crate::app) fn handle_mod_review_diffed(
        &mut self,
        kit: KitId,
        identity: String,
        digest: [u8; 32],
        diff: ModRowDiff,
    ) -> bool {
        let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() else {
            return true;
        };
        if dialog.kit != kit {
            return true;
        }
        dialog.diffing.remove(&identity);
        let current = dialog
            .snapshot
            .overlays
            .get(&identity)
            .is_some_and(|overlay| overlay.digest == digest);
        if !current {
            // The row's bytes changed while this ran: dropped, and the row,
            // still open with no result, is sent again on the next frame.
            return true;
        }
        dialog.diffs.insert(identity, diff);
        false
    }

    /// Dump everything the review is working from into `folder`, so a diff
    /// that looks wrong can be reproduced away from the UI.
    ///
    /// Writes the computed rows as JSON, and for every tag both sides as raw
    /// bytes: the tag as the game ships it and the tag as this workspace has
    /// it. Those two files are enough to re-run the comparison exactly.
    pub(in crate::app) fn save_review_diagnostic(&mut self, folder: &Path) -> Result<usize, String> {
        let Some(kit) = self
            .dialogs
            .get::<ModExportDialog>()
            .map(|dialog| dialog.kit)
            .and_then(|kit| self.model.resolve_kit(kit))
        else {
            return Err("The review is no longer open".to_owned());
        };
        let identities: Vec<String> = self
            .dialogs
            .get::<ModExportDialog>()
            .map(|dialog| dialog.rows.iter().map(|row| row.identity.clone()).collect())
            .unwrap_or_default();

        let mut tags = Vec::new();
        for identity in identities {
            // Computed on demand, so a diagnostic does not depend on which rows
            // the user happened to expand.
            if !self
                .dialogs
                .get::<ModExportDialog>()
                .is_some_and(|dialog| dialog.diffs.contains_key(&identity))
            {
                let diff = self.diff_reviewed_tag(kit, &identity);
                if let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() {
                    dialog.diffs.insert(identity.clone(), diff);
                }
            }
            let Some(dialog) = self.dialogs.get::<ModExportDialog>() else {
                break;
            };
            let Some(diff) = dialog.diffs.get(&identity) else {
                continue;
            };
            let Some(row) = dialog.rows.iter().find(|row| row.identity == identity) else {
                continue;
            };
            let stem = diagnostic_stem(&identity);
            for (suffix, tag) in [
                ("base", diff.base.as_ref()),
                ("edited", diff.edited.as_ref()),
            ] {
                let Some(tag) = tag else { continue };
                let bytes = tag
                    .write_to_bytes()
                    .map_err(|error| format!("Could not serialize {identity}: {error}"))?;
                std::fs::write(folder.join(format!("{stem}.{suffix}.tag")), bytes)
                    .map_err(|error| format!("Could not write {stem}.{suffix}.tag: {error}"))?;
            }
            tags.push(serde_json::json!({
                "identity": identity,
                "path": row.display_path,
                "kind": match row.kind {
                    ModExportChange::New => "new",
                    ModExportChange::Modified => "modified",
                    ModExportChange::Unresolved => "unresolved",
                    ModExportChange::Unchanged => "unchanged",
                    ModExportChange::Checking => "checking",
                },
                "bytes": row.bytes,
                "error": diff.error,
                "truncated": diff.truncated,
                "rows": diff
                    .rows
                    .iter()
                    .map(|row| serde_json::json!({
                        "path": row.path,
                        "base_path": row.base_path,
                        "before": row.a,
                        "after": row.b,
                    }))
                    .collect::<Vec<_>>(),
            }));
        }
        let count = tags.len();
        let document = serde_json::json!({ "tags": tags });
        let text = serde_json::to_string_pretty(&document)
            .map_err(|error| format!("Could not encode the diagnostic: {error}"))?;
        std::fs::write(folder.join("review-diagnostic.json"), text)
            .map_err(|error| format!("Could not write review-diagnostic.json: {error}"))?;
        Ok(count)
    }
}

/// What a stashed overlay is, for the export review.
///
/// Pure so the rule can be tested without a mounted game, which is what
/// reproducing the report needed: a tag stashed as modified whose bytes turn
/// out to equal the game's own copy.
pub(in crate::app) fn classify_overlay(
    resolvable: bool,
    kind: CampaignProjectTagKind,
    matches_shipped: bool,
) -> ModExportChange {
    match (resolvable, kind) {
        (false, _) => ModExportChange::Unresolved,
        (true, CampaignProjectTagKind::New) => ModExportChange::New,
        (true, CampaignProjectTagKind::Existing) if matches_shipped => ModExportChange::Unchanged,
        (true, CampaignProjectTagKind::Existing) => ModExportChange::Modified,
    }
}

/// Which wrapper the exporter hands the writer for a tag it writes whole.
///
/// The two ways a tag reaches that path want opposite treatment, and the
/// difference is already in the location. A copy Baboon made sits in a
/// container under `Container`, and the `.uasset` resolved for it is the tag it
/// was copied from — so its bindings are this tag's bindings. A tag authored
/// through New Tag sits under `NewContainer` with a *donor* recorded, some
/// unrelated tag that supplies structure only.
///
/// Getting this backwards is not a loud failure: an authored tag that kept its
/// donor's bindings presents as the donor, and a copy that lost its own
/// presents as nothing at all.
pub(in crate::app) fn wrapper_origin_for(
    location: &TagEntryLocation,
) -> Option<blam_tags::iostore::container::writer::WrapperOrigin> {
    use blam_tags::iostore::container::writer::WrapperOrigin;
    match location {
        TagEntryLocation::Container { .. } => Some(WrapperOrigin::Copy),
        // A Save As copy is wrapped in its source's own `.uasset`, whose
        // bindings are this tag's too; a donor's say nothing true about it.
        TagEntryLocation::NewContainer {
            template: NewContainerTemplate::Copy { .. },
            ..
        } => Some(WrapperOrigin::Copy),
        TagEntryLocation::NewContainer { .. } => Some(WrapperOrigin::Template),
        _ => None,
    }
}

/// Whether a stashed overlay is byte-for-byte what the game already ships.
/// `entry` is the overlay's tag in `source`. Reads only what it is given, so
/// it runs on a worker.
///
/// Answered on bytes rather than by diffing parsed tags: a diff can come
/// back empty for two tags that are not identical (a field the differ does
/// not reach), and "nothing to export" has to mean *nothing*, not "nothing
/// I looked at".
///
/// A tag only a mod provides has no shipped counterpart, so it is never
/// unchanged -- there is nothing for it to be identical to.
pub(in crate::app) fn overlay_matches_shipped(
    source: Option<&TagSource>,
    entry: Option<&TagEntry>,
    overlay: &CampaignProjectOverlay,
) -> bool {
    let (Some(source), Some(entry)) = (source, entry) else {
        return false;
    };
    matches!(
        crate::core::source::read_shipped_entry_bytes(source, entry),
        Ok(Some(bytes)) if bytes == *overlay.bytes
    )
}

/// A diff that could not be computed, saying why.
fn failed_diff(error: String) -> ModRowDiff {
    ModRowDiff {
        rows: Vec::new(),
        base: None,
        edited: None,
        truncated: false,
        error: Some(error),
        view: Default::default(),
    }
}

/// The field differences between a reviewed overlay and the tag as the game
/// ships it. Reads only what it is given, so it runs on a worker.
///
/// The baseline comes from the *shipped* containers, not from whatever the
/// mount resolved the tag to -- which is the comparison the reviewer actually
/// wants: what this mod changes about the game, not what changed since the
/// last autosave, and not "nothing" because an earlier export of this very
/// mod is installed under `Paks` and now serves the tag.
pub(in crate::app) fn compute_reviewed_diff(
    overlay: &CampaignProjectOverlay,
    entry: Option<&TagEntry>,
    source: Option<&TagSource>,
    names: &TagNameIndex,
) -> ModRowDiff {
    const LIMIT: usize = 5000;
    let Some(entry) = entry else {
        return failed_diff("This tag is no longer in the source".to_owned());
    };
    let Some(source) = source else {
        return failed_diff("No source loaded".to_owned());
    };
    let edited_tag = match TagFile::read_from_bytes(&overlay.bytes) {
        Ok(edited) => edited,
        Err(error) => return failed_diff(format!("Could not read the edited tag: {error}")),
    };
    // A tag this workspace created has no shipped counterpart to compare
    // against, so the whole tag is described instead.
    let describe_whole = |edited_tag: TagFile| {
        let (rows, truncated) = describe_tag(&edited_tag, names, LIMIT);
        ModRowDiff {
            rows,
            base: None,
            edited: Some(edited_tag),
            truncated,
            error: None,
            view: Default::default(),
        }
    };
    if overlay.kind == CampaignProjectTagKind::New {
        return describe_whole(edited_tag);
    }
    let base = match crate::core::source::read_shipped_entry(source, entry) {
        Ok(Some(base)) => base,
        // Only a mod carries this tag, so there is no shipped version to
        // difference against — describing it whole is the honest answer, and
        // it is what the reviewer needs to see either way.
        Ok(None) => return describe_whole(edited_tag),
        Err(error) => return failed_diff(format!("Could not read the shipped tag: {error}")),
    };
    let (rows, truncated) = diff_tags(&base, &edited_tag, names, LIMIT);
    ModRowDiff {
        rows,
        base: Some(base),
        edited: Some(edited_tag),
        truncated,
        error: None,
        view: Default::default(),
    }
}

/// A file-safe stem for one tag's diagnostic files.
///
/// Punctuation folds to `_`, so `v1.2` and `v1_2` would meet on one name and
/// one tag's files would replace the other's. A short digest of the whole
/// identity keeps every tag's apart while the readable part stays recognisable.
fn diagnostic_stem(identity: &str) -> String {
    use sha2::Digest as _;
    let readable: String = identity
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let digest = sha2::Sha256::digest(identity.as_bytes());
    let short: String = digest[..4].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{readable}_{short}")
}

#[cfg(test)]
mod diagnostic_stem_tests {
    use super::*;

    #[test]
    fn identities_that_differ_only_in_punctuation_get_separate_files() {
        assert_ne!(diagnostic_stem(r"0:objects\v1.2"), diagnostic_stem(r"0:objects\v1_2"));
        assert!(diagnostic_stem(r"0:objects\v1.2").starts_with("0_objects_v1_2_"));
    }
}
