//! Export Mod: writing the modified tags as a mod container in the game's mods
//! folder, named to load after what it overrides.

use super::*;
use crate::app::tag_ops::new_tag::new_container_template_bytes;
use crate::app::tag_ops::duplicate::resolve_source_uasset;
use std::fmt::Write as _;

/// Create the directory a mod's files are about to be written into.
///
/// This is what creates the game's `~mods` on a first export: the default
/// destination is inside it, and nothing else in the app makes it.
pub(in crate::app) fn ensure_export_directory(output: &Path) -> Result<(), String> {
    let Some(directory) = output.parent() else {
        return Ok(());
    };
    fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create {}: {error}", directory.display()))
}

impl Baboon {
    /// Open the review of what Export Mod would write.
    ///
    /// Nothing is written and no destination is chosen here. The snapshot is
    /// captured now and kept, so what the user reviews and what is written
    /// cannot drift apart between the two steps.
    pub(in crate::app) fn export_mod(&mut self) {
        self.open_mod_review(false);
    }

    /// Start writing the reviewed mod: the ticked tags as one portable `_P`
    /// overlay, with its `.baboon` sidecar beside the triplet. `included` are
    /// the identities the user kept.
    ///
    /// The container is built on a worker (a batch of animation graphs runs
    /// to gigabytes) and installed by [`Self::handle_mod_export_built`].
    /// Returns whether the build started; why not is on the status line.
    pub(in crate::app) fn write_reviewed_mod(
        &mut self,
        snapshot: &CampaignProjectSnapshot,
        included: &HashSet<String>,
        output: &Path,
        ctx: &egui::Context,
    ) -> bool {
        let exporting = self.model.active;
        if self.mods.mod_export_in_flight.is_some() {
            self.model.warning("An Export Mod is already being written");
            return false;
        }
        if let Err(error) = ensure_export_directory(output) {
            self.model.error(error);
            return false;
        }
        let Some(source) = self.model.source() else {
            self.model.warning("No source loaded");
            return false;
        };
        let TagSource::IoStoreContainerSet {
            containers,
            shipped,
            packages,
            ..
        } = &source.source
        else {
            self.model.warning("Export Mod is only for Campaign Evolved containers");
            return false;
        };
        // Tag bytes ride along as the `Arc` the overlay already holds rather
        // than as a copy. The writer only borrows slices from these, and a
        // batch of animation graphs is measured in gigabytes -- copying each
        // one to hand it over is a second full set nobody reads.
        let mut overrides: Vec<(
            std::sync::Arc<blam_tags::iostore::IoStoreArchive>,
            String,
            std::sync::Arc<Vec<u8>>,
        )> = Vec::new();
        // The origin rides along because the two ways a tag gets here want
        // opposite treatment of the wrapper: a copy keeps the bindings of what
        // it was copied from, an authored tag must not inherit its donor's.
        // Each new package's wrapper template, tag bytes, package path and origin.
        type NewPackage = (Vec<u8>, std::sync::Arc<Vec<u8>>, String, blam_tags::iostore::writer::WrapperOrigin);
        let mut new_pkgs: Vec<NewPackage> = Vec::new();
        let mut skipped = 0usize;
        // In identity order: the overlays are a hash map, and walking it as it
        // lies gave two exports of the same tags different chunk orders, and so
        // different bytes.
        let mut chosen: Vec<&CampaignProjectOverlay> = snapshot
            .overlays
            .values()
            .filter(|overlay| included.contains(&overlay.identity))
            .collect();
        chosen.sort_by(|a, b| a.identity.cmp(&b.identity));
        let selected = chosen.len();
        for overlay in chosen {
            let Some(entry) = self.model.campaign_entry_for_identity(exporting, &overlay.identity) else {
                skipped += 1;
                continue;
            };
            match &entry.location {
                // A copy Baboon made lives in a container like any other tag,
                // but the game ships no package for it — so an override chunk
                // would patch a package that exists only inside whichever mod
                // it was copied into, and the exported mod would be broken
                // anywhere else. It goes out as a new package, seeded with its
                // own wrapper.
                TagEntryLocation::Container {
                    container,
                    rel_path,
                } if overlay.kind == CampaignProjectTagKind::New => {
                    let Some(package) = overlay.package.clone() else {
                        skipped += 1;
                        continue;
                    };
                    let Ok(resolved) =
                        resolve_source_uasset(containers, packages, *container, rel_path)
                    else {
                        skipped += 1;
                        continue;
                    };
                    let Ok(template) =
                        containers
                            .get(resolved.container)
                            .ok_or(())
                            .and_then(|mounted| {
                                mounted.archive.read(&resolved.rel_path).map_err(|_| ())
                            })
                    else {
                        skipped += 1;
                        continue;
                    };
                    // A copy Baboon made: the template resolved just above is
                    // the very tag it was copied from, so its wrapper is this
                    // tag's wrapper. Stripping it would drop the Blueprint the
                    // copy presents as, and for a model would refuse the export
                    // outright over the region table it still names.
                    let Some(origin) = wrapper_origin_for(&entry.location) else {
                        skipped += 1;
                        continue;
                    };
                    new_pkgs.push((template, overlay.bytes.clone(), package, origin));
                }
                TagEntryLocation::Container {
                    container,
                    rel_path,
                } => {
                    // The base an override is built against is the game's own
                    // pack, not whatever the mount resolved this tag to. With a
                    // mod installed under `Paks`, the latter is that mod — so the
                    // export read its chunk layout out of the very file it was
                    // about to replace.
                    let base = shipped.container_for(rel_path).unwrap_or(*container);
                    let Some(m) = containers.get(base) else {
                        skipped += 1;
                        continue;
                    };
                    overrides.push((m.archive.clone(), rel_path.clone(), overlay.bytes.clone()));
                }
                TagEntryLocation::NewContainer {
                    template,
                    package,
                    group_tag,
                } => {
                    // A recorded donor is re-resolved against the kit being
                    // exported, not the active one: they differ, and the wrong
                    // kit's containers would drop the tag out of the export.
                    let Ok(template) = new_container_template_bytes(
                        template,
                        containers,
                        package,
                        overlay.bytes.len() as u64,
                        || self.model.find_container_template_in(exporting, *group_tag),
                    ) else {
                        skipped += 1;
                        continue;
                    };
                    // Authored from a recorded donor, which is some other tag:
                    // its bindings say nothing true about this one.
                    let Some(origin) = wrapper_origin_for(&entry.location) else {
                        skipped += 1;
                        continue;
                    };
                    new_pkgs.push((template, overlay.bytes.clone(), package.clone(), origin));
                }
                _ => skipped += 1,
            }
        }
        let count = overrides.len() + new_pkgs.len();
        if count == 0 {
            self.model.warning(nothing_exported_status(selected, skipped));
            return false;
        }
        // Built at a staging path with every container still mapped, then
        // swapped over the files at `output` once they are unmapped: the
        // writer reads each override's base container *while* it writes, and
        // for a tag only a mod carries that base is the container being
        // replaced, so "unmap, then write" cannot work here. The lease, taken
        // first and held until the build answers, refuses a second export to
        // the same files rather than interleaving it, and lets go of the
        // Unreal package workspace's own mappings before the swap.
        let (lease, staging) = match self.begin_replacing_container(output) {
            Ok(begun) => begun,
            Err(error) => {
                // Whatever the acquire idled is restarted now rather than on
                // the next frame's sweep.
                self.drain_pending_chimp_remounts(ctx);
                self.model.error(format!("Export Mod failed: {error}"));
                return false;
            }
        };
        let lease = self.park_container_write_lease(lease);
        let kit = self.model.kits[exporting].id;
        let request = self.mods.next_mod_export_request;
        self.mods.next_mod_export_request = request.wrapping_add(1);
        self.mods.mod_export_in_flight = Some(ModExportInFlight {
            request,
            kit,
            lease,
            staging: staging.clone(),
            output: output.to_path_buf(),
            snapshot: snapshot.clone(),
            included: included.clone(),
            count,
            skipped,
        });
        self.model.info(format!("Exporting {count} tag(s)…"));
        // The bytes and archives are moved into the build, so every borrow of
        // a mounted archive is gone when the worker returns, before the
        // unmap: one surviving clone is the difference between replacing the
        // mod and being told the workspace is reading it.
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let override_refs: Vec<(&blam_tags::iostore::IoStoreArchive, &str, &[u8])> = overrides
                    .iter()
                    .map(|(a, p, b)| (a.as_ref(), p.as_str(), b.as_slice()))
                    .collect();
                let new_refs: Vec<blam_tags::iostore::writer::NewPackage> = new_pkgs
                    .iter()
                    .map(
                        |(template, bytes, package, origin)| blam_tags::iostore::writer::NewPackage {
                            template_uasset: template.as_slice(),
                            tag_bytes: bytes.as_slice(),
                            new_package_path: package.as_str(),
                            redirect_from: None,
                            // Only ever set deliberately, and nothing here chooses
                            // one: an authored tag gets none, and a copy keeps
                            // whatever its original had rather than being handed a
                            // new one.
                            asset_reference: None,
                            origin: *origin,
                        },
                    )
                    .collect();
                let result =
                    blam_tags::iostore::writer::write_mod_container_ex(&override_refs, &new_refs, &staging)
                        .map_err(|error| error.to_string());
                WorkerMessage::ModExportBuilt { kit, request, result }
            },
            move |error| WorkerMessage::ModExportBuilt { kit, request, result: Err(error) },
        );
        true
    }

    /// Applies `WorkerMessage::ModExportBuilt`: install the built container
    /// over the export's output, then close the review it was started from,
    /// or put why it failed there. A build that is not the one in flight is
    /// dropped.
    pub(in crate::app) fn handle_mod_export_built(
        &mut self,
        kit: KitId,
        request: u64,
        result: Result<(), String>,
        ctx: &egui::Context,
    ) -> bool {
        let Some(flight) = self
            .mods
            .mod_export_in_flight
            .take_if(|flight| flight.request == request && flight.kit == kit)
        else {
            return true;
        };
        let written = self.install_mod_export(flight, result, ctx);
        if let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>()
            && dialog.kit == kit
            && dialog.writing
        {
            if written {
                self.dialogs.close::<ModExportDialog>();
            } else {
                dialog.writing = false;
                dialog.export_error = Some(self.model.status.text().to_owned());
            }
        }
        false
    }

    /// Install what the export's worker built, write the sidecar, checkpoint
    /// the workspace project and mount the new mod. Returns whether the mod
    /// was written; why not is on the status line.
    ///
    /// Disk changes are settled even when the exporting workspace has closed
    /// meanwhile; only the steps that need it are skipped.
    fn install_mod_export(
        &mut self,
        flight: ModExportInFlight,
        result: Result<(), String>,
        ctx: &egui::Context,
    ) -> bool {
        let ModExportInFlight {
            kit: exporting_id,
            lease,
            staging,
            output,
            snapshot,
            included,
            count,
            skipped,
            ..
        } = flight;
        let output = output.as_path();
        // The frame's lease sweep releases a lease whose workspace has gone,
        // and nothing was swapped then.
        let Some(lease) = self.take_container_write_lease(lease) else {
            discard_staging(&staging);
            self.model.warning("Export Mod stopped: its workspace closed before the mod was written. Nothing was replaced");
            return false;
        };
        let replaced = self.finish_replacing_container(lease, output, &staging, result);
        // Whatever the write idled is restarted now rather than on the next
        // frame's sweep.
        self.drain_pending_chimp_remounts(ctx);
        let replaced = match replaced {
            Ok(replaced) => replaced,
            Err(error) => {
                self.model.error(format!("Export Mod failed: {error}"));
                return false;
            }
        };
        let exporting = self.model.kit_index(exporting_id);
        // The lease unmaps the file in every workspace, so whether this one
        // already served it is a question about this one alone: another
        // workspace's mount must not stop the mod being mounted here.
        let replaced_mounts = replaced.replaced_mounts;
        let replaced_a_mount = replaced_mounts.contains(&exporting_id);
        let reopen_failures = replaced.reopen_failures;
        {
                let stem = output
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("mod")
                    .to_owned();
                let sidecar = output.with_extension("baboon");
                // Problems after the mod itself was written, said after the
                // status line below rather than overwritten by it.
                let mut afterwards = String::new();
                // A sidecar written next to an exported mod may be replacing an
                // older one, and nothing here knows what is in it.
                if let Err(error) = save_campaign_project(
                    &sidecar,
                    &sidecar_snapshot(&snapshot, &included),
                    None,
                    ProjectScope::ModSidecar,
                ) {
                    let _ = write!(
                        afterwards,
                        " — but the .baboon sidecar failed: {}",
                        ContainerWriteFailure::at(LeasePhase::Commit, &sidecar, error)
                    );
                }
                // The sidecar travels with the mod; the workspace keeps its own
                // project, checkpointed here so it carries what the export did.
                if let Some(exporting) = exporting
                    && let Err(error) = self.checkpoint_campaign_project(exporting, 0.0)
                {
                    let _ = write!(afterwards, " — the workspace project could not be saved: {error}");
                }
                let directory = output.parent().map(Path::to_path_buf).unwrap_or_default();
                // Anywhere inside the game's own Paks tree, not just its root:
                // a mod written to `Paks/~mods/` is already where the game will
                // find it, so there is nothing to copy there either. Asked of
                // the workspace that exported, which need not be the focused
                // one by the time the build answers.
                let in_place = exporting
                    .and_then(|exporting| self.model.kits[exporting].source.as_ref())
                    .map(|source| crate::core::tag_key::path_within(&directory, source.source.root_path()))
                    .unwrap_or(false);
                self.model.set_status(if !reopen_failures.is_empty() {
                    // The mod was written; what failed is picking it back up.
                    Status::error(format!(
                        "Exported {count} tag(s) as {stem}, but {} — reload the source",
                        ContainerWriteFailure::at(
                            LeasePhase::Remount,
                            output,
                            reopen_failures.join("; ")
                        )
                    ))
                } else if !replaced_a_mount {
                    Status::info(format!("Exported {count} tag(s) as {stem}"))
                } else {
                    // The container it replaced is mounted, so the browser is now
                    // showing the mod it just wrote. Anything that mod used to
                    // carry and no longer does still has an entry pointing at it.
                    Status::warning(format!(
                        "Exported {count} tag(s) as {stem}, replacing the mounted copy — reload \
                         the source if its tag list changed"
                    ))
                });
                // A mod replacing one that was already mounted came back
                // through the lease's reopen. One written under a name nothing
                // was mounted under is not in the set at all, and until now the
                // only way to see it was a reload — which rebuilds the
                // workspace and costs every open tab and the stash with it.
                // Every workspace on this install gets it, not just this one:
                // the game will load it, so each would otherwise go on serving
                // the base tags it overrides.
                if in_place {
                    for kit_index in self.model.workspaces_to_mount_into(&directory, &replaced_mounts) {
                        let folder_seeds = self.model.kits[kit_index].folder_seeds();
                        let mounted = self.model.kits[kit_index].source.as_mut().map(|source| {
                            crate::core::source::mount_additional_container(source, output, &folder_seeds)
                        });
                        let here = Some(kit_index) == exporting;
                        match mounted {
                            Some(Ok(count)) if count > 0 => {
                                self.model.kits[kit_index].generation =
                                    self.model.kits[kit_index].generation.wrapping_add(1);
                                self.model.kits[kit_index].field_index.invalidate();
                                if here {
                                    let _ = write!(self.model.status, " — mounted, {count} tag(s) now served by it");
                                }
                            }
                            Some(Err(error)) => {
                                let workspace = if here {
                                    String::new()
                                } else {
                                    format!(" in {}", self.model.workspace_label(kit_index))
                                };
                                let _ = write!(
                                    self.model.status,
                                    " — but {}{workspace}; reload the source to see it",
                                    ContainerWriteFailure::at(LeasePhase::Remount, output, error)
                                );
                                self.model.status.escalate(StatusKind::Error);
                            }
                            _ => {}
                        }
                    }
                }
                // The window that also counts these opens only for an export
                // outside the game folder, and the default destination is
                // inside it, so the status line is what always says it.
                self.model.status.push_str(&skipped_tags_note(skipped));
                if skipped > 0 {
                    self.model.status.escalate(StatusKind::Warning);
                }
                self.model.status.push_str(&afterwards);
                // Written straight into the game's own folder: there is nothing
                // to copy, so the instructions would only be noise.
                if !in_place {
                    self.dialogs.open(ExportedMod {
                        stem,
                        directory,
                        count,
                        skipped,
                    });
                }
            }
        true
    }
}

/// An Export Mod whose container a worker is building: what installing it
/// needs once the build answers.
pub(in crate::app) struct ModExportInFlight {
    pub(in crate::app) request: u64,
    pub(in crate::app) kit: KitId,
    /// The write lease on `output`, parked while the build runs.
    pub(in crate::app) lease: ContainerLeaseId,
    /// Where the build writes the new triplet.
    pub(in crate::app) staging: PathBuf,
    pub(in crate::app) output: PathBuf,
    pub(in crate::app) snapshot: CampaignProjectSnapshot,
    pub(in crate::app) included: HashSet<String>,
    /// The tags going into the mod, and those left out.
    pub(in crate::app) count: usize,
    pub(in crate::app) skipped: usize,
}

/// The status when nothing could go into the mod: either nothing was ticked,
/// or every tag that was could not be resolved.
fn nothing_exported_status(selected: usize, skipped: usize) -> String {
    if selected > 0 && skipped == selected {
        format!("None of the {selected} selected tag(s) could be resolved, so nothing was exported")
    } else {
        format!("Nothing selected to export{}", skipped_tags_note(skipped))
    }
}

/// The project written beside a mod: only the tags that went into it.
///
/// A tag unticked in the review is work in progress the author chose to keep
/// out, and the sidecar is downloaded by whoever installs the mod. History
/// and folders are left out here as well as by the sidecar scope, so they are
/// not copied only to be dropped.
fn sidecar_snapshot(
    snapshot: &CampaignProjectSnapshot,
    included: &HashSet<String>,
) -> CampaignProjectSnapshot {
    CampaignProjectSnapshot {
        game: snapshot.game.clone(),
        source_path: snapshot.source_path.clone(),
        selected_identity: snapshot.selected_identity.clone(),
        tabs: snapshot.tabs.clone(),
        overlays: snapshot
            .overlays
            .iter()
            .filter(|(identity, _)| included.contains(*identity))
            .map(|(identity, overlay)| (identity.clone(), overlay.clone()))
            .collect(),
        history: Default::default(),
        folders: Default::default(),
    }
}

/// What a status line adds when some of the tags picked for a mod could not
/// be resolved, and so were left out of it; nothing when every one was.
fn skipped_tags_note(skipped: usize) -> String {
    match skipped {
        0 => String::new(),
        1 => " — 1 tag could not be resolved and is not in this mod".to_owned(),
        count => format!(" — {count} tags could not be resolved and are not in this mod"),
    }
}

/// Move a mod's output into a folder of its own under `~mods`.
///
/// A mod is a triplet plus a sidecar, and a `Paks` directory that collects them
/// loose becomes impossible to tell apart from the game's own containers.
/// Grouping each mod under `~mods/<name>/` keeps them separable and replaceable,
/// and `~mods` is where the loader already expects mods to be, so a mod written
/// into the game's own `Paks` still mounts from where it lands.
///
/// The folder is named after the mod without the `_P` priority suffix, which is
/// a property of the container rather than part of what the user called it. A
/// path already inside a `~mods` folder is left where it is.
pub(in crate::app) fn mod_output_path(output: PathBuf) -> PathBuf {
    let Some(file_name) = output.file_name().map(|name| name.to_os_string()) else {
        return output;
    };
    let Some(parent) = output.parent() else {
        return output;
    };
    if parent
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(MODS_DIR))
    {
        return output;
    }
    let stem = output
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("mod");
    let folder = stem
        .strip_suffix("_P")
        .or_else(|| stem.strip_suffix("_p"))
        .unwrap_or(stem);
    parent.join(MODS_DIR).join(folder).join(file_name)
}

/// The folder Export Mod offers by default: the game's own `~mods`, inside the
/// `Paks` directory the source was mounted from.
///
/// `~mods` is where the engine's loader already looks — `FPakPlatformFile`
/// walks the pak folder recursively — so a mod written there is installed
/// where it lands, with nothing to copy afterwards.
pub(in crate::app) fn default_mod_export_folder(paks_root: &Path) -> PathBuf {
    paks_root.join(MODS_DIR)
}

/// Force the `_P` suffix onto a mod's file name.
///
/// It is what gives an override container priority over the game's own
/// containers; without it the mod mounts alongside them and the base tag wins,
/// so the mod builds correctly and does nothing. That is not a naming
/// preference to be respected -- a mod without it is simply broken -- and it is
/// exactly what a user renaming the default to something meaningful drops.
///
/// Confirmed against the game's own mount path: it compares the last six
/// characters to `_P.pak` case-insensitively and adds `100 × version` to the
/// pak order, where the version defaults to 1 and only rises if the name
/// carries `_<digits>_` before the suffix. A base pak scores 4, so any `_P`
/// mod at 104 outranks it, and `_p` is accepted just as readily.
/// `path` ending in `.utoc`.
///
/// Added rather than swapped in when the name has some other extension: in a
/// picked `v1.2`, the `2` is part of the name, and setting the extension over
/// it would write the TOC as `v1_P.2` beside a `.pak` the game pairs with a
/// `v1_P.utoc` that is not there.
pub(in crate::app) fn with_utoc_extension(path: PathBuf) -> PathBuf {
    let is_utoc = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("utoc"));
    if is_utoc {
        path
    } else {
        crate::app::import::append_extension(path, "utoc")
    }
}

pub(in crate::app) fn ensure_priority_suffix(path: PathBuf) -> PathBuf {
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return path;
    };
    // The last two *characters*, not the last two bytes: a name like `武器` has
    // three bytes per character, and slicing two from the end can land in the
    // middle of one, which panics in the middle of an Export Mod.
    let mut tail = stem.chars().rev();
    if matches!(
        (tail.next(), tail.next()),
        (Some('p' | 'P'), Some('_'))
    ) {
        return path;
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("utoc");
    path.with_file_name(format!("{stem}_P.{extension}"))
}

impl Model {
    /// The open Campaign Evolved workspaces a mod written into `directory`
    /// belongs in: every one whose install holds that folder, except those
    /// that already had the file mounted (`replaced`), which the write's
    /// lease reopened.
    pub(in crate::app) fn workspaces_to_mount_into(&self, directory: &Path, replaced: &[KitId]) -> Vec<usize> {
        (0..self.kits.len())
            .filter(|&kit_index| !replaced.contains(&self.kits[kit_index].id))
            .filter(|&kit_index| {
                self.kits[kit_index].source.as_ref().is_some_and(|source| {
                    source.source.is_container_set()
                        && crate::core::tag_key::path_within(directory, source.source.root_path())
                })
            })
            .collect()
    }

    /// The container a tag would be written into, and whether it is a mod.
    pub(in crate::app) fn container_label_for_tag(&self, kit: usize, key: &str) -> Option<(String, bool)> {
        let source = self.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        let TagEntryLocation::Container { container, .. } =
            &self.entry_for_key_in(kit, key)?.location
        else {
            return None;
        };
        containers
            .get(*container)
            .map(|container| (container.chunk_label.clone(), container.is_mod))
    }

    /// Every mod this workspace has mounted, by container label.
    pub(in crate::app) fn mounted_mod_labels(&self, kit: usize) -> Vec<String> {
        let Some(source) = self.kits.get(kit).and_then(|kit| kit.source.as_ref()) else {
            return Vec::new();
        };
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return Vec::new();
        };
        containers
            .iter()
            .filter(|container| container.is_mod)
            .map(|container| container.chunk_label.clone())
            .collect()
    }

    /// The mounted containers an export to `output` would replace, by label.
    ///
    /// A mod installed under `Paks` is mounted like any other container, and
    /// mounting memory-maps its `.ucas`. Replacing that file means releasing the
    /// mapping first — Windows refuses to truncate a file with a mapped section
    /// open — so this is what the review dialog says out loud and what the export
    /// releases before it writes.
    pub(in crate::app) fn export_replaces_mounted(&self, kit: usize, output: &Path) -> Vec<String> {
        let Some(source) = self.kits.get(kit).and_then(|kit| kit.source.as_ref()) else {
            return Vec::new();
        };
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return Vec::new();
        };
        crate::core::source::mounted_containers_at(&source.source, output)
            .into_iter()
            .filter_map(|index| containers.get(index))
            .map(|container| container.chunk_label.clone())
            .collect()
    }

    /// The mounted mod currently serving this tag, if the mount resolved it to
    /// one rather than to the game's own pack.
    pub(in crate::app) fn mod_serving_tag(&self, kit: usize, identity: &str) -> Option<String> {
        let source = self.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        let entry = self.campaign_entry_for_identity(kit, identity)?;
        let TagEntryLocation::Container { container, .. } = &entry.location else {
            return None;
        };
        containers
            .get(*container)
            .filter(|container| container.is_mod)
            .map(|container| container.chunk_label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::mods::export::default_mod_export_folder;
    use crate::app::mods::export::mod_output_path;
    use crate::app::mods::in_place::ContainerSaveRoute;
    use crate::app::mods::in_place::container_save_route;
    use crate::app::mods::review::classify_overlay;
    use crate::app::mods::review::wrapper_origin_for;
    use std::path::PathBuf;

    #[test]
    fn a_picked_name_with_a_dot_keeps_it_and_still_ends_in_utoc() {
        assert_eq!(
            ensure_priority_suffix(with_utoc_extension(PathBuf::from("/mods/v1.2"))),
            PathBuf::from("/mods/v1.2_P.utoc")
        );
        assert_eq!(with_utoc_extension(PathBuf::from("/mods/a.UTOC")), PathBuf::from("/mods/a.UTOC"));
        assert_eq!(with_utoc_extension(PathBuf::from("/mods/a")), PathBuf::from("/mods/a.utoc"));
    }

    /// A container set rooted at `root` with nothing in it.
    fn empty_install(root: &Path) -> crate::core::source::LoadedSourceData {
        crate::core::source::LoadedSourceData {
            label: "Paks".to_owned(),
            source: TagSource::IoStoreContainerSet {
                root: root.to_path_buf(),
                containers: Vec::new(),
                index: Default::default(),
                packages: Default::default(),
                shipped: Default::default(),
            },
            names: TagNameIndex::default(),
            game: Some(GameId::CampaignEvolved),
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        }
    }

    /// A mod exported into the install goes into every workspace on that
    /// install, not only the exporting one, and into none that already had
    /// it mounted (the write reopened those) or that are on another install.
    #[test]
    fn a_new_mod_is_mounted_into_every_workspace_on_its_install() {
        let mut app = Baboon::for_test();
        let paks = PathBuf::from("/game/Paks");
        app.install_loaded_source(empty_install(&paks));
        app.add_kit();
        app.install_loaded_source(empty_install(&paks));
        app.add_kit();
        app.install_loaded_source(empty_install(Path::new("/other/Paks")));
        let directory = paks.join("~mods");
        assert_eq!(app.model.workspaces_to_mount_into(&directory, &[]), [0, 1]);
        let first = app.model.kits[0].id;
        assert_eq!(app.model.workspaces_to_mount_into(&directory, &[first]), [1]);
    }

    #[test]
    fn a_selection_that_resolved_to_nothing_says_so() {
        assert!(nothing_exported_status(3, 3).starts_with("None of the 3 selected tag(s) could be resolved"));
        assert!(nothing_exported_status(0, 0).starts_with("Nothing selected to export"));
    }

    #[test]
    fn the_sidecar_carries_only_the_tags_that_went_into_the_mod() {
        let overlay = |identity: &str| CampaignProjectOverlay {
            identity: identity.to_owned(),
            group_tag: 0,
            logical_path: identity.to_owned(),
            kind: CampaignProjectTagKind::Existing,
            package: None,
            bytes: std::sync::Arc::new(vec![1]),
            digest: [0; 32],
            copied_from: None,
        };
        let snapshot = CampaignProjectSnapshot {
            game: "haloce_evolved".to_owned(),
            source_path: PathBuf::from("Paks"),
            selected_identity: None,
            tabs: Vec::new(),
            overlays: ["kept", "unticked"].iter().map(|id| ((*id).to_owned(), overlay(id))).collect(),
            history: Default::default(),
            folders: Default::default(),
        };
        let included: HashSet<String> = ["kept".to_owned()].into_iter().collect();
        let sidecar = sidecar_snapshot(&snapshot, &included);
        assert_eq!(sidecar.overlays.keys().collect::<Vec<_>>(), ["kept"]);
    }

    /// Tags left out of a mod are named in the status, which is all an export
    /// into the game folder shows.
    #[test]
    fn tags_left_out_of_a_mod_are_counted_in_the_status() {
        assert_eq!(skipped_tags_note(0), "");
        assert!(skipped_tags_note(1).contains("1 tag could not be resolved and is not in this mod"));
        assert!(skipped_tags_note(3).contains("3 tags could not be resolved and are not in this mod"));
    }

    #[test]
    fn a_mod_is_written_into_a_folder_of_its_own_under_mods() {
        // The name the user chose becomes the folder; `_P` is a property of the
        // container, not part of what they called it.
        assert_eq!(
            mod_output_path(PathBuf::from("D:/Game/Paks/coolmod_P.utoc")),
            PathBuf::from("D:/Game/Paks/~mods/coolmod/coolmod_P.utoc")
        );
        assert_eq!(
            mod_output_path(PathBuf::from("D:/Game/Paks/coolmod_p.utoc")),
            PathBuf::from("D:/Game/Paks/~mods/coolmod/coolmod_p.utoc")
        );
        // A name with no suffix keeps its whole stem as the folder.
        assert_eq!(
            mod_output_path(PathBuf::from("D:/Game/Paks/plain.utoc")),
            PathBuf::from("D:/Game/Paks/~mods/plain/plain.utoc")
        );
    }

    #[test]
    fn a_path_already_under_mods_is_left_alone() {
        // Browsing into the mods folder, or into a mod's own folder, must not
        // bury the output another level down each time.
        for path in [
            "D:/Game/Paks/~mods/coolmod_P.utoc",
            "D:/Game/Paks/~mods/coolmod/coolmod_P.utoc",
            "D:/Game/Paks/~MODS/coolmod/coolmod_P.utoc",
        ] {
            assert_eq!(mod_output_path(PathBuf::from(path)), PathBuf::from(path));
        }
    }

    #[test]
    fn saving_a_container_tag_never_touches_the_game_without_expert_mode() {
        // The confirmation preference is irrelevant outside expert mode: there
        // is nothing destructive left for it to guard. A user who once ticked
        // "don't ask again" must not silently get the in-place write back.
        for confirm in [true, false] {
            assert_eq!(
                container_save_route(false, confirm),
                ContainerSaveRoute::ExportReview,
                "confirm = {confirm}"
            );
        }
    }

    #[test]
    fn expert_mode_keeps_both_in_place_routes() {
        assert_eq!(
            container_save_route(true, true),
            ContainerSaveRoute::ConfirmOverwriteInPlace
        );
        assert_eq!(
            container_save_route(true, false),
            ContainerSaveRoute::OverwriteInPlace
        );
    }

    #[test]
    fn export_mod_defaults_into_the_games_own_mods_folder() {
        assert_eq!(
            default_mod_export_folder(Path::new("D:/Game/Meteorite/Content/Paks")),
            PathBuf::from("D:/Game/Meteorite/Content/Paks/~mods")
        );
    }

    #[test]
    fn the_default_export_creates_mods_when_it_is_missing() {
        // The one behaviour that must survive the destination change: a first
        // export into a `Paks` folder that has never had a mod in it makes
        // `~mods` rather than failing.
        let paks = std::env::temp_dir().join(format!(
            "baboon-export-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&paks).expect("a Paks folder to export into");
        let mods = default_mod_export_folder(&paks);
        assert!(!mods.exists(), "the fixture starts without a ~mods folder");

        ensure_export_directory(&mods.join("mymod_P.utoc")).expect("created");

        assert!(mods.is_dir(), "~mods was created for the export");
        // A mod picked straight into `Paks` gets a folder of its own under
        // `~mods`; one already under `~mods` stays where it was picked.
        assert_eq!(
            mod_output_path(paks.join("mymod_P.utoc")),
            mods.join("mymod").join("mymod_P.utoc")
        );
        assert_eq!(mod_output_path(mods.join("mymod_P.utoc")), mods.join("mymod_P.utoc"));
        let _ = fs::remove_dir_all(&paks);
    }

    #[test]
    fn a_copy_baboon_authored_exports_as_a_new_package() {
        // A duplicate mounts as an ordinary container tag, so without the
        // ledger's word for it the export would build a field override against
        // a package that exists only inside the mod it was copied into.
        let entry = TagEntry {
            key: "ublock:mymod_P:Tags/objects/copy-biped.ubulk".to_owned(),
            display_path: "objects/copy.biped".to_owned(),
            group_tag: parse_group_tag("bipd").unwrap(),
            group_name: Some("biped".to_owned()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/objects/copy-biped.ubulk".to_owned(),
            },
        };
        let package = "/Game/Tags/objects/copy-biped".to_owned();

        let (_, _, authored_kind, authored_package) =
            crate::app::mods::campaign_entry_project_parts_with(&entry, Some(package.clone()))
                .expect("a container entry has project parts");
        assert_eq!(authored_kind, CampaignProjectTagKind::New);
        assert_eq!(authored_package.as_deref(), Some(package.as_str()));
        // `New` never reaches the "identical to the game's copy" branch: there
        // is no shipped copy for it to be identical to.
        assert_eq!(
            classify_overlay(true, authored_kind, true),
            ModExportChange::New
        );

        // The same entry with nothing in the ledger is still what it looks
        // like: an edit to a tag the game ships.
        let (_, _, shipped_kind, shipped_package) =
            crate::app::mods::campaign_entry_project_parts_with(&entry, None).expect("project parts");
        assert_eq!(shipped_kind, CampaignProjectTagKind::Existing);
        assert_eq!(shipped_package, None);
        assert_eq!(
            classify_overlay(true, shipped_kind, false),
            ModExportChange::Modified
        );
    }

    // Separating the game's own packs from mods installed into the same tree.
    //
    // Baboon mounts the pak folder recursively, exactly as the game does, so a mod
    // in `Paks/~mods` -- or loose in `Paks` -- is mounted and wins every collision.
    // That is correct for reading, and it silently redefined "as the game ships it"
    // to mean "as this install currently loads it": every comparison against a
    // modded tag came back empty, including a mod compared against an earlier export
    // of itself.

    static PAKS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

    /// The install these fixtures run against, or `None` when there isn't one.
    ///
    /// `BABOON_CE_PAKS` overrides the default so the fixtures are runnable wherever
    /// the game happens to be installed. Without it a machine with a perfectly good
    /// install still skips every test here, and a skip reads exactly like a pass.
    fn paks() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("BABOON_CE_PAKS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(*PAKS));
        if !path.exists() {
            eprintln!(
                "skipping: Campaign Evolved not present at {}",
                path.display()
            );
            return None;
        }
        Some(path)
    }

    /// A mod container the install mounted, to copy from. Taken from the
    /// mount rather than a listing of `Paks`, because mods are installed under
    /// `Paks/~mods` (where Export Mod writes by default) and the mount finds
    /// them at any depth.
    fn mounted_mod(loaded: &crate::core::source::LoadedSourceData) -> Option<std::path::PathBuf> {
        let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
            return None;
        };
        containers
            .iter()
            .find(|container| container.is_mod)
            .map(|container| container.utoc_path.clone())
    }

    fn mount() -> Option<crate::core::source::LoadedSourceData> {
        let paks = paks()?;
        let defs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
        Some(
            crate::core::source::load_iostore_container_set(paks, &names, &defs)
                .expect("mount container set"),
        )
    }

    /// The game's own packs must not be mistaken for mods, or every tag would be
    /// compared against nothing and the whole shipped layer would be empty.
    #[test]
    fn the_games_own_packs_are_not_mods() {
        let Some(loaded) = mount() else { return };
        let TagSource::IoStoreContainerSet {
            containers,
            shipped,
            ..
        } = &loaded.source
        else {
            panic!("not a container set");
        };
        let pakchunks = containers
            .iter()
            .filter(|container| container.chunk_label.starts_with("pakchunk"))
            .collect::<Vec<_>>();
        assert!(!pakchunks.is_empty(), "the install has pakchunk containers");
        for container in pakchunks {
            assert!(
                !container.is_mod,
                "{} is one of the game's own packs",
                container.chunk_label
            );
        }
        assert!(
            !shipped.is_empty(),
            "the shipped layer holds the game's own payloads"
        );
    }

    /// Every tag the browser serves from a mod must still resolve to the game's own
    /// copy, or "what does this change about the game?" answers itself with
    /// "nothing" -- which is exactly what a user reported after installing an
    /// earlier export of their own mod.
    #[test]
    fn a_modded_tag_still_resolves_to_the_shipped_copy() {
        let Some(loaded) = mount() else { return };
        let TagSource::IoStoreContainerSet {
            containers,
            shipped,
            ..
        } = &loaded.source
        else {
            panic!("not a container set");
        };
        let mods = containers
            .iter()
            .enumerate()
            .filter(|(_, container)| container.is_mod)
            .map(|(index, container)| (index, container.chunk_label.clone()))
            .collect::<Vec<_>>();
        if mods.is_empty() {
            eprintln!("skipping: no mod is installed in this Paks folder");
            return;
        }
        eprintln!(
            "{} mod container(s): {}",
            mods.len(),
            mods.iter()
                .map(|(_, label)| label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mod_indices = mods.iter().map(|(index, _)| *index).collect::<Vec<_>>();
        let mut checked = 0usize;
        for entry in &loaded.entries {
            let TagEntryLocation::Container {
                container,
                rel_path,
            } = &entry.location
            else {
                continue;
            };
            if !mod_indices.contains(container) {
                continue;
            }
            checked += 1;
            // The mod is what the mount resolved the tag to -- that part is correct,
            // it is what the game loads.
            let mounted = crate::core::source::read_entry(&loaded.source, entry)
                .unwrap_or_else(|error| panic!("read {} as mounted: {error}", entry.display_path));
            // ...and the game's own copy has to remain reachable beside it.
            let base = crate::core::source::read_shipped_entry(&loaded.source, entry)
                .unwrap_or_else(|error| panic!("read {} as shipped: {error}", entry.display_path));
            let Some(base) = base else {
                eprintln!(
                    "{} exists only in the mod, nothing shipped to compare",
                    entry.display_path
                );
                continue;
            };
            let shipped_container = shipped
                .container_for(rel_path)
                .expect("a shipped copy was just read");
            assert!(
                !mod_indices.contains(&shipped_container),
                "{} resolved its shipped copy to a mod",
                entry.display_path
            );
            // Whether the mod actually changed anything is up to the mod; what
            // matters is that both sides are now readable and distinct.
            let (base_bytes, mounted_bytes) = (
                base.write_to_bytes().expect("serialize shipped"),
                mounted.write_to_bytes().expect("serialize mounted"),
            );
            eprintln!(
                "{}: shipped {} bytes from container {shipped_container}, mounted {} bytes from \
             container {container} ({})",
                entry.display_path,
                base_bytes.len(),
                mounted_bytes.len(),
                if base_bytes == mounted_bytes {
                    "identical"
                } else {
                    "differs"
                }
            );
        }
        assert!(checked > 0, "at least one tag is served from a mod");
    }

    /// Bulk extraction writes the *shipped* payload to a mirror of the browser
    /// tree.
    ///
    /// Run over a slice of the install rather than all of it: the layout, the
    /// choice of payload, and the skip accounting are what can be wrong, and none of
    /// them need forty thousand tags to show it.
    #[test]
    fn extracting_container_tags_mirrors_the_tree_with_shipped_bytes() {
        let Some(loaded) = mount() else { return };
        let sample = loaded
            .entries
            .iter()
            .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
            // Deliberately small. What can be wrong here is the layout, the choice
            // of payload, and the skip accounting, and none of them need volume to
            // show it — while a fixture that writes hundreds of files makes the
            // whole suite's disk busy, and the index tests share one SQLite file.
            .take(24)
            .cloned()
            .collect::<Vec<_>>();
        assert!(!sample.is_empty(), "the mount enumerated container tags");

        let output = std::env::temp_dir().join(format!("baboon-dump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&output);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let report = crate::app::export::container_dump::dump_shipped_container_tags(
            &loaded.source,
            &sample,
            &output,
            &cancel,
            &|_, _| {},
        )
        .expect("extract sample");

        assert_eq!(
            report.written + report.skipped + report.failed,
            sample.len(),
            "every sampled tag is accounted for"
        );
        assert!(report.written > 0, "the sample produced files");
        assert!(!report.cancelled);
        // Failures are named rather than swallowed. Not asserted to be zero: a run
        // over the whole install turns up a handful of payloads the Oodle decoder
        // rejects, and the contract is that those are reported and the rest are
        // still written — not that the game decompresses perfectly.
        assert_eq!(
            report.failures.len(),
            report.failed.min(20),
            "every failure up to the report cap is named"
        );

        for entry in &sample {
            let path = output.join(&entry.display_path);
            let shipped = match crate::core::source::read_shipped_entry_bytes(&loaded.source, entry) {
                Ok(shipped) => shipped,
                // Unreadable here means unreadable for the extraction too, and it is
                // already counted in `failed`.
                Err(_) => continue,
            };
            let Some(shipped) = shipped else {
                // Mod-only: counted as skipped, and nothing written for it.
                assert!(!path.exists(), "{} is mod-only", entry.display_path);
                continue;
            };
            // `display_path` is the browser's own path, so joining it onto the
            // output root is the whole layout claim.
            let written =
                std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            assert_eq!(
                written, shipped,
                "{} was extracted verbatim from the shipped pack",
                entry.display_path
            );
        }
        let _ = std::fs::remove_dir_all(&output);
    }

    /// Cancelling stops the run and still reports what it managed, rather than
    /// failing outright — a partial extraction has files on disk worth naming.
    #[test]
    fn a_cancelled_extraction_reports_what_it_wrote() {
        let Some(loaded) = mount() else { return };
        let sample = loaded
            .entries
            .iter()
            .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
            .take(24)
            .cloned()
            .collect::<Vec<_>>();
        assert!(!sample.is_empty());
        let output = std::env::temp_dir().join(format!("baboon-dump-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&output);
        // Already cancelled: every worker breaks on its first check, so nothing is
        // read and the run is still a reported outcome rather than an error.
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let report = crate::app::export::container_dump::dump_shipped_container_tags(
            &loaded.source,
            &sample,
            &output,
            &cancel,
            &|_, _| {},
        )
        .expect("a cancelled run is not a failure");
        assert!(report.cancelled);
        assert_eq!(report.written, 0);
        assert_eq!(report.failed, 0);
        let _ = std::fs::remove_dir_all(&output);
    }

    /// The primitives an export over an installed copy of itself relies on:
    /// load the container, release its partition, write over it in place and
    /// reopen it, on a copy of a real mod container so nothing in the install
    /// is touched. It does not drive the export's own sequence (lease, staging,
    /// unmap, swap); `write_reviewed_mod` is not called here.
    ///
    /// The mount holds the only reference to each archive — which is what lets the
    /// mapping be released at all — and the container has to come back readable
    /// afterwards, since the browser reads through it.
    #[test]
    fn a_mounted_container_can_be_released_replaced_and_remounted() {
        let Some(paks) = paks() else { return };
        let Some(install) = mount() else { return };
        // A real mod container, copied out of the install. Any non-pakchunk container
        // will do; without one there is nothing index-less to exercise.
        let Some(donor) = mounted_mod(&install)
        else {
            eprintln!("skipping: no mod container in this Paks folder to copy");
            return;
        };
        let scratch = std::env::temp_dir().join(format!("baboon-remount-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).expect("scratch dir");
        let target = scratch.join("copied_mod_P.utoc");
        for extension in ["utoc", "ucas", "pak"] {
            let from = donor.with_extension(extension);
            if from.exists() {
                std::fs::copy(&from, target.with_extension(extension)).expect("copy container");
            }
        }

        let defs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
        // Mounted against the real Paks, as the app does: an override container ships
        // no directory index, so only the containers it overrides can name its chunks.
        let mut loaded =
            crate::core::source::load_iostore_container(target.clone(), Some(paks), &names, &defs)
                .expect("mount the copied mod");

        assert_eq!(
            crate::core::source::mounted_containers_at(&loaded.source, &target),
            vec![0],
            "the export target is recognised as a mounted container"
        );
        let entry = loaded
            .entries
            .first()
            .cloned()
            .expect("the mod carries a tag");
        crate::core::source::read_entry(&loaded.source, &entry).expect("read while mapped");

        let root = match &loaded.source {
            TagSource::IoStoreContainerSet { root, .. } => root.clone(),
            _ => panic!("not a container set"),
        };
        {
            let TagSource::IoStoreContainerSet { containers, .. } = &mut loaded.source else {
                panic!("not a container set");
            };
            assert_eq!(
                std::sync::Arc::strong_count(&containers[0].archive),
                1,
                "the mount holds the only reference, so the mapping can be released"
            );
            std::sync::Arc::get_mut(&mut containers[0].archive)
                .expect("uniquely held archive")
                .release_partition();
            assert!(!containers[0].archive.is_partition_mapped());
        }
        assert!(
            crate::core::source::read_entry(&loaded.source, &entry).is_err(),
            "a read through a released partition is refused rather than served stale"
        );

        // What the release is for: the container is rewritten where it stands.
        let mut writer = blam_tags::iostore::writer::OverrideContainerWriter::new();
        let mut id = [0u8; 12];
        id[..8].copy_from_slice(&0x0bad_f00d_dead_beefu64.to_le_bytes());
        id[11] = blam_tags::iostore::CHUNK_TYPE_BULK_DATA;
        writer.add_chunk(blam_tags::iostore::FIoChunkId(id), vec![7u8; 2048]);
        writer
            .write(&target)
            .expect("replace the mounted container");

        let containers_snapshot = match &loaded.source {
            TagSource::IoStoreContainerSet { containers, .. } => containers.clone(),
            _ => panic!("not a container set"),
        };
        let reopened = crate::core::source::reopen_container_archive(&root, &containers_snapshot, 0)
            .expect("reopen the replaced container");
        assert!(
            reopened.is_partition_mapped(),
            "the remounted container is readable again"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// Every tag the install mounts must be able to name the `.uasset` wrapper it
    /// belongs to.
    ///
    /// The Marine biped could not: swapping `.ubulk` for `.uasset` on the indexed
    /// payload path produced `objects/characters/Marine/marine-biped.uasset`, and
    /// the container spells that folder `marine`. A directory index is matched byte
    /// for byte, so the copy failed with "path not found in container" against a
    /// path nothing had ever held. This is that failure, asked of every tag at once
    /// rather than of the one that happened to be reported.
    #[test]
    fn every_container_tag_can_name_its_wrapper() {
        let Some(loaded) = mount() else { return };
        let TagSource::IoStoreContainerSet {
            containers,
            packages,
            ..
        } = &loaded.source
        else {
            panic!("not a container set");
        };
        let mut unresolved = Vec::new();
        let mut assembled_would_have_failed = 0usize;
        for entry in &loaded.entries {
            let TagEntryLocation::Container {
                container,
                rel_path,
            } = &entry.location
            else {
                continue;
            };
            match resolve_source_uasset(containers, packages, *container, rel_path) {
                Ok(resolved) => {
                    if resolved.how != "same container" {
                        assembled_would_have_failed += 1;
                    }
                }
                Err(_) if unresolved.len() < 20 => {
                    unresolved.push(format!("{} ({rel_path})", entry.display_path))
                }
                Err(_) => {}
            }
        }
        eprintln!(
            "{assembled_would_have_failed} of {} tags need more than an extension swap to find their \
         wrapper",
            loaded.entries.len()
        );
        assert!(
            unresolved.is_empty(),
            "{} tag(s) have no resolvable wrapper, e.g. {}",
            unresolved.len(),
            unresolved.join(", ")
        );
    }

    /// A mod exported under a name nothing was mounted under is folded into the
    /// mount that is already there, rather than needing a reload — which rebuilds
    /// the workspace and costs every open tab and the Mod Stash with it.
    #[test]
    fn a_freshly_written_mod_can_be_mounted_without_reloading() {
        let Some(paks) = paks() else { return };
        let Some(mut loaded) = mount() else { return };
        let before = loaded.entries.len();
        let containers_before = match &loaded.source {
            TagSource::IoStoreContainerSet { containers, .. } => containers.len(),
            _ => panic!("not a container set"),
        };
        let Some(donor) = mounted_mod(&loaded)
        else {
            eprintln!("skipping: no mod container in this Paks folder to copy");
            return;
        };
        // Inside the real Paks tree, because an index-less container's chunks are
        // named from the containers it overrides and those are found from the root.
        let scratch = paks.join(format!(".baboon-mount-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).expect("scratch dir");
        // Removed however the test ends: the game walks `Paks` recursively,
        // so a `_P` container left behind by a failed assertion would load
        // as a live mod.
        let _cleanup = RemoveDirOnDrop(scratch.clone());
        let target = scratch.join("freshly_written_P.utoc");
        for extension in ["utoc", "ucas", "pak"] {
            let from = donor.with_extension(extension);
            if from.exists() {
                std::fs::copy(&from, target.with_extension(extension)).expect("copy container");
            }
        }

        // What every open tab, parsed document and undo stack is filed under.
        let keys_before: Vec<String> = loaded
            .entries
            .iter()
            .map(|entry| entry.key.clone())
            .collect();

        let contributed = crate::core::source::mount_additional_container(&mut loaded, &target, &[])
            .expect("mount the freshly written mod");

        // Mounting a mod over a tag changes where it is read from, never what it
        // is. Anything else orphans the tabs of the tags that were just exported.
        for key in &keys_before {
            assert!(
                loaded.entries.iter().any(|entry| entry.key == *key),
                "{key} lost its identity when the mod was mounted over it"
            );
        }

        let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
            panic!("not a container set");
        };
        assert_eq!(
            containers.len(),
            containers_before + 1,
            "the new container joined the set"
        );
        let mounted = containers.last().expect("the new container");
        assert!(
            mounted.is_mod,
            "a container outside the game's own packs is a mod"
        );
        assert_eq!(mounted.utoc_path, target);
        // A copy of an already-mounted mod may add nothing the original does
        // not already serve; the checks below are about its tags, so say when
        // there were none to check rather than pass quietly.
        if contributed == 0 {
            eprintln!(
                "skipping the entry checks: the copied mod contributed no tag the original \
                 does not already serve"
            );
        }
        if contributed > 0 {
            // Its tags are reachable through the mount, in sorted position, and
            // readable — which is the whole point of not needing the reload.
            assert!(loaded.entries.len() >= before);
            let entry = loaded
                .entries
                .iter()
                .find(|entry| matches!(
                    &entry.location,
                    TagEntryLocation::Container { container, .. } if *container == containers.len() - 1
                ))
                .cloned()
                .expect("the new container's tags are in the entry list");
            crate::core::source::read_entry(&loaded.source, &entry).expect("read through the new mount");
            assert!(
                loaded
                    .entries
                    .windows(2)
                    .all(|pair| crate::core::source::natural_key(&pair[0].display_path)
                        <= crate::core::source::natural_key(&pair[1].display_path)),
                "entries stay in the order the browser draws"
            );
        }
        // Mounting the same file twice is a no-op rather than a second container.
        assert_eq!(
            crate::core::source::mount_additional_container(&mut loaded, &target, &[]).expect("idempotent"),
            0
        );

    }

    /// Removes a directory when dropped, including while a test unwinds.
    struct RemoveDirOnDrop(PathBuf);

    impl Drop for RemoveDirOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A panicking test still removes what it put in the game's install.
    #[test]
    fn a_scratch_directory_is_removed_even_when_the_test_panics() {
        let dir = crate::core::test_kits::unique_temp_dir("remove-on-drop");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("freshly_written_P.utoc"), b"x").unwrap();
        let moved = dir.clone();
        let result = std::panic::catch_unwind(move || {
            let _cleanup = RemoveDirOnDrop(moved);
            panic!("an assertion failed");
        });
        assert!(result.is_err());
        assert!(!dir.exists());
    }

    /// The export target has to be recognised as a mounted container before the
    /// writer runs, since that is what decides whether a mapping must be released.
    #[test]
    fn an_export_over_a_mounted_container_is_detected() {
        let Some(loaded) = mount() else { return };
        let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
            panic!("not a container set");
        };
        let target = containers
            .first()
            .expect("the install mounts containers")
            .utoc_path
            .clone();
        assert_eq!(
            crate::core::source::mounted_containers_at(&loaded.source, &target),
            vec![0],
            "exporting over a mounted container is detected"
        );
        let free = target.with_file_name("a-name-nothing-has-taken_P.utoc");
        assert!(
            crate::core::source::mounted_containers_at(&loaded.source, &free).is_empty(),
            "an unused name is free to write"
        );
    }

    /// A tag stashed as modified whose bytes turn out to be exactly what the game
    /// ships is not an unexported change.
    ///
    /// From a user report: the export review listed seven modified tags, one of
    /// which had byte-identical content to the shipped copy and produced an empty
    /// diff. Listing it asserts the user made a change they did not make, and it
    /// would have been written into the mod as a redundant override. Reaching that
    /// state needs no deliberate undo — a value nudged and put back, or an edit that
    /// re-encodes identically, leaves the document flagged with nothing to show.
    #[test]
    fn an_overlay_identical_to_the_shipped_tag_is_not_a_change() {
        use crate::app::mods::review::classify_overlay;

        assert_eq!(
            classify_overlay(true, CampaignProjectTagKind::Existing, true),
            ModExportChange::Unchanged
        );
        assert_eq!(
            classify_overlay(true, CampaignProjectTagKind::Existing, false),
            ModExportChange::Modified
        );
        // A tag this workspace created has no shipped counterpart, so it can never
        // be "identical to the game's copy" -- there is no copy.
        assert_eq!(
            classify_overlay(true, CampaignProjectTagKind::New, true),
            ModExportChange::New
        );
        // Unresolvable wins over everything: it cannot be written at all.
        assert_eq!(
            classify_overlay(false, CampaignProjectTagKind::Existing, true),
            ModExportChange::Unresolved
        );
    }

    /// A copy and an authored tag are handed different wrappers, and the location
    /// is what decides.
    ///
    /// Both reach the exporter as `CampaignProjectTagKind::New` and are written
    /// whole, so the kind cannot tell them apart — the location can. A copy Baboon
    /// made lives in a container, and the `.uasset` resolved for it is the tag it
    /// was copied from; a tag from New Tag lives in a `NewContainer` with a donor
    /// recorded against it.
    ///
    /// This is gated because getting it backwards fails quietly in both directions.
    /// A copy stripped of its wrapper exports fine and presents as nothing in game —
    /// which is what shipped, and what users hit as an export that could never
    /// succeed once the tag was a `model`, since a model's wrapper names a region
    /// string table that stripping orphans.
    #[test]
    fn a_copy_keeps_its_wrapper_and_an_authored_tag_does_not() {
        use blam_tags::iostore::writer::WrapperOrigin;

        // A copy: it sits in a container like any other tag.
        assert_eq!(
            wrapper_origin_for(&TagEntryLocation::Container {
                container: 0,
                rel_path: "Meteorite/Content/Tags/objects/x/y-model.ubulk".to_owned(),
            }),
            Some(WrapperOrigin::Copy),
            "a copy must keep the bindings of the tag it was copied from"
        );

        // Authored through New Tag, both ways a wrapper is obtained: donated from
        // an unrelated same-group tag, or derived from the group's own rules.
        // Neither carries bindings that belong to the tag being created.
        for template in [
            NewContainerTemplate::Donor {
                container: 0,
                rel_path: "Meteorite/Content/Tags/objects/other/donor-model.ubulk".to_owned(),
            },
            NewContainerTemplate::Derived {
                group: "model".to_owned(),
            },
        ] {
            assert_eq!(
                wrapper_origin_for(&TagEntryLocation::NewContainer {
                    template,
                    package: "/Game/Tags/objects/x/y-model".to_owned(),
                    group_tag: u32::from_be_bytes(*b"mode"),
                }),
                Some(WrapperOrigin::Template),
                "an authored tag must not inherit its donor's bindings"
            );
        }
    }

    #[test]
    fn a_mod_always_gets_the_priority_suffix() {
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("/mods/h2a_magnum.utoc")),
            PathBuf::from("/mods/h2a_magnum_P.utoc")
        );
        // Already correct, including the platform suffix the game itself uses.
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("/mods/mymod-WinGDK_P.utoc")),
            PathBuf::from("/mods/mymod-WinGDK_P.utoc")
        );
        // The loader folds case before comparing, so a lowercase suffix
        // already has priority and must not collect a second one.
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("/mods/thing_p.utoc")),
            PathBuf::from("/mods/thing_p.utoc")
        );
        // A version before the suffix raises priority further; it is still a
        // suffixed name and must be left alone.
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("/mods/thing_2_P.utoc")),
            PathBuf::from("/mods/thing_2_P.utoc")
        );
    }
    /// The suffix test is about the last two *characters*. Slicing two bytes off
    /// a name whose last character is multibyte lands inside a character and
    /// panics — in the middle of an Export Mod, on a name like `武器.utoc`.
    #[test]
    fn a_multibyte_name_gets_the_priority_suffix_without_a_panic() {
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("武器.utoc")),
            PathBuf::from("武器_P.utoc"),
        );
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("武器_P.utoc")),
            PathBuf::from("武器_P.utoc"),
            "a name that already ends in the suffix is left alone",
        );
        // The ordinary cases, unchanged.
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("mymod.utoc")),
            PathBuf::from("mymod_P.utoc"),
        );
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("mymod_p")),
            PathBuf::from("mymod_p"),
            "the suffix is matched case-insensitively, as the game's loader does",
        );
        assert_eq!(
            ensure_priority_suffix(PathBuf::from("a_.utoc")),
            PathBuf::from("a__P.utoc"),
            "one trailing underscore is not the suffix",
        );
    }

}

