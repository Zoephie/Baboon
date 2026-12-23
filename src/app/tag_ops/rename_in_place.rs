//! Renaming a tag inside the container that already holds it: moving every
//! piece of per-key state that follows the tag, and the browser state that
//! describes where it now lives.
//! Container surgery belongs to `blam-tags`, and the dialogs belong to the UI
//! modules; what lives here is the bookkeeping in between.

use super::*;
use crate::app::documents::changes::ChangedTag;
use crate::app::mods::container_write::remake_reader;
use crate::core::created_tags::{CreatedTagOrigin, create_duplicate_backup, package_id_for};
use crate::core::source::store;
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagVersion};

use super::container_folders::normalize_folder_rel;
use super::duplicate::{
    backup_paths_text, container_duplicate_index_key, container_index_for_utoc,
    validate_leaf_characters,
};

/// Where a rename is going, in every form the write and the browser need.
struct RenameDestination {
    /// `/Game/Tags/<rel>-<group>` — the only form `blam-tags` is given. The
    /// container paths are derived there, from the directory index, so the
    /// pak's own spelling of its mount prefix is never guessed at here.
    package: String,
    /// `<rel>.<group>` as the browser shows it.
    display: String,
}

/// Work out where a rename lands, and refuse anything malformed before a
/// container is opened.
fn container_rename_destination(
    entry: &TagEntry,
    old_rel_path: &str,
    new_rel: &str,
) -> Result<RenameDestination, String> {
    let normalized = normalize_folder_rel(&tag_path::from_input(new_rel));
    if normalized.is_empty() {
        return Err(r"Enter a tag path (e.g. objects\vehicles\warthog)".to_owned());
    }
    // Every component, not just the leaf: a rename is also how a tag moves into
    // a folder, so the folder names have to survive the same rules the leaf does.
    for component in normalized.split(tag_path::SEPARATOR) {
        validate_leaf_characters(component, "A folder or tag name", "Enter a tag path")?;
    }
    let group_name = entry
        .group_name
        .as_deref()
        .map_or_else(|| format_group_tag(entry.group_tag), str::to_owned);
    // Taken from the path the container actually holds, not from the group name:
    // the two agree for everything Baboon writes, and the container is the one
    // that has to be able to find the tag afterwards.
    let stem = old_rel_path
        .rsplit('/')
        .next()
        .and_then(|file| file.strip_suffix(".ubulk"))
        .ok_or("This tag's container path is not a .ubulk")?;
    let group_suffix = stem
        .rsplit_once('-')
        .map(|(_, group)| group.to_owned())
        .ok_or("This tag's container path has no group suffix")?;
    Ok(RenameDestination {
        package: format!("/Game/Tags/{}-{group_suffix}", tag_path::to_unreal(&normalized)),
        // Lowercased as a mount lowercases every container display path, so
        // the renamed tag reads the same now as after the next reload and
        // exact display comparisons find it. The package keeps the case typed.
        display: format!("{}.{group_name}", normalized.to_ascii_lowercase()),
    })
}

#[derive(Clone)]
struct ContainerRenameWorkerInput {
    root: PathBuf,
    containers: Vec<crate::core::source::MountedContainer>,
    target_container: usize,
    key: String,
    group_tag: u32,
    group_name: String,
    old_package: String,
    new_package: String,
    old_ubulk: String,
    old_display: String,
    new_display: String,
    /// The provenance line from the ledger. The writer proves it again before
    /// moving anything, which is what keeps this off the game's own tags even
    /// if the eligibility check above were somehow wrong.
    minimum_appended_index: u32,
    target_label: String,
    is_mod: bool,
    /// The document's tag when it has unsaved edits, shared and serialized on
    /// the worker, so the rename carries them rather than forcing a save
    /// first. One transaction, one backup.
    edited: Option<std::sync::Arc<TagFile>>,
    /// The document's content stamp when `edited` was taken.
    carried_stamp: Option<crate::core::document::ContentStamp>,
    /// The document's tag when it is open with no unsaved edits, shared,
    /// with its stamp: serialized on the worker for the Export Mod stash the
    /// finish files (see `stash_renamed_authored_tag`), not on the UI thread.
    clean_open: Option<(std::sync::Arc<TagFile>, crate::core::document::ContentStamp)>,
}

/// The ledger row for a tag renamed to `new_uasset`/`new_ubulk`.
fn rename_record(
    input: &ContainerRenameWorkerInput,
    target: &crate::core::source::MountedContainer,
    new_uasset: &str,
    new_ubulk: &str,
) -> CreatedTagRecord {
    CreatedTagRecord {
        utoc_path: target.utoc_path.clone(),
        chunk_label: target.chunk_label.clone(),
        package_id: package_id_for(&input.new_package),
        package_path: input.new_package.clone(),
        uasset_path: new_uasset.to_owned(),
        ubulk_path: new_ubulk.to_owned(),
        display_path: input.new_display.clone(),
        group_tag: input.group_tag,
        source_display: input.old_display.clone(),
        container_entry_count_before: input.minimum_appended_index,
        // Overwritten by `record_rename` from whatever the old row said. Set
        // here only because the struct needs a value.
        origin: CreatedTagOrigin::Authored,
        created_unix_secs: 0,
    }
}

/// Where a rename put the tag's `.uasset` and `.ubulk`, predicted from the
/// old container path and the two package names, for when the container
/// cannot be read back. The writer keeps the container's spelling of the
/// mount prefix and changes only the package part, so the old path's prefix
/// carries over; the case of the rest may differ from the container's,
/// which the ledger's case-blind comparison does not mind.
fn predicted_container_paths(
    old_ubulk: &str,
    old_package: &str,
    new_package: &str,
) -> Option<(String, String)> {
    let old_tail = old_package.strip_prefix("/Game/")?;
    let new_tail = new_package.strip_prefix("/Game/")?;
    let suffix = format!("{old_tail}.ubulk").to_ascii_lowercase();
    let prefix_len = old_ubulk.len().checked_sub(suffix.len())?;
    if !old_ubulk.get(prefix_len..)?.eq_ignore_ascii_case(&suffix) {
        return None;
    }
    let prefix = old_ubulk.get(..prefix_len)?;
    Some((
        format!("{prefix}{new_tail}.uasset"),
        format!("{prefix}{new_tail}.ubulk"),
    ))
}

fn run_container_rename(mut input: ContainerRenameWorkerInput) -> ContainerRenameOutcome {
    let target = input
        .containers
        .get(input.target_container)
        .ok_or_else(|| ContainerRenameFailure::unwritten("Container provenance is stale"))?;
    let tag_bytes = input
        .edited
        .as_ref()
        .map(|tag| tag.write_to_bytes())
        .transpose()
        .map_err(|error| ContainerRenameFailure::unwritten(format!("Could not serialize unsaved edits: {error}")))?;
    let backup =
        create_duplicate_backup(&target.utoc_path).map_err(ContainerRenameFailure::unwritten)?;
    let archive = target.archive.clone();

    let request = blam_tags::iostore::container::writer::InPlaceTagRename {
        old_package_path: &input.old_package,
        new_package_path: &input.new_package,
        tag_bytes: tag_bytes.as_deref(),
        minimum_appended_index: Some(input.minimum_appended_index),
        // Deliberately none. A container redirect does not forward references —
        // measured in the game, with a tag every level scenario imports, moved
        // once with a redirect verified present in the rewritten container and
        // once without, to the same result. Writing one would add a header entry
        // that does nothing and then make the tag harder to move or retire
        // again, since both refuse a package a redirect points at.
        redirect: false,
    };
    if let Err(error) =
        blam_tags::iostore::container::writer::rename_tag_in_place_with(&archive, &target.utoc_path, &request)
    {
        return Err(Box::new(ContainerRenameFailure::unwritten(format!(
            "Renaming {} in {} failed: {error}. Backup kept at {}",
            input.old_display,
            input.target_label,
            backup_paths_text(&backup)
        ))));
    }

    // Everything from here on runs after the container was rewritten, so a
    // failure says so: the handler releases the lease as committed and asks
    // for a reload rather than reporting a rename that did happen as failed.
    // Each carries the predicted row, so the ledger still follows the tag.
    let predicted_move = predicted_container_paths(
        &input.old_ubulk,
        &input.old_package,
        &input.new_package,
    )
    .map(|(uasset, ubulk)| {
        (
            input.old_ubulk.clone(),
            rename_record(&input, target, &uasset, &ubulk),
        )
    });

    let reopened = crate::core::source::reopen_container_archive(
        &input.root,
        &input.containers,
        input.target_container,
    )
    .map_err(|error| {
        ContainerRenameFailure::after_write(format!(
            "Renamed {} in {}, but reopening failed: {error}. Backup kept at {}",
            input.old_display,
            input.target_label,
            backup_paths_text(&backup)
        ))
        .with_move(predicted_move.clone())
    })?;

    // Read back rather than predicted. `blam-tags` rewrites only the folder tail
    // and the leaf of the path the directory index already held, preserving the
    // container's own casing of everything else — so the container is the only
    // thing that can say where the tag now is.
    let wanted = input.new_package.to_ascii_lowercase();
    let new_uasset = reopened
        .entries()
        .iter()
        .find(|entry| {
            crate::core::source::container_package_name(&entry.path).as_deref() == Some(wanted.as_str())
        })
        .map(|entry| entry.path.clone())
        .ok_or_else(|| {
            ContainerRenameFailure::after_write(format!(
                "Renamed {} in {}, but the moved tag is not at {} in the reopened container. \
                 Backup kept at {}",
                input.old_display,
                input.target_label,
                input.new_package,
                backup_paths_text(&backup)
            ))
            .with_move(predicted_move.clone())
        })?;
    let new_ubulk = new_uasset
        .strip_suffix(".uasset")
        .map(|stem| format!("{stem}.ubulk"))
        .ok_or_else(|| {
            ContainerRenameFailure::after_write(format!(
                "Renamed {} in {}, but its container path is not a .uasset. Backup kept at {}",
                input.old_display,
                input.target_label,
                backup_paths_text(&backup)
            ))
            .with_move(predicted_move.clone())
        })?;

    let chunk_label = target.chunk_label.clone();
    let entry = TagEntry {
        key: crate::core::source::container_entry_key(&chunk_label, &new_ubulk),
        display_path: input.new_display.clone(),
        group_tag: input.group_tag,
        group_name: Some(crate::core::source::intern_group_name(&input.group_name)),
        location: TagEntryLocation::Container {
            container: input.target_container,
            rel_path: new_ubulk.clone(),
        },
    };
    let record = rename_record(&input, target, &new_uasset, &new_ubulk);

    // The bytes the finish stashes for Export Mod: the carried edits as
    // written, or the clean open document serialized here.
    let stash = match (tag_bytes, input.carried_stamp) {
        (Some(bytes), Some(stamp)) => Some((stamp, bytes)),
        _ => input.clean_open.take().and_then(|(tag, stamp)| tag.write_to_bytes().ok().map(|bytes| (stamp, bytes))),
    };
    Ok(Box::new(ContainerRenameResult {
        old_key: input.key,
        target_container: input.target_container,
        target_utoc: target.utoc_path.clone(),
        archive: Arc::new(reopened),
        entry,
        group_tag: input.group_tag,
        old_package: input.old_package,
        new_package: input.new_package,
        new_uasset_path: new_uasset,
        old_ubulk_path: input.old_ubulk,
        new_ubulk_path: new_ubulk,
        old_display: input.old_display,
        target_label: input.target_label,
        is_mod: input.is_mod,
        backup,
        record,
        carried_stamp: input.carried_stamp,
        stash,
    }))
}

/// Take `stored`, the version the tag has at its new place, into the renamed
/// document, and mark it saved when the rename wrote its edits into the
/// container and it has not been edited since.
///
/// The edits are on disk once the rename lands, so leaving the document dirty
/// would ask for a second, redundant write on Save, and Don't Save at close
/// would leave edits in the pak the user believes were discarded. The editor
/// is not locked while the write runs, so a document edited again in the
/// meantime keeps its dirty flag: those later edits are not in the pak.
fn settle_carried_edits(
    kit: &mut Kit,
    key: &str,
    carried: Option<crate::core::document::ContentStamp>,
    stored: TagVersion,
) {
    let Some(document) = kit.parsed_tags.get_mut(key) else {
        return;
    };
    match carried {
        Some(carried) => {
            document.mark_saved(carried, stored);
        }
        None => document.note_stored(stored),
    }
}

/// Move one entry of a key-addressed map from `old` to `new`.
///
/// A miss is not an error — most of these maps hold state only for tags the
/// user has actually touched, so an absent key means "nothing to carry".
fn move_key<V>(map: &mut HashMap<String, V>, old: &str, new: &str) {
    if let Some(value) = map.remove(old) {
        map.insert(new.to_owned(), value);
    }
}

/// Carry every per-key trace of a tag from `old` to `new`.
///
/// The counterpart of `forget_tag_in_kit`, and the harder half of the pair. A
/// delete only has to *drop* state, and a map it misses merely leaks. A rename
/// has to *carry* it, and a map this misses strands the tag's document, its
/// undo history, or its keywords under a key nothing will ever ask for again —
/// which is worse than a crash, because from the outside it looks like the
/// rename worked.
///
/// Deliberately does **not** touch the source's entries, tree or indices; that
/// is `apply_container_rename_source_state`, which runs against the mounted
/// source and can fail on its own terms. Splitting them keeps this function
/// total: given any kit, its view and any two keys, it always leaves both
/// consistent.
///
/// A read of `old` still in flight is not carried: it lands under `old`,
/// finds it unwanted and is dropped, so a carried "loading" mark would stay
/// on `new` for good, leaving it unreadable and read-only. The mark and its
/// pending reload are dropped instead, and the return says a read was in
/// flight (`Some(reload)`) so the caller can ask again under `new` with
/// [`Baboon::reread_rekeyed_tag`].
#[must_use = "a read in flight for the old key has to be asked again under the new one"]
pub(in crate::app) fn rekey_tag_in_kit(kit: &mut Kit, view: &mut KitView, old: &str, new: &str) -> Option<bool> {
    rekey_tags_in_kit(kit, view, &[(old, new)]).pop().flatten()
}

/// [`rekey_tag_in_kit`] for several tags at once, in order, returning each
/// one's read in flight. The keyword sidecar is rekeyed, saved and reindexed
/// once for the lot, and the generation moved once: a folder renamed in
/// letter case moves every tag in it, and doing each alone scanned the whole
/// sidecar and rebuilt its index once per tag.
#[must_use = "a read in flight for an old key has to be asked again under the new one"]
pub(in crate::app) fn rekey_tags_in_kit(
    kit: &mut Kit,
    view: &mut KitView,
    moves: &[(&str, &str)],
) -> Vec<Option<bool>> {
    let in_flight: Vec<Option<bool>> =
        moves.iter().map(|&(old, new)| carry_tag_state(kit, view, old, new)).collect();
    if moves.iter().all(|(old, new)| old == new) {
        return in_flight;
    }
    kit.keywords.rekey_tags(moves.iter().copied());
    kit.keywords.save_if_dirty();

    // What the kit knows of a tag (its references, its text) goes with it,
    // unless a tag is still listed under the old key: a Save As leaves the
    // original where it was, with a row of its own.
    let mut gone: HashSet<&str> = moves.iter().map(|&(old, _)| old).collect();
    if let Some(source) = &kit.source {
        for entry in source.full_entry_set() {
            gone.remove(entry.key.as_str());
        }
    }
    for &(old, new) in moves.iter().filter(|(old, new)| old != new && gone.contains(old)) {
        kit.rename_tag_row(old, new);
    }

    // `modified_tags` maps keys to entries, so it has to be rebuilt; its
    // signature holds the generation moved below, which sees to that.

    // Last, and what makes the rest visible: the browser's memoised filter and
    // the deletable-key set are keyed on the generation, so without this the
    // browser keeps answering with the old key.
    kit.entries_changed();
    in_flight
}

/// The per-key half of [`rekey_tags_in_kit`]: everything filed under `old`
/// alone, which each tag moves for itself. Keywords and the kit-wide caches
/// are left to the caller, to do once for every tag moved.
fn carry_tag_state(kit: &mut Kit, view: &mut KitView, old: &str, new: &str) -> Option<bool> {
    view.browser.remap_tag_selection(|key| (key == old).then(|| new.to_owned()));
    if old == new {
        return None;
    }

    // The document moves whole — `TagDocument` carries the parsed tag, its
    // dirty flag and its undo journal together, and a rename is not a reason
    // to lose any of the three.
    move_key(&mut kit.parsed_tags, old, new);
    move_key(&mut kit.restore.pending_history, old, new);
    move_key(&mut kit.restore.pending_history_identity, old, new);
    move_key(&mut view.caches.bitmap_previews, old, new);
    move_key(&mut view.caches.model_previews, old, new);
    move_key(&mut view.caches.objectives, old, new);
    move_key(&mut view.caches.shader_models, old, new);
    move_key(&mut view.caches.grids, old, new);
    move_key(&mut view.caches.ce_sound_bindings, old, new);
    move_key(&mut view.pending_expand, old, new);
    move_key(&mut view.find_filter_applied, old, new);

    let in_flight = kit.loading_tags.remove(old).then(|| {
        // `parsed_tags` has moved already.
        kit.disk.reloads.remove(old).is_some() || kit.parsed_tags.contains_key(new)
    });
    kit.disk.rekey(old, new);
    // Held documents follow the rename, as held and as holder: a model's
    // Material Editor keeps its shaders when either is renamed.
    move_key(&mut kit.held_documents, old, new);
    for holders in kit.held_documents.values_mut() {
        if holders.remove(old) {
            holders.insert(new.to_owned());
        }
    }

    // Half-typed field values are dropped rather than carried. A draft is a
    // value the user is mid-way through typing into a specific document, and
    // re-applying one over a document that has just changed identity is a
    // silent edit nobody asked for.
    view.edit_buffers.forget_tag(old);
    view.forget_row_heights(old);

    if kit.selected_key.as_deref() == Some(old) {
        kit.selected_key = Some(new.to_owned());
    }
    for tab in &mut kit.open_tabs {
        if tab == old {
            new.clone_into(tab);
        }
    }
    // The pane payload *is* the key, so the tiles are edited in place. Closing
    // and reopening the tab would work and would also throw away wherever the
    // user had split or dragged it to.
    // In whichever window it is open.
    for (_, tree) in view.tag_trees.iter_mut() {
        for (_, tile) in tree.tiles.iter_mut() {
            if let egui_tiles::Tile::Pane(key) = tile
                && key == old
            {
                new.clone_into(key);
            }
        }
    }
    for staged in &mut kit.restore.pending_restore_tags {
        if staged.key == old {
            new.clone_into(&mut staged.key);
        }
    }
    in_flight
}

impl Baboon {
    /// Ask again, under `new`, for a read that was in flight for a tag's old
    /// key when [`rekey_tag_in_kit`] moved it; `reload` when it was reading
    /// over a document already open. Nothing is read if nothing wants it.
    pub(in crate::app) fn reread_rekeyed_tag(&mut self, kit_index: usize, new: &str, reload: bool, ctx: &egui::Context) {
        if self.model.kits[kit_index].document_is_wanted(new) {
            self.load_tag_in(kit_index, new.to_owned(), ctx, reload);
        }
    }
}

/// What a rename is allowed to proceed on: the provenance line the writer
/// re-checks before it moves anything.
///
/// Only ever produced for a tag Baboon itself put in the container, and that is
/// the whole safety argument — see [`container_rename_eligibility`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct AuthoredRename {
    /// How many chunks the container held before Baboon first wrote to it.
    /// Every chunk of the tag being moved sits at or past this, which the
    /// writer proves again for itself.
    pub(in crate::app) minimum_appended_index: u32,
}

/// Whether a tag may be renamed inside the pak that holds it — or why it may
/// not.
///
/// Only a tag **Baboon authored** may be. This was going to be a two-tier
/// policy, with the game's own tags behind Expert mode and a confirmation, on
/// the reasoning that a rename is closer to duplication than to deletion: it
/// retires two chunks, writes equivalents, and leaves a forwarding redirect.
///
/// The redirect does not forward. That was measured in the game rather than
/// argued about: renaming `assault_rifle-weapon` removes the assault rifle,
/// and renaming it with a redirect verified present in the rewritten container
/// removes it just the same. So a rename does not relocate a tag that anything
/// points at — it deletes it and leaves a copy under a name nothing asks for.
///
/// A tag Baboon authored is safe for exactly one reason: nothing the game
/// shipped can reference it, because it did not exist when the game was built.
/// Whatever references it, the user made, and can move with it.
///
/// The shipped case is refused rather than gated, because a warning cannot make
/// a broken reference work. Renaming those needs every referrer's import table
/// rewritten in the same transaction, which is a separate piece of work.
///
/// What this cannot see, and does not try to: whether the container is encrypted
/// or signed, whether it carries ordinal-keyed blocks, whether the package owns
/// an unexpected chunk. Those are properties of the container rather than of
/// Baboon's records, and `blam-tags` refuses them where it can prove them.
pub(in crate::app) fn container_rename_eligibility(
    entry: &TagEntry,
    containers: &[crate::core::source::MountedContainer],
    ledger: &CreatedTagLedger,
) -> Result<AuthoredRename, String> {
    let (container, rel_path) = match &entry.location {
        TagEntryLocation::Container {
            container,
            rel_path,
        } => (*container, rel_path.as_str()),
        TagEntryLocation::NewContainer { .. } => {
            return Err(
                "This tag is not in a pak yet — rename it from its tab, which costs nothing"
                    .to_owned(),
            );
        }
        TagEntryLocation::LooseFile(_) => {
            return Err("Loose tags are renamed on disk, not inside a pak".to_owned());
        }
        TagEntryLocation::Monolithic { .. } => {
            return Err("Monolithic cache tags are read-only".to_owned());
        }
    };
    let target = containers
        .get(container)
        .ok_or("This tag's container is no longer mounted")?;

    if let Some(rename) = rename_verdict(ledger, &target.utoc_path, rel_path) {
        return Ok(rename);
    }
    Err(format!(
        "{} is one of the game's own tags. Renaming it inside {} would move it \
         out from under everything that references it, and the pak format has no \
         way to forward those references. Duplicate it instead, and rename the copy.",
        entry.display_path, target.chunk_label
    ))
}

/// The ledger's half of [`container_rename_eligibility`]: the provenance line
/// for a tag Baboon authored in this container, `None` for any other. A row
/// that says `RenamedFromShipped` still names a tag the game shipped, so it
/// does not qualify — otherwise renaming twice would launder one into a tag
/// that renames freely.
fn rename_verdict(ledger: &CreatedTagLedger, utoc_path: &Path, rel_path: &str) -> Option<AuthoredRename> {
    let record = ledger.find(utoc_path, rel_path)?;
    (record.origin == CreatedTagOrigin::Authored).then_some(AuthoredRename {
        minimum_appended_index: record.container_entry_count_before,
    })
}

/// Where a renamed tag was, and where it now is, in the terms the mounted
/// source is indexed by.
///
/// Both halves are carried explicitly rather than derived from the entry pair:
/// the container spells a path in its own casing, which is routinely not the
/// casing of the package name, and re-deriving one from the other is exactly
/// the mistake that files a tag under a second, sibling folder node.
pub(in crate::app) struct ContainerRenameMove<'a> {
    pub(in crate::app) container: usize,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) old_package: &'a str,
    pub(in crate::app) new_package: &'a str,
    pub(in crate::app) new_uasset_path: &'a str,
    pub(in crate::app) old_ubulk_path: &'a str,
    pub(in crate::app) new_ubulk_path: &'a str,
    /// Whether the container this landed in is a mod rather than one of the
    /// game's own packs, which is what the shipped index records.
    pub(in crate::app) is_mod: bool,
}

/// Move a renamed tag through the mounted source: its indices, its entry, the
/// browser tree, and the reference graph.
///
/// The counterpart of `apply_container_duplicate_source_state`, and not a
/// variation on it — a duplicate only inserts, while this also removes the
/// old rows.
pub(in crate::app) fn apply_container_rename_source_state(
    source: &mut LoadedSourceData,
    old_key: &str,
    entry: &TagEntry,
    request: &ContainerRenameMove<'_>,
    pending_folders: &[String],
) -> Result<(), String> {
    {
        let TagSource::IoStoreContainerSet {
            index,
            packages,
            shipped,
            ..
        } = &mut source.source
        else {
            return Err("Rename completed against a non-container source".to_owned());
        };
        let old_index_key =
            container_duplicate_index_key(request.group_tag, request.old_ubulk_path)
                .ok_or("Rename completed from an invalid container path")?;
        let new_index_key =
            container_duplicate_index_key(request.group_tag, request.new_ubulk_path)
                .ok_or("Rename completed with an invalid container destination path")?;
        let index = Arc::make_mut(index);
        // No redirect is written (see `run_container_rename`), so nothing
        // claims the old path still resolves.
        index.remove(&old_index_key);
        index.insert(
            new_index_key,
            request.container,
            request.new_ubulk_path.to_owned(),
        );

        // This container no longer provides the old package; what it provides
        // at the new one replaces anything it had there. Other containers'
        // copies of either are untouched.
        let packages = Arc::make_mut(packages);
        packages.remove(request.old_package, request.container);
        packages.insert(
            request.new_package.to_owned(),
            request.container,
            request.new_uasset_path.to_owned(),
        );

        if !request.is_mod {
            let shipped = Arc::make_mut(shipped);
            shipped.remove(request.old_ubulk_path);
            shipped.insert(request.new_ubulk_path, request.container);
        }
    }

    // Sorted rather than pushed (upsert_entry keeps a container's list in
    // `natural_key` order), for the same reason a duplicate is: a pushed entry
    // would land at the bottom of its new folder instead of where the user
    // will look for it.
    source.remove_entry(old_key, pending_folders);
    source.upsert_entry(entry.clone(), pending_folders);
    // Patched, not dropped: a container index is built only on request and
    // costs minutes, so dropping it here would cost the user every reference
    // feature until they rebuild it. A rename changes one referring key, which
    // is all that moves. The referred-to side is keyed by path, and the tags
    // that refer to this one still name its old path, because nothing
    // rewrote them, so their rows stay as they are.
    if let Some(index) = source.reverse_dependencies.as_mut().map(std::sync::Arc::make_mut) {
        let moved = index.dependencies_of(old_key).to_vec();
        index.clear_tag(old_key);
        index.set_tag_dependencies(entry.key.clone(), moved);
    }
    Ok(())
}

impl Baboon {
    /// Move a Baboon-authored tag to a new path inside the pak that holds it.
    ///
    /// `new_rel` is the whole path, not just a leaf, so this is also how a tag
    /// moves into a folder — which is what makes a pending folder become a real
    /// one, since a pak cannot encode a directory that has no file under it.
    pub(in crate::app) fn begin_container_rename_in_place(
        &mut self,
        key: &str,
        new_rel: &str,
        ctx: &egui::Context,
    ) {
        let kit = self.model.active_kit_id();
        // All three in-place writers are mutually exclusive per workspace: two
        // of them on one `.utoc` would race, and each validates against a handle
        // the other is invalidating.
        if self.tag_ops.container_write_running(kit) {
            self.model.warning("Another container write is already running in this workspace");
            return;
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return;
        };
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = entry.location.clone()
        else {
            self.model.warning("Only Campaign Evolved container tags are renamed in place");
            return;
        };

        let containers = self.model.mounted_containers().unwrap_or_default();
        let grounds = match container_rename_eligibility(&entry, &containers, &self.tag_ops.created_tags) {
            Ok(grounds) => grounds,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let destination = match container_rename_destination(&entry, &rel_path, new_rel) {
            Ok(destination) => destination,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let Some(old_package) = container_rel_to_package_path(&rel_path) else {
            self.model.warning("This tag's container path has no package name");
            return;
        };
        if destination.package.eq_ignore_ascii_case(&old_package) {
            // `FPackageId` lowercases, so a case-only change hashes to the id it
            // already has and the writer would refuse it anyway. Saying so here
            // costs nothing and does not open a container to find out.
            self.model.warning(format!("{} is already at that path", entry.display_path));
            return;
        }
        if self.model.source().is_some_and(|source| {
            source
                .entries
                .iter()
                .chain(source.all_entries.iter())
                .any(|existing| existing.display_path.eq_ignore_ascii_case(&destination.display))
        }) {
            self.model.warning(format!("A tag already exists at {}", destination.display));
            return;
        }

        let Some(target) = containers.get(container) else {
            self.model.warning("This tag's container is no longer mounted");
            return;
        };
        let (target_label, is_mod, target_utoc) = (
            target.chunk_label.clone(),
            target.is_mod,
            target.utoc_path.clone(),
        );
        let root = match self.model.source().map(|source| &source.source) {
            Some(TagSource::IoStoreContainerSet { root, .. }) => root.clone(),
            _ => {
                self.model.warning("Source is not a Campaign Evolved container source");
                return;
            }
        };
        // Carried rather than refused: Chimp aside, the only other way to keep
        // an edit is to save first, which for a container tag is a second
        // in-place write with its own backup. One transaction is both simpler
        // and safer. Shared here, serialized on the worker.
        let (edited, carried_stamp) = match self.model.kits[self.model.active]
            .parsed_tags
            .get(key)
            .filter(|document| document.dirty.is_set())
        {
            // Refused here, before the lease, if the edits cannot be written:
            // the worker's own serialize then cannot fail.
            Some(document) => match document.tag().check_writable() {
                Ok(()) => {
                    let (tag, stamp) = document.share();
                    (Some(tag), Some(stamp))
                }
                Err(error) => {
                    self.model.error(format!("Could not serialize unsaved edits: {error}"));
                    return;
                }
            },
            None => (None, None),
        };
        let clean_open = match self.model.kits[self.model.active].parsed_tags.get(key) {
            Some(document) if !document.dirty.is_set() => Some(document.share()),
            _ => None,
        };

        let lease = match self
            .acquire_container_write_lease(&target_utoc, ContainerWriteMode::AppendInPlace)
        {
            Ok(lease) => lease,
            Err(failure) => {
                self.model.error(failure.to_string());
                return;
            }
        };
        let lease_id = self.park_container_write_lease(lease);
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[self.model.active].generation,
        };
        self.tag_ops.container_rename_running.insert(kit);
        self.model.info(format!("Renaming {} → {}…", entry.display_path, destination.display));
        let input = ContainerRenameWorkerInput {
            root,
            containers,
            target_container: container,
            key: key.to_owned(),
            group_tag: entry.group_tag,
            group_name: entry
                .group_name
                .as_deref()
                .map_or_else(|| format_group_tag(entry.group_tag), str::to_owned),
            old_package,
            new_package: destination.package,
            old_ubulk: rel_path,
            old_display: entry.display_path,
            new_display: destination.display,
            minimum_appended_index: grounds.minimum_appended_index,
            target_label,
            is_mod,
            edited,
            carried_stamp,
            clean_open,
        };
        // Every refusal above has passed: the dialog that asked for this can
        // close now, keeping what was typed for as long as it might be needed.
        self.dialogs.close::<RenameTagState>();
        // Through spawn_worker so the lease always comes back, as for Duplicate.
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ContainerRenameFinished {
                stamp,
                lease: lease_id,
                result: run_container_rename(input),
            },
            move |error| WorkerMessage::ContainerRenameFinished {
                stamp,
                lease: lease_id,
                result: Err(Box::new(ContainerRenameFailure::unwritten(error))),
            },
        );
    }

    /// Stash a renamed tag Baboon authored under its new identity, from its
    /// document when one is loaded and otherwise from the payload just
    /// written. A tag the game ships has no ledger row and is left alone.
    fn stash_renamed_authored_tag(
        &mut self,
        kit_index: usize,
        result: &mut ContainerRenameResult,
        now: f64,
    ) {
        let Some(package) = self.authored_package_for_entry(kit_index, &result.entry) else {
            return;
        };
        let bytes = match self.model.kits[kit_index].parsed_tags.get(&result.entry.key) {
            // Serialized on the worker from this very version of the
            // document: the same bytes, without the UI thread's time.
            Some(document)
                if result.stash.as_ref().is_some_and(|(stamp, _)| *stamp == document.content_stamp()) =>
            {
                Ok(result.stash.take().expect("checked above").1)
            }
            Some(document) => document.tag().write_to_bytes().map_err(|error| error.to_string()),
            None => result
                .archive
                .read(&result.new_ubulk_path)
                .map_err(|error| error.to_string()),
        };
        match bytes {
            Ok(bytes) => self.stash_authored_tag(kit_index, &result.entry, package, bytes, now),
            Err(error) => {
                self.model.error(format!(
                    "{} — but it could not be stashed for Export Mod: {error}",
                    self.model.status
                ));
            }
        }
    }

    /// File a landed rename in the ledger and save it. A tag the ledger files
    /// as renamed from the game's own is also added to the list beside its
    /// container, which keeps Delete refusing it if the ledger row is ever
    /// lost. Returns what could not be saved.
    fn file_container_rename(&mut self, old_ubulk: &str, record: CreatedTagRecord) -> Option<String> {
        let utoc = record.utoc_path.clone();
        let ubulk = record.ubulk_path.clone();
        self.tag_ops.created_tags.record_rename(old_ubulk, record);
        let mut errors = Vec::new();
        if self
            .tag_ops
            .created_tags
            .find(&utoc, &ubulk)
            .is_some_and(|row| row.origin == CreatedTagOrigin::RenamedFromShipped)
            && let Err(error) = crate::core::created_tags::record_renamed_shipped_tag(&utoc, &ubulk)
        {
            errors.push(error);
        }
        if let Err(error) = self.tag_ops.created_tags.save() {
            errors.push(error);
        }
        (!errors.is_empty()).then(|| errors.join("; "))
    }

    /// Add a ledger save failure to a status an early return set, so a
    /// completion that stopped short still says the record was not saved.
    pub(in crate::app) fn note_ledger_error(&mut self, ledger_error: Option<&str>) {
        if let Some(error) = ledger_error {
            self.model.error(format!(
                "{} The tag's record could not be saved either: {error}",
                self.model.status
            ));
        }
    }

    pub(in crate::app) fn handle_container_rename_finished(
        &mut self,
        stamp: KitStamp,
        lease: ContainerLeaseId,
        result: ContainerRenameOutcome,
        ctx: &egui::Context,
    ) {
        // Settled first, and on both paths: a write that landed changed the
        // `.utoc`, so the Unreal workspace's parsed copy of it is stale, and a
        // failed write still released nothing until this runs. A failure after
        // the write landed is still a committed write: released as unchanged,
        // Chimp would go on reading the TOC from before it.
        if let Some(lease) = self.take_container_write_lease(lease) {
            let landed = match &result {
                Ok(_) => true,
                Err(failure) => failure.landed,
            };
            let outcome = if landed {
                ContainerWriteOutcome::Committed
            } else {
                ContainerWriteOutcome::Unchanged
            };
            self.release_container_write_lease(lease, outcome, ctx);
        }
        self.tag_ops.container_rename_running.remove(&stamp.kit);
        let kit_index = self.model.kit_index(stamp.kit);

        let result = match result {
            Ok(result) => result,
            Err(failure) => {
                // The tag moved, but this workspace cannot follow it (finding
                // out where is what failed): a reload reads it from the
                // container again. The ledger is app-wide and outlives the
                // reload, so it is moved to the predicted path now; left at
                // the old one, the tag would read as shipped from then on.
                let ledger_error = failure
                    .moved
                    .clone()
                    .and_then(|(old_ubulk, record)| self.file_container_rename(&old_ubulk, record));
                let landed = failure.landed;
                let (title, message) = if landed {
                    (
                        "Renamed — reload the source",
                        format!(
                            "{} The tag was renamed in its container, but this workspace \
                             could not follow it. Reload the source to see it at its new path.",
                            failure.message
                        ),
                    )
                } else {
                    ("Rename failed", failure.message)
                };
                let message = match ledger_error {
                    Some(error) => format!("{message} The tag's record could not be saved: {error}"),
                    None => message,
                };
                self.model.error(message.clone());
                self.dialogs.open(OperationNotice {
                    title: title.to_owned(),
                    message,
                    // A rename that landed did change the container.
                    failure_note: (!landed).then_some(OperationNotice::CONTAINER_UNCHANGED),
                });
                return;
            }
        };
        // Recorded before anything can return: the tag is at its new path in the
        // pak whatever has happened to this workspace, and the ledger is
        // app-wide. Left at the old path, the row would make the moved tag read
        // as shipped from then on -- refused for rename and delete -- and the
        // row itself would name a path nothing is at. The ledger decides the
        // origin from the row being replaced, so a tag that was Baboon's stays
        // Baboon's across any number of moves.
        let ledger_error =
            self.file_container_rename(&result.old_ubulk_path, result.record.clone());
        let Some(kit_index) = kit_index else {
            // The workspace closed mid-write. The tag is at its new path in the
            // pak and will be there on the next load; there is no browser left
            // to move it in.
            return;
        };
        let Some(target_container) = container_index_for_utoc(
            self.model.kits[kit_index].source.as_ref(),
            result.target_container,
            &result.target_utoc,
        ) else {
            self.model.warning(format!(
                "Renamed in {}, but this workspace no longer has that container mounted — \
                 reload the source to see it. Backup: {}",
                result.target_label,
                backup_paths_text(&result.backup)
            ));
            self.note_ledger_error(ledger_error.as_deref());
            return;
        };

        let mut result = result;
        result.target_container = target_container;
        if let TagEntryLocation::Container { container, .. } = &mut result.entry.location {
            *container = target_container;
        }
        let new_key = result.entry.key.clone();
        let folder_seeds = self.model.kits[kit_index].folder_seeds();
        // The project stashes overlays under the tag's logical path, so the old
        // identity has to go or a checkpoint restores the tag at both paths.
        // Forgotten first, while the old entry still resolves: the source
        // state below removes it, and the lookup by key would then find
        // nothing and leave the overlay behind.
        self.forget_campaign_overlay(kit_index, &result.old_key);
        // What the app is told below: no tag at the old path, this one at the
        // new. The version is the one the kit's reader gives everybody else.
        let (stored, changes) = {
            let Some(source) = self.model.kits[kit_index].source.as_mut() else {
                self.model.warning("Rename completed after its source was unloaded");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            };
            let version_of = |source: &LoadedSourceData, entry: &TagEntry| {
                source.tags.store().backend().tag_version(&store::tag_file_name(&source.source, entry))
            };
            let renamed = |source: &LoadedSourceData, entry: &TagEntry, from: TagVersion, to: TagVersion| ChangedTag {
                change: TagChange {
                    tag: store::tag_key(&source.tags, entry),
                    from,
                    to,
                    parts: ChangedParts::Whole,
                    cause: ChangeCause::Rename,
                    settled: true,
                },
                entry: Some(Arc::from(entry.key.as_str())),
            };
            // Asked while the source still has the tag there.
            let left = source
                .entry_for_key(&result.old_key)
                .map(|entry| renamed(source, entry, version_of(source, entry), TagVersion::Missing));
            let TagSource::IoStoreContainerSet { containers, .. } = &mut source.source else {
                self.model.warning("Rename completed against a non-container source");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            };
            let Some(target) = containers.get_mut(target_container) else {
                self.model.warning("Rename completed with stale container provenance");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            };
            target.archive = result.archive.clone();
            let request = ContainerRenameMove {
                container: target_container,
                group_tag: result.group_tag,
                old_package: &result.old_package,
                new_package: &result.new_package,
                new_uasset_path: &result.new_uasset_path,
                old_ubulk_path: &result.old_ubulk_path,
                new_ubulk_path: &result.new_ubulk_path,
                is_mod: result.is_mod,
            };
            if let Err(error) = apply_container_rename_source_state(
                source,
                &result.old_key,
                &result.entry,
                &request,
                &folder_seeds,
            ) {
                self.model.error(error);
                self.note_ledger_error(ledger_error.as_deref());
                return;
            }
            remake_reader(source);
            let stored = version_of(source, &result.entry);
            let arrived = renamed(source, &result.entry, TagVersion::Missing, stored.clone());
            (stored, left.into_iter().chain([arrived]).collect::<Vec<_>>())
        };

        // What the tag refers to, under its new key. The source state moved the
        // indexed row already; a loaded document is used instead when there is
        // one, since its edits may be what was just written. Sent through the
        // kit, both halves, so a reference build running now hears of the move.
        let references = self.model.kits[kit_index]
            .parsed_tags
            .get(&result.old_key)
            .map(|document| {
                let mut refs = Vec::new();
                refs.extend(crate::core::source::TagDependencies::of_tag(document.tag().root()));
                refs
            })
            .or_else(|| {
                self.model.kits[kit_index]
                    .source
                    .as_ref()
                    .and_then(|source| source.reverse_dependencies.as_ref())
                    .filter(|index| index.contains_tag(&new_key))
                    .map(|index| index.dependencies_of(&new_key).to_vec())
            });
        self.model.kits[kit_index].set_tag_references(&result.old_key, None);
        if let Some(references) = references {
            self.model.kits[kit_index].set_tag_references(&new_key, Some(references));
        }
        let KitMut { kit, view } = self.kit_and_view(kit_index);
        let in_flight = rekey_tag_in_kit(kit, view, &result.old_key, &new_key);
        settle_carried_edits(kit, &new_key, result.carried_stamp, stored);
        self.queue_changes(stamp.kit, changes);
        if let Some(reload) = in_flight {
            self.reread_rekeyed_tag(kit_index, &new_key, reload, ctx);
        }
        self.refresh_favorite_entries_for(kit_index);
        let browser = &mut self.views[self.model.kits[kit_index].id].browser;
        for view in browser.views_mut() {
            if view.reveal_target.as_ref().is_some_and(|target| target.key == result.old_key) {
                view.reveal_target = None;
            }
        }

        self.model.set_status(match ledger_error {
            Some(error) => Status::error(format!(
                "Renamed {} → {} in {}, but the record could not be saved: {error}",
                result.old_display, result.entry.display_path, result.target_label
            )),
            None => Status::info(format!(
                "Renamed {} → {} in {}",
                result.old_display, result.entry.display_path, result.target_label
            )),
        });
        // A tag Baboon wrote is stashed under its new identity straight away,
        // as a duplicate is: a clean one is otherwise in no overlay, and Export
        // Mod, which lists only overlays, would leave it out.
        let now = ctx.input(|input| input.time);
        self.stash_renamed_authored_tag(kit_index, &mut result, now);
        self.refresh_open_mod_review(kit_index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A renamed container tag's display path is lowercase, as a mount gives
    /// it, while its package keeps the case typed.
    #[test]
    fn a_renamed_container_tags_display_path_is_lowercase() {
        let entry = TagEntry {
            key: "k".to_owned(),
            display_path: "objects\\old.biped".to_owned(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: Some("biped".into()),
            location: TagEntryLocation::Container { container: 0, rel_path: "x".to_owned() },
        };
        let destination = container_rename_destination(
            &entry,
            "Meteorite/Content/Tags/objects/old-biped.ubulk",
            "objects\\Marine_Copy",
        )
        .unwrap();
        assert_eq!(destination.display, "objects\\marine_copy.biped");
        assert!(destination.package.contains("Marine_Copy"), "{}", destination.package);
    }
    use crate::app::browser::KitBrowser;
    use crate::app::editor::shader::grid_forms::GridInputs;
    use crate::app::editor::{AppliedFindFilter, EditorCaches, PendingExpand};
    use crate::app::kits::{KitView, tag_tree_id};
    use crate::app::loose_fixture::LooseKit;
    use crate::app::model_preview::state::PreviewTab;
    use crate::app::mods::TagHistory;
    use crate::app::shell::session::LastSessionTag;
    use crate::app::shell::session::RestorePlan;

    // Moving a tag's identity without losing anything filed under it.
    //
    // `TagEntry::key` is what documents, tabs, previews, undo history and the
    // keyword sidecar are all addressed by, so a rename has to carry every one of
    // them. A map that gets missed does not crash — it strands that state under a
    // key nothing resolves any more, and from the outside the rename looks as
    // though it worked. These tests are the cheapest place to catch that.

    const OLD: &str = "ublock:pakchunk0:objects/vehicles/warthog";
    const NEW: &str = "ublock:pakchunk0:objects/vehicles/scorpion";
    /// A second tag in the same kit, which must come through untouched.
    const BYSTANDER: &str = "ublock:pakchunk0:objects/weapons/magnum";

    /// When the container cannot be read back after a rename landed, the
    /// ledger is moved to a predicted path; it must address the row the
    /// read-back path would have, so the tag does not read as shipped.
    #[test]
    fn a_landed_rename_predicts_the_path_the_ledger_files_it_under() {
        let (uasset, ubulk) = predicted_container_paths(
            "../../../Meteorite/Content/Tags/Objects/Warthog-vehicle.ubulk",
            "/Game/Tags/objects/warthog-vehicle",
            "/Game/Tags/objects/moved/scorpion-vehicle",
        )
        .expect("the old path ends with the old package");
        assert_eq!(uasset, "../../../Meteorite/Content/Tags/objects/moved/scorpion-vehicle.uasset");
        assert_eq!(ubulk, "../../../Meteorite/Content/Tags/objects/moved/scorpion-vehicle.ubulk");

        let mut ledger = CreatedTagLedger::default();
        let old = "../../../Meteorite/Content/Tags/Objects/Warthog-vehicle.ubulk";
        let utoc = "C:/Game/Paks/pakchunk240-Windows.utoc";
        ledger.record(CreatedTagRecord {
            utoc_path: PathBuf::from(utoc),
            chunk_label: "pakchunk240-Windows".to_owned(),
            package_path: "/Game/Tags/objects/warthog-vehicle".to_owned(),
            package_id: 1,
            uasset_path: String::new(),
            ubulk_path: old.to_owned(),
            display_path: "objects\\warthog.vehicle".to_owned(),
            group_tag: 0,
            source_display: String::new(),
            container_entry_count_before: 9,
            origin: CreatedTagOrigin::Authored,
            created_unix_secs: 1,
        });
        let moved = CreatedTagRecord {
            ubulk_path: ubulk,
            ..ledger.find(Path::new(utoc), old).unwrap().clone()
        };
        ledger.record_rename(old, moved);
        // The container's own spelling, as a reload would read it.
        let reread = "../../../Meteorite/Content/Tags/Objects/Moved/Scorpion-vehicle.ubulk";
        let row = ledger.find(Path::new(utoc), reread).expect("the row followed the tag");
        assert_eq!(row.origin, CreatedTagOrigin::Authored);
        assert!(ledger.find(Path::new(utoc), old).is_none());

        assert!(
            predicted_container_paths("Tags/other-vehicle.ubulk", "/Game/Tags/warthog-vehicle", "/Game/Tags/x-vehicle")
                .is_none(),
            "a path that does not end with the package predicts nothing"
        );
    }

    fn definition(group: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("definitions")
            .join("haloce_evolved")
            .join(format!("{group}.json"))
    }

    fn document() -> TagDocument {
        let tag = TagFile::new(definition("cinematic_scene")).expect("build a tag from the CE schema");
        TagDocument::modified(tag)
    }

    /// A kit and its view holding something for `OLD` in every map a rename has
    /// to carry, plus the same state for a bystander tag.
    fn kit_with_state() -> (Kit, KitView) {
        let mut kit = Kit::empty(KitId(1), TagNameIndex::default());
        let mut view = KitView::for_test(&kit);
        for key in [OLD, BYSTANDER] {
            kit.parsed_tags.insert(key.to_owned(), document());
            kit.restore.pending_history
                .insert(key.to_owned(), TagHistory::default());
            view.caches.bitmap_previews
                .insert(key.to_owned(), BitmapPreviewState::default());
            view.caches.model_previews
                .insert(key.to_owned(), PreviewTab::default());
            view.caches.grids.insert(
                key.to_owned(),
                GridInputs { forms: Arc::default(), reads: Default::default(), number: 1 },
            );
            view.caches.ce_sound_bindings.insert(
                key.to_owned(),
                std::sync::Arc::new(crate::core::source::ce_audio::CeSoundBinding::default()),
            );
            view.pending_expand.insert(key.to_owned(), PendingExpand { open: true, pane: "pane".to_owned() });
            view.find_filter_applied.insert(
                key.to_owned(),
                AppliedFindFilter {
                    signature: "shield".to_owned(),
                    filter: Default::default(),
                    captured_cells: None,
                    panes: Default::default(),
                },
            );
            kit.loading_tags.insert(key.to_owned());
            kit.keywords.add(key, "vehicle");
            kit.open_tabs.push(key.to_owned());
            kit.restore.pending_restore_tags.push(LastSessionTag {
                key: key.to_owned(),
                label: key.to_owned(),
                group_tag: 0,
                path: None,
            });
            view.edit_buffers
                .insert_clean(format!("{key}|name"), "typed".to_owned());
        }
        kit.selected_key = Some(OLD.to_owned());
        *view.tag_trees.home_tree_mut() = egui_tiles::Tree::new_tabs(
            tag_tree_id(kit.id, crate::app::shell::WindowId(0)),
            vec![OLD.to_owned(), BYSTANDER.to_owned()],
        );
        view.browser.modified_signature = Some(1);
        (kit, view)
    }

    /// Sorted, because `Tiles::iter` is not in tab order — what matters here is
    /// which keys the panes carry, not where they sit.
    fn panes(view: &KitView) -> Vec<String> {
        let mut keys: Vec<String> = view
            .tag_trees
            .home_tree()
            .unwrap()
            .tiles
            .iter()
            .filter_map(|(_, tile)| match tile {
                egui_tiles::Tile::Pane(key) => Some(key.clone()),
                _ => None,
            })
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn a_rekey_carries_every_map_the_old_key_addressed() {
        let (mut kit, mut view) = kit_with_state();
        let before = kit.generation;
        let in_flight = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);

        assert!(!kit.parsed_tags.contains_key(OLD));
        assert!(kit.parsed_tags.contains_key(NEW));
        assert!(kit.restore.pending_history.contains_key(NEW));
        assert!(view.caches.bitmap_previews.contains_key(NEW));
        assert!(view.caches.model_previews.contains_key(NEW));
        assert!(view.caches.grids.contains_key(NEW) && !view.caches.grids.contains_key(OLD));
        assert!(view.caches.ce_sound_bindings.contains_key(NEW));
        assert_eq!(view.pending_expand.get(NEW).map(|pending| pending.open), Some(true));
        assert_eq!(
            view.find_filter_applied
                .get(NEW)
                .map(|applied| applied.signature.as_str()),
            Some("shield")
        );
        // The read in flight is not carried (it lands under OLD and is
        // dropped, leaving NEW marked loading for good); the caller is told
        // to read NEW again, as a reload over the open document.
        assert!(!kit.loading_tags.contains(OLD) && !kit.loading_tags.contains(NEW));
        assert_eq!(in_flight, Some(true));
        assert_eq!(kit.keywords.keywords(NEW), ["vehicle".to_owned()]);
        assert!(kit.keywords.keywords(OLD).is_empty());
        assert_eq!(kit.selected_key.as_deref(), Some(NEW));
        assert_eq!(kit.open_tabs, vec![NEW.to_owned(), BYSTANDER.to_owned()]);
        assert_eq!(panes(&view), vec![NEW.to_owned(), BYSTANDER.to_owned()]);
        assert!(
            kit.restore.pending_restore_tags
                .iter()
                .any(|staged| staged.key == NEW)
        );

        // The generation is what makes any of it visible: the browser's filter
        // cache and the deletable-key set are keyed on it.
        assert_ne!(kit.generation, before);
    }

    /// A tag that left its old key takes what the kit knows of it along. A
    /// Save As leaves the original listed, and its references with it.
    #[test]
    fn a_tags_row_moves_only_when_nothing_is_listed_under_the_old_key() {
        let files = LooseKit::new("rekey-row", "halo3_mcc");
        files.write_mcc("objects\\a", "model", |_| {});
        let old = files.key("objects\\a.model");
        let new = file_entry_key(&files.path("objects\\b.model"));
        let (mut kit, mut view) = kit_with_state();
        let mut source = files.source();
        source.reverse_dependencies = Some(Arc::new(TagDependencies::default()));
        kit.source = Some(source);
        let refers_to = TagDependency { group_tag: u32::from_be_bytes(*b"mode"), rel_path: "objects\\a".to_owned() };
        kit.set_tag_references(&old, Some(vec![refers_to]));
        let known = |kit: &Kit, key: &str| {
            kit.source.as_ref().unwrap().reverse_dependencies.as_ref().unwrap().contains_tag(key)
        };

        let _ = rekey_tag_in_kit(&mut kit, &mut view, &old, &new);
        assert!(known(&kit, &old) && !known(&kit, &new), "the original keeps its own");

        let source = kit.source.as_mut().unwrap();
        source.entries.clear();
        source.all_entries = Vec::new().into();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, &old, &new);
        assert!(!known(&kit, &old) && known(&kit, &new), "the moved tag takes it along");
    }

    /// Rekeying several tags at once leaves the kit as rekeying each in turn
    /// does, but moves the generation once.
    #[test]
    fn a_batched_rekey_matches_one_rekey_per_tag() {
        const OTHER: &str = "ublock:pakchunk0:objects/weapons/pistol";
        let moves = [(OLD, NEW), (BYSTANDER, OTHER)];
        let (mut each, mut each_view) = kit_with_state();
        let each_in_flight: Vec<Option<bool>> = moves
            .iter()
            .map(|&(old, new)| rekey_tag_in_kit(&mut each, &mut each_view, old, new))
            .collect();
        let (mut batch, mut batch_view) = kit_with_state();
        let before = batch.generation;
        let batch_in_flight = rekey_tags_in_kit(&mut batch, &mut batch_view, &moves);

        assert_eq!(batch_in_flight, each_in_flight);
        assert_eq!(batch.generation, before.wrapping_add(1), "one generation for the lot");
        let sorted_keys = |kit: &Kit| {
            let mut keys: Vec<String> = kit.parsed_tags.keys().cloned().collect();
            keys.sort();
            keys
        };
        assert_eq!(sorted_keys(&batch), sorted_keys(&each));
        for key in [OLD, NEW, BYSTANDER, OTHER] {
            assert_eq!(batch.keywords.keywords(key), each.keywords.keywords(key), "{key}");
            assert_eq!(batch.loading_tags.contains(key), each.loading_tags.contains(key), "{key}");
        }
        assert_eq!(batch.selected_key, each.selected_key);
        assert_eq!(batch.open_tabs, each.open_tabs);
        assert_eq!(panes(&batch_view), panes(&each_view));
        let staged = |kit: &Kit| kit.restore.pending_restore_tags.iter().map(|tag| tag.key.clone()).collect::<Vec<_>>();
        assert_eq!(staged(&batch), staged(&each));
    }

    /// The document is carried, not rebuilt. A rename that re-registered the tag
    /// would produce a document that is equally present and has quietly lost the
    /// unsaved edits and the undo stack that made it worth keeping open.
    #[test]
    fn the_document_keeps_its_unsaved_state_across_the_rename() {
        let (mut kit, mut view) = kit_with_state();
        assert!(kit.parsed_tags[OLD].dirty.is_set());
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);
        assert!(
            kit.parsed_tags[NEW].dirty.is_set(),
            "the renamed tag is still unsaved"
        );
    }

    /// The edits a rename wrote are in the pak, so the document no longer
    /// holds anything unsaved.
    #[test]
    fn a_rename_that_carried_the_edits_leaves_the_document_saved() {
        let (mut kit, mut view) = kit_with_state();
        let carried = kit.parsed_tags[OLD].content_stamp();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);
        settle_carried_edits(&mut kit, NEW, Some(carried), TagVersion::Missing);
        assert!(!kit.parsed_tags[NEW].dirty.is_set());
    }

    /// An edit made while the write ran is not in the pak, so it stays unsaved.
    #[test]
    fn an_edit_made_during_the_rename_stays_unsaved() {
        let (mut kit, mut view) = kit_with_state();
        let carried = kit.parsed_tags[OLD].content_stamp();
        kit.parsed_tags.get_mut(OLD).unwrap().test_touch();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);
        settle_carried_edits(&mut kit, NEW, Some(carried), TagVersion::Missing);
        assert!(kit.parsed_tags[NEW].dirty.is_set());
    }

    /// A rename that carried no edits leaves a dirty document as it was.
    #[test]
    fn a_rename_without_edits_does_not_mark_a_document_saved() {
        let (mut kit, mut view) = kit_with_state();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);
        settle_carried_edits(&mut kit, NEW, None, TagVersion::Missing);
        assert!(kit.parsed_tags[NEW].dirty.is_set());
    }

    /// Held documents follow the rename both ways, as held and as holder, and
    /// so does the old key's disk notice: a model's Material Editor keeps its
    /// shaders, and a missing file's banner stays on the renamed tab.
    #[test]
    fn a_rekey_carries_held_documents_and_disk_notices() {
        let (mut kit, mut view) = kit_with_state();
        kit.held_documents.insert(OLD.to_owned(), [BYSTANDER.to_owned()].into_iter().collect());
        kit.held_documents.insert(BYSTANDER.to_owned(), [OLD.to_owned()].into_iter().collect());
        kit.disk.notices.insert(
            OLD.to_owned(),
            crate::app::documents::DiskNotice::Missing(entry_at("Objects/Copy-biped.ubulk")),
        );
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);

        assert!(!kit.held_documents.contains_key(OLD));
        assert_eq!(kit.held_documents[NEW].iter().collect::<Vec<_>>(), [BYSTANDER]);
        assert_eq!(kit.held_documents[BYSTANDER].iter().collect::<Vec<_>>(), [NEW]);
        assert!(!kit.disk.notices.contains_key(OLD));
        assert!(kit.disk.notices.contains_key(NEW));
    }

    #[test]
    fn nothing_belonging_to_another_tag_moves() {
        let (mut kit, mut view) = kit_with_state();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);

        assert!(kit.parsed_tags.contains_key(BYSTANDER));
        assert!(view.caches.bitmap_previews.contains_key(BYSTANDER));
        assert!(kit.loading_tags.contains(BYSTANDER));
        assert_eq!(kit.keywords.keywords(BYSTANDER), ["vehicle".to_owned()]);
        assert!(kit.open_tabs.contains(&BYSTANDER.to_owned()));
    }

    /// Renaming a tag to the path it already has is a no-op, not a self-move that
    /// removes the key and then puts it back.
    #[test]
    fn rekeying_a_tag_onto_itself_changes_nothing() {
        let (mut kit, mut view) = kit_with_state();
        let before = kit.generation;
        assert_eq!(rekey_tag_in_kit(&mut kit, &mut view, OLD, OLD), None);
        assert!(kit.parsed_tags.contains_key(OLD));
        assert_eq!(kit.selected_key.as_deref(), Some(OLD));
        assert_eq!(kit.generation, before);
    }

    /// Half-typed field values are dropped rather than carried, because replaying
    /// one over a document that has just changed identity is an edit nobody asked
    /// for. Stated as a test so the choice is deliberate and not a missed map.
    /// `EditDrafts` has no reader — `retain` visiting every entry is how a test
    /// sees what is in it without growing the type an accessor only tests use.
    fn draft_keys(view: &mut KitView) -> Vec<String> {
        let mut keys = Vec::new();
        view.edit_buffers.retain(|key, _| {
            keys.push(key.clone());
            true
        });
        keys
    }

    #[test]
    fn in_progress_drafts_are_discarded_rather_than_followed() {
        let (mut kit, mut view) = kit_with_state();
        let _ = rekey_tag_in_kit(&mut kit, &mut view, OLD, NEW);
        assert_eq!(
            draft_keys(&mut view),
            vec![format!("{BYSTANDER}|name")],
            "the renamed tag's draft is gone and the bystander is still mid-edit"
        );
    }

    /// Every field of `Kit` and of its `KitView` is either state a rename carries
    /// or state it does not reach. Destructured exhaustively, with no `..`, on
    /// purpose: adding a field to either breaks this test's compile, which is the
    /// only mechanism Rust offers to make that classification a decision rather
    /// than an oversight.
    #[test]
    fn every_field_of_a_kit_is_accounted_for() {
        let kit = Kit::empty(KitId(9), TagNameIndex::default());
        let view = KitView::for_test(&kit);
        let Kit {
            // Carried by `rekey_tag_in_kit`.
            parsed_tags: _,
            loading_tags: _,
            disk: _,
            tag_load_epoch: _,
            selected_key: _,
            // Follows `selected_key` at the next sync.
            current_pane: _,
            open_tabs: _,
            held_documents: _,
            keywords: _,

            // The tag's row moves with it, unless the old key is still listed.
            values: _,
            // Moved on by it, or told of the row.
            index_jobs: _,
            generation: _,

            // The source's own entries, tree and indices, which the rename moves
            // through `apply_container_rename_source_state` rather than here: it
            // runs against the mounted source and can fail on its own terms, while
            // this function is total.
            source: _,

            // Chimp is a separate surface over the same container, keyed by package
            // path rather than tag key, and a rename does not carry it. The two key
            // spaces do not convert into one another, and a Chimp document holds
            // the package as it was parsed, names included, so moving its key
            // would show the old package under the new path. The lease release
            // remounts Chimp over the rewritten container instead, and a Chimp tab
            // left on the old package path names a package that is no longer
            // there.
            chimp: _,

            // Re-derived by the caller once the source entries have moved, because
            // it needs the tag's new `display_path` and this function only has keys.
            active_favorite_entries: _,
            favorite_keys: _,
            active_favorite_folders: _,

            // Not addressed by a tag key at all.
            id: _,
            names: _,
            scanning_entries: _,
            requested_path: _,
            loading_label: _,
            profile: _,
            project: _,
            pending_container_folders: _,
            // Classified field by field below.
            restore: _,
            source_session: _,
        } = kit;
        let KitView {
            // Carried by `rekey_tag_in_kit`.
            tag_trees: _,
            pending_expand: _,
            find_filter_applied: _,

            // Dropped by it, deliberately.
            edit_buffers: _,
            // Measured again under the new key on its first draw.
            row_heights: _,

            // The Bitmap and Model Libraries: their search and the size of their
            // cards. Their pictures are kept by the store, by what each was
            // drawn from, so nothing here is filed under a tag key.
            bitmap_browser: _,
            model_browser: _,
            git_review: _,

            // Chimp's side of the surface switch and how it is browsed; see
            // `chimp` above.
            surface: _,
            chimp: _,

            // Not addressed by a tag key at all.
            navigation_hidden: _,
            blam: _,
            terminal: _,
            // Classified field by field below.
            browser: _,
            caches: _,
        } = view;
        let RestorePlan {
            // Carried by `rekey_tag_in_kit`.
            pending_history: _,
            pending_history_identity: _,
            pending_restore_tags: _,
            // Keyed by package path and not carried, for the reason given at
            // `chimp` above.
            pending_restore_chimp_packages: _,
            pending_restore_active_chimp_package: _,
            // Not addressed by a tag key at all; consumed once the source lands.
            pending_restore_folders: _,
            pending_restore_layout: _,
            pending_restore_windows: _,
            pending_restore_selected: _,
            pending_restore_bitmap_library: _,
            pending_restore_model_library: _,
            pending_launch_tags: _,
        } = RestorePlan::default();
        let KitBrowser {
            recent_entries: _,
            // Each window's view, checked below.
            views: _,
            // A window, not a tag key.
            home: _,
            // Holds the generation `rekey_tag_in_kit` moves, so it misses.
            modified_signature: _,
            modified_tags: _,
            deletable_keys: _,
            deletable_keys_generation: _,
            deletable_provenance: _,
            folder_browsers: _,
        } = KitBrowser::default();
        let crate::app::browser::BrowserView {
            // Carried by `rekey_tag_in_kit` in every window's view, including
            // each folder browser.
            selected_tag: _,
            // Rebuilt from the generation the moment it moves.
            filter_cache: _,
            // A view preference, not addressed by a tag key.
            search_scope: _,
            // A renamed current tag is followed to its new row.
            followed_item: _,
            // Not addressed by a tag key at all.
            mode: _,
            sort: _,
            filter: _,
            // Keywords, not tag keys.
            keyword_terms: _,
            search_folders: _,
            collapse_all: _,
            // A reveal waiting on the old key is dropped, in every window's
            // view, by the rename's finish (`reveal_target` cleared when it
            // names `old_key`).
            reveal_target: _,
        } = crate::app::browser::BrowserView::default();
        let EditorCaches {
            // Document identities survive key changes.
            layout_checks: _,
            // Carried by `rekey_tag_in_kit`.
            bitmap_previews: _,
            model_previews: _,
            objectives: _,
            shader_models: _,
            grids: _,
            ce_sound_bindings: _,
            // Made again under the new key the next time one is opened.
            menus: _,
        } = EditorCaches::default();
    }

    // Who may rename a tag inside the pak that holds it.
    //
    // Only tags Baboon authored, and the reason is a measurement rather than a
    // policy: a container redirect does not forward references. Renaming the
    // assault rifle removes it from the game, and renaming it with a redirect
    // verified present in the container removes it just the same. So a rename
    // relocates a tag only when nothing points at it — which for a tag Baboon
    // created is true by construction, because it did not exist when the game was
    // built.

    const UTOC: &str = "C:/Game/Paks/pakchunk240-Windows.utoc";
    const REL: &str = "Meteorite/Content/Tags/objects/copy-biped.ubulk";

    /// A rename whose workspace closed while the pak was rewritten still moves
    /// its ledger row: the tag is at its new path in the pak, and the ledger is
    /// app-wide. Left at the old path, the moved tag read as shipped from then
    /// on and could no longer be renamed or deleted.
    #[test]
    fn a_rename_that_lands_after_its_workspace_closed_still_moves_its_ledger_row() {
        const NEW: &str = "Meteorite/Content/Tags/objects/moved-biped.ubulk";
        let dir = crate::core::test_kits::unique_temp_dir("rename-ledger");
        let utoc = dir.join("mod.utoc");
        blam_tags::iostore::container::writer::write_package_mod_container(&[], &utoc).expect("an empty container");
        let archive = Arc::new(blam_tags::iostore::IoStoreArchive::open(&utoc).expect("it opens"));

        let mut app = crate::app::loose_fixture::app();
        app.tag_ops.created_tags = CreatedTagLedger::default();
        app.tag_ops.created_tags.record(record(CreatedTagOrigin::Authored));
        let mut moved = record(CreatedTagOrigin::Authored);
        moved.ubulk_path = NEW.to_owned();
        let lease = app
            .acquire_container_write_lease(Path::new(UTOC), crate::app::mods::container_write::ContainerWriteMode::AppendInPlace)
            .expect("a lease");
        let lease = app.park_container_write_lease(lease);
        // A kit id nothing holds: the workspace has closed.
        let stamp = KitStamp { kit: KitId(u64::MAX), generation: 0 };
        let result = ContainerRenameResult {
            old_key: entry_at(REL).key,
            target_container: 0,
            target_utoc: PathBuf::from(UTOC),
            archive,
            entry: entry_at(NEW),
            group_tag: 0x6269_7064,
            old_package: "/Game/Tags/objects/copy-biped".to_owned(),
            new_package: "/Game/Tags/objects/moved-biped".to_owned(),
            new_uasset_path: "Meteorite/Content/Tags/objects/moved-biped.uasset".to_owned(),
            old_ubulk_path: REL.to_owned(),
            new_ubulk_path: NEW.to_owned(),
            old_display: "objects\\copy.biped".to_owned(),
            target_label: "pakchunk240-Windows".to_owned(),
            is_mod: false,
            backup: DuplicateBackupPaths { utoc: dir.join("backup.utoc"), manifest: dir.join("backup.json") },
            record: moved,
            carried_stamp: None,
            stash: None,
        };
        app.handle_container_rename_finished(stamp, lease, Ok(Box::new(result)), &crate::app::loose_fixture::ctx());

        let ledger = &app.tag_ops.created_tags;
        assert!(ledger.find(Path::new(UTOC), NEW).is_some(), "the row did not follow the tag");
        assert!(ledger.find(Path::new(UTOC), REL).is_none(), "the old row names a path nothing is at");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A failure after the write landed is reported as a rename that happened
    /// and needs a reload, and its lease is released rather than left parked.
    #[test]
    fn a_failure_after_the_write_landed_says_the_tag_was_renamed() {
        let mut app = crate::app::loose_fixture::app();
        let lease = app
            .acquire_container_write_lease(Path::new(UTOC), crate::app::mods::container_write::ContainerWriteMode::AppendInPlace)
            .expect("a lease");
        let lease = app.park_container_write_lease(lease);
        let stamp = KitStamp { kit: app.model.active_kit_id(), generation: 0 };
        app.handle_container_rename_finished(
            stamp,
            lease,
            Err(Box::new(ContainerRenameFailure::after_write("Renamed a in b, but reopening failed: gone."))),
            &crate::app::loose_fixture::ctx(),
        );
        assert!(app.mods.container_write_leases.is_empty());
        let notice = app.dialogs.get::<OperationNotice>().expect("a notice");
        assert_eq!(notice.title, "Renamed — reload the source");
        assert!(notice.message.contains("Reload the source"));
        // The rename landed, so the notice must not say the container is unchanged.
        assert_eq!(notice.failure_note, None);
    }

    fn entry_at(rel_path: &str) -> TagEntry {
        TagEntry {
            key: format!("ublock:pakchunk240-Windows:{rel_path}"),
            display_path: "objects\\copy.biped".to_owned(),
            group_tag: 0x6269_7064,
            group_name: Some("biped".into()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: rel_path.to_owned(),
            },
        }
    }

    fn record(origin: CreatedTagOrigin) -> CreatedTagRecord {
        CreatedTagRecord {
            utoc_path: PathBuf::from(UTOC),
            chunk_label: "pakchunk240-Windows".to_owned(),
            package_path: "/Game/Tags/objects/copy-biped".to_owned(),
            package_id: 7,
            uasset_path: "Meteorite/Content/Tags/objects/copy-biped.uasset".to_owned(),
            ubulk_path: REL.to_owned(),
            display_path: "objects\\copy.biped".to_owned(),
            group_tag: 0x6269_7064,
            source_display: "objects\\original.biped".to_owned(),
            container_entry_count_before: 4096,
            origin,
            created_unix_secs: 1,
        }
    }

    /// A `MountedContainer` needs a real archive, which a unit test has no way to
    /// build — so the container list is empty and the tests that need one assert on
    /// the refusal that produces. Everything the tier decision actually turns on is
    /// reachable without it.
    fn no_containers() -> Vec<crate::core::source::MountedContainer> {
        Vec::new()
    }

    #[test]
    fn a_tag_that_is_not_in_a_pak_is_refused_with_a_reason_that_names_the_alternative() {
        let ledger = CreatedTagLedger::default();
        let new_container = TagEntry {
            key: "new:1".to_owned(),
            display_path: "objects\\fresh.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/template-biped.uasset".to_owned(),
                },
                package: "/Game/Tags/objects/fresh-biped".to_owned(),
                group_tag: 0,
            },
        };
        let loose = TagEntry {
            key: "file:1".to_owned(),
            display_path: "objects\\loose.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from("C:/kit/tags/objects/loose.biped")),
        };
        let monolithic = TagEntry {
            key: r"cache:bipd:objects\cached".to_owned(),
            display_path: "objects\\cached.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::Monolithic {
                name: "objects\\cached".to_owned(),
                group_tag: 0,
            },
        };

        let unsaved = container_rename_eligibility(&new_container, &no_containers(), &ledger)
            .expect_err("an unsaved tag has no pak to rename inside");
        assert!(unsaved.contains("not in a pak yet"), "{unsaved}");
        assert!(
            container_rename_eligibility(&loose, &no_containers(), &ledger).is_err(),
            "a loose tag is renamed on disk"
        );
        assert!(container_rename_eligibility(&monolithic, &no_containers(), &ledger).is_err());
    }

    #[test]
    fn a_tag_whose_container_is_gone_is_refused_before_anything_is_decided() {
        let mut ledger = CreatedTagLedger::default();
        ledger.record(record(CreatedTagOrigin::Authored));
        let error = container_rename_eligibility(&entry_at(REL), &no_containers(), &ledger)
            .expect_err("the container is not mounted");
        assert!(error.contains("no longer mounted"), "{error}");
    }

    /// A row saying the tag came from a shipped one must not qualify it. Renaming
    /// twice would otherwise launder a shipped tag into one that renames freely,
    /// which is the same hole `CreatedTagOrigin` exists to close on the delete side
    /// — and here the consequence is a reference that silently stops resolving.
    #[test]
    fn a_renamed_shipped_tag_does_not_become_an_authored_one() {
        let mut ledger = CreatedTagLedger::default();
        ledger.record(record(CreatedTagOrigin::RenamedFromShipped));
        assert_eq!(rename_verdict(&ledger, Path::new(UTOC), REL), None, "only an Authored row may be renamed in place");
        // Nor a tag the ledger has no row for.
        assert_eq!(rename_verdict(&CreatedTagLedger::default(), Path::new(UTOC), REL), None);
    }

    /// The line handed to the writer comes from the ledger row, not from anything
    /// derived at the call site — the writer re-checks it, and a number invented
    /// here would either refuse a valid rename or authorise an invalid one.
    #[test]
    fn the_provenance_line_is_the_one_the_ledger_recorded() {
        let mut ledger = CreatedTagLedger::default();
        ledger.record(record(CreatedTagOrigin::Authored));
        assert_eq!(
            rename_verdict(&ledger, Path::new(UTOC), REL),
            Some(AuthoredRename { minimum_appended_index: 4096 })
        );
    }

    // Moving a renamed tag through the mounted source without reloading it.
    //
    // Three indices, an entry list, two trees and a reference graph all describe
    // where a container tag lives. A reload would rebuild all of them, and is what
    // the code deliberately avoids — so each one has to be moved by hand, and the
    // order of two of those moves matters.

    const GROUP: u32 = 0x6269_7064; // 'bipd'
    const OLD_UBULK: &str = "Meteorite/Content/Tags/objects/vehicles/warthog-vehicle.ubulk";
    const NEW_UBULK: &str = "Meteorite/Content/Tags/objects/vehicles/scorpion-vehicle.ubulk";
    const OLD_UASSET: &str = "Meteorite/Content/Tags/objects/vehicles/warthog-vehicle.uasset";
    const NEW_UASSET: &str = "Meteorite/Content/Tags/objects/vehicles/scorpion-vehicle.uasset";
    const OLD_PACKAGE: &str = "/Game/Tags/objects/vehicles/warthog-vehicle";
    const NEW_PACKAGE: &str = "/Game/Tags/objects/vehicles/scorpion-vehicle";
    const OLD_KEY: &str = "ublock:pakchunk0:objects/vehicles/warthog";
    const NEW_KEY: &str = "ublock:pakchunk0:objects/vehicles/scorpion";

    fn entry(key: &str, logical: &str, rel_path: &str) -> TagEntry {
        TagEntry {
            key: key.to_owned(),
            display_path: format!("{logical}.vehicle"),
            group_tag: GROUP,
            group_name: Some("vehicle".into()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: rel_path.to_owned(),
            },
        }
    }

    /// A mounted container source holding one tag, indexed exactly as the mount
    /// would have indexed it.
    fn source_with_one_tag() -> LoadedSourceData {
        let mut index = crate::core::source::ContainerTagIndex::default();
        index.insert(
            crate::core::source::container_ref_key(GROUP, "objects\\vehicles\\warthog"),
            0,
            OLD_UBULK.to_owned(),
        );
        let mut packages = crate::core::source::ContainerPackageIndex::default();
        packages.insert(OLD_PACKAGE.to_ascii_lowercase(), 0, OLD_UASSET.to_owned());
        let mut shipped = crate::core::source::ShippedTagIndex::default();
        shipped.insert(OLD_UBULK, 0);

        let entries = vec![
            entry(OLD_KEY, "objects\\vehicles\\warthog", OLD_UBULK),
            // A neighbour, so the sorted re-insert has something to sort against.
            entry(
                "ublock:pakchunk0:objects/vehicles/mongoose",
                "objects\\vehicles\\mongoose",
                "Meteorite/Content/Tags/objects/vehicles/mongoose-vehicle.ubulk",
            ),
        ];
        LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            game: Some(GameId::CampaignEvolved),
            entries: entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::IoStoreContainerSet {
                    root: PathBuf::from("D:/Paks"),
                    containers: Vec::new(),
                    index: Arc::new(index),
                    packages: Arc::new(packages),
                    shipped: Arc::new(shipped),
                },
                Vec::new(),
            )
        }
    }

    fn move_request() -> ContainerRenameMove<'static> {
        ContainerRenameMove {
            container: 0,
            group_tag: GROUP,
            old_package: OLD_PACKAGE,
            new_package: NEW_PACKAGE,
            new_uasset_path: NEW_UASSET,
            old_ubulk_path: OLD_UBULK,
            new_ubulk_path: NEW_UBULK,
            is_mod: false,
        }
    }

    fn indices(
        source: &LoadedSourceData,
    ) -> (
        &crate::core::source::ContainerTagIndex,
        &crate::core::source::ContainerPackageIndex,
        &crate::core::source::ShippedTagIndex,
    ) {
        let TagSource::IoStoreContainerSet {
            index,
            packages,
            shipped,
            ..
        } = &source.source
        else {
            panic!("the fixture is a container source");
        };
        (index, packages, shipped)
    }

    fn apply(source: &mut LoadedSourceData) {
        apply_container_rename_source_state(
            source,
            OLD_KEY,
            &entry(NEW_KEY, "objects\\vehicles\\scorpion", NEW_UBULK),
            &move_request(),
            &[],
        )
        .expect("the fixture is a container source");
    }

    #[test]
    fn the_tag_leaves_its_old_path_and_arrives_at_the_new_one() {
        let mut source = source_with_one_tag();
        apply(&mut source);

        let (index, packages, shipped) = indices(&source);
        assert_eq!(
            index.lookup(GROUP, "objects\\vehicles\\scorpion"),
            Some((0, NEW_UBULK))
        );
        assert_eq!(index.lookup(GROUP, "objects\\vehicles\\warthog"), None);
        assert_eq!(packages.lookup(NEW_PACKAGE), Some((0, NEW_UASSET)));
        assert_eq!(packages.lookup(OLD_PACKAGE), None);
        assert_eq!(shipped.container_for(NEW_UBULK), Some(0));
        assert_eq!(shipped.container_for(OLD_UBULK), None);

        assert!(source.entries.iter().all(|entry| entry.key != OLD_KEY));
        assert!(source.entries.iter().any(|entry| entry.key == NEW_KEY));
    }

    /// A destination row the container already had for the new package (left
    /// over from an earlier use of the name) is replaced by the rename's own,
    /// not kept: the package index replaces a container's row on insert.
    #[test]
    fn the_package_index_is_not_left_pointing_at_the_retired_path() {
        let mut source = source_with_one_tag();
        // Seed the destination as though it had been in use before.
        {
            let TagSource::IoStoreContainerSet { packages, .. } = &mut source.source else {
                unreachable!()
            };
            Arc::make_mut(packages).insert(NEW_PACKAGE.to_ascii_lowercase(), 0, OLD_UASSET.to_owned());
        }
        apply(&mut source);
        let (_, packages, _) = indices(&source);
        assert_eq!(
            packages.lookup(NEW_PACKAGE),
            Some((0, NEW_UASSET)),
            "the stale row was replaced, not kept"
        );
    }

    /// The browser draws a folder in entry-vector order, so an entry pushed onto
    /// the end lands at the bottom of its folder rather than where the user will
    /// look for it.
    #[test]
    fn the_renamed_entry_is_filed_in_order_rather_than_appended() {
        let mut source = source_with_one_tag();
        apply(&mut source);
        let paths: Vec<&str> = source
            .entries
            .iter()
            .map(|entry| entry.display_path.as_str())
            .collect();
        assert_eq!(
            paths,
            vec![
                "objects\\vehicles\\mongoose.vehicle",
                "objects\\vehicles\\scorpion.vehicle"
            ]
        );
    }

    /// A container's reference index is built only on request, so a rename
    /// moves the renamed tag's row to its new key rather than dropping the
    /// whole index.
    #[test]
    fn the_reference_graph_moves_the_renamed_tags_row_to_its_new_key() {
        let mut source = source_with_one_tag();
        let mut index = crate::core::source::TagDependencies::default();
        let target = crate::core::source::TagDependency {
            group_tag: u32::from_be_bytes(*b"bitm"),
            rel_path: "objects\\vehicles\\warthog\\bitmaps\\hull".to_owned(),
        };
        index.set_tag_dependencies(OLD_KEY.to_owned(), [target.clone()]);
        source.reverse_dependencies = Some(std::sync::Arc::new(index));
        apply(&mut source);
        let index = source.reverse_dependencies.as_ref().expect("the index is kept");
        assert!(!index.contains_tag(OLD_KEY));
        assert_eq!(index.dependencies_of(NEW_KEY).to_vec(), std::slice::from_ref(&target));
        assert_eq!(
            index.dependents_for(target.group_tag, &target.rel_path).to_vec(),
            [NEW_KEY.to_owned()]
        );
    }

    /// A mod's paths are not the game's, so the shipped index — which answers "what
    /// does the game itself carry here?" — must not learn a mod's rename as though
    /// it were shipped content.
    #[test]
    fn renaming_inside_a_mod_leaves_the_shipped_index_alone() {
        let mut source = source_with_one_tag();
        let mut request = move_request();
        request.is_mod = true;
        apply_container_rename_source_state(
            &mut source,
            OLD_KEY,
            &entry(NEW_KEY, "objects\\vehicles\\scorpion", NEW_UBULK),
            &request,
            &[],
        )
        .expect("a container source");

        let (_, _, shipped) = indices(&source);
        assert_eq!(
            shipped.container_for(OLD_UBULK),
            Some(0),
            "the game still ships the tag at its own path"
        );
        assert_eq!(shipped.container_for(NEW_UBULK), None);
    }
}
