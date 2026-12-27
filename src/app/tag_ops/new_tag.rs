//! New Tag: choosing a group and path, and creating the tag as a loose file or,
//! in Campaign Evolved, as a new container tag from a shipped template.

use super::*;
use crate::app::tag_ops::group_report::{group_authorability, shipped_count_of_group};
use crate::app::documents::saving::register_saved_copy_in_loaded_source;
use crate::app::mods::campaign_entry_project_parts;
use crate::app::documents::saving::{new_tag_output_path_from_dialog, tag_path_in_root};
use crate::core::group_folders::TagNaming;
use crate::app::documents::saving::load_new_tag_groups;
use crate::core::source::{KitTagRow, RowParts, row_of, store};
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagHandle, TagVersion};
use blam_tags_definitions::new_procs::apply_new_procs;

/// All of a tag's row.
pub(super) const WHOLE_ROW: RowParts = RowParts { references: true, values: true };

/// Keep the row of the tag open at `key`, which exists only in memory: made
/// from its document, because there is no saved tag that a search or the
/// reference index could read it from.
fn keep_row_of_unsaved_tag(kit: &mut Kit, key: &str) {
    let game = kit.source.as_ref().and_then(|source| source.game);
    let row = kit
        .parsed_tags
        .get(key)
        .map(|document| row_of(document.tag(), document.tag().group().tag, game, WHOLE_ROW));
    if let Some(row) = row {
        kit.set_tag_row(key, row);
    }
}

impl Baboon {
    pub(in crate::app) fn open_new_tag_dialog(&mut self) {
        self.dialogs.open(self.new_tag_dialog());
    }

    /// A fresh New Tag dialog for the active workspace.
    fn new_tag_dialog(&self) -> NewTagDialog {
        let default_game = self
            .model.source()
            .and_then(|source| source.game)
            .unwrap_or(GameId::Halo3);
        let mut dialog = NewTagDialog {
            kit: self.model.active_kit_id(),
            game: default_game,
            rel_path: String::new(),
            output_path: None,
            groups: Vec::new(),
            selected_group: 0,
            error: None,
            authorability: None,
        };
        dialog.refresh_groups(&self.model);
        let kit = &self.model.kits[self.model.active];
        let view = &self.views[kit.id];
        let folder = kit.current_pane.as_deref()
            .and_then(|pane| view.browser.folder_browsers.get(pane))
            .map(|folder| tag_path::relative_tag_path(&folder.rel_path))
            .or_else(|| {
                let entry = kit.entry_for_key(kit.selected_key.as_deref()?)?;
                let path = tag_path::from_input(&entry.display_path);
                Some(tag_path::parent(&path).unwrap_or_default().to_owned())
            })
            .unwrap_or_default();
        dialog.set_folder(&folder);
        dialog
    }

    /// Open the New Tag dialog pre-filled with a container folder (from a
    /// right-clicked folder node), leaving the leaf name for the user to type.
    pub(in crate::app) fn open_new_tag_dialog_in_folder(&mut self, folder_rel: Option<&str>) {
        let mut dialog = self.new_tag_dialog();
        dialog.set_folder(folder_rel.unwrap_or_default());
        self.dialogs.open(dialog);
    }

    /// Create the tag the New Tag dialog describes. The dialog is taken out of
    /// the host while it is, and put back — carrying the reason — when the
    /// tag cannot be made.
    pub(in crate::app) fn create_new_tag(&mut self) {
        let Some(mut dialog) = self.dialogs.close::<NewTagDialog>() else {
            return;
        };
        if !self.create_tag_from(&mut dialog) {
            self.dialogs.open(dialog);
        }
    }

    /// Whether the tag `dialog` describes was created.
    fn create_tag_from(&mut self, dialog: &mut NewTagDialog) -> bool {
        // The tag is written into the active kit's source, and nothing below
        // names a workspace, so without this the tag is created in whichever
        // game was focused when Create was pressed rather than the one the
        // dialog was opened for.
        if !self.focus_navigation_kit(dialog.kit) {
            dialog.error = Some("The workspace this tag was being created in is closed".to_owned());
            return false;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return false;
        }
        // Campaign Evolved containers have no loose tags folder to write into —
        // create the tag purely in memory and let Save / Export Mod write it.
        if self.model.current_source_is_container() {
            return self.create_new_container_tag(dialog);
        }
        let Some(root) = self.model.loaded_tags_root() else {
            dialog.error =
                Some("Load a loose editing-kit tags folder before creating a tag".to_owned());
            return false;
        };
        let Some(group) = dialog.groups.get(dialog.selected_group).cloned() else {
            dialog.error = Some("Choose a tag group".to_owned());
            return false;
        };
        // The other tools don't look for a 1999 tag where its own do, or know
        // one by its folder, so neither kit could use the other's.
        if self.model.keeps_group_folders(self.model.active) != (dialog.naming() == TagNaming::GroupFolder) {
            dialog.error = Some(if dialog.naming() == TagNaming::GroupFolder {
                "A 1999 Halo CE tag can only be made in a 1999 Halo CE kit".to_owned()
            } else {
                "Only 1999 Halo CE tags can be made in this kit".to_owned()
            });
            return false;
        }
        let chosen = match &dialog.output_path {
            Some(output) => new_tag_picked_output_path(&root, output, &group, dialog.naming()),
            None => new_tag_typed_output_path(&root, &dialog.rel_path, &group, dialog.naming()),
        };
        let output = match chosen {
            Ok((output, rel_path)) => {
                dialog.rel_path = rel_path;
                output
            }
            Err(error) => {
                dialog.error = Some(error);
                return false;
            }
        };
        if output.exists() {
            dialog.error = Some(format!("{} already exists", output.display()));
            return false;
        }
        // A Halo CE or Halo 2 kit takes the classic file, with the 64-byte
        // header its tool writes; `TagFile::new` makes the MCC container, which
        // that kit's Guerilla cannot load.
        let classic = dialog.game.classic_engine();
        let created = match classic {
            Some(engine) => {
                TagFile::new_classic(&group.schema_path, engine).map_err(|e| e.to_string())
            }
            None => TagFile::new(&group.schema_path).map_err(|e| e.to_string()),
        };
        let tag = match created {
            Ok(mut tag) => {
                apply_new_procs(&mut tag, dialog.game);
                if CONVERSION_PROFILES.contains(&dialog.game.as_str())
                    && let Err(error) = apply_editing_kit_mcc_header(&mut tag, dialog.game.as_str())
                {
                    dialog.error = Some(error);
                    return false;
                }
                tag
            }
            Err(error) => {
                dialog.error = Some(format!("Could not create tag: {error}"));
                return false;
            }
        };
        if let Some(parent) = output.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            dialog.error = Some(format!("Could not create {}: {error}", parent.display()));
            return false;
        }
        let stamp = match tag.write_atomic_bytes().and_then(|bytes| tag.save(&output, &bytes)) {
            Ok(stamp) => stamp,
            Err(error) => {
                dialog.error = Some(format!("Could not write {}: {error}", output.display()));
                return false;
            }
        };

        let Some(source) = self.model.source() else {
            dialog.error = Some(format!("Wrote {}, but its tags folder is not loaded", output.display()));
            return false;
        };
        // Built the way the folder scan builds it, so the key is the scan's
        // `file:` key: a bare display-path key cannot be read back out of the
        // entry index, and a row carrying one made the whole index fail to load.
        let entry = match loose_file_entry(&root, &output, &source.names) {
            Ok(Some(entry)) => entry,
            Ok(None) => {
                dialog.error = Some(format!(
                    "Wrote {}, but it does not read back as a tag",
                    output.display()
                ));
                return false;
            }
            Err(error) => {
                dialog.error = Some(format!(
                    "Wrote {}, but could not inspect it: {error:#}",
                    output.display()
                ));
                return false;
            }
        };
        let row = row_of(&tag, entry.group_tag, source.game, WHOLE_ROW);
        let written = TagHandle {
            key: store::tag_key(&source.tags, &entry),
            tag: Arc::new(tag),
            version: TagVersion::File(stamp),
        };
        self.register_created_tag(self.model.active, &entry, written, row);
        self.model.info(format!("Created {}", output.display()));
        true
    }

    /// Create a brand-new Campaign Evolved tag in memory (no pak write). The tag
    /// is a defaults-initialized `TagFile::new` from the group schema, registered
    /// dirty at the dialog's container-relative path; Save / Export Mod then write
    /// it via `write_new_tag_container`.
    fn create_new_container_tag(&mut self, dialog: &mut NewTagDialog) -> bool {
        let Some(group) = dialog.groups.get(dialog.selected_group).cloned() else {
            dialog.error = Some("Choose a tag group".to_owned());
            return false;
        };
        if !dialog.has_tag_name() {
            dialog.error = Some("Enter a name for the new tag".to_owned());
            return false;
        }
        let rel = normalize_container_tag_rel(&dialog.rel_path);
        if rel.is_empty() {
            dialog.error = Some(r"Enter a tag path (e.g. objects\foo\bar)".to_owned());
            return false;
        }
        let tag = match TagFile::new(&group.schema_path) {
            Ok(mut tag) => {
                // `TagFile::new` stamps the generation of the profile its
                // definitions folder names; stamped again by game here so a
                // schema read from anywhere still carries Campaign Evolved's,
                // which the simulation expects.
                if let Err(error) = apply_editing_kit_mcc_header(&mut tag, GameId::CampaignEvolved.as_str()) {
                    dialog.error = Some(error);
                    return false;
                }
                tag
            }
            Err(error) => {
                dialog.error = Some(format!("Could not create tag: {error}"));
                return false;
            }
        };
        match self.add_new_container_tag(&rel, group.group_tag, &group.name, &group.extension, tag)
        {
            Ok(()) => {
                self.model.info(format!("Created {rel}.{} (unsaved)", group.extension));
                true
            }
            Err(error) => {
                dialog.error = Some(error);
                false
            }
        }
    }

    /// Register a brand-new in-memory container tag (shared by New Tag and
    /// Import-of-a-new-path). `logical` is the normalized container-relative path
    /// (no extension). Fails if the path is empty, the group's wrapper can be
    /// neither cloned nor derived, or a new tag already occupies that path.
    pub(in crate::app) fn add_new_container_tag(
        &mut self,
        logical: &str,
        group_tag: u32,
        group_name: &str,
        extension: &str,
        tag: TagFile,
    ) -> Result<(), String> {
        let entry = self.new_container_tag_entry(logical, group_tag, group_name, extension)?;
        self.register_in_memory_tag(entry, tag);
        Ok(())
    }

    /// The entry [`Self::add_new_container_tag`] would register, or why it
    /// cannot: checked apart from the tag, so a caller can keep the tag when
    /// the path is refused.
    pub(in crate::app) fn new_container_tag_entry(
        &self,
        logical: &str,
        group_tag: u32,
        group_name: &str,
        extension: &str,
    ) -> Result<TagEntry, String> {
        if logical.is_empty() {
            return Err("Enter a tag path (e.g. objects\\foo\\bar)".to_owned());
        }
        // Every folder and the leaf, by the rules Duplicate and New Folder
        // apply: each becomes a directory node in a pak's index and a path
        // component on disk during extraction, so `..`, Windows-illegal
        // characters and reserved names are refused rather than written.
        for segment in logical.split(tag_path::SEPARATOR) {
            super::duplicate::validate_leaf_characters(segment, "A folder or tag name", "Enter a tag path")?;
        }
        let template =
            new_container_template_for(self.model.find_container_template(group_tag), group_name)?;
        let package = new_container_package(logical, group_name);
        let key = new_tag_entry_key(&package);
        let entry = TagEntry {
            key,
            display_path: format!("{logical}.{extension}"),
            group_tag,
            group_name: Some(crate::core::source::intern_group_name(group_name)),
            location: TagEntryLocation::NewContainer {
                template,
                package,
                group_tag,
            },
        };
        if self.model.campaign_path_taken(self.model.active, &entry, None) {
            return Err(format!("A tag already exists at {logical}"));
        }
        Ok(entry)
    }

    /// Save As for a tag the game ships: an unsaved copy at `new_rel`, which the
    /// editor moves to. Nothing is written until Save or Export Mod, as with New
    /// Tag. The copy is wrapped in the original's own `.uasset`, so it keeps the
    /// Unreal bindings the original has. The original's tab gives way, unless
    /// it holds unsaved edits: those stay with it. Returns the status line.
    pub(in crate::app) fn save_container_tag_as_copy(
        &mut self,
        key: &str,
        new_rel: &str,
    ) -> Result<String, String> {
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
        if new_rel.is_empty() {
            return Err("Enter a tag path (e.g. objects\\foo\\bar)".to_owned());
        }
        let (wrapper_container, uasset) = self
            .model
            .source()
            .and_then(|source| container_wrapper_path(&source.source, *container, rel_path))
            .ok_or("This tag is not stored as a .ubulk")?;
        let (source, ..) = campaign_entry_project_parts(&entry)
            .ok_or("This tag has no project identity to copy it from")?;
        let (group_name, extension) = group_name_and_extension(&entry);
        let package = new_container_package(new_rel, &group_name);
        let copy_entry = TagEntry {
            key: new_tag_entry_key(&package),
            display_path: format!("{new_rel}.{extension}"),
            group_tag: entry.group_tag,
            group_name: Some(crate::core::source::intern_group_name(&group_name)),
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Copy {
                    container: wrapper_container,
                    rel_path: uasset,
                    source,
                },
                package,
                group_tag: entry.group_tag,
            },
        };
        let kit = self.model.active;
        if self.model.campaign_path_taken(kit, &copy_entry, None) {
            return Err(format!("A tag already exists at {}", copy_entry.display_path));
        }
        let document = self.model.kits[kit]
            .parsed_tags
            .get(key)
            .ok_or("Load the tag before saving it as a copy")?;
        let original_clean = !document.dirty.is_set();
        // A clone keeps everything Save would write; it equals the tag's own
        // bytes read back.
        let copy = document.tag().clone();
        let copy_key = copy_entry.key.clone();
        let display = copy_entry.display_path.clone();
        self.register_in_memory_tag(copy_entry, copy);
        if original_clean {
            self.close_tab(key);
            self.model.kits[kit].selected_key = Some(copy_key);
        }
        Ok(format!("Saved as {display} (unsaved until Save or Export Mod)"))
    }

    /// Rename/move (`duplicate == false`) or copy (`duplicate == true`) a
    /// brand-new container tag to `new_rel`. Nothing is written: a new tag lives
    /// only in its document until Save/Export Mod, so this rewrites the entry
    /// (and re-homes the document under the new key) in memory. Returns the
    /// status line to show.
    pub(in crate::app) fn apply_new_container_rename(
        &mut self,
        key: &str,
        new_rel: &str,
        duplicate: bool,
    ) -> Result<String, String> {
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            return Err("Tag is no longer in the source".to_owned());
        };
        let TagEntryLocation::NewContainer {
            template,
            group_tag,
            ..
        } = &entry.location
        else {
            return Err("Not a new Campaign Evolved tag".to_owned());
        };
        let (template, group_tag) = (template.clone(), *group_tag);
        if new_rel.is_empty() {
            return Err("Enter a tag path (e.g. objects\\foo\\bar)".to_owned());
        }
        let (group_name, extension) = group_name_and_extension(&entry);

        if duplicate {
            let copy = self.model.kits[self.model.active]
                .parsed_tags
                .get(key)
                .ok_or("Load the tag before copying it")?
                .tag()
                .clone();
            // A copy of a Save As copy wears the same shipped tag's wrapper; a
            // fresh donor would drop the bindings it was made to keep.
            if let NewContainerTemplate::Copy { .. } = &template {
                let package = new_container_package(new_rel, &group_name);
                let copy_entry = TagEntry {
                    key: new_tag_entry_key(&package),
                    display_path: format!("{new_rel}.{extension}"),
                    group_tag,
                    group_name: Some(crate::core::source::intern_group_name(&group_name)),
                    location: TagEntryLocation::NewContainer {
                        template,
                        package,
                        group_tag,
                    },
                };
                if self.model.campaign_path_taken(self.model.active, &copy_entry, None) {
                    return Err(format!("A tag already exists at {new_rel}"));
                }
                self.register_in_memory_tag(copy_entry, copy);
            } else {
                self.add_new_container_tag(new_rel, group_tag, &group_name, &extension, copy)?;
            }
            return Ok(format!("Copied to {new_rel}.{extension} (unsaved)"));
        }

        let package = new_container_package(new_rel, &group_name);
        let new_key = new_tag_entry_key(&package);
        if new_key == key {
            return Ok(format!("{} is already at that path", entry.display_path));
        }
        let moved = TagEntry {
            key: new_key.clone(),
            display_path: format!("{new_rel}.{extension}"),
            group_tag: entry.group_tag,
            group_name: entry.group_name.clone(),
            location: TagEntryLocation::NewContainer {
                template,
                package,
                group_tag,
            },
        };
        // The tag being moved may itself answer to the new identity (a change
        // of letter case only), and is not in its own way.
        if self.model.campaign_path_taken(self.model.active, &moved, Some(key)) {
            return Err(format!("A tag already exists at {new_rel}"));
        }
        let kit = self.model.active;
        if !self.model.kits[kit].parsed_tags.contains_key(key) {
            return Err("Load the tag before renaming it".to_owned());
        }
        // The project stashes overlays under the package path, so the old
        // identity has to go — otherwise the checkpoint keeps a copy of the tag
        // at its previous path and restores it as a second tag next session.
        self.forget_campaign_overlay(kit, key);
        // Re-keyed rather than forgotten and registered afresh: a rename is
        // not a reason to lose the document's undo journal, its keywords, the
        // documents held with it, or where its tab sits.
        let old_display = entry.display_path.clone();
        let folder_seeds = self.model.kits[kit].folder_seeds();
        if let Some(source) = self.model.kits[kit].source.as_mut() {
            source.remove_entry(key, &folder_seeds);
            source.upsert_entry(moved, &folder_seeds);
        }
        let KitMut { kit: kit_state, view } = self.kit_and_view(kit);
        // An unsaved new tag lives in memory and is never read from disk, so
        // no read can be in flight for it.
        let _ = super::rename_in_place::rekey_tag_in_kit(kit_state, view, key, &new_key);
        // Made again rather than moved: the document may have been edited
        // since, and nothing is ever saved that would bring its row up to date.
        kit_state.forget_tag_row(key);
        keep_row_of_unsaved_tag(kit_state, &new_key);
        self.model.kits[kit].selected_key = Some(new_key);
        Ok(format!(
            "Renamed {old_display} → {new_rel}.{extension} (unsaved)"
        ))
    }

    /// Register an in-memory (unsaved) container tag: insert it into the browser
    /// entries, rebuild the folder + group trees so it shows up, open it in a
    /// **dirty** tab, and select it. Used by New Tag and Import for CE.
    pub(in crate::app) fn register_in_memory_tag(&mut self, entry: TagEntry, tag: TagFile) {
        let key = entry.key.clone();
        self.stash_in_memory_tag(entry, tag);
        self.kit_and_view(self.model.active).open_tag_pane(&key);
        self.model.kits[self.model.active].selected_key = Some(key);
    }

    /// The same registration without opening or selecting the tag.
    ///
    /// Recovering a stashed new tag at startup has to put it back in the browser
    /// without deciding what the user is looking at: adopting two of them would
    /// otherwise open two tabs and steal the selection on every launch.
    pub(in crate::app) fn stash_in_memory_tag(&mut self, entry: TagEntry, tag: TagFile) {
        let key = entry.key.clone();
        let kit = &mut self.model.kits[self.model.active];
        let folder_seeds = kit.folder_seeds();
        if let Some(source) = kit.source.as_mut() {
            source.upsert_entry(entry, &folder_seeds);
        }
        kit.entries_changed();
        kit.parsed_tags.insert(key.clone(), TagDocument::modified(tag));
        keep_row_of_unsaved_tag(kit, &key);
    }

    /// Add the tag at `entry`, whose file Baboon just wrote, to kit
    /// `kit_index`'s browser, and open it there. `written` is the tag as that
    /// file has it.
    ///
    /// `row` is what the kit keeps of it. With its references known at once it
    /// is listed as a referrer straight away: a duplicate copies a tag's
    /// references, and Delete on a tag the copy refers to must name the copy.
    pub(in crate::app) fn register_created_tag(
        &mut self,
        kit_index: usize,
        entry: &TagEntry,
        written: TagHandle,
        row: KitTagRow,
    ) {
        let kit = &mut self.model.kits[kit_index];
        let folder_seeds = kit.folder_seeds();
        if let Some(source) = kit.source.as_mut() {
            source.upsert_entry(entry.clone(), &folder_seeds);
        }
        kit.entries_changed();
        self.record_saved_row(kit_index, entry, row);
        self.open_written_tag(kit_index, &entry.key, written);
    }

    /// Open and select the tag at `key` in kit `kit_index`, which Baboon just
    /// wrote and `written` holds, and say that it is there now: a level or a
    /// model that found nothing under its name loads it.
    pub(super) fn open_written_tag(&mut self, kit_index: usize, key: &str, written: TagHandle) {
        // Nobody has to parse what was in hand here.
        store::instances().offer(&written);
        if let TagVersion::File(stamp) = &written.version
            && let Some(path) = file_key_path(key)
        {
            self.model.kits[kit_index].disk.note_own_write(path, Some(*stamp));
        }
        let change = TagChange {
            tag: written.key.clone(),
            from: TagVersion::Missing,
            to: written.version.clone(),
            parts: ChangedParts::Whole,
            // The kit's row of the tag came with it.
            cause: ChangeCause::Save,
            settled: true,
        };
        let mut both = self.kit_and_view(kit_index);
        both.kit.parsed_tags.insert(key.to_owned(), TagDocument::opened(written));
        both.open_tag_pane(key);
        both.kit.selected_key = Some(key.to_owned());
        let kit = self.model.kits[kit_index].id;
        self.queue_change(kit, change, Some(Arc::from(key)));
    }

    /// Add a tag file Baboon just wrote at `path` to kit `kit`'s browser,
    /// if it lies inside the kit's loaded tags folder; `None` when it does
    /// not.
    pub(in crate::app) fn register_saved_copy_in_kit(&mut self, kit: usize, path: &Path) -> Result<Option<TagEntry>, String> {
        let Some(source) = self.model.kits[kit].source.as_mut() else {
            return Ok(None);
        };
        let registered = register_saved_copy_in_loaded_source(source, path)?;
        if registered.is_some() {
            self.model.kits[kit].entries_changed();
        }
        Ok(registered)
    }
}

impl Model {
    /// Whether a new Campaign Evolved tag at `entry`'s path would collide with
    /// one already in kit `kit`, other than the tag at key `except`.
    ///
    /// By key **and** by identity. A new tag is keyed by its package and a
    /// shipped one by its chunk and payload path, so two tags at the same
    /// logical path never share a key; only the identity sees that a shipped
    /// tag is already there, and the new one would shadow it on Save or Export
    /// Mod.
    pub(in crate::app) fn campaign_path_taken(
        &self,
        kit: usize,
        entry: &TagEntry,
        except: Option<&str>,
    ) -> bool {
        let Some(state) = self.kits.get(kit) else {
            return false;
        };
        let other = |key: &str| except != Some(key);
        if other(&entry.key)
            && (state.parsed_tags.contains_key(&entry.key)
                || state
                    .source
                    .as_ref()
                    .is_some_and(|source| source.entry_for_key(&entry.key).is_some()))
        {
            return true;
        }
        campaign_entry_project_parts(entry).is_some_and(|(identity, ..)| {
            self.campaign_entry_for_identity(kit, &identity)
                .is_some_and(|found| other(&found.key))
        })
    }
}

/// Choose the container tag whose `.uasset` a new tag will donate its package
/// structure from, returning its container index and container path.
///
/// Same-group only. A donor of another group is not an option: its wrapper is
/// the wrong shape for the destination class, and the two ways that can go
/// wrong are both silent. A donor carrying properties names *different*
/// properties under the destination's schema, because they are positional; a
/// bare donor given to a class that has properties declares none of them.
///
/// It does not have to be an option, either. A group the game ships no tag of
/// is served by [`NewContainerTemplate::Derived`] instead, which builds the
/// wrapper from the group's own rules. Measured over the mounted paks by
/// `blam-tags`' `ce_group_census` example: of the 141 defined groups the game
/// ships 101, and 36 of the remaining 40 derive. The last four are
/// `object`/`unit`/`item`/`device` — Halo's abstract base groups, which have no
/// standalone instances by design and are refused rather than fabricated.
pub(in crate::app) fn pick_container_template<'a>(
    entries: impl Iterator<Item = &'a TagEntry>,
    group_tag: u32,
) -> Option<(usize, String)> {
    entries
        .filter(|entry| entry.group_tag == group_tag)
        .find_map(|entry| match &entry.location {
            TagEntryLocation::Container {
                container,
                rel_path,
            } => rel_path
                .strip_suffix(".ubulk")
                .map(|stem| (*container, format!("{stem}.uasset"))),
            _ => None,
        })
}

/// Where the wrapper of the container tag at `container`/`ubulk` is, as the
/// mount has it: resolved the way Duplicate resolves it, which finds a wrapper
/// whose folder differs in case from its payload's, or one only a lower layer
/// carries. The swapped `.ubulk` → `.uasset` path is only the answer when
/// nothing resolves, as with no containers to ask. `None` for a payload that is
/// not a `.ubulk`.
pub(in crate::app) fn container_wrapper_path(
    source: &TagSource,
    container: usize,
    ubulk: &str,
) -> Option<(usize, String)> {
    let swapped = ubulk
        .strip_suffix(".ubulk")
        .map(|stem| format!("{stem}.uasset"))?;
    if let TagSource::IoStoreContainerSet {
        containers,
        packages,
        ..
    } = source
        && let Ok(resolved) =
            crate::app::tag_ops::duplicate::resolve_source_uasset(containers, packages, container, ubulk)
    {
        return Some((resolved.container, resolved.rel_path));
    }
    Some((container, swapped))
}

/// Normalize a user-entered container tag path into its container-relative
/// logical tag path: lowercase, either separator taken as `\`, empty
/// segments dropped (so repeated and leading/trailing separators go), and a
/// tag extension on the leaf trimmed. `Objects//Foo/bar.biped` is
/// `objects\foo\bar`.
pub(in crate::app) fn normalize_container_tag_rel(input: &str) -> String {
    let lowered = tag_path::from_input(input.trim()).to_ascii_lowercase();
    let mut segments: Vec<&str> = tag_path::segments(&lowered).collect();
    // Drop a trailing tag extension on the leaf (`foo.biped` → `foo`).
    if let Some(last) = segments.last_mut()
        && let Some((stem, _ext)) = tag_path::split_extension(last)
    {
        *last = stem;
    }
    segments.join("\\")
}

/// Decide where a new tag's `.uasset` wrapper will come from.
///
/// A same-group tag in the mounted paks is the first choice: cloning one is the
/// path with the most mileage on it, and it is right for every group the game
/// actually ships. When there is none, the wrapper is derivable — but only for
/// a group whose class adds nothing over `BlamTagDataAssetBase`, since anything
/// more names other packages and needs an import map that cannot be derived
/// from the group alone. A group with neither is refused here rather than
/// producing a tag that cannot be saved later.
pub(in crate::app) fn new_container_template_for(
    donor: Option<(usize, String)>,
    group_name: &str,
) -> Result<NewContainerTemplate, String> {
    if let Some((container, rel_path)) = donor {
        return Ok(NewContainerTemplate::Donor {
            container,
            rel_path,
        });
    }
    let usmap = blam_tags::iostore::object::usmap::Usmap::meteorite_shared()
        .ok_or_else(|| "Could not load the Unreal mappings".to_owned())?;
    if blam_tags::iostore::asset::tag_package::is_bare_group(group_name, usmap) {
        return Ok(NewContainerTemplate::Derived {
            group: group_name.to_owned(),
        });
    }
    Err(format!(
        "No existing {group_name} tag in the mounted paks to use as a template, and a \
         {group_name} wrapper cannot be derived because the group carries Unreal properties \
         that name other packages"
    ))
}

/// The `.uasset` bytes to seed a new tag's package with, cloned or derived.
///
/// `reresolve` finds a fresh donor when the recorded one no longer reads. It is
/// a closure rather than a container index because the two callers scope it to
/// different kits: Save uses the active one, Export Mod the one being exported.
pub(in crate::app) fn new_container_template_bytes(
    template: &NewContainerTemplate,
    containers: &[crate::core::source::MountedContainer],
    package: &str,
    tag_len: u64,
    reresolve: impl FnOnce() -> Option<(usize, String)>,
) -> Result<Vec<u8>, String> {
    match template {
        NewContainerTemplate::Donor {
            container,
            rel_path,
        } => {
            // The recorded donor is a hint, not a fact: container indices are
            // positional, so a remount reorders them and a tag stashed in a
            // project outlives the index it was created against. Re-resolving
            // on a miss is what keeps such a tag saveable instead of failing
            // with "template container is stale".
            if let Some(bytes) = containers
                .get(*container)
                .and_then(|mounted| mounted.archive.read(rel_path).ok())
            {
                return Ok(bytes);
            }
            let (container, rel_path) =
                reresolve().ok_or("No tag in the mounted paks can donate a package template")?;
            containers
                .get(container)
                .ok_or("Template container is stale")?
                .archive
                .read(&rel_path)
                .map_err(|error| format!("Failed to read template .uasset: {error}"))
        }
        NewContainerTemplate::Copy {
            container,
            rel_path,
            source,
        } => containers
            .get(*container)
            .and_then(|mounted| mounted.archive.read(rel_path).ok())
            .ok_or_else(|| {
                format!("{source}, the tag this was copied from, is no longer in the mounted paks")
            }),
        NewContainerTemplate::Derived { group } => {
            // The cached parse: this runs on every save of a derived tag.
            let usmap = blam_tags::iostore::object::usmap::Usmap::meteorite_shared()
                .ok_or_else(|| "Could not load the Unreal mappings".to_owned())?;
            // A derived wrapper is a valid template of its own group, so it goes
            // through the same writer path a cloned one does: that path rewrites
            // an identity this already has, and finds nothing to strip.
            blam_tags::iostore::asset::tag_package::build_bare_tag_package(
                group, package, tag_len, usmap,
            )
            .map(|(bytes, _store)| bytes)
            .map_err(|error| format!("Could not derive a {group} wrapper: {error}"))
        }
    }
}

/// The UE package path a brand-new tag will be written at, from its tag path
/// and group name (`objects\foo\bar` + `camera_track` →
/// `/Game/Tags/objects/foo/bar-camera_track`).
///
/// Shared by creation and rename on purpose: the entry key derives from this,
/// and a rename that derived either differently would produce an entry the save
/// and project-overlay paths no longer recognize as the same tag.
pub(in crate::app) fn new_container_package(logical: &str, group_name: &str) -> String {
    format!("/Game/Tags/{}-{group_name}", tag_path::to_unreal(logical))
}

/// A container-relative payload path as a `/Game/…` package path, the one the
/// runtime hashes: `Meteorite/Content/Tags/objects/.../foo-biped.ubulk` is
/// `/Game/Tags/objects/.../foo-biped`.
///
/// The content root is stripped case-insensitively and the remainder is left
/// exactly as the container spells it. Matching `Meteorite/Content/` literally
/// meant a container that wrote `meteorite/content/` produced a package path
/// with the cook's directory layout still embedded in it, which resolves to
/// nothing — the same class of bug as reassembling a `.uasset` path from a
/// `.ubulk` one. Lowercasing the remainder would be the other failure: the
/// package path is what the destination's directory-index entry is built from,
/// and that index is case-sensitive.
pub(in crate::app) fn container_rel_to_package_path(rel: &str) -> Option<String> {
    let no_ext = rel
        .strip_suffix(".ubulk")
        .or_else(|| rel.strip_suffix(".uasset"))
        .unwrap_or(rel);
    let after = strip_content_root(no_ext);
    Some(format!("/Game/{after}"))
}

/// `entry`'s group name (its tag in letters when unnamed) and the extension
/// its display path carries, which falls back to the group name.
fn group_name_and_extension(entry: &TagEntry) -> (String, String) {
    let group_name = entry
        .group_name
        .as_deref()
        .map_or_else(|| format_group_tag(entry.group_tag), str::to_owned);
    let extension = tag_path::split_extension(&entry.display_path)
        .map_or_else(|| group_name.clone(), |(_, ext)| ext.to_owned());
    (group_name, extension)
}

/// Strip a container's content root (`Meteorite/Content/`, or a bare
/// `Content/`) however it is capitalised, leaving the rest untouched.
pub(in crate::app) fn strip_content_root(rel: &str) -> &str {
    ["Meteorite/Content/", "Content/"]
        .into_iter()
        .find_map(|prefix| crate::core::tag_path::strip_prefix_ignore_ascii_case(rel, prefix))
        .unwrap_or(rel)
}

impl NewTagDialog {
    pub(in crate::app) fn set_folder(&mut self, folder: &str) {
        let folder = tag_path::from_input(folder);
        let folder = folder.trim_matches(tag_path::SEPARATOR);
        self.output_path = None;
        if self.naming() == TagNaming::GroupFolder {
            // The folder is the group, which is chosen apart from the name.
            self.rel_path.clear();
            if let Some(group) = self.groups.iter().position(|group| group.extension.eq_ignore_ascii_case(folder)) {
                self.selected_group = group;
            }
            return;
        }
        self.rel_path = if folder.is_empty() { String::new() } else { format!("{folder}\\") };
    }

    /// How the chosen game names the new tag's file.
    pub(in crate::app) fn naming(&self) -> TagNaming {
        TagNaming::of(Some(self.game))
    }

    pub(in crate::app) fn has_tag_name(&self) -> bool {
        let path = tag_path::from_input(self.rel_path.trim());
        !matches!(tag_path::name(&path).trim(), "" | "." | "..")
    }

    /// Whether the kit the dialog was opened for is a Campaign Evolved
    /// container set, where a new tag is made in memory.
    pub(in crate::app) fn kit_is_container(&self, model: &Model) -> bool {
        model
            .kit_index(self.kit)
            .and_then(|index| model.kits[index].source.as_ref())
            .is_some_and(|source| source.source.is_container_set())
    }

    /// The loose tags folder of the kit the dialog was opened for.
    pub(in crate::app) fn tags_root(&self, model: &Model) -> Option<PathBuf> {
        model.loaded_tags_root_for(model.kit_index(self.kit)?)
    }

    /// Reload the groups for the selected game, and what the selected one
    /// allows.
    pub(in crate::app) fn refresh_groups(&mut self, model: &Model) {
        self.load_groups();
        self.refresh_authorability(model);
    }

    /// Load the groups the selected game's schemas define, keeping the
    /// selection in range and clearing what depended on the old list.
    fn load_groups(&mut self) {
        match load_new_tag_groups(self.game) {
            Ok(groups) if groups.is_empty() => {
                self.groups = groups;
                self.selected_group = 0;
                self.error = Some(format!(
                    "No tag schemas found for {}",
                    self.game
                ));
            }
            Ok(groups) => {
                self.groups = groups;
                self.selected_group = self
                    .selected_group
                    .min(self.groups.len() - 1);
                self.output_path = None;
                self.error = None;
            }
            Err(error) => {
                self.groups.clear();
                self.selected_group = 0;
                self.output_path = None;
                self.error = Some(error);
            }
        }
    }

    /// Answer "can I make one of these?" for the group the New Tag dialog has
    /// selected, and cache it.
    ///
    /// Called when the group or the game changes, which is the only time the
    /// answer can move — it parses the whole mapping table, so it must not run
    /// per frame.
    pub(in crate::app) fn refresh_authorability(&mut self, model: &Model) {
        self.authorability = None;
        // Only Campaign Evolved has native classes standing behind its groups.
        // Everywhere else a new tag is a file, and there is nothing to refuse.
        if self.game != GameId::CampaignEvolved {
            return;
        }
        let Some(group) = self
            .groups
            .get(self.selected_group)
        else {
            return;
        };
        // Parsed once per process: this runs on every group change, a mouse
        // wheel step over the group button included.
        let Some(usmap) = blam_tags::iostore::object::usmap::Usmap::meteorite_shared() else {
            return;
        };
        let shipped = model
            .kit_index(self.kit)
            .and_then(|index| model.kits[index].source.as_ref())
            .map(|source| shipped_count_of_group(source, group.group_tag))
            .unwrap_or(0);
        let verdict = group_authorability(&group.name, shipped, usmap);
        self.authorability = Some(Authorability {
            authorable: verdict.authorable(),
            summary: verdict.summary(),
        });
    }

    /// Ask where to write the new tag, under the loaded tags folder.
    pub(in crate::app) fn choose_output_path(&mut self, model: &Model) {
        let Some(root) = self.tags_root(model) else {
            self.error =
                Some("Load a loose editing-kit tags folder before creating a tag".to_owned());
            return;
        };
        let Some(group) = self
            .groups
            .get(self.selected_group)
            .cloned()
        else {
            self.error = Some("Choose a tag group".to_owned());
            return;
        };

        let mut dialog = rfd::FileDialog::new()
            .set_title(format!("Create New {}", group.name))
            .set_directory(&root);
        if self.naming() == TagNaming::GroupFolder {
            let folder = root.join(&group.extension);
            if folder.is_dir() {
                dialog = dialog.set_directory(folder);
            }
            if self.has_tag_name() {
                dialog = dialog.set_file_name(tag_path::name(&tag_path::from_input(self.rel_path.trim())));
            }
        } else if let Some(output) = self.output_path.as_ref()
            && let Some(parent) = output.parent()
        {
            dialog = dialog
                .add_filter(format!("{} tag", group.extension), &[group.extension.as_str()])
                .set_directory(parent);
        } else {
            dialog = dialog.add_filter(format!("{} tag", group.extension), &[group.extension.as_str()]);
            let path = tag_path::from_input(&self.rel_path);
            let folder = tag_path::parent(&path).unwrap_or_default();
            let directory = root.join(tag_path::to_relative(folder));
            if directory.is_dir() {
                dialog = dialog.set_directory(directory);
            }
            if self.has_tag_name() {
                dialog = dialog.set_file_name(tag_path::name(&path));
            }
        }
        let Some(picked) = dialog.save_file() else {
            return;
        };
        match new_tag_picked_output_path(&root, &picked, &group, self.naming()) {
            Ok((output, rel_path)) => {
                self.output_path = Some(output);
                self.naming().split(&rel_path).0.clone_into(&mut self.rel_path);
                self.error = None;
            }
            Err(error) => {
                self.output_path = None;
                self.rel_path.clear();
                self.error = Some(error);
            }
        }
    }
}

/// The file and tag path of a new tag of `group` saved as `picked`.
fn new_tag_picked_output_path(
    root: &Path,
    picked: &Path,
    group: &NewTagGroup,
    naming: TagNaming,
) -> Result<(PathBuf, String), String> {
    match naming {
        TagNaming::Extension => new_tag_output_path_from_dialog(root, picked, &group.extension),
        TagNaming::GroupFolder => {
            let path = tag_path_in_root(root, picked)
                .ok_or_else(|| "Choose a location inside the loaded tags folder".to_owned())?;
            naming.check_file(&path, group.group_tag)?;
            Ok((root.join(tag_path::to_relative(&path)), path))
        }
    }
}

/// The file and tag path of a new tag of `group` whose path was typed as
/// `input`. A 1999 tag's name is enough: its group is its folder.
fn new_tag_typed_output_path(
    root: &Path,
    input: &str,
    group: &NewTagGroup,
    naming: TagNaming,
) -> Result<(PathBuf, String), String> {
    let path = tag_path::from_input(input.trim());
    if matches!(tag_path::name(&path).trim(), "" | "." | "..") {
        return Err("Enter a name for the new tag".to_owned());
    }
    if naming == TagNaming::GroupFolder {
        let typed = if path.contains(tag_path::SEPARATOR) { path } else { naming.tag_path(&path, &group.extension) };
        naming.check_file(&typed, group.group_tag)?;
        // The folder as the game spells it, whatever was typed.
        let path = naming.tag_path(naming.reference(&typed), &group.extension);
        return Ok((root.join(tag_path::to_relative(&path)), path));
    }
    let relative = PathBuf::from(path.replace('\\', "/"));
    // Unix treats Windows drive paths as relative filenames. Tag paths must
    // stay relative on every host, including drive-relative forms like C:foo.
    let has_drive_prefix = path.as_bytes().get(1) == Some(&b':');
    if has_drive_prefix || relative.components().any(|part| matches!(part,
        std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
        return Err("Enter a path inside the loaded tags folder".to_owned());
    }
    new_tag_output_path_from_dialog(root, &root.join(relative), &group.extension)
}

impl Model {
    /// Find an existing container tag of `group_tag` and return its owning
    /// container index plus its `.uasset` container path — the package template
    /// for a new tag of the same group.
    pub(in crate::app) fn find_container_template(&self, group_tag: u32) -> Option<(usize, String)> {
        self.find_container_template_in(self.active, group_tag)
    }

    /// A specific kit's template. Project recovery names its kit: the container
    /// a stashed new tag is modelled on has to come from the source that tag
    /// belongs to, not from whichever kit happens to be focused.
    ///
    /// Returning `None` is an ordinary answer, not a failure: it means the game
    /// ships no tag of this group, and the caller derives the wrapper instead.
    /// See [`pick_container_template`] for why no other group can stand in.
    pub(in crate::app) fn find_container_template_in(
        &self,
        kit: usize,
        group_tag: u32,
    ) -> Option<(usize, String)> {
        let source = self.kits.get(kit)?.source.as_ref()?;
        // A donor whose wrapper the mount can actually find, first. The first
        // tag of a group may be one whose wrapper is not at its payload's
        // swapped path (a case mismatch, a payload-only mod), and choosing it
        // made every new tag of that group unsaveable, since re-resolving
        // picked the same tag again.
        if let TagSource::IoStoreContainerSet {
            containers,
            packages,
            ..
        } = &source.source
            && let Some(resolved) = source
                .entries
                .iter()
                .chain(source.all_entries.iter())
                .filter(|entry| entry.group_tag == group_tag)
                .find_map(|entry| match &entry.location {
                    TagEntryLocation::Container {
                        container,
                        rel_path,
                    } => crate::app::tag_ops::duplicate::resolve_source_uasset(
                        containers, packages, *container, rel_path,
                    )
                    .ok()
                    .map(|resolved| (resolved.container, resolved.rel_path)),
                    _ => None,
                })
        {
            return Some(resolved);
        }
        pick_container_template(
            source.entries.iter().chain(source.all_entries.iter()),
            group_tag,
        )
    }
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use super::*;
    use blam_tags::convert::CAMPAIGN_EVOLVED_GENERATION;

    // Creating a Campaign Evolved tag in a group the game ships no instance of.
    //
    // The dialog offers all 141 groups the definitions define, but the game ships a
    // tag for only 101 of them. Creation used to require an existing same-group
    // `.uasset` to donate the UE5 package structure, so the other 40 -- among them
    // `cinematic_scene`, the reported case -- could not be created at all. The
    // wrapper is now *derived* from the group's own rules when no same-group tag
    // ships, which covers 36 of those 40. The last four are `object`, `unit`,
    // `item` and `device`: Halo's abstract base groups, which have no standalone
    // instances by design and stay refused.

    fn definitions() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    fn definition(group: &str) -> std::path::PathBuf {
        definitions()
            .join("haloce_evolved")
            .join(format!("{group}.json"))
    }

    /// A mounted container tag, as the browser would have indexed it.
    fn container_entry(container: usize, path: &str, group: &str) -> TagEntry {
        let group_tag = TagFile::new(definition(group))
            .unwrap_or_else(|e| panic!("{group} has no CE schema: {e}"))
            .header
            .group_tag;
        TagEntry {
            key: format!("ublock:pakchunk0:{path}"),
            display_path: format!("{path}.{group}"),
            group_tag,
            group_name: Some(crate::core::source::intern_group_name(group)),
            location: TagEntryLocation::Container {
                container,
                rel_path: format!("Tags/{path}-{group}.ubulk"),
            },
        }
    }

    /// An app with `entries` mounted as a Campaign Evolved container set, and
    /// `open` open as a clean document.
    fn campaign_app(entries: Vec<TagEntry>, open: &TagEntry) -> Baboon {
        let mut app = Baboon::for_test();
        app.install_loaded_source(crate::app::tag_ops::container_test_source("C:/save-as-test/Paks", entries));
        let group = open.group_name.clone().unwrap();
        app.model.kits[0]
            .parsed_tags
            .insert(open.key.clone(), TagDocument::clean(TagFile::new(definition(&group)).unwrap()));
        app.kit_and_view(0).open_tag_pane(&open.key);
        app.model.kits[0].selected_key = Some(open.key.clone());
        app
    }

    fn tab_open(app: &Baboon, key: &str) -> bool {
        app.model.kits[0].open_tabs.iter().any(|tab| tab == key)
    }

    fn group_tag_of(group: &str) -> u32 {
        TagFile::new(definition(group))
            .unwrap_or_else(|e| panic!("{group} has no CE schema: {e}"))
            .header
            .group_tag
    }

    /// A new Campaign Evolved tag carries the generation the game ships, both as
    /// `TagFile::new` builds it and after New Tag stamps it again.
    ///
    /// The engine stamps it itself now: it takes the game from the definitions
    /// folder, which `TagFile::new` used to read from `_meta.json` (where Campaign
    /// Evolved calls itself `halocampaignevolved`, a name no table knew, so the
    /// header stayed zeroed). Baboon's own stamp, from the profile's game, must
    /// agree with it rather than undo it.
    ///
    /// The values are measured, not chosen: all 12,289 shipped CE tag blobs read
    /// `1 / 2 / 0xffffffff`, across all 101 groups, with no variation. See
    /// `the_shipped_tag_header_generation` in blam-tags.
    #[test]
    fn a_new_campaign_evolved_tag_carries_the_shipped_generation() {
        let mut tag = TagFile::new(definition("cinematic_scene")).expect("build from the CE schema");
        let generation = |tag: &TagFile| {
            (
                tag.header.build_version,
                tag.header.build_number,
                tag.header.version,
            )
        };
        assert_eq!(
            generation(&tag),
            CAMPAIGN_EVOLVED_GENERATION,
            "TagFile::new stamps a Campaign Evolved tag from its definitions folder"
        );
        apply_editing_kit_mcc_header(&mut tag, GameId::CampaignEvolved.as_str()).expect("CE is a known game");
        assert_eq!(generation(&tag), CAMPAIGN_EVOLVED_GENERATION);
    }

    /// Campaign Evolved's generation is Halo Reach's, because a CE `.ubulk` *is* a
    /// Reach-format tag — the UE5 package around it is only a wrapper. Pinned as an
    /// equality rather than two copies of the same literals, so the two can never be
    /// changed apart by accident.
    #[test]
    fn campaign_evolved_carries_the_same_generation_as_reach() {
        let stamp = |game: &str| {
            let mut tag = TagFile::new(definition("cinematic_scene")).expect("any tag will do");
            apply_editing_kit_mcc_header(&mut tag, game).unwrap_or_else(|e| panic!("{game}: {e}"));
            (
                tag.header.build_version,
                tag.header.build_number,
                tag.header.version,
            )
        };
        assert_eq!(stamp(GameId::CampaignEvolved.as_str()), stamp("haloreach_mcc"));
        assert_eq!(stamp(GameId::CampaignEvolved.as_str()), CAMPAIGN_EVOLVED_GENERATION);
    }

    /// Adding Campaign Evolved must not have moved the editing-kit games.
    ///
    /// `apply_editing_kit_mcc_header` is the only function the CE creation path
    /// shares with them, so it is the only place a CE change could reach
    /// H2EK/H3EK/H3ODSTEK/H4EK/H2AMPEK tags. The generations are pinned here as well
    /// as in `editing_kit_header_defaults_match_profile_generations` because that
    /// test asserts on serialized bytes and this one asserts on the match arms —
    /// CE joined the `build_number = 2` group, and H3/ODST must stay at 1.
    #[test]
    fn adding_campaign_evolved_left_the_editing_kit_games_alone() {
        for (game, build_number) in [
            ("halo3_mcc", 1),
            ("halo3odst_mcc", 1),
            ("haloreach_mcc", 2),
            ("halo4_mcc", 2),
            ("halo2amp_mcc", 2),
        ] {
            let schema = definitions().join(game).join("globals.json");
            let mut tag = TagFile::new(&schema).unwrap_or_else(|e| panic!("{game} globals: {e}"));
            apply_editing_kit_mcc_header(&mut tag, game).unwrap_or_else(|e| panic!("{game}: {e}"));
            assert_eq!(tag.header.build_version, 1, "{game} build_version");
            assert_eq!(tag.header.build_number, build_number, "{game} build_number");
            assert_eq!(tag.header.version, u32::MAX, "{game} version");
        }
    }

    /// The CE arm is an early return on one exact string, so it must not have
    /// widened what the function accepts. A game with no known generation is still
    /// an error rather than a tag stamped with someone else's.
    #[test]
    fn a_game_with_no_known_generation_is_still_rejected() {
        for game in ["", "haloce_evolved_x", "halo5", "haloce"] {
            let mut tag = TagFile::new(definition("cinematic_scene")).expect("any tag will do");
            // Start from a blank generation so any stamp at all shows: the engine
            // already stamps a CE-schema tag with Reach's values, which a wrong
            // stamp could repeat unseen.
            tag.header.build_version = 0;
            tag.header.build_number = 0;
            tag.header.version = 0;
            let before = (tag.header.build_version, tag.header.build_number, tag.header.version);
            assert!(
                apply_editing_kit_mcc_header(&mut tag, game).is_err(),
                "{game:?} should have no known tag-header defaults"
            );
            let after = (tag.header.build_version, tag.header.build_number, tag.header.version);
            assert_eq!(after, before, "{game:?} changed the header anyway");
        }
    }

    /// The classic profiles are a deliberate no-op, not an error.
    ///
    /// Halo CE and Halo 2 tags have no MCC generation: `write_classic_tag` copies the
    /// original 64-byte header through and patches only the checksum, so those three
    /// fields are not part of the format. Returning an error here would make every
    /// classic conversion fail; stamping them would corrupt the header the kit reads.
    /// The contract is "leave it alone, and say that went fine".
    #[test]
    fn a_classic_profile_is_left_unstamped_without_failing() {
        for game in ["haloce_mcc", "halo2_mcc"] {
            let mut tag = TagFile::new(definition("cinematic_scene")).expect("any tag will do");
            // Start from a blank generation so any stamp at all shows: the engine
            // already stamps a CE-schema tag with Reach's values, which a wrong
            // stamp could repeat unseen.
            tag.header.build_version = 0;
            tag.header.build_number = 0;
            tag.header.version = 0;
            let before = (tag.header.build_version, tag.header.build_number, tag.header.version);
            assert!(
                apply_editing_kit_mcc_header(&mut tag, game).is_ok(),
                "{game:?} should be a no-op, not an error"
            );
            let after = (tag.header.build_version, tag.header.build_number, tag.header.version);
            assert_eq!(after, before, "{game:?} changed the header anyway");
        }
    }

    /// Every way a Campaign Evolved tag comes into existence has to end up with the
    /// same generation, or "correct" depends on which menu item was used.
    ///
    /// Three paths reach `add_new_container_tag`: New Tag builds from the schema and
    /// stamps; Copy round-trips an existing CE tag through its own bytes and so
    /// inherits a header that is already right; Import takes a file from disk, whose
    /// header is the *source's* and has to be restamped. This pins the two that go
    /// through a `TagFile` the caller supplies.
    #[test]
    fn an_imported_tag_is_restamped_for_campaign_evolved() {
        // A tag carrying another kit's generation — Halo 3's, `build_number = 1`.
        let mut foreign = TagFile::new(definition("cinematic_scene")).expect("any tag will do");
        apply_editing_kit_mcc_header(&mut foreign, "halo3_mcc").expect("H3 is a known game");
        assert_ne!(
            (
                foreign.header.build_version,
                foreign.header.build_number,
                foreign.header.version
            ),
            CAMPAIGN_EVOLVED_GENERATION,
            "the fixture has to start wrong for this to prove anything"
        );

        apply_editing_kit_mcc_header(&mut foreign, GameId::CampaignEvolved.as_str()).expect("CE is a known game");
        assert_eq!(
            (
                foreign.header.build_version,
                foreign.header.build_number,
                foreign.header.version
            ),
            CAMPAIGN_EVOLVED_GENERATION
        );

        // And a zeroed header — what an older Baboon wrote — restamps too.
        let mut zeroed = TagFile::new(definition("cinematic_scene")).expect("any tag will do");
        apply_editing_kit_mcc_header(&mut zeroed, GameId::CampaignEvolved.as_str()).expect("CE is a known game");
        assert_eq!(
            (
                zeroed.header.build_version,
                zeroed.header.build_number,
                zeroed.header.version
            ),
            CAMPAIGN_EVOLVED_GENERATION
        );
    }

    /// Every group the dialog offers must have a schema on disk, or the group list
    /// and the creation path disagree about what is creatable.
    #[test]
    fn every_offered_campaign_evolved_group_has_a_schema() {
        let groups = load_new_tag_groups(GameId::CampaignEvolved).expect("the CE group table loads");
        assert!(
            groups.len() > 100,
            "expected the full CE group table, got {}",
            groups.len()
        );
        for group in &groups {
            assert!(group.schema_path.is_file(), "{} has no schema", group.name);
        }
        assert!(
            groups.iter().any(|g| g.name == "cinematic_scene"),
            "cinematic_scene is offered by the dialog"
        );
    }

    /// A group the game *does* ship donates its own wrapper, which is both the
    /// closest match and the only donor a binding can be carried through.
    #[test]
    fn a_shipped_group_donates_its_own_wrapper() {
        let entries = [container_entry(0, "objects/vehicles/warthog/warthog", "collision_model"),
            container_entry(0, "objects/characters/elite/elite", "biped")];
        let (container, rel) = pick_container_template(entries.iter(), group_tag_of("biped"))
            .expect("biped is mounted, so it donates its own");
        assert_eq!(container, 0);
        assert!(rel.ends_with("-biped.uasset"), "got {rel}");
    }

    /// The reported bug. `cinematic_scene` ships no tag, so the same-group scan
    /// finds nothing — and creation used to stop there with "No existing
    /// cinematic_scene tag in the mounted paks to use as a template".
    ///
    /// It now derives instead, which is why the scan returning `None` is the
    /// *expected* answer here rather than the failure it used to be. Both halves are
    /// asserted: no donor is found, and the group is still creatable.
    #[test]
    fn a_group_the_game_ships_no_tag_of_is_derived_rather_than_donated() {
        let entries = [container_entry(0, "objects/characters/elite/elite", "biped"),
            container_entry(1, "objects/vehicles/warthog/warthog", "collision_model")];
        let donor = pick_container_template(entries.iter(), group_tag_of("cinematic_scene"));
        assert!(
            donor.is_none(),
            "no other group may stand in as a donor, got {donor:?}"
        );
        assert!(
            matches!(
                new_container_template_for(donor, "cinematic_scene"),
                Ok(NewContainerTemplate::Derived { .. })
            ),
            "cinematic_scene has to remain creatable without one"
        );
    }

    /// The four groups that are neither shipped nor derivable are Halo's abstract
    /// base groups. Refusing them is the point: they have no standalone instances,
    /// and a wrapper donated from some bare group would declare none of the
    /// properties their classes actually carry — the silent failure cloning had.
    ///
    /// This is the half that makes the test above mean something. Asserting only
    /// that `cinematic_scene` is allowed would pass just as well if the gate had
    /// been deleted outright.
    #[test]
    fn an_abstract_base_group_is_refused_by_name() {
        for group in ["object", "unit", "item", "device"] {
            let error = new_container_template_for(None, group)
                .expect_err("an abstract base group has no wrapper to derive");
            assert!(
                error.contains(group),
                "the refusal has to name the group, got {error:?}"
            );
        }
    }

    /// A `biped` wrapper holds an `AssetReference` indexed against
    /// `BlamBipedTagDataAsset`'s schema, so donating it to another group would name
    /// a different property under the destination's.
    #[test]
    fn a_donor_of_another_group_is_never_offered() {
        let entries = [container_entry(
            0,
            "objects/characters/elite/elite",
            "biped",
        )];
        assert!(
            pick_container_template(entries.iter(), group_tag_of("cinematic_scene")).is_none(),
            "biped is not a cross-group donor"
        );
        // Nor is a bare one. `collision_model` carries no properties of its own, so
        // `blam-tags` would accept it as a donor — the reason it is refused is the
        // destination, not the donor.
        let bare = [container_entry(
            0,
            "objects/vehicles/warthog/warthog",
            "collision_model",
        )];
        assert!(
            pick_container_template(bare.iter(), group_tag_of("cinematic_scene")).is_none(),
            "a bare donor is still the wrong group"
        );
    }

    /// Only mounted container tags can donate. An in-memory tag created earlier in
    /// the session has no `.uasset` in any pak to read.
    #[test]
    fn an_unsaved_tag_is_not_a_donor() {
        let entries = [TagEntry {
            key: "newtag:/Game/Tags/test/probe-collision_model".into(),
            display_path: "test/probe.collision_model".into(),
            group_tag: group_tag_of("collision_model"),
            group_name: Some("collision_model".into()),
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/other-collision_model.uasset".into(),
                },
                package: "/Game/Tags/test/probe-collision_model".into(),
                group_tag: group_tag_of("collision_model"),
            },
        }];
        assert!(
            pick_container_template(entries.iter(), group_tag_of("collision_model")).is_none(),
            "an unsaved tag has no .uasset to donate"
        );
    }

    #[test]
    fn normalize_container_tag_rel_cleans_path() {
        // Lowercases, takes a typed `/`, trims separators, drops a leaf extension.
        assert_eq!(
            normalize_container_tag_rel("Objects\\Characters/Foo/Bar"),
            "objects\\characters\\foo\\bar"
        );
        assert_eq!(
            normalize_container_tag_rel("/objects//foo/bar.biped/"),
            "objects\\foo\\bar"
        );
        assert_eq!(normalize_container_tag_rel("  Foo.Weapon  "), "foo");
        assert_eq!(normalize_container_tag_rel(""), "");
        assert_eq!(normalize_container_tag_rel("///"), "");
    }

    // The New Tag dialog through its Create: the create takes the dialog back
    // from the host, and returns it — with the reason — only when no tag was
    // made.

    /// A loose Halo 3 editing kit in a fresh temporary folder, holding nothing.
    fn loose_app() -> (Baboon, PathBuf) {
        loose_kit(GameId::Halo3)
    }

    /// A loose `game` editing kit in a fresh temporary folder, holding nothing.
    fn loose_kit(game: GameId) -> (Baboon, PathBuf) {
        let root = crate::core::test_kits::unique_temp_path("new-tag").join("tags");
        fs::create_dir_all(&root).unwrap();
        let mut app = Baboon::for_test();
        let source = crate::core::source::load_editing_kit_layout(
            root.clone(),
            "New Tag Kit".to_owned(),
            game,
            &app.model.default_names,
            &crate::core::bundled::locate_definitions_root(),
        )
        .expect("an empty loose kit loads");
        app.install_loaded_source(source);
        (app, root)
    }

    /// With nowhere to write, Create leaves the dialog open and says why.
    #[test]
    fn a_refused_create_keeps_the_dialog_with_its_reason() {
        let mut app = Baboon::for_test();
        app.open_new_tag_dialog();
        app.create_new_tag();
        let dialog = app.dialogs.get::<NewTagDialog>().expect("still open");
        assert_eq!(
            dialog.error.as_deref(),
            Some("Load a loose editing-kit tags folder before creating a tag")
        );
    }

    /// A tag that can be made is written, and the dialog closes.
    #[test]
    fn a_created_tag_closes_the_dialog() {
        let (mut app, root) = loose_app();
        app.open_new_tag_dialog();
        let output = root.join("objects").join("new").join("new.scenery");
        {
            let dialog = app.dialogs.get_mut::<NewTagDialog>().expect("open");
            dialog.selected_group = dialog
                .groups
                .iter()
                .position(|group| group.name == "scenery")
                .expect("Halo 3 defines scenery");
            dialog.output_path = Some(output.clone());
        }
        app.create_new_tag();
        let created = output.exists();
        let _ = fs::remove_dir_all(root.parent().unwrap());
        assert!(created, "{}", app.model.status);
        assert!(app.dialogs.get::<NewTagDialog>().is_none());
        assert_eq!(app.model.status, format!("Created {}", output.display()));
    }

    #[test]
    fn a_typed_tag_path_creates_the_selected_group_and_requires_a_name() {
        let (mut app, root) = loose_app();
        app.open_new_tag_dialog_in_folder(Some("objects/new"));
        app.create_new_tag();
        assert_eq!(app.dialogs.get::<NewTagDialog>().unwrap().error.as_deref(),
            Some("Enter a name for the new tag"));
        {
            let dialog = app.dialogs.get_mut::<NewTagDialog>().unwrap();
            dialog.selected_group = dialog.groups.iter().position(|group| group.name == "scenery").unwrap();
            dialog.rel_path.push_str("new_tag");
        }
        app.create_new_tag();
        assert!(app.dialogs.get::<NewTagDialog>().is_none(), "{}", app.model.status);
        let output = root.join("objects/new/new_tag.scenery");
        assert!(output.exists());
        assert!(TagFile::read(&output).is_ok());
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn typed_tag_paths_cannot_escape_the_tags_folder_or_name_a_folder() {
        // Nothing is written here, but a path of its own keeps it apart from
        // a parallel run all the same.
        let root = crate::core::test_kits::unique_temp_path("new-tag-path").join("tags");
        let scenery = NewTagGroup {
            group_tag: u32::from_be_bytes(*b"scen"),
            name: "scenery".to_owned(),
            schema_path: PathBuf::new(),
            extension: "scenery".to_owned(),
        };
        for path in ["", "objects/", "objects/..", "../outside", "objects/../../outside",
            "C:/outside", "C:\\outside", "C:outside", "z:/outside", "/outside", "\\\\server\\share\\outside"] {
            assert!(new_tag_typed_output_path(&root, path, &scenery, TagNaming::Extension).is_err(), "{path}");
        }
        let (output, display) = new_tag_typed_output_path(&root, "objects/new_tag.biped", &scenery, TagNaming::Extension).unwrap();
        assert_eq!(output, root.join("objects/new_tag.scenery"));
        assert_eq!(display, "objects\\new_tag.scenery");
    }

    /// A Halo CE or Halo 2 kit gets a classic tag, with the header its tool
    /// writes, that reads back as that game's. New Tag refused both games,
    /// saying it had no writer for the classic header.
    #[test]
    fn a_classic_kit_gets_a_classic_tag() {
        use blam_tags::tag_files::tag_files_dx9::ClassicEngine;
        for (game, group, engine) in [
            (GameId::HaloCe, "scenery", ClassicEngine::HaloCe),
            (GameId::Halo2, "weapon", ClassicEngine::Halo2V4),
        ] {
            let (mut app, root) = loose_kit(game);
            app.open_new_tag_dialog();
            let output = root.join(format!("objects/new/new.{group}"));
            {
                let dialog = app.dialogs.get_mut::<NewTagDialog>().expect("open");
                assert_eq!(dialog.game, game);
                dialog.selected_group = dialog
                    .groups
                    .iter()
                    .position(|candidate| candidate.name == group)
                    .unwrap_or_else(|| panic!("{game:?} defines {group}"));
                dialog.output_path = Some(output.clone());
            }
            app.create_new_tag();
            let still_open = app
                .dialogs
                .get::<NewTagDialog>()
                .map(|dialog| dialog.error.clone());
            let read = crate::core::source::read_tag_at_path(
                &output,
                Some(game),
                Some(&crate::core::bundled::locate_definitions_root()),
                load_new_tag_groups(game)
                    .unwrap()
                    .iter()
                    .find(|candidate| candidate.name == group)
                    .unwrap()
                    .group_tag,
            );
            let _ = fs::remove_dir_all(root.parent().unwrap());
            assert_eq!(still_open, None, "{game:?}: {}", app.model.status);
            let tag = read.unwrap_or_else(|error| panic!("{game:?}: {error:#}"));
            assert_eq!(tag.classic_engine(), Some(engine), "{game:?}");
        }
    }

    /// A shader made with New Tag names the render method definition its
    /// game's tool gives a new shader, so the shader grid can show its
    /// options; it used to be written with the reference empty. Control: a
    /// `sound_classes` is written as `TagFile::new` builds it.
    #[test]
    fn a_new_shader_names_its_render_method_definition() {
        let (mut app, root) = loose_kit(GameId::HaloReach);
        let create = |app: &mut Baboon, group: &str| {
            let output = root.join(format!("shaders/new/new.{group}"));
            app.open_new_tag_dialog();
            {
                let dialog = app.dialogs.get_mut::<NewTagDialog>().expect("open");
                dialog.selected_group = dialog
                    .groups
                    .iter()
                    .position(|candidate| candidate.name == group)
                    .unwrap_or_else(|| panic!("Reach defines {group}"));
                dialog.output_path = Some(output.clone());
            }
            app.create_new_tag();
            assert!(
                app.dialogs.get::<NewTagDialog>().is_none(),
                "{}",
                app.model.status
            );
            fs::read(&output).unwrap()
        };
        let shader = create(&mut app, "shader");
        let sound_classes = create(&mut app, "sound_classes");
        let _ = fs::remove_dir_all(root.parent().unwrap());

        let shader = TagFile::read_from_bytes(&shader).expect("the shader reads back");
        let shader_root = shader.root();
        let render_method = shader_root.descend("render_method").unwrap();
        assert_eq!(
            render_method.read_tag_ref_with_group("definition"),
            Some((u32::from_be_bytes(*b"rmdf"), "shaders\\shader".to_owned()))
        );
        assert_eq!(render_method.read_int_any("version"), Some(8));

        let schema = crate::core::bundled::locate_definitions_root()
            .join("haloreach_mcc/sound_classes.json");
        let expected = TagFile::new(schema).unwrap();
        let sound_classes =
            TagFile::read_from_bytes(&sound_classes).expect("sound_classes reads back");
        assert!(
            sound_classes.root().raw() == expected.root().raw(),
            "sound_classes is as TagFile::new built it"
        );
    }

    // Editor unit and fixture tests.
    // It owns test-only characterization and does not participate in runtime application behavior.

    #[test]
    fn new_tags_strip_doc_strings_and_explanations_on_write() {
        // The engine strips explanation fields + cleans field names when building
        // a layout from JSON, so a freshly-created tag's embedded blay matches
        // shipped tags — no `#help`/`:units` text, no explanation bodies.
        let tag = TagFile::new(crate::core::test_kits::test_definition_path("haloreach_mcc/sound_classes.json")).unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(
            !contains(b"attenuating"),
            "must not embed explanation/help text"
        );
        assert!(
            !contains(b"world units"),
            "must not embed `:units` annotations"
        );
        // And it must still round-trip cleanly.
        TagFile::read_from_bytes(&bytes).expect("stripped tag must parse");
    }

    /// Save As of a shipped tag makes an unsaved copy and moves the editor to
    /// it. The copy is wrapped in the original's own `.uasset`, so it keeps the
    /// original's Unreal bindings when it is written.
    #[test]
    fn save_as_of_a_shipped_tag_switches_to_an_unsaved_copy() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let mut app = campaign_app(vec![original.clone()], &original);

        let status = app
            .save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();

        assert!(status.starts_with("Saved as objects/props/crate_copy"), "{status}");
        let selected = app.model.kits[0].selected_key.clone().unwrap();
        let copy = app.model.entry_for_key(&selected).cloned().expect("the copy is in the browser");
        assert_eq!(copy.display_path, "objects/props/crate_copy.camera_track");
        match &copy.location {
            TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Copy { container, rel_path, source },
                ..
            } => {
                assert_eq!(*container, 0);
                assert_eq!(rel_path, "Tags/objects/props/crate-camera_track.uasset");
                assert_eq!(
                    Some(source.as_str()),
                    campaign_entry_project_parts(&original).map(|parts| parts.0).as_deref()
                );
            }
            _ => panic!("expected a copy of the original's wrapper"),
        }
        assert_eq!(
            crate::app::mods::review::wrapper_origin_for(&copy.location),
            Some(blam_tags::iostore::container::writer::WrapperOrigin::Copy),
            "the copy keeps its bindings"
        );
        assert!(app.model.kits[0].parsed_tags[&selected].dirty.is_set(), "nothing is written yet");
        assert!(tab_open(&app, &selected));
        assert!(!tab_open(&app, &original.key), "the clean original gives way");
    }

    /// An original with unsaved edits keeps its tab: the edits stay with it
    /// rather than closing with the tab.
    #[test]
    fn save_as_keeps_an_original_with_unsaved_edits_open() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let mut app = campaign_app(vec![original.clone()], &original);
        app.model.kits[0].parsed_tags.get_mut(&original.key).unwrap().test_touch();

        app.save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();

        let selected = app.model.kits[0].selected_key.clone().unwrap();
        assert_ne!(selected, original.key, "the editor is on the copy");
        assert!(tab_open(&app, &original.key));
        assert!(app.model.kits[0].parsed_tags[&original.key].dirty.is_set());
    }

    /// A path a shipped tag already holds is refused: the copy would shadow it.
    #[test]
    fn save_as_onto_a_shipped_tag_is_refused() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let other = container_entry(0, "objects/props/barrel", "camera_track");
        let mut app = campaign_app(vec![original.clone(), other], &original);

        let error = app
            .save_container_tag_as_copy(&original.key, "objects/props/barrel")
            .unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert_eq!(app.model.kits[0].selected_key.as_deref(), Some(original.key.as_str()));
        assert!(tab_open(&app, &original.key));
    }

    /// A tag created from another (a loose duplicate) is a referrer of what it
    /// refers to as soon as it exists, not once the index is rebuilt.
    #[test]
    fn a_created_tag_is_listed_as_a_referrer_straight_away() {
        use crate::app::loose_fixture::{LooseKit, app, group_tag as group_of, set_reference};
        let kit = LooseKit::new("created-tag-references", "halo3_mcc");
        let render_model = group_of("halo3_mcc", "render_model");
        kit.write_mcc("objects\\props\\crate", "render_model", |_| {});
        let model = kit.write_mcc("objects\\props\\crate", "model", |tag| {
            set_reference(tag, "render model", render_model, "objects\\props\\crate")
        });
        let mut app = app();
        kit.install_indexed(&mut app);
        let copy_path = kit.path("objects\\props\\crate_copy.model");
        std::fs::copy(&model, &copy_path).unwrap();
        let entry = crate::core::source::loose_file_entry(&kit.root, &copy_path, &kit.names())
            .unwrap()
            .expect("the copy probes as a tag");
        let source = app.model.kits[0].source.as_ref().expect("a source");
        let written = read_entry_handle(&source.source, &entry).unwrap();
        let row = row_of(&written, entry.group_tag, source.game, WHOLE_ROW);

        app.register_created_tag(0, &entry, written, row);

        let index = app.model.kits[0]
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .expect("the kit is indexed");
        assert!(
            index
                .dependents_for(render_model, "objects\\props\\crate")
                .iter()
                .any(|key| key == entry.key),
            "the copy is not listed as a referrer"
        );
    }

    /// A new container tag's path is refused when any folder or the leaf
    /// breaks the rules Duplicate and New Folder apply.
    #[test]
    fn a_new_container_tag_path_with_a_bad_segment_is_refused() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let app = campaign_app(vec![original.clone()], &original);
        let group_tag = original.group_tag;
        for bad in ["objects\\..\\foo", "objects\\con", "obj:ects\\foo"] {
            let Err(error) = app.new_container_tag_entry(bad, group_tag, "camera_track", "camera_track") else {
                panic!("{bad} must be refused");
            };
            assert!(!error.is_empty(), "{bad}");
        }
        assert!(app
            .new_container_tag_entry("objects\\props\\barrel", group_tag, "camera_track", "camera_track")
            .is_ok());
    }

    /// Renaming a new tag moves its document, keywords and source entry to
    /// the new key, rather than dropping them and registering a fresh one.
    #[test]
    fn renaming_a_new_tag_keeps_its_document_and_keywords() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let mut app = campaign_app(vec![original.clone()], &original);
        app.save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();
        let copy = app.model.kits[0].selected_key.clone().unwrap();
        app.model.kits[0].keywords.add(&copy, "tracked");

        app.apply_new_container_rename(&copy, "objects/props/crate_moved", false)
            .unwrap();

        let moved = app.model.kits[0].selected_key.clone().unwrap();
        assert_ne!(moved, copy);
        assert!(app.model.entry_for_key(&copy).is_none(), "the old entry is gone");
        assert!(app.model.entry_for_key(&moved).is_some());
        assert!(app.model.kits[0].parsed_tags[&moved].dirty.is_set(), "still unsaved");
        assert_eq!(app.model.kits[0].keywords.keywords(&moved), ["tracked".to_owned()]);
        assert!(app.model.kits[0].keywords.keywords(&copy).is_empty());
    }

    /// Moving a new tag onto a path a shipped tag holds is refused: they are
    /// keyed differently, and the new one would shadow the shipped one.
    #[test]
    fn renaming_a_new_tag_onto_a_shipped_tag_is_refused() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let other = container_entry(0, "objects/props/barrel", "camera_track");
        let mut app = campaign_app(vec![original.clone(), other], &original);
        app.save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();
        let copy = app.model.kits[0].selected_key.clone().unwrap();

        let error = app
            .apply_new_container_rename(&copy, "objects/props/barrel", false)
            .unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert!(app.model.entry_for_key(&copy).is_some(), "the new tag stays where it was");
    }

    /// The same for a copy of a new tag.
    #[test]
    fn copying_a_new_tag_onto_a_shipped_tag_is_refused() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let other = container_entry(0, "objects/props/barrel", "camera_track");
        let mut app = campaign_app(vec![original.clone(), other], &original);
        app.save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();
        let copy = app.model.kits[0].selected_key.clone().unwrap();

        let error = app
            .apply_new_container_rename(&copy, "objects/props/barrel", true)
            .unwrap_err();

        assert!(error.contains("already exists"), "{error}");
    }

    /// Save As of an unsaved copy keeps wearing the shipped tag's wrapper.
    #[test]
    fn a_copy_of_a_copy_keeps_the_shipped_wrapper() {
        let original = container_entry(0, "objects/props/crate", "camera_track");
        let mut app = campaign_app(vec![original.clone()], &original);
        app.save_container_tag_as_copy(&original.key, "objects/props/crate_copy")
            .unwrap();
        let first = app.model.kits[0].selected_key.clone().unwrap();

        app.apply_new_container_rename(&first, "objects/props/crate_copy_2", true)
            .unwrap();

        let second = app.model.kits[0].selected_key.clone().unwrap();
        assert_ne!(second, first);
        let location = &app.model.entry_for_key(&second).unwrap().location;
        assert!(matches!(
            location,
            TagEntryLocation::NewContainer { template: NewContainerTemplate::Copy { .. }, .. }
        ));
    }

    /// The capability matrix for a brand-new container tag, in one place: what
    /// it can do, and the two things it deliberately cannot. Every one of these
    /// gates gets its answer from a `match` on `TagEntryLocation`, and each one
    /// that forgot the `NewContainer` arm broke the tag in a different way —
    /// the editability gate made every field and block button inert.
    #[test]
    fn a_new_container_tag_has_the_expected_capabilities() {
        let camera_track = parse_group_tag("trak").unwrap();
        let entry = new_container_entry("test\\example.camera_track", camera_track, "camera_track");

        assert!(
            crate::core::document::value::is_editable_tag(&entry),
            "fields and block controls must be live for a new tag"
        );
        assert!(
            crate::app::browser::supports_rename_menu(&entry),
            "rename/move is the only way to correct a mistyped new-tag path"
        );
        // No `.ubulk` behind it, so there is nothing to pull out.
        assert!(
            !crate::app::browser::is_embedded_tag_entry(&entry),
            "a new tag has no embedded payload to extract"
        );
    }

    /// A tag created this session at `display_path` in `group_name`, cloned
    /// from a donor in container 0, as New Tag lists it.
    pub(in crate::app) fn new_container_entry(display_path: &str, group_tag: u32, group_name: &str) -> TagEntry {
        let logical = crate::core::tag_path::without_extension(display_path);
        let package = new_container_package(logical, group_name);
        TagEntry {
            key: new_tag_entry_key(&package),
            display_path: display_path.to_owned(),
            group_tag,
            group_name: Some(crate::core::source::intern_group_name(group_name)),
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/other-camera_track.uasset".to_owned(),
                },
                package,
                group_tag,
            },
        }
    }

    /// A group the game ships no tag of is authorable when its wrapper can be
    /// derived, and refused when it cannot.
    ///
    /// Both halves matter. Only checking that `cinematic_scene` is allowed
    /// would pass just as well if the gate had been deleted outright, and the
    /// refusal is what keeps a tag from being created that could never be
    /// saved — the group's Unreal class names other packages, and no import map
    /// for those can be derived from the group alone.
    #[test]
    fn a_group_with_no_shipped_tag_is_authorable_only_when_its_wrapper_derives() {
        // Nothing to clone: the decision falls to whether the group is bare.
        let derived = new_container_template_for(None, "cinematic_scene")
            .expect("cinematic_scene ships no tag but its wrapper derives");
        assert!(matches!(
            derived,
            NewContainerTemplate::Derived { ref group } if group == "cinematic_scene"
        ));
        for group in ["scenario_hs_source_file", "flock", "point_physics"] {
            assert!(
                matches!(
                    new_container_template_for(None, group),
                    Ok(NewContainerTemplate::Derived { .. })
                ),
                "{group} is bare and should derive"
            );
        }

        // `object` and `unit` carry `AssetReference`, so there is nothing to
        // derive and nothing to clone.
        for group in ["object", "unit", "item", "device"] {
            let error = new_container_template_for(None, group)
                .err()
                .unwrap_or_else(|| panic!("{group} must not be authorable without a donor"));
            assert!(
                error.contains(group),
                "the refusal should name the group, got: {error}"
            );
        }

        // A donor always wins, bare or not: cloning is the path with the most
        // mileage on it and is right for every group the game actually ships.
        let donor =
            new_container_template_for(Some((3, "Tags/x-biped.uasset".to_owned())), "biped")
                .expect("a donor is always usable");
        assert!(matches!(
            donor,
            NewContainerTemplate::Donor { container: 3, .. }
        ));
    }

    /// Renaming a new tag must land on exactly the key and package that
    /// creating it at that path would have produced — the save and project-
    /// overlay paths identify the tag by them, so a second derivation that
    /// drifted would strand the renamed tag.
    #[test]
    fn renaming_a_new_tag_derives_the_same_identity_as_creating_it_there() {
        let created = new_container_package("objects\\foo\\bar", "camera_track");
        assert_eq!(created, "/Game/Tags/objects/foo/bar-camera_track");
        assert_eq!(
            new_tag_entry_key(&created),
            "newtag:/Game/Tags/objects/foo/bar-camera_track"
        );

        // The rename path normalizes its input first — backslashes, case, and
        // stray separators must not fork the identity.
        let renamed = new_container_package(
            &normalize_container_tag_rel("/Objects\\Foo//Bar/"),
            "camera_track",
        );
        assert_eq!(renamed, created);
    }
}
