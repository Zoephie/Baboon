//! Saving a Campaign Evolved tag by overwriting its container in place, as a
//! job that holds the container's write lease.

use super::*;
use crate::app::tag_ops::new_tag::new_container_template_bytes;
use crate::app::tag_ops::new_tag::container_rel_to_package_path;
use crate::app::tag_ops::duplicate::resolve_source_uasset;
use crate::core::document::ContentStamp;
use crate::core::source::rows::{KitTagRow, RowParts, row_of};
use crate::core::source::store;
use blam_tags::{MountId, TagVersion};

impl Baboon {
    /// Export a container tag, renamed, as a higher-priority override
    /// container: a new tag at `/Game/Tags/<new_rel>-<group>`. `redirect` adds
    /// an old→new package redirect so existing references resolve to the
    /// renamed tag. The base game is never modified.
    ///
    /// Everything up to the file dialog runs here; the tag is serialized and
    /// the container built on a worker ([`Self::start_new_container_write`]),
    /// which reports how it went. A cancelled dialog writes nothing.
    pub(in crate::app) fn begin_export_container_override(&mut self, key: &str, new_rel: &str, redirect: bool) {
        match self.prepare_container_override(key, new_rel, redirect) {
            Ok(Some((write, payload))) => self.start_new_container_write(write, payload),
            Ok(None) => {}
            Err(e) => self.model.error(format!("Export failed: {e}")),
        }
    }

    /// The UI-thread half of [`Self::begin_export_container_override`]: the
    /// wrapper, the payload and the output, or `None` if the save dialog was
    /// cancelled.
    fn prepare_container_override(
        &mut self,
        key: &str,
        new_rel: &str,
        redirect: bool,
    ) -> Result<Option<(NewContainerWrite, ContainerTagPayload)>, String> {
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            return Err("Tag is no longer in the source".to_owned());
        };
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return Err("Not a Campaign Evolved container tag".to_owned());
        };
        // A tag whose edits were stashed and whose tab was since closed has no
        // document, and the container still holds the game's bytes. Opened the
        // way selecting it would, so what is written is the stashed edit rather
        // than the original with the edit left behind under the old identity.
        let active = self.model.active;
        self.load_campaign_overlay_for_key(active, key);
        let Some(source) = self.model.source() else {
            return Err("No source loaded".to_owned());
        };
        let TagSource::IoStoreContainerSet {
            containers,
            packages,
            ..
        } = &source.source
        else {
            return Err("Source is not a container".to_owned());
        };
        let archive = containers
            .get(*container)
            .ok_or("container provenance is stale")?
            .archive
            .clone();
        // The wrapper a rename reuses, found the way Duplicate and Export Mod
        // find it rather than by swapping the payload's suffix: a directory
        // index matches byte for byte, so a wrapper whose folder differs in
        // case from its payload's, or one only a lower layer carries, is not
        // at the swapped path.
        let resolved = resolve_source_uasset(containers, packages, *container, rel_path)?;
        let template = containers
            .get(resolved.container)
            .ok_or("container provenance is stale")?
            .archive
            .read(&resolved.rel_path)
            .map_err(|e| format!("read template .uasset: {e}"))?;
        let rel_path = rel_path.clone();
        let group = entry.group_name.clone().unwrap_or_default();
        // What the `.uasset` about to be reused is *to* this tag. It is read
        // back out of this tag's own package below, so its bindings are this
        // tag's bindings -- `wrapper_origin_for` is the one place that call is
        // made, so a Save As cannot start disagreeing with an Export Mod.
        let wrapper_origin =
            wrapper_origin_for(&entry.location).ok_or("Not a Campaign Evolved container tag")?;

        // Tag content: the edited document if the tag is loaded, shared for
        // the worker to serialize (whether it can is checked here, where
        // serializing it used to fail), else the original `.ubulk`.
        let payload = if let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(key) {
            doc.tag()
                .check_writable()
                .map_err(|e| format!("serialize tag: {e}"))?;
            ContainerTagPayload::Shared(doc.share().0)
        } else {
            ContainerTagPayload::Bytes(
                archive
                    .read(&rel_path)
                    .map_err(|e| format!("read tag: {e}"))?,
            )
        };

        let old_pkg = container_rel_to_package_path(&rel_path)
            .ok_or("could not derive source package path")?;
        let new_pkg = format!("/Game/Tags/{}-{group}", tag_path::to_unreal(new_rel));
        let leaf = tag_path::name(new_rel);
        let Some(output) = pick_override_utoc(&format!("{leaf}-{group}_P.utoc")) else {
            return Ok(None);
        };
        super::export::ensure_export_directory(&output)?;
        Ok(Some((
            NewContainerWrite {
                template,
                package: new_pkg,
                redirect: redirect.then_some(old_pkg),
                wrapper_origin,
                output,
                purpose: NewContainerPurpose::RenameExport,
            },
            payload,
        )))
    }

    /// Build the override container `write` describes from `payload` on a
    /// worker, through the replacing write: renaming to the same name again
    /// after a reload mounted the first result, or saving onto an installed
    /// mod, picks a container that is mapped. The lease on the output is
    /// taken here and held until the build answers
    /// ([`Self::handle_new_container_written`]).
    pub(in crate::app) fn start_new_container_write(&mut self, write: NewContainerWrite, payload: ContainerTagPayload) {
        let (lease, staging) = match self.begin_replacing_container(&write.output) {
            Ok(begun) => begun,
            Err(error) => {
                self.report_new_container_write(&write.purpose, &write.output, Err(error));
                return;
            }
        };
        let lease = self.park_container_write_lease(lease);
        let (panic_purpose, panic_output, panic_staging) =
            (write.purpose.clone(), write.output.clone(), staging.clone());
        self.spawn_job(
            move || {
                let built = build_new_container(&write, payload, &staging);
                let NewContainerWrite { mut purpose, output, .. } = write;
                if built.is_ok() {
                    purpose.make_row();
                }
                WorkerMessage::NewContainerWritten {
                    purpose,
                    output,
                    lease,
                    staging,
                    built,
                }
            },
            move |error| WorkerMessage::NewContainerWritten {
                purpose: panic_purpose,
                output: panic_output,
                lease,
                staging: panic_staging,
                built: Err(format!("the write crashed: {error}")),
            },
        );
    }

    /// Applies `WorkerMessage::NewContainerWritten`: swap the built container
    /// over its output and report, as the write did when it ran on the UI
    /// thread.
    pub(in crate::app) fn handle_new_container_written(
        &mut self,
        purpose: &NewContainerPurpose,
        output: &Path,
        lease: ContainerLeaseId,
        staging: &Path,
        built: Result<(), String>,
    ) {
        // The frame's lease sweep releases a lease whose workspace has gone,
        // and nothing was swapped then.
        let Some(lease) = self.take_container_write_lease(lease) else {
            discard_staging(staging);
            self.report_new_container_write(
                purpose,
                output,
                Err("its workspace closed before the container was written. Nothing was replaced".to_owned()),
            );
            return;
        };
        let replaced = self.finish_replacing_container(lease, output, staging, built);
        self.report_new_container_write(purpose, output, replaced.map(drop));
    }

    /// Say how a new override container's write went, and for a new tag's
    /// Save mark it saved if it still holds what was written.
    fn report_new_container_write(
        &mut self,
        purpose: &NewContainerPurpose,
        output: &Path,
        result: Result<(), String>,
    ) {
        match (purpose, result) {
            (NewContainerPurpose::RenameExport, Ok(())) => {
                // The full path, not the stem: the containers land under a
                // `~mods` folder when the pick was outside one, which is
                // not where the user looked.
                self.model.info(format!(
                    "Exported renamed tag → {}.utoc/.ucas/.pak — copy all three into \
                     Meteorite/Content/Paks/ (base game unchanged)",
                    output.with_extension("").display()
                ));
            }
            (NewContainerPurpose::RenameExport, Err(e)) => self.model.error(format!("Export failed: {e}")),
            (NewContainerPurpose::SaveNew { kit, key, stamp, tag, row, in_place, .. }, Ok(())) => {
                if let Some(kit) = self.model.resolve_kit(*kit) {
                    let stored = self.version_in_package(kit, key, output);
                    self.document_saved(kit, key, *stamp, stored, Arc::clone(tag), row.clone());
                }
                let stem = output.file_stem().and_then(|s| s.to_str()).unwrap_or("mod");
                self.model.info(if *in_place {
                    format!("Saved new tag → {}.utoc/.ucas/.pak", output.with_extension("").display())
                } else {
                    format!(
                        "Saved new tag → {stem}.utoc/.ucas/.pak in {} — copy all three into \
                         Meteorite/Content/Paks/ (base game unchanged)",
                        output.parent().map(|folder| folder.display().to_string()).unwrap_or_default()
                    )
                });
            }
            (NewContainerPurpose::SaveNew { .. }, Err(e)) => self.model.error(format!("Save failed: {e}")),
        }
    }

    /// Overwrite the current container tag inside its own pak, in place, and
    /// wait for it. **Destructive** — modifies the shipped game files.
    ///
    /// For the close prompt's Save, which reads the result off the document's
    /// dirty flag before it lets the app or workspace close. Everything else
    /// uses [`Self::begin_overwrite_current_tag_in_place`].
    pub(in crate::app) fn overwrite_current_tag_in_place(&mut self, key: &str) {
        let Some((job, lease, tag)) = self.prepare_in_place_overwrite(key) else {
            return;
        };
        let mut written = run_in_place_overwrite(&job, tag);
        self.release_overwrite_lease(&job, lease, &mut written);
        self.finish_in_place_overwrite(&job, written);
    }

    /// The same, with the write and the pak reopen on a worker. Only reached
    /// after the user confirms the overwrite, or has turned that off.
    pub(in crate::app) fn begin_overwrite_current_tag_in_place(&mut self, key: &str, ctx: &egui::Context) {
        let Some((job, lease, tag)) = self.prepare_in_place_overwrite(key) else {
            return;
        };
        let lease = self.park_container_write_lease(lease);
        self.mods.in_place_saves_running.push(job.stamp.kit);
        self.model.info(format!("Saving into {}…", job.utoc_path.display()));
        let panic_job = job.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let written = run_in_place_overwrite(&job, tag);
                WorkerMessage::InPlaceOverwriteFinished {
                    job: Box::new(job),
                    lease,
                    written: Box::new(written),
                }
            },
            move |error| WorkerMessage::InPlaceOverwriteFinished {
                job: Box::new(panic_job),
                lease,
                // A panic may have come after the write: remount rather than
                // trust the TOCs.
                written: Box::new(InPlaceOverwrite {
                    write: Err(error),
                    reopened: None,
                    touched: true,
                }),
            },
        );
    }

    /// Applies `WorkerMessage::InPlaceOverwriteFinished`.
    pub(in crate::app) fn handle_in_place_overwrite_finished(
        &mut self,
        job: &InPlaceOverwriteJob,
        lease: ContainerLeaseId,
        mut written: InPlaceOverwrite,
    ) {
        if let Some(running) =
            self.mods.in_place_saves_running.iter().position(|kit| *kit == job.stamp.kit)
        {
            self.mods.in_place_saves_running.swap_remove(running);
        }
        let Some(lease) = self.take_container_write_lease(lease) else { return };
        self.release_overwrite_lease(job, lease, &mut written);
        self.finish_in_place_overwrite(job, written);
    }

    /// Give back the lease of the overwrite `job`, which tells every
    /// workspace on this container what it did to the tags in it. The one
    /// whose document was written hears of that tag from
    /// [`Self::document_saved`], which a failed write never reaches.
    fn release_overwrite_lease(
        &mut self, job: &InPlaceOverwriteJob, mut lease: ContainerWriteLease, written: &mut InPlaceOverwrite,
    ) {
        lease.note_rewritten_tag(&job.rel_path, written.write.is_ok().then_some(job.stamp.kit));
        if let Some(Ok(archive)) = written.reopened.take() {
            lease.use_reopened_archive(archive);
        }
        let report = self.release_in_place_lease(lease, written.outcome());
        if !report.reopen_failures.is_empty() {
            written.reopened = Some(Err(report.reopen_failures.join("; ")));
        }
    }

    /// The version of the tag `key` in kit `kit`, now that its package
    /// `utoc` was written: what the kit's reader says, so that the document
    /// and whoever reads the saved tag agree, or, for a package the kit does
    /// not mount, the package file's own.
    fn version_in_package(&self, kit: usize, key: &str, utoc: &Path) -> TagVersion {
        let kit = &self.model.kits[kit];
        kit.source
            .as_ref()
            .zip(kit.entry_for_key(key))
            .map(|(source, entry)| source.tags.store().backend().tag_version(&store::tag_file_name(&source.source, entry)))
            .filter(|version| matches!(version, TagVersion::Packed(_)))
            .unwrap_or_else(|| {
                TagFileStamp::of_file(utoc)
                    .map_or(TagVersion::Missing, |stamp| TagVersion::Packed(MountId::of(utoc, &stamp)))
            })
    }

    /// Everything the in-place overwrite needs from the UI thread: the
    /// container, the write lease Duplicate, Rename and Delete take on the
    /// same files, and the document shared (it is serialized where the
    /// write runs, on the worker for Save). Whether it serializes at all is
    /// checked here, so a tag that cannot is refused before the lease, as it
    /// was when it was serialized here.
    pub(in crate::app) fn prepare_in_place_overwrite(
        &mut self,
        key: &str,
    ) -> Option<(InPlaceOverwriteJob, ContainerWriteLease, std::sync::Arc<TagFile>)> {
        if self.refuse_read_only_edit(self.model.active) {
            return None;
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return None;
        };
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            self.model.warning("Not a Campaign Evolved container tag");
            return None;
        };
        let container_idx = *container;
        let rel_path = rel_path.clone();
        let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(key) else {
            self.model.warning("Load the tag before saving");
            return None;
        };
        if let Err(e) = doc.tag().check_writable() {
            self.model.error(format!("Failed to serialize tag: {e}"));
            return None;
        }
        let (tag, content) = doc.share();
        let (root, containers) = {
            let Some(source) = self.model.source() else {
                self.model.warning("No source loaded");
                return None;
            };
            let TagSource::IoStoreContainerSet {
                root, containers, ..
            } = &source.source
            else {
                self.model.warning("Source is not a container");
                return None;
            };
            (root.clone(), containers.clone())
        };
        let Some(utoc_path) = containers.get(container_idx).map(|m| m.utoc_path.clone()) else {
            self.model.warning("Container provenance is stale");
            return None;
        };
        // The same lease Duplicate, Rename and Delete take: it refuses a second
        // write to this container while one is in flight (from this workspace
        // or another on the same install).
        let lease = match self
            .acquire_container_write_lease(&utoc_path, ContainerWriteMode::AppendInPlace)
        {
            Ok(lease) => lease,
            Err(failure) => {
                self.model.error(failure.to_string());
                return None;
            }
        };
        Some((
            InPlaceOverwriteJob {
                stamp: self.model.kit_stamp(),
                key: key.to_owned(),
                content,
                group_tag: entry.group_tag,
                root,
                containers,
                container_idx,
                utoc_path,
                rel_path,
            },
            lease,
            tag,
        ))
    }

    /// Install the reopened pak and report. The document is marked clean only
    /// if it was not edited while the write ran: the bytes on disk are the
    /// document as it was shared before it started.
    pub(in crate::app) fn finish_in_place_overwrite(&mut self, job: &InPlaceOverwriteJob, written: InPlaceOverwrite) {
        let saved = match written.write {
            Ok(saved) => saved,
            Err(e) => {
                // A mod exported by an older build carries the tag alone, so there
                // is no `.uasset` chunk to rewrite the declared length into and
                // nothing can be added to a container in place.
                let hint = if e.contains("no paired .uasset") {
                    " — export this mod again instead of saving into it"
                } else {
                    ""
                };
                self.model.error(format!("Overwrite failed: {e}{hint}"));
                return;
            }
        };
        // By kit, not by generation: the write has happened whatever bumped
        // the generation meanwhile (Export Mod mounting a new mod does), and
        // dropping the reopened archive then would leave the kit reading the
        // TOC from before the save. Neither step below needs the generation:
        // the archive goes only onto the container with this file, and the
        // document is marked saved only if its content has not moved.
        let Some(kit) = self.model.resolve_kit(job.stamp.kit) else {
            self.model.warning(format!(
                "Saved into {}, but the workspace closed meanwhile",
                job.utoc_path.display()
            ));
            return;
        };
        let disk = TagFileStamp::of_file(&job.utoc_path)
            .map_or(TagVersion::Missing, |stamp| TagVersion::Packed(MountId::of(&job.utoc_path, &stamp)));
        let stored = self.version_in_package(kit, &job.key, &job.utoc_path);
        let still_owns_entry = self.model.kits[kit].source.as_ref().is_some_and(|source| {
            self.model.kits[kit].entry_for_key(&job.key).is_some_and(|entry| {
                let TagEntryLocation::Container { container, rel_path } = &entry.location else { return false };
                *rel_path == job.rel_path
                    && crate::core::source::mounted_containers_at(&source.source, &job.utoc_path).contains(container)
            })
        });
        if still_owns_entry && stored.same(&disk) {
            self.document_saved(kit, &job.key, job.content, stored, saved.tag, Some(saved.row));
        } else if self.model.kits[kit].source.is_none()
            && let Some(doc) = self.model.kits[kit].parsed_tags.get_mut(&job.key)
        {
            doc.mark_saved(job.content, disk);
        }
        let reload_error = written.reopened.and_then(Result::err);
        self.model.set_status(match reload_error {
            Some(e) => Status::error(format!(
                "Saved into {}, but reloading the pak failed: {e}",
                job.utoc_path.display()
            )),
            None => Status::info(format!(
                "Saved into {} (game files modified)",
                job.utoc_path.display()
            )),
        });
    }

    /// Save a brand-new (in-memory) container tag as a new `_P` override
    /// container, and wait for it. A new tag has no baseline in the paks to
    /// overwrite, so this writes a standalone override package via
    /// `write_new_tag_container`, seeded with a same-group tag's `.uasset`
    /// or, for a group the game ships none of, one derived from the group.
    /// The base game is untouched; the user copies the emitted
    /// `.utoc`/`.ucas`/`.pak` into `Paks/`.
    ///
    /// For the close prompt's Save, which reads the result off the
    /// document's dirty flag. Ctrl+S uses
    /// [`Self::begin_save_new_container_tag`].
    pub(in crate::app) fn save_new_container_tag(&mut self, key: &str) {
        let Some((mut write, payload)) = self.prepare_new_container_save(key) else {
            return;
        };
        let written = self.write_replacing_container(&write.output, |staging| {
            build_new_container(&write, payload, staging)
        });
        if written.is_ok() {
            write.purpose.make_row();
        }
        self.report_new_container_write(&write.purpose, &write.output, written.map(drop));
    }

    /// The same, with the tag serialized and the container built on a
    /// worker ([`Self::start_new_container_write`]).
    pub(in crate::app) fn begin_save_new_container_tag(&mut self, key: &str) {
        if let Some((write, payload)) = self.prepare_new_container_save(key) {
            self.start_new_container_write(write, payload);
        }
    }

    /// Everything a new container tag's Save checks and picks on the UI
    /// thread, the file dialog included, in the order it always has. The
    /// document is shared for the worker to serialize, except under a
    /// derived wrapper, which is built from the tag's length before the
    /// dialog and so needs it serialized here.
    fn prepare_new_container_save(&mut self, key: &str) -> Option<(NewContainerWrite, ContainerTagPayload)> {
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return None;
        };
        let TagEntryLocation::NewContainer {
            template,
            package,
            group_tag,
        } = &entry.location
        else {
            self.model.warning("Not a new container tag");
            return None;
        };
        let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(key) else {
            self.model.warning("Load the tag before saving");
            return None;
        };
        let (tag, stamp) = doc.share();
        let payload = if matches!(template, NewContainerTemplate::Derived { .. }) {
            match tag.write_to_bytes() {
                Ok(b) => ContainerTagPayload::Bytes(b),
                Err(e) => {
                    self.model.error(format!("Failed to serialize tag: {e}"));
                    return None;
                }
            }
        } else {
            if let Err(e) = tag.check_writable() {
                self.model.error(format!("Failed to serialize tag: {e}"));
                return None;
            }
            ContainerTagPayload::Shared(Arc::clone(&tag))
        };
        let template = {
            let Some(source) = self.model.source() else {
                self.model.warning("No source loaded");
                return None;
            };
            let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
                self.model.warning("Source is not a container");
                return None;
            };
            // Only a derived wrapper reads the length; a cloned one is the
            // donor's bytes whatever the tag's size.
            let tag_len = match &payload {
                ContainerTagPayload::Bytes(bytes) => bytes.len() as u64,
                ContainerTagPayload::Shared(_) => 0,
            };
            match new_container_template_bytes(
                template,
                containers,
                package,
                tag_len,
                || self.model.find_container_template(*group_tag),
            ) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.model.error(error);
                    return None;
                }
            }
        };
        // An authored tag's wrapper came from an unrelated donor, so the
        // writer has to strip the donor's bindings rather than carry them.
        let Some(wrapper_origin) = wrapper_origin_for(&entry.location) else {
            self.model.warning("Not a new container tag");
            return None;
        };
        let leaf = package.rsplit('/').next().unwrap_or("tag");
        let output = pick_override_utoc(&format!("{leaf}_P.utoc"))?;
        if let Err(error) = super::export::ensure_export_directory(&output) {
            self.model.error(error);
            return None;
        }
        // Picked inside the game's own Paks tree, the files are already
        // where the game looks, and the copy instruction would be noise.
        let in_place = self
            .model
            .source()
            .is_some_and(|source| crate::core::tag_key::path_within(&output, source.source.root_path()));
        Some((
            NewContainerWrite {
                template,
                package: package.clone(),
                redirect: None,
                wrapper_origin,
                output,
                purpose: NewContainerPurpose::SaveNew {
                    kit: self.model.active_kit_id(),
                    key: key.to_owned(),
                    stamp,
                    tag,
                    group_tag: *group_tag,
                    row: None,
                    in_place,
                },
            },
            payload,
        ))
    }
}

/// Prompt for an override `.utoc` output path, defaulting to `default_name`.
///
/// The chosen path names the mod; where it goes is decided by
/// [`mod_output_path`], so every mod Baboon writes is laid out the same way.
pub(in crate::app) fn pick_override_utoc(default_name: &str) -> Option<PathBuf> {
    let output = rfd::FileDialog::new()
        .set_title("Export Override Container")
        .set_file_name(default_name)
        .add_filter("IoStore TOC", &["utoc"])
        .save_file()?;
    Some(mod_output_path(ensure_priority_suffix(with_utoc_extension(output))))
}

/// A tag for a new override container: the document shared, serialized
/// where the container is built, or bytes already.
pub(in crate::app) enum ContainerTagPayload {
    Shared(std::sync::Arc<TagFile>),
    Bytes(Vec<u8>),
}

/// A new override container to build: the wrapper, the package it names,
/// the optional redirect from the old package, and where it goes.
pub(in crate::app) struct NewContainerWrite {
    template: Vec<u8>,
    package: String,
    redirect: Option<String>,
    wrapper_origin: blam_tags::iostore::container::writer::WrapperOrigin,
    output: PathBuf,
    purpose: NewContainerPurpose,
}

/// What a new override container is written for, which decides what is
/// said once it is.
#[derive(Clone, Debug)]
pub(in crate::app) enum NewContainerPurpose {
    /// Save of the brand-new tag `key` in kit `kit`: clean once written if
    /// its document still holds `stamp`, whose contents `tag` is.
    SaveNew {
        kit: KitId,
        key: String,
        stamp: ContentStamp,
        tag: Arc<TagFile>,
        group_tag: u32,
        /// What the kit keeps of the tag, once [`Self::make_row`] made it.
        row: Option<KitTagRow>,
        /// The output is inside the game's own Paks tree.
        in_place: bool,
    },
    /// Rename of a shipped tag, exported as an override.
    RenameExport,
}

impl NewContainerPurpose {
    /// Make the kit's row of a saved new tag while its container is written,
    /// on the thread that writes it.
    fn make_row(&mut self) {
        match self {
            Self::SaveNew { tag, group_tag, row, .. } => *row = Some(row_of_container_tag(tag, *group_tag)),
            Self::RenameExport => {}
        }
    }
}

/// The kit's row of a tag written into a container, its references and its
/// searchable text. Only Campaign Evolved keeps tags in containers.
fn row_of_container_tag(tag: &TagFile, group_tag: u32) -> KitTagRow {
    row_of(tag, group_tag, Some(GameId::CampaignEvolved), RowParts { references: true, values: true })
}

/// Serialize `payload` and build `write`'s container at `staging`. No UI
/// state: runs on a worker, or inline for the close prompt.
fn build_new_container(write: &NewContainerWrite, payload: ContainerTagPayload, staging: &Path) -> Result<(), String> {
    let bytes = match payload {
        // Checked before the dialog, so this is not expected to fail.
        ContainerTagPayload::Shared(tag) => tag.write_to_bytes().map_err(|e| format!("serialize tag: {e}"))?,
        ContainerTagPayload::Bytes(bytes) => bytes,
    };
    blam_tags::iostore::container::writer::write_new_tag_container(
        &write.template,
        &bytes,
        &write.package,
        write.redirect.as_deref(),
        write.wrapper_origin,
        staging,
    )
    .map_err(|e| match write.purpose {
        NewContainerPurpose::RenameExport => format!("write container: {e}"),
        NewContainerPurpose::SaveNew { .. } => e.to_string(),
    })
}

/// An in-place container overwrite, as the worker needs it.
#[derive(Clone)]
pub(in crate::app) struct InPlaceOverwriteJob {
    stamp: KitStamp,
    key: String,
    /// The document and its contents as they were shared for the write.
    content: ContentStamp,
    group_tag: u32,
    root: PathBuf,
    containers: Vec<crate::core::source::MountedContainer>,
    container_idx: usize,
    utoc_path: PathBuf,
    rel_path: String,
}

/// The tag an in-place overwrite wrote, and what the kit keeps of it.
struct OverwrittenTag {
    tag: Arc<TagFile>,
    row: KitTagRow,
}

/// What an in-place overwrite did.
pub(in crate::app) struct InPlaceOverwrite {
    write: Result<OverwrittenTag, String>,
    /// The container reopened after a successful write, so later reads see it.
    reopened: Option<Result<blam_tags::iostore::IoStoreArchive, String>>,
    /// Whether the container's files may have changed.
    touched: bool,
}

impl InPlaceOverwrite {
    fn outcome(&self) -> ContainerWriteOutcome {
        if self.touched {
            ContainerWriteOutcome::Committed
        } else {
            ContainerWriteOutcome::Unchanged
        }
    }
}

/// Serialize `tag`, write it into its container and reopen it, and make the
/// kit's row of the tag. No UI state: runs on a worker, or inline for the
/// close prompt.
pub(in crate::app) fn run_in_place_overwrite(job: &InPlaceOverwriteJob, tag: Arc<TagFile>) -> InPlaceOverwrite {
    // `prepare_in_place_overwrite` checked it serializes, so a failure here
    // touched nothing and reads as a failed overwrite.
    let bytes = match tag.write_to_bytes() {
        Ok(bytes) => bytes,
        Err(error) => {
            return InPlaceOverwrite {
                write: Err(format!("serialize tag: {error}")),
                reopened: None,
                touched: false,
            };
        }
    };
    // Resolve against the MOUNTED archive, not a fresh handle: an override
    // container (an exported mod the user then reloaded) ships no directory
    // index, and only the mounted handle has the rebuilt file list that can
    // name `rel_path`.
    let archive = &job.containers[job.container_idx].archive;
    let write = blam_tags::iostore::container::writer::overwrite_tag_in_place_with(
        archive,
        &job.utoc_path,
        &job.rel_path,
        &bytes,
    )
    .map_err(|error| error.to_string());
    drop(bytes);
    let touched = write.is_ok();
    let reopened = touched.then(|| {
        crate::core::source::reopen_container_archive(&job.root, &job.containers, job.container_idx)
            .map_err(|error| error.to_string())
    });
    InPlaceOverwrite {
        write: write.map(|()| OverwrittenTag { row: row_of_container_tag(&tag, job.group_tag), tag }),
        reopened,
        touched,
    }
}

/// What Save does with an edited Campaign Evolved container tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ContainerSaveRoute {
    /// Show what shipping the change looks like. The edit is already carried in
    /// the workspace's stash, so nothing is lost by not writing.
    ExportReview,
    /// Overwrite the tag inside the game's own pak, after confirming.
    ConfirmOverwriteInPlace,
    /// The same overwrite, for a user who has turned the confirmation off.
    OverwriteInPlace,
}

/// Route Save for a container tag.
///
/// Writing back into the game's own paks edits the installed game, which is not
/// how a change should be shipped and is not something a user should reach by
/// pressing Save. It is an expert-mode route; everyone else is sent to the
/// export, which is the supported one.
pub(in crate::app) fn container_save_route(expert_mode: bool, confirm: bool) -> ContainerSaveRoute {
    match (expert_mode, confirm) {
        (false, _) => ContainerSaveRoute::ExportReview,
        (true, true) => ContainerSaveRoute::ConfirmOverwriteInPlace,
        (true, false) => ContainerSaveRoute::OverwriteInPlace,
    }
}

impl Model {
    pub(in crate::app) fn current_source_is_container(&self) -> bool {
        matches!(
            self.source().map(|s| &s.source),
            Some(TagSource::IoStoreContainerSet { .. })
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::mods::in_place::InPlaceOverwrite;
    use crate::app::mods::in_place::InPlaceOverwriteJob;

    fn camera_track() -> TagFile {
        TagFile::new(crate::app::test_definition_path("halo4_mcc/camera_track.json")).unwrap()
    }

    fn job(app: &Baboon, content: ContentStamp) -> InPlaceOverwriteJob {
        InPlaceOverwriteJob {
            stamp: app.model.kit_stamp(),
            key: "tag".to_owned(),
            content,
            group_tag: u32::from_be_bytes(*b"trak"),
            root: PathBuf::new(),
            containers: Vec::new(),
            container_idx: 0,
            utoc_path: std::env::temp_dir().join("baboon-in-place-test/pakchunk0-Windows.utoc"),
            rel_path: String::new(),
        }
    }

    fn saved(app: &Baboon) -> InPlaceOverwrite {
        let tag = app.model.kits[0].parsed_tags["tag"].share().0;
        InPlaceOverwrite {
            write: Ok(OverwrittenTag { tag, row: KitTagRow::default() }),
            reopened: None,
            touched: true,
        }
    }

    /// A new tag in kit 0 under "tag", and a container write for it whose
    /// wrapper is no package, so the build fails.
    fn failing_new_container_write(app: &mut Baboon, name: &str, purpose: impl FnOnce(&Baboon) -> NewContainerPurpose) -> (NewContainerWrite, ContainerTagPayload, PathBuf) {
        app.model.kits[0].parsed_tags.insert("tag".to_owned(), TagDocument::modified(camera_track()));
        let folder = crate::core::test_kits::unique_temp_dir(name);
        let write = NewContainerWrite {
            template: vec![0xEE; 16],
            package: "/Game/Tags/tag-camera_track".to_owned(),
            redirect: None,
            wrapper_origin: blam_tags::iostore::container::writer::WrapperOrigin::Template,
            output: folder.join("tag_P.utoc"),
            purpose: purpose(app),
        };
        let payload = ContainerTagPayload::Shared(app.model.kits[0].parsed_tags["tag"].share().0);
        (write, payload, folder)
    }

    /// A new tag's Save builds its container on a worker. The tag stays
    /// modified until the swap; a failed build replaces nothing, lets go of
    /// the output's lease and says so as the write on the UI thread did.
    #[test]
    fn a_new_container_save_builds_on_its_worker() {
        use crate::app::loose_fixture::pump_until;
        let mut app = Baboon::for_test();
        let (write, payload, folder) = failing_new_container_write(&mut app, "new-container-worker", |app| {
            let (tag, stamp) = app.model.kits[0].parsed_tags["tag"].share();
            NewContainerPurpose::SaveNew {
                kit: app.model.active_kit_id(),
                key: "tag".to_owned(),
                stamp,
                tag,
                group_tag: u32::from_be_bytes(*b"trak"),
                row: None,
                in_place: false,
            }
        });
        let output = write.output.clone();
        app.start_new_container_write(write, payload);
        assert!(app.model.kits[0].parsed_tags["tag"].dirty.is_set());
        pump_until(&mut app, "the write", |app| app.model.status.text().starts_with("Save failed"));
        assert!(app.model.status.text().ends_with("Nothing was replaced"), "{}", app.model.status);
        assert!(app.model.kits[0].parsed_tags["tag"].dirty.is_set(), "nothing was saved");
        assert!(!output.exists());
        let again = app
            .acquire_container_write_lease(&output, ContainerWriteMode::Replace)
            .expect("the worker let go of its lease");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A rename's override export builds on the same worker and reports as
    /// Export did.
    #[test]
    fn a_rename_export_builds_on_its_worker() {
        use crate::app::loose_fixture::pump_until;
        let mut app = Baboon::for_test();
        let (write, payload, folder) =
            failing_new_container_write(&mut app, "rename-export-worker", |_| NewContainerPurpose::RenameExport);
        let output = write.output.clone();
        app.start_new_container_write(write, payload);
        pump_until(&mut app, "the write", |app| app.model.status.text().starts_with("Export failed"));
        assert!(app.model.status.text().ends_with("Nothing was replaced"), "{}", app.model.status);
        assert!(!output.exists());
        let again = app
            .acquire_container_write_lease(&output, ContainerWriteMode::Replace)
            .expect("the worker let go of its lease");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The write runs on a worker from bytes serialized before it started.
    /// An edit made meanwhile is not in them, so the tag stays dirty.
    #[test]
    fn a_tag_edited_during_its_save_stays_dirty() {
        let mut app = Baboon::for_test();
        app.model.kits[0]
            .parsed_tags
            .insert("tag".to_owned(), TagDocument::modified(camera_track()));
        let at_save = app.model.kits[0].parsed_tags["tag"].content_stamp();

        app.model.kits[0].parsed_tags.get_mut("tag").unwrap().test_touch();
        app.finish_in_place_overwrite(&job(&app, at_save), saved(&app));
        assert!(
            app.model.kits[0].parsed_tags["tag"].dirty.is_set(),
            "edited mid-save"
        );

        let now = app.model.kits[0].parsed_tags["tag"].content_stamp();
        app.finish_in_place_overwrite(&job(&app, now), saved(&app));
        assert!(
            !app.model.kits[0].parsed_tags["tag"].dirty.is_set(),
            "saved as it stands"
        );
    }

    /// The write has happened whatever moved the generation meanwhile (an
    /// Export Mod mount does), so the save still lands on its document.
    #[test]
    fn a_save_lands_after_the_generation_moves() {
        let mut app = Baboon::for_test();
        app.model.kits[0]
            .parsed_tags
            .insert("tag".to_owned(), TagDocument::modified(camera_track()));
        let at_save = app.model.kits[0].parsed_tags["tag"].content_stamp();
        let job = job(&app, at_save);
        app.model.kits[0].entries_changed();
        app.finish_in_place_overwrite(&job, saved(&app));
        assert!(
            !app.model.kits[0].parsed_tags["tag"].dirty.is_set(),
            "{}",
            app.model.status
        );
    }

    /// The worker's lease is released whatever the write did, or the
    /// container refuses every later write.
    #[test]
    fn a_failed_in_place_overwrite_releases_its_lease() {
        let mut app = Baboon::for_test();
        let job = job(&app, TagDocument::modified(camera_track()).content_stamp());
        let lease = app
            .acquire_container_write_lease(&job.utoc_path, ContainerWriteMode::AppendInPlace)
            .unwrap();
        let lease = app.park_container_write_lease(lease);
        let failed = InPlaceOverwrite {
            write: Err("no paired .uasset".to_owned()),
            reopened: None,
            touched: false,
        };
        let utoc = job.utoc_path.clone();
        app.handle_in_place_overwrite_finished(&job, lease, failed);
        assert!(
            app.model.status.text().contains("export this mod again"),
            "{}",
            app.model.status
        );
        let again = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("the container is writable again");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
    }
}
