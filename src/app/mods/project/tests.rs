use crate::core::format::TagNameIndexExt as _;
use super::open_save::stashed_document;
use super::*;

/// The identity built from a group and display path is the one an entry
/// is filed under, so a deleted tag's overlay can be found without its
/// entry.
#[test]
fn a_project_identity_from_group_and_path_matches_the_entrys() {
    let entry = TagEntry {
        key: "ublock:pakchunk240-Windows:Tags/objects/copy-biped.ubulk".to_owned(),
        display_path: r"objects\copy.biped".to_owned(),
        group_tag: u32::from_be_bytes(*b"bipd"),
        group_name: Some("biped".into()),
        location: TagEntryLocation::Container { container: 0, rel_path: "Tags/objects/copy-biped.ubulk".to_owned() },
    };
    let (identity, ..) = campaign_entry_project_parts(&entry).unwrap();
    assert_eq!(campaign_project_identity(entry.group_tag, &entry.display_path), identity);
}

#[test]
fn forgetting_the_stash_forgets_new_tags_still_waiting_to_be_placed() {
    let mut app = Baboon::for_test();
    let mut project = ActiveCampaignProject::fresh(PathBuf::from("recovery.baboon"), 0.0);
    project.pending_new_overlays.push(CampaignProjectOverlay {
        identity: "tag:new".to_owned(),
        group_tag: u32::from_be_bytes(*b"bitm"),
        logical_path: "objects/new".to_owned(),
        kind: CampaignProjectTagKind::New,
        package: None,
        bytes: Arc::new(Vec::new()),
        digest: [0; 32],
        copied_from: None,
    });
    app.model.kits[0].project.active = Some(project);
    assert_eq!(app.forget_all_campaign_overlays(0), 1);
    assert!(app.model.kits[0].project.active.as_ref().unwrap().pending_new_overlays.is_empty());
}

#[test]
fn a_damaged_optional_table_is_an_error_not_an_empty_one() {
    let connection = Connection::open_in_memory().unwrap();
    assert!(read_project_folders(&connection).unwrap().is_empty(), "absent reads as none");
    assert!(read_overlay_origins(&connection).unwrap().is_empty());
    // Present but not what a project writes: a column missing.
    connection
        .execute_batch("CREATE TABLE overlay_origins (identity TEXT); CREATE TABLE folders (other TEXT);")
        .unwrap();
    assert!(read_overlay_origins(&connection).is_err());
    assert!(read_project_folders(&connection).is_err());
}

#[test]
fn a_project_beside_a_mod_is_saved_as_its_sidecar() {
    let dir = crate::core::test_kits::unique_temp_path("sidecar-scope");
    fs::create_dir_all(&dir).unwrap();
    let sidecar = dir.join("mod_P.baboon");
    assert_eq!(project_scope_for(&sidecar), ProjectScope::Session);
    fs::write(dir.join("mod_P.utoc"), b"").unwrap();
    assert_eq!(project_scope_for(&sidecar), ProjectScope::ModSidecar);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_project_name_with_a_dot_still_gets_its_extension() {
    assert_eq!(with_baboon_extension(PathBuf::from("/p/v1.2")), PathBuf::from("/p/v1.2.baboon"));
    assert_eq!(with_baboon_extension(PathBuf::from("/p/a")), PathBuf::from("/p/a.baboon"));
    assert_eq!(with_baboon_extension(PathBuf::from("/p/a.Baboon")), PathBuf::from("/p/a.Baboon"));
}

#[test]
fn a_stored_group_tag_out_of_range_is_refused_rather_than_wrapped() {
    assert_eq!(stored_group_tag(0x6269_746D, "a"), Ok(0x6269_746D));
    assert!(stored_group_tag(-1, "a").is_err());
    assert!(stored_group_tag(i64::from(u32::MAX) + 1, "a").is_err());
}
use crate::app::documents::{PendingCloseAction, SaveChangesPrompt};
use crate::app::loose_fixture::*;
use crate::app::mods::{CampaignProjectSnapshot, CampaignProjectTagKind, campaign_entry_project_parts};
use crate::core::test_kits::{compat_json, compat_samples, unique_temp_dir};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

fn overlay(identity: &str, bytes: &[u8]) -> CampaignProjectOverlay {
    CampaignProjectOverlay {
        identity: identity.to_owned(),
        group_tag: 0x1234_5678,
        logical_path: identity.to_owned(),
        kind: CampaignProjectTagKind::Existing,
        package: None,
        digest: overlay_digest(bytes),
        bytes: Arc::new(bytes.to_vec()),
        copied_from: None,
    }
}

/// A tag Baboon wrote, stashed with exactly what its container serves,
/// opens clean; edited since, or with nothing to compare against, it opens
/// as the stashed edit it is.
#[test]
fn an_authored_tag_stashed_as_written_opens_clean() {
    let definition = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("definitions")
        .join("haloce_evolved")
        .join("camera_track.json");
    let tag = || TagFile::new(&definition).expect("a CE tag");
    let bytes = tag().write_to_bytes().expect("it serializes");
    let mut authored = overlay("0:objects\\copy", &bytes);
    authored.kind = CampaignProjectTagKind::New;

    assert!(!stashed_document(tag(), &authored, Some(&bytes)).dirty.is_set());
    assert!(stashed_document(tag(), &authored, Some(b"other")).dirty.is_set());
    assert!(stashed_document(tag(), &authored, None).dirty.is_set());
    // A stashed edit of a shipped tag is an edit, whatever the container
    // holds.
    let existing = overlay("0:objects\\shipped", &bytes);
    assert!(stashed_document(tag(), &existing, Some(&bytes)).dirty.is_set());
}

fn history_of(sizes: &[usize]) -> TagHistory {
    TagHistory {
        undo: sizes
            .iter()
            .enumerate()
            .map(|(index, size)| HistoryStep {
                id: index as u64 + 1,
                label: format!("edit {index}"),
                bytes: Arc::new(vec![0; *size]),
            })
            .collect(),
        redo: Vec::new(),
        revision: 1,
    }
}

#[test]
fn history_is_trimmed_to_the_newest_steps() {
    let mut history = BTreeMap::from([("a".to_owned(), history_of(&[1; 20]))]);

    trim_history_for_disk(&mut history, 16, 1024);

    let kept: Vec<&str> = history["a"]
        .undo
        .iter()
        .map(|step| step.label.as_str())
        .collect();
    assert_eq!(kept.len(), 16);
    assert_eq!(
        kept.first().copied(),
        Some("edit 4"),
        "the oldest four steps are the ones dropped"
    );
    assert_eq!(kept.last().copied(), Some("edit 19"));
}

#[test]
fn a_reloaded_journal_with_the_same_counts_still_changes_the_history_digest() {
    let mut before = snapshot_of(Vec::new());
    before.history.insert("a".to_owned(), history_of(&[1, 1]));
    let mut after = before.clone();
    if let Some(entry) = after.history.get_mut("a") {
        entry.undo[1].id = 99;
    }
    assert_ne!(before.history_digest(), after.history_digest());
}

#[test]
fn a_recent_step_outlives_older_steps_of_another_tag() {
    let mut recent = history_of(&[400]);
    recent.undo[0].id = 100;
    let mut history = BTreeMap::from([
        ("a".to_owned(), history_of(&[400, 400, 400, 400])),
        ("b".to_owned(), recent),
    ]);

    trim_history_for_disk(&mut history, 16, 1200);

    assert_eq!(history["b"].undo.len(), 1, "the newest step of all is kept");
    assert_eq!(history["a"].undo.len(), 2);
    assert_eq!(history["a"].undo[0].label, "edit 2", "a lost its two oldest");
}

#[test]
fn the_byte_budget_is_shared_across_every_open_tag() {
    // The budget bounds the recovery file, so it cannot be per tag — ten
    // tags each holding "only" their own allowance is ten times the file.
    let mut history = BTreeMap::from([
        ("a".to_owned(), history_of(&[400, 400, 400])),
        ("b".to_owned(), history_of(&[400, 400, 400])),
    ]);

    trim_history_for_disk(&mut history, 16, 1000);

    let total: usize = history
        .values()
        .flat_map(|entry| entry.undo.iter().chain(entry.redo.iter()))
        .map(|step| step.bytes.len())
        .sum();
    assert!(total <= 1000, "kept {total} bytes against a 1000 budget");
    // What survives is the newest of each tag, not one tag's whole stack.
    for identity in ["a", "b"] {
        assert_eq!(
            history[identity]
                .undo
                .last()
                .map(|step| step.label.as_str()),
            Some("edit 2"),
            "{identity} kept its most recent step"
        );
    }
}

/// A save writes only the history steps it has not written before: an
/// unchanged history not at all, and a stack that moved only its new step.
/// Every step is a whole tag, and saves run twice a second while editing.
#[test]
fn a_save_writes_only_new_history_steps() {
    let path = temp_project("history-skip");
    let _path_cleanup = crate::core::test_kits::TempDirGuard::adopt(path.clone());
    let step = |id: u64, label: &str| HistoryStep {
        id,
        label: label.to_owned(),
        bytes: Arc::new(vec![id as u8; 3]),
    };
    let mut snapshot = snapshot_of(vec![overlay("a", b"one")]);
    snapshot.history = BTreeMap::from([(
        "a".to_owned(),
        TagHistory {
            undo: vec![step(1, "Edit color")],
            redo: Vec::new(),
            revision: 7,
        },
    )]);
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
    let saved = snapshot.digests();

    // Mark the row on disk, so a rewrite of it is detectable.
    let mark = || {
        let connection = Connection::open(&path).unwrap();
        connection
            .execute("UPDATE history_steps SET label = 'sentinel'", [])
            .unwrap();
    };
    mark();

    // The tag was edited again, but the journal did not move.
    let mut later = snapshot_of(vec![overlay("a", b"two")]);
    later.history = snapshot.history;
    save_campaign_project(&path, &later, Some(&saved), ProjectScope::Session).unwrap();
    let loaded = load_campaign_project(&path).unwrap();
    assert_eq!(loaded.history["a"].undo[0].label, "sentinel", "rewritten");
    assert_eq!(*loaded.overlays["a"].bytes, b"two".to_vec());

    // A new edit: the old step moves below it and is not written again.
    let mut moved = later.clone();
    let entry = moved.history.get_mut("a").unwrap();
    entry.undo.push(step(2, "Edit name"));
    entry.undo.push(step(5, "Edit size"));
    entry.revision = 8;
    save_campaign_project(&path, &moved, Some(&later.digests()), ProjectScope::Session)
        .unwrap();
    let loaded = load_campaign_project(&path).unwrap();
    let labels: Vec<&str> = loaded.history["a"]
        .undo
        .iter()
        .map(|step| step.label.as_str())
        .collect();
    assert_eq!(
        labels,
        ["sentinel", "Edit name", "Edit size"],
        "only the new steps are written"
    );

    // A new edit pushes the two oldest past the budget and one is then
    // undone: step 5 moves from the top to the bottom, beneath a new
    // step, and the file must read back in the snapshot's order.
    let mut shifted = moved.clone();
    let entry = shifted.history.get_mut("a").unwrap();
    entry.undo = vec![step(5, "Edit size"), step(7, "Edit scale")];
    entry.redo = vec![step(8, "Edit scale")];
    entry.revision = 9;
    save_campaign_project(
        &path,
        &shifted,
        Some(&moved.digests()),
        ProjectScope::Session,
    )
    .unwrap();
    let loaded = load_campaign_project(&path).unwrap();
    let ids = |steps: &[HistoryStep]| steps.iter().map(|step| step.id).collect::<Vec<_>>();
    assert_eq!(ids(&loaded.history["a"].undo), [5, 7]);
    assert_eq!(ids(&loaded.history["a"].redo), [8]);

}

/// A recovery file from before steps had ids keeps its history in the old
/// table. It still opens with its history, and the next save moves it
/// across rather than trusting a row map that does not describe it.
#[test]
fn history_in_the_old_table_is_read_and_moved_across() {
    let path = temp_project("history-legacy");
    let _path_cleanup = crate::core::test_kits::TempDirGuard::adopt(path.clone());
    let snapshot = snapshot_of(vec![overlay("a", b"one")]);
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                 identity TEXT NOT NULL, stack TEXT NOT NULL, position INTEGER NOT NULL,
                 label TEXT NOT NULL, bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, stack, position));
             INSERT INTO history VALUES ('a', 'undo', 0, 'Old edit', x'0102');",
        )
        .unwrap();
    drop(connection);

    let loaded = load_campaign_project(&path).unwrap();
    assert_eq!(loaded.history["a"].undo[0].label, "Old edit");
    // What the app believes is on disk after adopting the file.
    let adopted = loaded.digests();
    let mut next = loaded;
    next.history.get_mut("a").unwrap().revision += 1;
    save_campaign_project(&path, &next, Some(&adopted), ProjectScope::Session).unwrap();

    let connection = Connection::open(&path).unwrap();
    let legacy: i64 = connection
        .query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))
        .unwrap();
    assert_eq!(legacy, 0, "the old table is cleared");
    drop(connection);
    let reloaded = load_campaign_project(&path).unwrap();
    assert_eq!(
        reloaded.history["a"].undo[0].label, "Old edit",
        "and nothing lost"
    );
}

#[test]
fn a_tag_trimmed_to_nothing_leaves_no_row_behind() {
    let mut history = BTreeMap::from([("a".to_owned(), TagHistory::default())]);
    trim_history_for_disk(&mut history, 16, 1000);
    assert!(history.is_empty());
}

fn snapshot_of(overlays: Vec<CampaignProjectOverlay>) -> CampaignProjectSnapshot {
    CampaignProjectSnapshot {
        game: GameId::CampaignEvolved,
        source_path: PathBuf::from("Paks"),
        selected_identity: None,
        tabs: Vec::new(),
        overlays: overlays
            .into_iter()
            .map(|overlay| (overlay.identity.clone(), overlay))
            .collect(),
        history: BTreeMap::new(),
        folders: Default::default(),
    }
}

/// A save must rewrite only the overlays whose bytes changed. Stashing a
/// 105 MiB animation graph alongside a 4 MiB scenario meant every edit to
/// the scenario rewrote both.
#[test]
fn a_save_rewrites_only_the_overlays_whose_bytes_changed() {
    let path = crate::core::test_kits::unique_temp_path("project-diff").with_extension("baboon");
    let _path_cleanup = crate::core::test_kits::TempDirGuard::adopt(path.clone());
    let first = snapshot_of(vec![overlay("a", b"one"), overlay("b", b"two")]);
    save_campaign_project(&path, &first, None, ProjectScope::Session).unwrap();

    // "a" is unchanged, "b" is gone, "c" is new. The claim that "a" is
    // already on disk is honoured by digest, so passing different bytes
    // under its old digest proves the row really was skipped.
    let mut stale = overlay("a", b"REWRITTEN");
    stale.digest = overlay_digest(b"one");
    let second = snapshot_of(vec![stale, overlay("c", b"three")]);
    save_campaign_project(
        &path,
        &second,
        Some(&first.digests()),
        ProjectScope::Session,
    )
    .unwrap();

    let loaded = load_campaign_project(&path).unwrap();
    let mut identities: Vec<&String> = loaded.overlays.keys().collect();
    identities.sort();
    assert_eq!(identities, vec!["a", "c"], "b was dropped, c was added");
    assert_eq!(
        loaded.overlays["a"].bytes.as_slice(),
        b"one",
        "a's row was left alone"
    );
    assert_eq!(loaded.overlays["c"].bytes.as_slice(), b"three");
}

/// The fingerprint is what autosave compares to decide whether to write, so
/// it has to notice a changed overlay while never touching its bytes.
#[test]
fn the_fingerprint_follows_the_digest() {
    let before = snapshot_of(vec![overlay("a", b"one")]);
    let same = snapshot_of(vec![overlay("a", b"one")]);
    let changed = snapshot_of(vec![overlay("a", b"other")]);
    assert_eq!(before.fingerprint(), same.fingerprint());
    assert_ne!(before.fingerprint(), changed.fingerprint());
}

fn temp_project(name: &str) -> PathBuf {
    crate::core::test_kits::unique_temp_path(name).with_extension("baboon")
}

fn identities_in(path: &Path) -> Vec<String> {
    let mut identities: Vec<String> = load_campaign_project(path)
        .unwrap()
        .overlays
        .into_keys()
        .collect();
    identities.sort();
    identities
}

/// A `.baboon` the user opened is not what the workspace writes to. It was,
/// and so an exported mod's sidecar became a live file the moment it was
/// opened: autosave rewrote it, and declining to save at exit deleted the
/// stashed rows straight out of it — which is how an exported mod's project
/// came back empty two sessions later.
#[test]
fn an_opened_project_is_never_the_autosave_target() {
    let recovery = temp_project("recovery");
    let _recovery_cleanup = crate::core::test_kits::TempDirGuard::adopt(recovery.clone());
    let opened = temp_project("opened");
    let _opened_cleanup = crate::core::test_kits::TempDirGuard::adopt(opened.clone());
    let snapshot = snapshot_of(vec![overlay("a", b"one")]);
    let project =
        ActiveCampaignProject::imported(recovery.clone(), opened.clone(), &snapshot, 0.0);
    assert_eq!(project.recovery_path, recovery);
    assert_eq!(project.project_path, Some(opened.clone()));
    assert_eq!(
        project.label(),
        opened.file_name().unwrap().to_string_lossy(),
        "the workspace is labelled with the project the user opened"
    );
}

/// An imported project's overlays have never been in the recovery file, so
/// neither the digests nor the fingerprint may claim they have. Either one
/// would let the first autosave decide there was nothing to write — leaving
/// the workspace's live copy as whatever the last session left there.
#[test]
fn an_imported_project_replaces_a_stale_recovery_file() {
    let recovery = temp_project("stale-recovery");
    let _recovery_cleanup = crate::core::test_kits::TempDirGuard::adopt(recovery.clone());
    // What an earlier session of this workspace left behind.
    save_campaign_project(
        &recovery,
        &snapshot_of(vec![overlay("old", b"x")]),
        None,
        ProjectScope::Session,
    )
    .unwrap();

    let imported = snapshot_of(vec![overlay("new", b"y")]);
    let project = ActiveCampaignProject::imported(
        recovery.clone(),
        temp_project("opened"),
        &imported,
        0.0,
    );
    assert!(
        project.saved_digests.is_none(),
        "nothing is known about the recovery file, so it must be replaced whole"
    );
    assert_ne!(
        project.last_saved_fingerprint,
        imported.fingerprint(),
        "the recovery file does not hold these bytes yet, so a write is due"
    );
    // Exactly what `checkpoint_campaign_project` then does with them.
    save_campaign_project(
        &recovery,
        &imported,
        project.saved_digests.as_ref(),
        ProjectScope::Session,
    )
    .unwrap();
    assert_eq!(
        identities_in(&recovery),
        vec!["new"],
        "the stale row was replaced, not merged into"
    );
}

fn autosave_of(project: &ActiveCampaignProject, revision: u64) -> CampaignProjectWrite {
    let snapshot = snapshot_of(vec![overlay("a", b"one")]);
    CampaignProjectWrite {
        revision,
        path: project.recovery_path.clone(),
        fingerprint: snapshot.fingerprint(),
        snapshot,
        on_disk: None,
        write_lock: project.write_lock.clone(),
        latest_write_revision: project.latest_write_revision.clone(),
    }
}

/// An autosave that panicked sent nothing, so its save stayed in flight and
/// every later autosave was skipped for the session.
#[test]
fn an_autosave_that_panics_is_no_longer_in_flight() {
    let mut app = Baboon::for_test();
    let recovery = temp_project("panicking-autosave");
    let _recovery_cleanup = crate::core::test_kits::TempDirGuard::adopt(recovery.clone());
    let mut project = ActiveCampaignProject::adopted(recovery, &snapshot_of(Vec::new()), 0.0);
    project.save_in_flight = Some(3);
    project.latest_write_revision.store(3, Ordering::SeqCst);
    let write = autosave_of(&project, 3);
    app.model.kits[0].project.active = Some(project);

    let ctx = egui::Context::default();
    crate::app::shell::with_panicking_workers(|| {
        write_campaign_project_in_background(&app.tx, &ctx, write)
    });
    assert!(
        crate::app::shell::apply_next_worker_message(&mut app),
        "the autosave answered"
    );
    let project = app.model.kits[0].project.active.as_ref().unwrap();
    assert_eq!(project.save_in_flight, None);
    assert!(app.model.status.text().contains("crashed"), "{}", app.model.status);
}

/// The writer lock guards only the order of writes. A writer that panicked
/// while holding it poisoned it, and every later checkpoint then failed.
#[test]
fn a_poisoned_writer_lock_does_not_stop_later_saves() {
    let recovery = temp_project("poisoned-lock");
    let _recovery_cleanup = crate::core::test_kits::TempDirGuard::adopt(recovery.clone());
    let project = ActiveCampaignProject::adopted(recovery.clone(), &snapshot_of(Vec::new()), 0.0);
    project.latest_write_revision.store(1, Ordering::SeqCst);
    let lock = project.write_lock.clone();
    let _ = std::thread::spawn(move || {
        let _guard = lock.lock().unwrap();
        panic!("a writer fell over while holding the lock");
    })
    .join();
    assert!(project.write_lock.is_poisoned());

    let (tx, rx) = std::sync::mpsc::channel();
    write_campaign_project_in_background(&tx, &egui::Context::default(), autosave_of(&project, 1));
    let Ok(WorkerMessage::CampaignProjectSaved { result, .. }) =
        rx.recv_timeout(std::time::Duration::from_secs(10))
    else {
        panic!("the autosave did not answer");
    };
    let identities = load_campaign_project(&recovery).map(|loaded| loaded.overlays.len());
    assert_eq!(result, Ok(()));
    assert_eq!(identities.ok(), Some(1), "the write reached the file");
}

/// The recovery file the workspace autosaves to is picked back up as-is, so
/// it needs neither a rewrite nor a full replace until something changes.
#[test]
fn an_adopted_recovery_file_is_believed() {
    let recovery = temp_project("adopted");
    let _recovery_cleanup = crate::core::test_kits::TempDirGuard::adopt(recovery.clone());
    let snapshot = snapshot_of(vec![overlay("a", b"one")]);
    let project = ActiveCampaignProject::adopted(recovery, &snapshot, 0.0);
    assert_eq!(project.saved_digests, Some(snapshot.digests()));
    assert_eq!(project.last_saved_fingerprint, snapshot.fingerprint());
    assert_eq!(project.project_path, None);
    assert_eq!(
        project.label(),
        "unsaved",
        "a recovery file is not a project the user named"
    );
}

/// One folder reached by different spellings is one workspace: the recovery
/// file's name and the adoption check go by the normalized root, so a trailing
/// separator, a `..` detour or a symlink does not orphan the stash. A different
/// folder still gets a different file.
#[test]
fn a_root_spelled_differently_keeps_its_recovery_file() {
    let root = fs::canonicalize(unique_temp_dir("recovery-root")).unwrap();
    let inner = root.join("Paks");
    fs::create_dir_all(&inner).unwrap();
    let mut trailing = inner.as_os_str().to_owned();
    trailing.push(std::path::MAIN_SEPARATOR_STR);
    let detour = inner.join("..").join("Paks");
    for spelling in [PathBuf::from(trailing), detour] {
        assert_eq!(recovery_root_key(&spelling), recovery_root_key(&inner), "{spelling:?}");
        assert_eq!(campaign_recovery_path(Some(&spelling)), campaign_recovery_path(Some(&inner)));
        assert!(recovery_source_matches(&spelling, &inner));
    }
    #[cfg(unix)]
    {
        let link = root.join("link");
        std::os::unix::fs::symlink(&inner, &link).unwrap();
        assert_eq!(campaign_recovery_path(Some(&link)), campaign_recovery_path(Some(&inner)));
    }
    if cfg!(any(windows, target_os = "macos")) {
        let upper = PathBuf::from(inner.to_string_lossy().to_uppercase());
        assert_eq!(recovery_root_key(&upper), recovery_root_key(&inner));
    }
    // The disagreeing case: another folder is another workspace.
    let other = root.join("Other");
    fs::create_dir_all(&other).unwrap();
    assert_ne!(campaign_recovery_path(Some(&other)), campaign_recovery_path(Some(&inner)));
    assert!(!recovery_source_matches(&other, &inner));
    // A bare root keeps its separator.
    #[cfg(unix)]
    assert_eq!(recovery_root_key(Path::new("/")), "/");
}

/// A recovery file an older version named by the unnormalized root is moved
/// to the new name when nothing is there yet, and left alone when the new
/// name is already taken (that file is the fresher one).
#[test]
fn a_legacy_recovery_file_moves_to_the_normalized_name() {
    let scratch = unique_temp_dir("recovery-migrate");
    let legacy = scratch.join("legacy.baboon");
    let current = scratch.join("current.baboon");
    fs::write(&legacy, b"old").unwrap();
    migrate_recovery_file(&legacy, &current);
    assert!(!legacy.exists());
    assert_eq!(fs::read(&current).unwrap(), b"old");

    // The new name taken: neither file changes.
    fs::write(&legacy, b"older").unwrap();
    migrate_recovery_file(&legacy, &current);
    assert_eq!(fs::read(&legacy).unwrap(), b"older");
    assert_eq!(fs::read(&current).unwrap(), b"old");

    // Nothing to migrate: nothing appears.
    let absent = scratch.join("absent.baboon");
    let target = scratch.join("target.baboon");
    migrate_recovery_file(&absent, &target);
    assert!(!target.exists());
}

/// Baboon's own recovery files are not save targets, and a session that
/// recorded one — every session written while the two were the same file —
/// must not come back reading as though the user had a project open.
#[test]
fn recovery_files_are_recognized_as_baboons_own() {
    assert!(is_campaign_recovery_file(&campaign_recovery_path(Some(
        Path::new("/games/evolved/Paks")
    ))));
    assert!(is_campaign_recovery_file(&campaign_recovery_path(None)));
    assert!(!is_campaign_recovery_file(Path::new(
        "/games/evolved/Paks/~mods/mymod_P.baboon"
    )));
    // A name the user chose that only starts like Baboon's is theirs.
    assert!(!is_campaign_recovery_file(Path::new(
        "/projects/campaign_evolved_recovery_backup.baboon"
    )));
}

/// Making a folder changes no overlay, no tab and no history, so if the
/// autosave fingerprint ignored it the write would be skipped and the
/// folder would be gone at the next launch — after looking, all session,
/// exactly as though it had been saved.
#[test]
fn the_autosave_fingerprint_notices_a_folder_only_change() {
    let base = snapshot_of(Vec::new());
    let mut with_folder = base.clone();
    with_folder.folders = ["objects/vehicles".to_owned()].into_iter().collect();
    assert_ne!(base.fingerprint(), with_folder.fingerprint());

    // And a different folder is a different session.
    let mut other = base.clone();
    other.folders = ["objects/characters".to_owned()].into_iter().collect();
    assert_ne!(with_folder.fingerprint(), other.fingerprint());

    // Same set, same fingerprint — otherwise every tick would rewrite.
    let mut repeat = base;
    repeat.folders = ["objects/vehicles".to_owned()].into_iter().collect();
    assert_eq!(with_folder.fingerprint(), repeat.fingerprint());
}

/// A `.baboon` written before folders existed must still open.
///
/// An added table needs no `CAMPAIGN_PROJECT_VERSION` bump: it is purely
/// additive, so an older build ignores it and a newer one reads its
/// absence as "no folders". (The file written here is version 1, so it
/// also goes through the version 1 upgrade on the way in.)
#[test]
fn a_project_written_before_the_folders_table_still_opens() {
    let path = crate::core::test_kits::unique_temp_path("project-v1").with_extension("baboon");
    let _path_cleanup = crate::core::test_kits::TempDirGuard::adopt(path.clone());
    // The v1 schema, written literally — no `folders` table.
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE project (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 version INTEGER NOT NULL,
                 game TEXT NOT NULL,
                 source_path TEXT NOT NULL,
                 selected_identity TEXT
             );
             CREATE TABLE tabs (
                 position INTEGER PRIMARY KEY,
                 identity TEXT NOT NULL UNIQUE,
                 label TEXT NOT NULL,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 floating INTEGER NOT NULL
             );
             CREATE TABLE overlays (
                 identity TEXT PRIMARY KEY,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 bytes BLOB NOT NULL
             );
             CREATE TABLE history (
                 identity TEXT NOT NULL,
                 stack TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 label TEXT NOT NULL,
                 bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, stack, position)
             );
             INSERT INTO project (id, version, game, source_path, selected_identity)
             VALUES (1, 1, 'haloce_evolved', 'Paks', NULL);",
        )
        .unwrap();
    drop(connection);

    let loaded = load_campaign_project(&path).expect("a v1 project still opens");
    assert!(loaded.folders.is_empty());

    // And saving it forward adds the table without disturbing anything.
    let mut forward = loaded;
    forward.folders = ["objects/vehicles".to_owned()].into_iter().collect();
    save_campaign_project(&path, &forward, None, ProjectScope::Session).unwrap();
    let reloaded = load_campaign_project(&path).unwrap();
    assert_eq!(reloaded.folders, forward.folders);
}

#[test]
fn campaign_project_round_trips_binary_overlays_and_tab_order() {
    let path = crate::core::test_kits::unique_temp_path("project").with_extension("baboon");
    let _path_cleanup = crate::core::test_kits::TempDirGuard::adopt(path.clone());
    let overlay = CampaignProjectOverlay {
        identity: "12345678:objects/test".to_owned(),
        group_tag: 0x1234_5678,
        logical_path: "objects/test".to_owned(),
        kind: CampaignProjectTagKind::Existing,
        package: None,
        digest: overlay_digest(&[0, 1, 2, 0xff]),
        bytes: Arc::new(vec![0, 1, 2, 0xff]),
        copied_from: None,
    };
    let snapshot = CampaignProjectSnapshot {
        game: GameId::CampaignEvolved,
        source_path: PathBuf::from("Paks"),
        selected_identity: Some(overlay.identity.clone()),
        tabs: vec![CampaignProjectTab {
            identity: overlay.identity.clone(),
            label: "objects/test.weapon".to_owned(),
            group_tag: overlay.group_tag,
            logical_path: overlay.logical_path.clone(),
            kind: overlay.kind,
            package: None,
            floating: false,
        }],
        overlays: HashMap::from([(overlay.identity.clone(), overlay.clone())]),
        history: BTreeMap::from([(
            overlay.identity.clone(),
            TagHistory {
                undo: vec![HistoryStep {
                    id: 1,
                    label: "Edit color".to_owned(),
                    bytes: Arc::new(vec![7, 7, 7]),
                }],
                redo: vec![HistoryStep {
                    id: 2,
                    label: "Block edit".to_owned(),
                    bytes: Arc::new(vec![9]),
                }],
                revision: 3,
            },
        )]),
        folders: ["objects/vehicles".to_owned(), "sound/new".to_owned()]
            .into_iter()
            .collect(),
    };
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
    let loaded = load_campaign_project(&path).unwrap();
    assert_eq!(loaded.tabs.len(), 1);
    assert_eq!(loaded.tabs[0].identity, overlay.identity);
    assert_eq!(
        loaded.overlays[&loaded.tabs[0].identity].bytes,
        overlay.bytes
    );
    // The session, not just the files: which tags were open, what was
    // edited, and the steps that got there.
    let restored = &loaded.history[&overlay.identity];
    assert_eq!(restored.undo.len(), 1);
    assert_eq!(restored.undo[0].label, "Edit color");
    assert_eq!(*restored.undo[0].bytes, vec![7, 7, 7]);
    assert_eq!(restored.redo.len(), 1);
    assert_eq!(restored.redo[0].label, "Block edit");
    assert_eq!(*restored.redo[0].bytes, vec![9]);
    // A folder no tag has landed in exists nowhere but the workspace, so
    // without this it is gone on the next launch.
    assert_eq!(loaded.folders, snapshot.folders);

    // The same snapshot written as a mod's sidecar carries the tags and
    // nothing about how they were arrived at: that file is downloaded by
    // whoever installs the mod.
    let sidecar = path.with_extension("sidecar.baboon");
    save_campaign_project(&sidecar, &snapshot, None, ProjectScope::ModSidecar).unwrap();
    let published = load_campaign_project(&sidecar).unwrap();
    assert!(
        published.history.is_empty(),
        "an exported mod must not ship the author's undo history"
    );
    assert!(
        published.folders.is_empty(),
        "an exported mod must not ship the author's workspace folders"
    );
    assert_eq!(published.overlays.len(), snapshot.overlays.len());
    assert!(published.tabs.is_empty(), "an exported mod must not ship the author's open tabs");
    assert!(published.selected_identity.is_none());
    assert_eq!(
        published.source_path,
        PathBuf::new(),
        "an exported mod must not ship the author's install path"
    );
    let _ = fs::remove_file(&sidecar);

    let connection = Connection::open(&path).unwrap();
    connection
        .execute("UPDATE project SET version = 99 WHERE id = 1", [])
        .unwrap();
    drop(connection);
    assert!(
        load_campaign_project(&path)
            .unwrap_err()
            .contains("Unsupported Baboon project version")
    );
}

/// Export resolves each stashed overlay back to a tag by identity string,
/// taking the first entry that produces a match. Two tags sharing an
/// identity would therefore send one tag's edited bytes to the other's
/// path in the container -- a mod that builds and does the wrong thing, or
/// nothing.
#[test]
fn container_tag_identities_are_unique() {
    static PAKS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));
    if !std::path::Path::new(*PAKS).exists() {
        eprintln!("skipping: Campaign Evolved not present");
        return;
    }
    let defs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
    let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
    let loaded = crate::core::source::load_iostore_container_set(
        std::path::PathBuf::from(*PAKS),
        &names,
        &defs,
    )
    .expect("mount container set");

    let mut seen: HashMap<String, String> = HashMap::new();
    let mut collisions = Vec::new();
    let mut identified = 0usize;
    for entry in loaded.entries.iter().chain(loaded.all_entries.iter()) {
        let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
            continue;
        };
        identified += 1;
        let location = match &entry.location {
            TagEntryLocation::Container {
                container,
                rel_path,
            } => format!("container {container}: {rel_path}"),
            TagEntryLocation::NewContainer { package, .. } => format!("new: {package}"),
            _ => "other".to_owned(),
        };
        match seen.get(&identity) {
            Some(existing) if *existing != location => {
                collisions.push(format!("{identity}: {existing} vs {location}"));
            }
            Some(_) => {}
            None => {
                seen.insert(identity, location);
            }
        }
    }
    eprintln!("{identified} identified tag(s), {} distinct", seen.len());
    assert!(
        collisions.is_empty(),
        "{} identity collision(s):\n{}",
        collisions.len(),
        collisions
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

// Every saved format Baboon reads, fed through the real readers from the
// synthetic samples in `testdata/compat` (see its README; regenerate with
// `gen_samples.py`). Old files must keep loading, files a newer build wrote
// must not be destroyed by this one, and the cases a reader refuses are
// pinned beside the ones it accepts, so a reader that accepted everything
// would fail here too.

#[test]
fn compat_projects() {
    use crate::app::mods::project::{
        ProjectScope, is_campaign_recovery_file, load_campaign_project, save_campaign_project,
    };
    let project = compat_samples().join("project");
    let recovery = project.join("campaign_evolved_recovery-46ec1ffb674b.baboon");
    assert!(is_campaign_recovery_file(&recovery));
    assert!(!is_campaign_recovery_file(
        &project.join("user_project.history_table_only.baboon")
    ));
    // Opening a project never writes to it, upgraded or not.
    let before = std::fs::read(&recovery).unwrap();
    let (snap, upgraded) =
        crate::app::mods::project::load_campaign_project_upgrading(&recovery).expect("recovery");
    assert!(upgraded, "the sample is version 1");
    assert_eq!(std::fs::read(&recovery).unwrap(), before, "opening the project changed it");
    assert_eq!(snap.game, GameId::CampaignEvolved);
    assert_eq!(snap.tabs.len(), 4);
    assert_eq!(snap.overlays.len(), 2);
    assert_eq!(snap.folders.len(), 2);
    // Version 1 spelled tag paths with `/`; they are read as tag paths.
    let marine = r"62697064:objects\characters\marine\marine";
    assert_eq!(snap.selected_identity.as_deref(), Some(marine));
    assert!(snap.folders.contains(r"objects\my_new_folder"), "{:?}", snap.folders);
    assert_eq!(
        snap.overlays[r"7472616b:objects\foo\bar"].package.as_deref(),
        Some("/Game/Tags/objects/foo/bar-camera_track"),
        "a package is an Unreal path, and keeps its `/`"
    );
    // Version 2 holds the same project already spelled that way.
    let (current, upgraded) = crate::app::mods::project::load_campaign_project_upgrading(
        &project.join("user_project.version2.baboon"),
    )
    .expect("version 2");
    assert!(!upgraded);
    assert_eq!(
        current.tabs.iter().map(|tab| (&tab.identity, &tab.logical_path)).collect::<Vec<_>>(),
        snap.tabs.iter().map(|tab| (&tab.identity, &tab.logical_path)).collect::<Vec<_>>()
    );
    assert_eq!(current.folders, snap.folders);
    assert_eq!(
        current.history.keys().collect::<Vec<_>>(),
        snap.history.keys().collect::<Vec<_>>()
    );
    let history = &snap.history[marine];
    assert_eq!(
        (history.undo.len(), history.redo.len()),
        (2, 1),
        "a stack name this build does not know is skipped"
    );
    // Versions before the root was normalized named the recovery file by
    // sha256(source_path as given); that name is what migration looks for.
    let expected = {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(snap.source_path.to_string_lossy().as_bytes());
        digest[..6]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    assert_eq!(expected, "46ec1ffb674b");
    // And the legacy name the app derives, so a change to the derivation
    // fails here rather than only a hand-computed copy of it.
    assert_eq!(
        legacy_campaign_recovery_path(&snap.source_path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some("campaign_evolved_recovery-46ec1ffb674b.baboon".to_owned())
    );
    // The current name hashes the normalized root instead.
    assert_eq!(
        campaign_recovery_path(Some(&snap.source_path)),
        recovery_path_for_hashed(&recovery_root_key(&snap.source_path))
    );

    let scratch = unique_temp_dir("project");
    let _scratch_cleanup = crate::core::test_kits::TempDirGuard::adopt(scratch.clone());
    // An adopted version 1 recovery file is saved over itself, with nothing
    // taken as already on disk: every row comes back in the new spelling,
    // none in the old.
    let upgraded_copy = scratch.join("upgraded.baboon");
    std::fs::copy(&recovery, &upgraded_copy).unwrap();
    save_campaign_project(&upgraded_copy, &snap, None, ProjectScope::Session).unwrap();
    let (reopened, upgraded) =
        crate::app::mods::project::load_campaign_project_upgrading(&upgraded_copy).unwrap();
    assert!(!upgraded, "the save wrote version 2");
    let mut identities: Vec<&String> = reopened.tabs.iter().map(|tab| &tab.identity).collect();
    identities.extend(reopened.overlays.keys());
    identities.extend(reopened.history.keys());
    identities.extend(&reopened.folders);
    assert!(identities.iter().all(|identity| !identity.contains('/')), "{identities:?}");
    assert_eq!(reopened.overlays.len(), snap.overlays.len(), "no row was left behind");
    assert_eq!(reopened.history.len(), snap.history.len());

    let out = scratch.join("roundtrip.baboon");
    save_campaign_project(&out, &snap, None, ProjectScope::Session).unwrap();
    let back = load_campaign_project(&out).unwrap();
    let identities =
        |snap: &CampaignProjectSnapshot| snap.tabs.iter().map(|tab| tab.identity.clone()).collect::<Vec<_>>();
    assert_eq!(identities(&back), identities(&snap));
    assert_eq!(back.folders, snap.folders);

    let legacy = load_campaign_project(&project.join("user_project.history_table_only.baboon"))
        .expect("history table only");
    assert_eq!(legacy.history[marine].undo.len(), 1);
    let original = load_campaign_project(&project.join("user_project.original_v1_schema.baboon"))
        .expect("original schema");
    assert!(original.history.is_empty() && original.folders.is_empty());
    for rejected in [
        "rejected.version3.baboon",
        "rejected.game_halo3_mcc.baboon",
        "rejected.unknown_kind.baboon",
    ] {
        assert!(
            load_campaign_project(&project.join(rejected)).is_err(),
            "{rejected} must be refused"
        );
    }
}

/// A Campaign Evolved tag's project identity is `{group:08x}:{logical path}`,
/// the display path lowered without its extension. Dotted names keep their
/// dots (bb6315b); an identity written before that, cut at the last dot, still
/// finds its tag when only one tag had it.
#[test]
fn compat_campaign_identities() {
    let container = |logical: &str, group: &[u8; 4], extension: &str| TagEntry {
        key: crate::core::source::container_entry_key(
            "pakchunk0-WinGDK",
            &format!("Meteorite/Content/Tags/{logical}-{extension}.ubulk"),
        ),
        display_path: format!("{}.{extension}", tag_path::from_unreal(logical)),
        group_tag: u32::from_be_bytes(*group),
        group_name: Some(crate::core::source::intern_group_name(extension)),
        location: TagEntryLocation::Container {
            container: 0,
            rel_path: format!("Meteorite/Content/Tags/{logical}-{extension}.ubulk"),
        },
    };
    let identity = |entry: &TagEntry| campaign_entry_project_parts(entry).unwrap().0;
    assert_eq!(
        identity(&container("objects/characters/marine/marine", b"bipd", "biped")),
        r"62697064:objects\characters\marine\marine"
    );
    assert_eq!(
        identity(&container("Levels/V1.2/Bitmaps/Rock", b"bitm", "bitmap")),
        r"6269746d:levels\v1.2\bitmaps\rock"
    );
    assert_eq!(
        identity(&container("sound/machines/piston_close2.l", b"snd!", "sound")),
        r"736e6421:sound\machines\piston_close2.l"
    );
    let package = "/Game/Tags/objects/foo/bar-camera_track";
    assert_eq!(
        crate::core::tag_key::new_tag_entry_key(package),
        compat_json("tag_keys.json")["newtag_ce"].as_str().unwrap()
    );
    let authored = TagEntry {
        key: crate::core::tag_key::new_tag_entry_key(package),
        display_path: r"objects\foo\bar.camera_track".to_owned(),
        group_tag: u32::from_be_bytes(*b"trak"),
        group_name: Some("camera_track".into()),
        location: TagEntryLocation::NewContainer {
            template: crate::core::source::NewContainerTemplate::Derived {
                group: "camera_track".to_owned(),
            },
            package: package.to_owned(),
            group_tag: u32::from_be_bytes(*b"trak"),
        },
    };
    let (new_identity, _, kind, new_package) = campaign_entry_project_parts(&authored).unwrap();
    assert_eq!(new_identity, r"7472616b:objects\foo\bar");
    assert_eq!(kind, CampaignProjectTagKind::New);
    assert_eq!(new_package.as_deref(), Some(package));

    // The project file holding both spellings, against a mounted source with
    // one dotted tag in it. It is a version 1 file, read upgraded.
    let snap = crate::app::mods::project::load_campaign_project(
        &compat_samples().join("project/user_project.dotted_identities.baboon"),
    )
    .expect("dotted identities");
    let tabs: Vec<&str> = snap.tabs.iter().map(|tab| tab.identity.as_str()).collect();
    assert_eq!(
        tabs,
        [
            r"6269746d:levels\v1.2\bitmaps\rock",
            r"6269746d:levels\v1",
            r"736e6421:sound\machines\piston_close2.l",
        ]
    );
    let mut app = Baboon::for_test();
    let mounted = |entries: Vec<TagEntry>| LoadedSourceData {
        label: "ce".to_owned(),
        entries: entries.into(),
        complete_scan: false,
        ..LoadedSourceData::for_test(TagSource::LooseFolder {
            root: PathBuf::from("/ce"),
            game: None,
            definitions_root: PathBuf::new(),
        }, Vec::new())
    };
    let rock = container("levels/v1.2/bitmaps/rock", b"bitm", "bitmap");
    app.install_loaded_source(mounted(vec![rock.clone()]));
    for tab in &tabs[..2] {
        assert_eq!(
            app.model.campaign_entry_for_identity(0, tab).map(|entry| entry.key),
            Some(rock.key.clone()),
            "{tab}"
        );
    }
    assert!(app.model.campaign_entry_for_identity(0, tabs[2]).is_none());
    // Two tags that had the same old identity: neither is guessed.
    app.install_loaded_source(mounted(vec![
        rock,
        container("levels/v1.3/bitmaps/rock", b"bitm", "bitmap"),
    ]));
    assert!(app.model.campaign_entry_for_identity(0, tabs[1]).is_none());
    assert!(app.model.campaign_entry_for_identity(0, tabs[0]).is_some());
}

/// A stashed new tag that can never be placed leaves the retry queue and
/// says why. It used to stay queued, and adoption runs every frame, so it
/// redid the entry scans and the parse every frame for the whole session.
#[test]
fn an_overlay_that_cannot_be_placed_is_not_retried_every_frame() {
    let mut app = Baboon::for_test();
    app.install_loaded_source(LoadedSourceData {
        label: "test".to_owned(),
        complete_scan: false,
        ..LoadedSourceData::for_test(TagSource::SingleFile {
            path: PathBuf::from("a.model"),
        }, Vec::new())
    });
    let mut project = ActiveCampaignProject::fresh(PathBuf::from("recovery.baboon"), 0.0);
    project.pending_new_overlays.push(CampaignProjectOverlay {
        identity: "tag:unknown".to_owned(),
        group_tag: u32::from_be_bytes(*b"zzzz"),
        logical_path: "objects/unknown".to_owned(),
        kind: CampaignProjectTagKind::New,
        package: None,
        bytes: Arc::new(Vec::new()),
        digest: [0; 32],
        copied_from: None,
    });
    app.model.kits[0].project.active = Some(project);

    app.adopt_pending_new_overlays(0);

    let queue = &app.model.kits[0]
        .project.active
        .as_ref()
        .unwrap()
        .pending_new_overlays;
    assert!(queue.is_empty(), "dropped from the retry queue");
    assert!(app.model.status.text().contains("Could not restore 1"), "{}", app.model.status);
}

// Characterization of Campaign Evolved project persistence and mod-export
// review, without an install.
//
// The source is a container set with no containers mounted: its browser
// entries are container tags, and their documents are built from the
// Campaign Evolved definitions. That reaches everything that works off the
// entries and documents -- capture, the recovery file, autosave, the stash,
// the close prompt's stash and discard, the export review -- and stops where
// a real `.utoc` would be read or written: building a mod container, and
// telling a stashed tag apart from the shipped one, need an install
// (`mod_override_tests.rs` covers those against `BLAM_TEST_CE`).

const GROUP: &str = "point_physics";
const FRICTION: &str = "air friction";

/// A stand-in `Paks` directory, and the recovery file Baboon keys off it.
struct CeKit {
    root: PathBuf,
}

impl CeKit {
    fn new(name: &str) -> Self {
        let root = fs::canonicalize(crate::core::test_kits::unique_temp_dir(name)).unwrap();
        Self { root }
    }

    fn recovery(&self) -> PathBuf {
        campaign_recovery_path(Some(&self.root))
    }

    fn entry(&self, path: &str) -> TagEntry {
        TagEntry {
            key: format!("ublock:pakchunk0:{path}"),
            display_path: format!("{}.{GROUP}", tag_path::from_unreal(path)),
            group_tag: group_tag("haloce_evolved", GROUP),
            group_name: Some(crate::core::source::intern_group_name(GROUP)),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Tags/{path}-{GROUP}.ubulk"),
            },
        }
    }

    /// A container tag's project identity: its group, then its tag path
    /// (`\`-separated) without the extension.
    fn identity(&self, path: &str) -> String {
        format!("{:08x}:{}", group_tag("haloce_evolved", GROUP), tag_path::from_unreal(path))
    }

    /// An app with this source installed and `paths` open, the first one
    /// selected.
    fn app(&self, paths: &[&str]) -> Baboon {
        let entries: Vec<TagEntry> = paths.iter().map(|path| self.entry(path)).collect();
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            names: TagNameIndex::load_game(&locate_definitions_root(), GameId::CampaignEvolved)
                .unwrap(),
            game: Some(GameId::CampaignEvolved),
            entries: entries.clone().into(),
            all_entries: entries.clone().into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::IoStoreContainerSet {
                root: self.root.clone(),
                containers: Vec::new(),
                index: Default::default(),
                packages: Default::default(),
                shipped: Default::default(),
            }, Vec::new())
        });
        for entry in entries.iter().rev() {
            let tag = TagFile::new(definition("haloce_evolved", GROUP)).unwrap();
            app.model.kits[0]
                .parsed_tags
                .insert(entry.key.clone(), TagDocument::clean(tag));
            app.kit_and_view(0).open_tag_pane(&entry.key);
        }
        app.model.kits[0].selected_key = Some(entries[0].key.clone());
        app
    }
}

impl Drop for CeKit {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.recovery());
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn key(path: &str) -> String {
    format!("ublock:pakchunk0:{path}")
}

fn friction_in(bytes: &[u8]) -> Option<f32> {
    real_of(&TagFile::read_from_bytes(bytes).ok()?, FRICTION)
}

/// One frame at `time` running the autosave.
fn autosave_at(app: &mut Baboon, ctx: &egui::Context, time: f64) {
    let _ = crate::app::run_ui_test(ctx, screen(Vec::new(), time), |ui| {
        app.maybe_autosave_campaign_projects(ui.ctx())
    });
}

fn project(app: &Baboon) -> &ActiveCampaignProject {
    app.model.kits[0].project.active.as_ref().expect("a project")
}

fn step(id: u64, label: &str, bytes: &[u8]) -> HistoryStep {
    HistoryStep {
        id,
        label: label.to_owned(),
        bytes: Arc::new(bytes.to_vec()),
    }
}

fn kind_overlay(identity: &str, kind: CampaignProjectTagKind, bytes: &[u8]) -> CampaignProjectOverlay {
    let (_, logical_path) = identity.split_once(':').unwrap();
    CampaignProjectOverlay {
        identity: identity.to_owned(),
        group_tag: 0x7070_6879,
        logical_path: logical_path.to_owned(),
        kind,
        package: (kind == CampaignProjectTagKind::New)
            .then(|| format!("/Game/Tags/{logical_path}")),
        digest: overlay_digest(bytes),
        bytes: Arc::new(bytes.to_vec()),
        copied_from: None,
    }
}

/// `snapshot` as it reads back: history revisions are not stored.
fn without_revisions(snapshot: &CampaignProjectSnapshot) -> CampaignProjectSnapshot {
    let mut snapshot = snapshot.clone();
    for history in snapshot.history.values_mut() {
        history.revision = 0;
    }
    snapshot
}

/// Everything a project holds, written and read back.
#[test]
fn a_saved_project_loads_back_field_for_field() {
    let kit = CeKit::new("project-round-trip");
    let existing = r"70706879:objects\rock";
    let new = r"70706879:objects\mine\pebble";
    let binary: Vec<u8> = (0..=255).chain([0, 0, 255]).collect();
    let snapshot = CampaignProjectSnapshot {
        game: GameId::CampaignEvolved,
        source_path: kit.root.clone(),
        selected_identity: Some(new.to_owned()),
        tabs: vec![
            CampaignProjectTab {
                identity: new.to_owned(),
                label: r"objects\mine\pebble.point_physics".to_owned(),
                group_tag: 0x7070_6879,
                logical_path: r"objects\mine\pebble".to_owned(),
                kind: CampaignProjectTagKind::New,
                package: Some("/Game/Tags/objects/mine/pebble-point_physics".to_owned()),
                floating: false,
            },
            CampaignProjectTab {
                identity: existing.to_owned(),
                label: r"objects\rock.point_physics".to_owned(),
                group_tag: 0x7070_6879,
                logical_path: r"objects\rock".to_owned(),
                kind: CampaignProjectTagKind::Existing,
                package: None,
                floating: false,
            },
        ],
        overlays: HashMap::from([
            (
                existing.to_owned(),
                kind_overlay(existing, CampaignProjectTagKind::Existing, &binary),
            ),
            (
                new.to_owned(),
                kind_overlay(new, CampaignProjectTagKind::New, b"new tag bytes"),
            ),
        ]),
        history: BTreeMap::from([(
            existing.to_owned(),
            TagHistory {
                undo: vec![step(1, "Edit", b"first"), step(2, "Edit", b"second")],
                redo: vec![step(3, "Block edit", b"undone")],
                revision: 7,
            },
        )]),
        folders: BTreeSet::from(["objects/mine".to_owned(), "levels/new".to_owned()]),
    };
    let path = kit.root.join("project.baboon");

    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
    let loaded = load_campaign_project(&path).unwrap();

    assert_eq!(loaded.game, GameId::CampaignEvolved);
    assert_eq!(loaded.source_path, kit.root);
    assert_eq!(loaded.selected_identity.as_deref(), Some(new));
    let tabs = |snapshot: &CampaignProjectSnapshot| {
        snapshot
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.identity.clone(),
                    tab.label.clone(),
                    tab.group_tag,
                    tab.logical_path.clone(),
                    tab.kind,
                    tab.package.clone(),
                    tab.floating,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(tabs(&loaded), tabs(&snapshot), "tabs, in order");
    assert_eq!(loaded.overlays.len(), 2);
    for (identity, expected) in &snapshot.overlays {
        let got = &loaded.overlays[identity];
        assert_eq!(*got.bytes, *expected.bytes, "{identity}");
        assert_eq!(got.digest, expected.digest);
        assert_eq!(got.kind, expected.kind);
        assert_eq!(got.package, expected.package);
        assert_eq!(got.logical_path, expected.logical_path);
        assert_eq!(got.group_tag, expected.group_tag);
    }
    let history = &loaded.history[existing];
    let steps = |steps: &[HistoryStep]| {
        steps
            .iter()
            .map(|step| (step.id, step.label.clone(), step.bytes.to_vec()))
            .collect::<Vec<_>>()
    };
    assert_eq!(steps(&history.undo), steps(&snapshot.history[existing].undo));
    assert_eq!(steps(&history.redo), steps(&snapshot.history[existing].redo));
    // QUIRK: the journal revision is not stored; it reads back as zero.
    assert_eq!(history.revision, 0);
    assert_eq!(loaded.folders, snapshot.folders);
    // The fingerprint covers the revision too, so it is the one difference.
    assert_eq!(loaded.fingerprint(), without_revisions(&snapshot).fingerprint());
    assert_ne!(loaded.fingerprint(), snapshot.fingerprint());

    // A mod's sidecar project carries no history.
    let sidecar = kit.root.join("sidecar.baboon");
    save_campaign_project(&sidecar, &snapshot, None, ProjectScope::ModSidecar).unwrap();
    let loaded = load_campaign_project(&sidecar).unwrap();
    assert!(loaded.history.is_empty());
    assert_eq!(loaded.overlays.len(), 2);
}

/// A copy Baboon wrote into a mounted container is filed as new, but it is
/// already a container entry: opening the project maps its overlay to that
/// entry instead of registering a second, in-memory one beside it.
#[test]
fn opening_a_project_does_not_register_a_mounted_copy_twice() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-open-authored-copy");
    let mut app = kit.app(&["objects/copy"]);
    let identity = kit.identity("objects/copy");
    let bytes = TagFile::new(definition("haloce_evolved", GROUP))
        .unwrap()
        .write_to_bytes()
        .unwrap();
    let mut snapshot = snapshot_of(vec![kind_overlay(&identity, CampaignProjectTagKind::New, &bytes)]);
    snapshot.source_path = kit.root.clone();

    app.open_campaign_project_snapshot(
        0,
        OpenedProject {
            path: kit.root.join("copy.baboon"),
            snapshot,
            recovery_writable: true,
            note: None,
        },
        1.0,
        &crate::app::loose_fixture::ctx(),
    );

    let source = app.model.kits[0].source.as_ref().unwrap();
    let named: Vec<&TagEntry> = source
        .entries
        .iter()
        .chain(source.all_entries.iter())
        .filter(|entry| entry.display_path.starts_with(r"objects\copy."))
        .collect();
    assert!(!named.is_empty());
    assert!(
        named
            .iter()
            .all(|entry| matches!(entry.location, TagEntryLocation::Container { .. })),
        "no in-memory entry was registered beside the mounted copy"
    );
}

/// A stashed new tag that is not an open tab still gets its undo trail
/// back when the project opens, and its document is recorded as the
/// overlay's bytes so the checkpoint does not serialize it again.
#[test]
fn opening_a_project_restores_a_closed_new_tags_history() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-open-closed-new");
    let mut app = kit.app(&["objects/rock"]);
    let identity = kit.identity("objects/fresh");
    let bytes = TagFile::new(definition("haloce_evolved", GROUP))
        .unwrap()
        .write_to_bytes()
        .unwrap();
    let mut snapshot = snapshot_of(vec![kind_overlay(&identity, CampaignProjectTagKind::New, &bytes)]);
    snapshot.source_path = kit.root.clone();
    snapshot.history.insert(
        identity.clone(),
        TagHistory { undo: vec![step(1, "Edit", &bytes)], redo: Vec::new(), revision: 0 },
    );

    app.open_campaign_project_snapshot(
        0,
        OpenedProject {
            path: kit.root.join("fresh.baboon"),
            snapshot,
            recovery_writable: true,
            note: None,
        },
        1.0,
        &crate::app::loose_fixture::ctx(),
    );

    let Some(key) = app.model.campaign_entry_for_identity(0, &identity).map(|entry| entry.key) else {
        eprintln!("skipping: the new tag could not be placed ({})", app.model.status);
        return;
    };
    assert!(!app.model.kits[0].open_tabs.contains(&key), "the new tag is not a tab");
    let document = &app.model.kits[0].parsed_tags[&key];
    assert!(document.journal.can_undo(), "the closed new tag lost its undo trail");
    assert!(!app.model.kits[0].restore.pending_history.contains_key(&key), "the trail was left staged");
    assert_eq!(project(&app).captured_revisions.get(&key), Some(&document.content_stamp()));
}

/// Opening a project whose source is already mounted applies it to the
/// workspace that has it, instead of staging it for a load that never
/// starts.
#[test]
fn opening_a_project_for_a_mounted_source_applies_it_there() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-open-mounted");
    // A container beside the root, so the root reads as a Paks folder.
    fs::write(kit.root.join("pakchunk0-Windows.utoc"), b"").unwrap();
    let mut app = kit.app(&["objects/rock"]);
    let snapshot = app.capture_campaign_project(0, 1.0).unwrap().expect("a snapshot");
    let path = kit.root.join("opened.baboon");
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

    app.begin_open_campaign_project_path(path.clone(), crate::app::loose_fixture::ctx());

    assert_eq!(app.model.kits.len(), 1, "no second workspace mounts the same paks");
    assert!(app.model.kits[0].project.pending.is_none(), "nothing left staged");
    assert_eq!(project(&app).project_path.as_deref(), Some(path.as_path()));
}

/// An overlay an older build filed under a dotted name's legacy identity is
/// moved to the tag's current identity, so the lookups by key find it.
#[test]
fn a_legacy_identity_overlay_is_filed_under_the_current_identity() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-legacy-rekey");
    let path = "levels/v1.2/bitmaps/rock";
    let mut app = kit.app(&[path]);
    app.capture_campaign_project(0, 1.0).unwrap();
    // As a project holds it once loaded: version 1's `/` upgraded to `\`.
    let legacy = format!("{:08x}:levels\\v1", group_tag("haloce_evolved", GROUP));
    app.model.kits[0]
        .project
        .active
        .as_mut()
        .unwrap()
        .overlays
        .insert(legacy.clone(), overlay(&legacy, b"stashed"));
    assert!(!app.model.tag_has_stashed_overlay(0, &key(path)), "missed by key");

    app.rekey_legacy_overlays(0);

    let project = app.model.kits[0].project.active.as_ref().unwrap();
    assert!(!project.overlays.contains_key(&legacy));
    assert_eq!(project.overlays[&kit.identity(path)].identity, kit.identity(path));
    assert!(project.saved_digests.is_none(), "the file is rewritten whole");
    assert!(app.model.tag_has_stashed_overlay(0, &key(path)));
}

/// A project from another machine looks for the install among the
/// saved Campaign Evolved profiles and the open Campaign Evolved
/// workspaces, not only the configured paths a restart leaves empty.
#[test]
fn a_projects_install_is_looked_for_in_profiles_and_open_workspaces() {
    let kit = CeKit::new("project-source-candidates");
    let mut app = kit.app(&["objects/rock"]);
    app.model.prefs.editing_kit_paths.clear();
    app.model.prefs.custom_editing_kit_profiles = vec![crate::app::prefs::CustomEditingKitProfile {
        recovery: Default::default(),
        read_only: false,
        git_tracked: false,
        id: "ce".to_owned(),
        name: "CE".to_owned(),
        game: GameId::CampaignEvolved,
        root: PathBuf::from("K/CE"),
        icon: None,
        tags_folder: None,
        data_folder: None,
    }];
    let candidates = app.model.campaign_source_candidates();
    assert!(candidates.contains(&PathBuf::from("K/CE")), "{candidates:?}");
    assert!(candidates.contains(&kit.root), "{candidates:?}");
}

/// The modified-tags signature names the same set whatever order the
/// keys come in, and moves with the keys or the generation.
#[test]
fn the_modified_signature_follows_the_set_not_its_order() {
    let of = |dirty: &[&str], stashed: &[&str], generation| {
        modified_signature(dirty.iter().copied(), stashed.iter().copied(), generation)
    };
    assert_eq!(of(&["b", "a"], &["c"], 1), of(&["a"], &["c", "b"], 1));
    assert_ne!(of(&["a"], &[], 1), of(&["a", "b"], &[], 1));
    assert_ne!(of(&["a"], &[], 1), of(&["a"], &[], 2));
}

/// A tag whose edits live only in the stash still holds unsaved edits,
/// so importing over it asks first, as it does for an open dirty tab.
#[test]
fn a_stashed_edit_with_no_open_document_counts_as_unsaved() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-stashed-unsaved");
    let mut app = kit.app(&["objects/rock"]);
    let rock = key("objects/rock");
    assert!(!app.model.holds_unsaved_edits(0, &rock));
    edit_field(&mut app, &rock, FRICTION, "0.25");
    app.capture_campaign_project(0, 1.0).unwrap();
    app.model.kits[0].parsed_tags.remove(&rock);
    assert!(app.model.holds_unsaved_edits(0, &rock), "the stashed edit was missed");
}

/// Undoing a tag back to how it was loaded takes its edit out of the stash,
/// or the tag would still read as modified, export, and come back on the
/// next launch.
#[test]
fn undoing_back_to_the_loaded_state_drops_the_stashed_edit() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-undo-to-saved");
    let mut app = kit.app(&["objects/rock"]);
    let rock = key("objects/rock");
    edit_field(&mut app, &rock, FRICTION, "0.25");
    app.capture_campaign_project(0, 1.0).unwrap();
    assert!(app.model.tag_has_stashed_overlay(0, &rock));

    let restored = app.model.kits[0]
        .parsed_tags
        .get_mut(&rock)
        .and_then(|document| document.journal_undo());
    app.restore_snapshot(&rock, restored, "Undo");
    assert!(!app.model.kits[0].parsed_tags[&rock].dirty.is_set(), "back as loaded");

    let snapshot = app.capture_campaign_project(0, 2.0).unwrap().expect("a snapshot");
    assert!(snapshot.overlays.is_empty(), "the undone edit is not stashed");
    assert!(!app.model.tag_has_stashed_overlay(0, &rock));
}

/// What the app captures: an overlay per dirty document, the open tabs, the
/// selection, each document's undo trail and the folders made this session;
/// a checkpoint writes exactly that to the recovery file.
#[test]
fn a_capture_holds_the_workspace_and_a_checkpoint_writes_it() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-capture");
    let mut app = kit.app(&["objects/rock", "objects/stone"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.25");
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    app.model.kits[0]
        .pending_container_folders
        .insert("objects/mine".to_owned());

    let snapshot = app.capture_campaign_project(0, 1.0).unwrap().expect("a snapshot");

    assert_eq!(snapshot.source_path, kit.root);
    assert_eq!(
        snapshot.overlays.keys().cloned().collect::<Vec<_>>(),
        vec![kit.identity("objects/rock")],
        "only the dirty document"
    );
    let rock = &snapshot.overlays[&kit.identity("objects/rock")];
    assert_eq!(rock.kind, CampaignProjectTagKind::Existing);
    assert_eq!(rock.package, None);
    assert_eq!(friction_in(&rock.bytes), Some(0.5));
    assert_eq!(
        *rock.bytes,
        app.model.kits[0].parsed_tags[&key("objects/rock")].tag().write_to_bytes().unwrap()
    );
    let open: Vec<String> = app.model.kits[0]
        .open_tabs
        .iter()
        .map(|key| kit.identity(&key["ublock:pakchunk0:".len()..]))
        .collect();
    assert_eq!(
        snapshot.tabs.iter().map(|tab| tab.identity.clone()).collect::<Vec<_>>(),
        open,
        "in open-tab order"
    );
    assert_eq!(
        snapshot.selected_identity.as_deref(),
        Some(kit.identity("objects/rock").as_str())
    );
    assert_eq!(snapshot.history.len(), 1, "only the edited document has history");
    let history = &snapshot.history[&kit.identity("objects/rock")];
    assert_eq!(history.undo.len(), 2);
    assert!(history.redo.is_empty());
    assert_eq!(friction_in(&history.undo[1].bytes), Some(0.25), "the state before the step");
    assert_eq!(snapshot.folders, BTreeSet::from(["objects/mine".to_owned()]));
    assert!(app.model.tag_has_stashed_overlay(0, &key("objects/rock")));
    assert!(!app.model.tag_has_stashed_overlay(0, &key("objects/stone")));
    assert_eq!(app.model.stashed_campaign_tags(0), vec![r"objects\rock".to_owned()]);
    assert!(app.model.clearable_modifications(0).0, "the stash is offered for clearing");

    assert_eq!(app.checkpoint_campaign_project(0, 1.0), Ok(true));
    let written = load_campaign_project(&kit.recovery()).unwrap();
    assert_eq!(written.fingerprint(), without_revisions(&snapshot).fingerprint());
    assert_eq!(
        app.checkpoint_campaign_project(0, 2.0),
        Ok(false),
        "nothing changed, nothing written"
    );
    assert_eq!(project(&app).next_autosave_at, 2.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);

    // A loose kit has no project to capture.
    let loose = LooseKit::new("project-capture-loose", "halo3_mcc");
    let mut app = Baboon::for_test();
    loose.install(&mut app);
    assert!(matches!(app.capture_campaign_project(0, 1.0), Ok(None)));
    assert!(app.model.kits[0].project.active.is_none());
}

/// When the autosave writes: not before it is due, once something changed,
/// never twice for the same state, and not while a write is in flight.
#[test]
fn autosave_writes_only_when_due_and_changed() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-autosave");
    let mut app = kit.app(&["objects/rock"]);
    let ctx = egui::Context::default();

    autosave_at(&mut app, &ctx, 10.0);
    assert_eq!(project(&app).next_autosave_at, 10.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
    assert_eq!(project(&app).revision, 0, "not due yet");
    assert!(project(&app).project_path.is_none(), "autosave never names a project");

    // Due, and never written: even an empty workspace is written once.
    autosave_at(&mut app, &ctx, 11.0);
    assert_eq!(project(&app).revision, 1);
    assert_eq!(project(&app).save_in_flight, Some(1));
    pump_until(&mut app, "the autosave", |app| {
        project(app).save_in_flight.is_none()
    });
    assert!(project(&app).saved_digests.is_some());
    assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());

    // Due again, nothing changed: no write.
    autosave_at(&mut app, &ctx, 12.0);
    assert_eq!(project(&app).revision, 1);
    assert_eq!(project(&app).save_in_flight, None);
    assert_eq!(project(&app).next_autosave_at, 12.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);

    // An edit is written at the next due tick, and not before.
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
    autosave_at(&mut app, &ctx, 12.5);
    assert_eq!(project(&app).revision, 1, "not due");
    autosave_at(&mut app, &ctx, 13.0);
    assert_eq!(project(&app).revision, 2);
    pump_until(&mut app, "the second autosave", |app| {
        project(app).save_in_flight.is_none()
    });
    let written = load_campaign_project(&kit.recovery()).unwrap();
    assert_eq!(
        friction_in(&written.overlays[&kit.identity("objects/rock")].bytes),
        Some(0.75)
    );

    // While a write is in flight a due tick only pushes the next one back.
    edit_field(&mut app, &key("objects/rock"), FRICTION, "1");
    app.model.kits[0].project.active.as_mut().unwrap().save_in_flight = Some(99);
    autosave_at(&mut app, &ctx, 14.0);
    assert_eq!(project(&app).revision, 2);
    assert_eq!(project(&app).next_autosave_at, 14.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
    assert_eq!(
        friction_in(&project(&app).overlays[&kit.identity("objects/rock")].bytes),
        Some(0.75),
        "not even captured"
    );
    assert!(app.rx.recv_timeout(Duration::from_millis(100)).is_err());

    // A loose kit never gets a project.
    let loose = LooseKit::new("project-autosave-loose", "halo3_mcc");
    let mut app = Baboon::for_test();
    loose.install(&mut app);
    autosave_at(&mut app, &ctx, 20.0);
    assert!(app.model.kits[0].project.active.is_none());
}

/// An autosave with an edit to serialize does that on a worker, the
/// project taking the overlay once it lands; a document reloaded (discarded)
/// while the worker ran does not get those bytes back.
#[test]
fn an_autosave_serializes_on_a_worker_and_a_discard_meanwhile_wins() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-autosave-worker");
    let mut app = kit.app(&["objects/rock"]);
    let ctx = egui::Context::default();
    autosave_at(&mut app, &ctx, 10.0);
    autosave_at(&mut app, &ctx, 11.0);
    pump_until(&mut app, "the first autosave", |app| project(app).save_in_flight.is_none());
    let rock = kit.identity("objects/rock");

    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
    autosave_at(&mut app, &ctx, 12.0);
    assert!(project(&app).save_in_flight.is_some(), "written on a worker");
    assert!(!project(&app).overlays.contains_key(&rock), "the overlay is made there too");
    pump_until(&mut app, "the autosave", |app| project(app).save_in_flight.is_none());
    assert_eq!(friction_in(&project(&app).overlays[&rock].bytes), Some(0.75));
    assert!(project(&app).captured_revisions.contains_key(&key("objects/rock")));
    assert_eq!(
        friction_in(&load_campaign_project(&kit.recovery()).unwrap().overlays[&rock].bytes),
        Some(0.75)
    );

    edit_field(&mut app, &key("objects/rock"), FRICTION, "1");
    autosave_at(&mut app, &ctx, 13.0);
    assert!(project(&app).save_in_flight.is_some());
    let tag = TagFile::new(definition("haloce_evolved", GROUP)).unwrap();
    app.model.kits[0].parsed_tags.insert(key("objects/rock"), TagDocument::clean(tag));
    pump_until(&mut app, "the second autosave", |app| project(app).save_in_flight.is_none());
    assert_eq!(
        friction_in(&project(&app).overlays[&rock].bytes),
        Some(0.75),
        "the edit made for a document that no longer holds it is not put back"
    );
}

/// A recovery file that cannot be written is tried again less and less
/// often, not captured and rewritten every 0.75 s; a write that succeeds
/// brings back the usual interval.
#[test]
fn a_failing_autosave_backs_off() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-autosave-backoff");
    let mut app = kit.app(&["objects/rock"]);
    let ctx = egui::Context::default();
    autosave_at(&mut app, &ctx, 10.0);
    // A folder where the recovery file should be: every write fails.
    let blocked = kit.recovery().with_extension("blocked");
    std::fs::create_dir_all(blocked.join("inside")).unwrap();
    app.model.kits[0].project.active.as_mut().unwrap().recovery_path = blocked.clone();

    autosave_at(&mut app, &ctx, 11.0);
    pump_until(&mut app, "the first write", |app| project(app).save_in_flight.is_none());
    assert_eq!(project(&app).failed_writes, 1);
    autosave_at(&mut app, &ctx, 12.0);
    assert_eq!(project(&app).next_autosave_at, 12.0 + 2.0 * CAMPAIGN_PROJECT_AUTOSAVE_SECS);
    pump_until(&mut app, "the second write", |app| project(app).save_in_flight.is_none());
    assert_eq!(project(&app).failed_writes, 2);
    autosave_at(&mut app, &ctx, 13.0);
    assert_eq!(project(&app).revision, 2, "not due yet");
    autosave_at(&mut app, &ctx, 14.0);
    assert_eq!(project(&app).next_autosave_at, 14.0 + 4.0 * CAMPAIGN_PROJECT_AUTOSAVE_SECS);
    pump_until(&mut app, "the third write", |app| project(app).save_in_flight.is_none());

    let _ = std::fs::remove_dir_all(&blocked);
    app.model.kits[0].project.active.as_mut().unwrap().recovery_path = kit.recovery();
    autosave_at(&mut app, &ctx, 20.0);
    pump_until(&mut app, "a write that succeeds", |app| project(app).save_in_flight.is_none());
    assert_eq!(project(&app).failed_writes, 0);
    assert!(
        project(&app).next_autosave_at <= 20.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS,
        "the backoff ends with the write that succeeded, not after it"
    );
}

/// The recovery file's undo trails come back with the session, and the writes
/// in between do not delete the ones that have not been applied yet.
///
/// Two halves, both from the audit's WP10d-02. Adopting the file recorded its
/// history rows as *on disk* and then captured history only from open
/// journals, which after a restart hold nothing: the first write reconciled
/// against rows it could no longer see and deleted them, so a session's undo
/// history survived exactly as long as it took the autosave to come round --
/// and only a `File > Open Baboon Project` ever moved it into
/// `pending_history`, which is what `apply_pending_history` reads when a
/// restored document appears. The relaunch path is not that one.
#[test]
fn a_restarted_workspace_restores_undo_history_and_keeps_it_until_applied() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-restore-history");
    let rock = kit.identity("objects/rock");
    let stone = kit.identity("objects/stone");
    let mut app = kit.app(&["objects/rock", "objects/stone"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
    edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
    app.checkpoint_campaign_project(0, 1.0).unwrap();
    let written = load_campaign_project(&kit.recovery()).unwrap().history;
    assert_eq!(
        written.keys().collect::<Vec<_>>(),
        vec![&rock, &stone],
        "both tags' trails are in the file"
    );
    let rock_steps = written[&rock].undo.len();
    assert!(rock_steps >= 2, "{rock_steps} undo steps for two edits");

    // A new session with the same source: the documents are not open yet, and
    // nothing has been clicked, so no journal holds anything.
    let mut next = kit.app(&["objects/rock", "objects/stone"]);
    next.model.kits[0].parsed_tags.clear();
    autosave_at(&mut next, &ctx(), 2.0);
    assert!(
        project(&next).saved_digests.is_some(),
        "the file was adopted, not started over"
    );

    // The carry. A write here is the one that used to reconcile against
    // `pending_history` never being filled and drop both trails.
    next.checkpoint_campaign_project(0, 3.0).unwrap();
    let carried = load_campaign_project(&kit.recovery()).unwrap().history;
    assert_eq!(
        carried.keys().collect::<Vec<_>>(),
        vec![&rock, &stone],
        "the first write after a restart deleted history the session had not \
         reopened yet: {:?}",
        carried.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        carried[&rock].undo.len(),
        rock_steps,
        "and it truncated the trail it kept"
    );

    // The apply. Opening the stashed tag -- by `load_campaign_overlay_for_key`,
    // which is how Export Mod and the review window bring a document up -- has
    // to hand the trail to the journal with it.
    assert!(next.load_campaign_overlay_for_key(0, &key("objects/rock")));
    let (undo, redo) = next.model.kits[0].parsed_tags[&key("objects/rock")]
        .journal
        .stacks();
    assert_eq!(
        undo.len(),
        rock_steps,
        "the restored document came back with {} undo step(s) and {} redo",
        undo.len(),
        redo.len()
    );
    assert!(redo.is_empty());
    assert_eq!(
        project(&next).awaiting_restore_history.keys().collect::<Vec<_>>(),
        vec![&stone],
        "rock's trail is in a journal now, so the project should stop carrying it"
    );
    // And it undoes to what the last session started from.
    next.undo_current_tag();
    assert_eq!(
        real_of(next.model.kits[0].parsed_tags[&key("objects/rock")].tag(), FRICTION),
        Some(0.5),
        "one undo back from 0.75"
    );
}

/// Discarding throws away a restarted session's adopted undo trails along with
/// the stashed bytes. Left staged, the tag reloaded as the game ships it would
/// get the discarded edits back one Undo away, and every capture carried them on
/// into the file. Clear Stash drops every trail; discarding one tag drops its own
/// and leaves the others.
#[test]
fn discarding_a_restarted_session_s_stash_drops_its_undo_trails_too() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-discard-history");
    let stone = kit.identity("objects/stone");
    let restarted = || {
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
        app.checkpoint_campaign_project(0, 1.0).unwrap();
        let mut next = kit.app(&["objects/rock", "objects/stone"]);
        next.model.kits[0].parsed_tags.clear();
        autosave_at(&mut next, &ctx(), 2.0);
        next.stage_awaiting_restore_history(0);
        assert!(
            next.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")),
            "the adopted trail is staged for the tag, so the discard below has one to drop"
        );
        next
    };
    let trails_in_file =
        || load_campaign_project(&kit.recovery()).unwrap().history.into_keys().collect::<Vec<_>>();

    let mut cleared = restarted();
    cleared.clear_campaign_stash(0, &ctx());
    assert_eq!(trails_in_file(), Vec::<String>::new(), "Clear Stash wrote the trails back");
    assert!(cleared.model.kits[0].restore.pending_history.is_empty(), "a reload would be handed a trail");
    assert!(project(&cleared).awaiting_restore_history.is_empty());

    let mut one = restarted();
    assert!(one.discard_campaign_stash_for(0, &key("objects/rock")), "rock had a stashed overlay");
    one.checkpoint_campaign_project(0, 3.0).unwrap();
    assert_eq!(trails_in_file(), vec![stone], "rock's trail outlived its discard, or stone's went with it");
    assert!(!one.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")));
    assert!(one.model.kits[0].restore.pending_history.contains_key(&key("objects/stone")));
}

/// Opening a project used to replace the recovery file unread. Now it looks
/// first: nothing there, or nothing the project lacks, opens straight over it;
/// a stashed tag the project lacks, or has in another version, asks; an
/// unreadable file is kept aside as adoption keeps it.
#[test]
fn opening_a_project_looks_at_the_recovery_file_first() {
    let root = Path::new("/the/source");
    let path = recovery_path("before-open");
    let mut project = snapshot_of(vec![overlay("a", b"same")]);
    project.source_path = root.to_path_buf();
    let save = |overlays| {
        let mut recovery = snapshot_of(overlays);
        recovery.source_path = root.to_path_buf();
        save_campaign_project(&path, &recovery, None, ProjectScope::Session).unwrap();
    };
    let _ = fs::remove_file(&path);
    assert!(matches!(recovery_before_open(&path, Some(root), &project, 1.0), RecoveryBeforeOpen::Clear));

    save(vec![overlay("a", b"same")]);
    assert!(matches!(recovery_before_open(&path, Some(root), &project, 1.0), RecoveryBeforeOpen::Clear));

    save(vec![overlay("a", b"same"), overlay("b", b"only stashed")]);
    let RecoveryBeforeOpen::Ask(recovery) = recovery_before_open(&path, Some(root), &project, 1.0) else {
        panic!("a stashed tag the project lacks did not ask");
    };
    assert_eq!(stash_the_project_lacks(&recovery, &project), [("b".to_owned(), false)]);

    save(vec![overlay("a", b"a newer edit")]);
    let RecoveryBeforeOpen::Ask(recovery) = recovery_before_open(&path, Some(root), &project, 1.0) else {
        panic!("a stashed tag the project has in another version did not ask");
    };
    assert_eq!(stash_the_project_lacks(&recovery, &project), [("a".to_owned(), true)]);

    fs::write(&path, b"not a project").unwrap();
    let RecoveryBeforeOpen::SetAside(kept) = recovery_before_open(&path, Some(root), &project, 1.0) else {
        panic!("an unreadable recovery file was not kept aside");
    };
    assert_eq!(fs::read(&kept).unwrap(), b"not a project");
    assert!(!path.exists());
    let _ = fs::remove_file(&kept);
}

/// The question and each answer, end to end: a workspace whose recovery file
/// stashes rock and stone opens a project that has only stone.
#[test]
fn opening_a_project_over_a_stash_it_lacks_asks_and_does_what_was_answered() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-open-over-stash");
    let rock = kit.identity("objects/rock");
    let stone = kit.identity("objects/stone");
    let user = kit.root.join("stone-only.baboon");
    {
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
        save_user_project(&mut app, &user);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.checkpoint_campaign_project(0, 3.0).unwrap();
    }
    let stashed_bytes = fs::read(kit.recovery()).unwrap();
    let overlays_in = |path: &Path| {
        let mut ids: Vec<String> = load_campaign_project(path).unwrap().overlays.into_keys().collect();
        ids.sort();
        ids
    };
    assert_eq!(overlays_in(&kit.recovery()), [rock.clone(), stone.clone()]);
    assert_eq!(overlays_in(&user), std::slice::from_ref(&stone));

    let opening = || {
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        app.model.kits[0].parsed_tags.clear();
        app.model.kits[0].project.active = None;
        app.model.kits[0].project.pending = Some(PendingCampaignProject {
            path: user.clone(),
            snapshot: Some(load_campaign_project(&user).unwrap()),
            source: None,
        });
        app.apply_pending_campaign_project(0, 4.0, &ctx());
        let confirm = app.dialogs.get::<OpenProjectConfirm>().expect("the question");
        assert_eq!(confirm.lacking.len(), 1, "{:?}", confirm.lacking);
        assert!(confirm.lacking[0].0.contains("rock") && !confirm.lacking[0].1, "{:?}", confirm.lacking);
        // While it waits, nothing adopts or writes the recovery file.
        autosave_at(&mut app, &ctx(), 10.0);
        assert!(app.model.kits[0].project.active.is_none(), "the recovery file was adopted under the question");
        assert!(fs::read(kit.recovery()).unwrap() == stashed_bytes, "the recovery file changed under the question");
        app
    };
    let answer = |app: &mut Baboon, choice| {
        let kit = app.model.kits[0].id;
        app.apply_mods_command(ModsCommand::ResolveProjectOpen { kit, choice }, &ctx());
    };

    // Merge: the project gains rock, keeps its own stone, and the recovery
    // file follows it.
    let mut merged = opening();
    answer(&mut merged, ProjectOpenChoice::Merge);
    let mut ids: Vec<&String> = project(&merged).overlays.keys().collect();
    ids.sort();
    assert_eq!(ids, [&rock, &stone]);
    assert_eq!(project(&merged).project_path.as_deref(), Some(user.as_path()));
    assert_eq!(overlays_in(&kit.recovery()), [rock.clone(), stone.clone()]);

    // Keep Aside: the stash is kept whole under a dated name, and the project
    // opens as it is.
    fs::write(kit.recovery(), &stashed_bytes).unwrap();
    let mut kept = opening();
    answer(&mut kept, ProjectOpenChoice::SetAside);
    let kept_file = fs::read_dir(kit.recovery().parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| {
            path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                name.starts_with(kit.recovery().file_stem().unwrap().to_str().unwrap())
                    && name.contains("-kept-")
            })
        })
        .expect("the stash kept aside");
    assert!(fs::read(&kept_file).unwrap() == stashed_bytes, "the kept stash is not the stash");
    assert_eq!(overlays_in(&kit.recovery()), std::slice::from_ref(&stone));
    let _ = fs::remove_file(&kept_file);

    // Don't Open: the workspace adopts its own stash, and the project is not
    // its save target.
    fs::write(kit.recovery(), &stashed_bytes).unwrap();
    let mut cancelled = opening();
    answer(&mut cancelled, ProjectOpenChoice::Cancel);
    let mut ids: Vec<&String> = project(&cancelled).overlays.keys().collect();
    ids.sort();
    assert_eq!(ids, [&rock, &stone]);
    assert!(project(&cancelled).project_path.is_none());
    assert!(fs::read(kit.recovery()).unwrap() == stashed_bytes);
}

/// A project staged for one install and left waiting on its kit is not
/// applied when that kit mounts a different one.
#[test]
fn a_project_staged_for_another_source_is_not_applied() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-other-source");
    let user = kit.root.join("rock.baboon");
    {
        let mut app = kit.app(&["objects/rock"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        save_user_project(&mut app, &user);
    }
    let _ = fs::remove_file(kit.recovery());
    let elsewhere = kit.root.join("another-install");
    let mut app = kit.app(&["objects/rock"]);
    app.model.kits[0].parsed_tags.clear();
    app.model.kits[0].project.active = None;
    app.model.kits[0].project.pending = Some(PendingCampaignProject {
        path: user.clone(),
        snapshot: Some(load_campaign_project(&user).unwrap()),
        source: Some(elsewhere),
    });
    app.apply_pending_campaign_project(0, 2.0, &ctx());
    assert!(app.model.status.text().contains("was opened for"), "{}", app.model.status);
    assert!(app.model.kits[0].project.pending.is_none(), "taken, not left waiting");
    assert!(
        app.model.kits[0].project.active.as_ref().is_none_or(|project| project.project_path.is_none()),
        "the project did not become this kit's"
    );
    assert!(!app.model.kits[0].parsed_tags.contains_key(&key("objects/rock")), "no edits were loaded");
}

/// Opening a project hands each restored document its undo trail, and the
/// project then stops carrying that trail. The trails were applied before the
/// project was installed, so the installed project kept them as awaiting,
/// re-staged them and wrote them back.
#[test]
fn an_opened_project_stops_carrying_the_trails_its_documents_took() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-open-trails");
    let rock = kit.identity("objects/rock");
    let user = kit.root.join("rock.baboon");
    {
        let mut app = kit.app(&["objects/rock"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
        save_user_project(&mut app, &user);
    }
    assert!(load_campaign_project(&user).unwrap().history.contains_key(&rock), "the project carries rock's trail");
    let _ = fs::remove_file(kit.recovery());

    let mut app = kit.app(&["objects/rock"]);
    app.model.kits[0].parsed_tags.clear();
    app.model.kits[0].project.active = None;
    app.model.kits[0].project.pending = Some(PendingCampaignProject {
        path: user.clone(),
        snapshot: Some(load_campaign_project(&user).unwrap()),
        source: None,
    });
    app.apply_pending_campaign_project(0, 2.0, &ctx());

    let (undo, _) = app.model.kits[0].parsed_tags[&key("objects/rock")].journal.stacks();
    assert!(!undo.is_empty(), "the restored document did not get its trail");
    assert!(
        !project(&app).awaiting_restore_history.contains_key(&rock),
        "the project still carries a trail its document took"
    );
    assert!(!app.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")));
}

/// A checkpoint that overtakes a background write replaces the file instead
/// of merging into it.
///
/// The audit's WP10d-03. `checkpoint_campaign_project` cleared `save_in_flight`
/// and then blocked on the writer lock, so the write it was waiting for
/// finished, had its result thrown away for want of a matching revision, and
/// left `saved_digests` describing the file as it was *before* it. Reconciling
/// against that belief is what made the two wrong outcomes: the rows the lost
/// write added were never deleted, and the bytes it changed were skipped as
/// already matching.
#[test]
fn a_checkpoint_after_an_overtaken_write_replaces_what_the_file_holds() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-checkpoint-overtake");
    let rock = kit.identity("objects/rock");
    let mut app = kit.app(&["objects/rock", "objects/stone"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    app.checkpoint_campaign_project(0, 1.0).unwrap();
    let before = project(&app).saved_digests.clone().unwrap();

    // The write a background autosave is carrying out right now: both tags
    // stashed, rock at 0.7. Written to the file the way the worker writes it,
    // against the digests it read when it started.
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.7");
    edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
    let overtaken = app.capture_campaign_project(0, 1.5).unwrap().unwrap();
    save_campaign_project(
        &project(&app).recovery_path,
        &overtaken,
        Some(&before),
        ProjectScope::Session,
    )
    .unwrap();
    assert_eq!(
        load_campaign_project(&kit.recovery())
            .unwrap()
            .overlays
            .len(),
        2,
        "the write that is in flight put both overlays on disk"
    );
    let revision = project(&app).revision + 1;
    let active = app.model.kits[0].project.active.as_mut().unwrap();
    active.revision = revision;
    active.save_in_flight = Some(revision);
    active.pending_digests = Some(overtaken.digests());

    // Then the user takes it all back, so this checkpoint's snapshot is the
    // file as it was before that write -- except for the undo history.
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    // Stone's edit is discarded rather than retyped: a dirty document is
    // captured again, and the point is a snapshot that no longer holds it.
    app.model.kits[0].parsed_tags.remove(&key("objects/stone"));
    app.model.kits[0]
        .open_tabs
        .retain(|open| open != &key("objects/stone"));
    app.model.kits[0]
        .project
        .active
        .as_mut()
        .unwrap()
        .overlays
        .remove(&kit.identity("objects/stone"));

    let wrote = app.checkpoint_campaign_project(0, 2.0).unwrap();
    assert!(wrote, "the snapshot differs from the file, so it is written");
    let saved = load_campaign_project(&kit.recovery()).unwrap();
    assert_eq!(
        saved.overlays.keys().collect::<Vec<_>>(),
        vec![&rock],
        "the lost write's extra overlay survived a checkpoint that reconciled \
         against digests it had never seen: {:?}",
        saved.overlays.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        friction_in(&saved.overlays[&rock].bytes).map(|friction| (friction * 100.0).round() / 100.0),
        Some(0.5),
        "rock's digest matched the stale belief, so the file kept the other \
         snapshot's bytes"
    );
    // What the project believes is on disk, against the rows the file really
    // holds. `history` itself is left out: a revision counter is not stored, so
    // a read-back snapshot digests differently by design (see
    // `without_revisions`).
    let believed = app.model.kits[0]
        .project
        .active
        .as_ref()
        .unwrap()
        .saved_digests
        .clone()
        .unwrap();
    let written = without_revisions(&saved).digests();
    assert_eq!(
        believed.overlays, written.overlays,
        "the project's overlay digests do not describe the file"
    );
    assert_eq!(
        believed.history_rows, written.history_rows,
        "and neither do its history rows"
    );
}

/// A recovery file left by an earlier session is adopted, not overwritten:
/// the next session starts with its stash.
#[test]
fn a_new_session_adopts_the_recovery_file() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-adopt");
    let mut app = kit.app(&["objects/rock"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    app.checkpoint_campaign_project(0, 1.0).unwrap();

    let mut next = kit.app(&["objects/rock"]);
    next.model.kits[0].parsed_tags.clear();
    autosave_at(&mut next, &egui::Context::default(), 1.0);

    assert!(next.model.tag_has_stashed_overlay(0, &key("objects/rock")));
    assert_eq!(
        next.model.status,
        "Restored 1 stashed modification(s) from this workspace's last session"
    );
    assert!(project(&next).saved_digests.is_some(), "believed, so not rewritten");
    // Opening the tag serves it from the stash.
    assert!(next.load_campaign_overlay_for_key(0, &key("objects/rock")));
    assert_eq!(
        real_of(next.model.kits[0].parsed_tags[&key("objects/rock")].tag(), FRICTION),
        Some(0.5)
    );
}

/// A recovery file that could be neither read nor moved aside holds stashed edits
/// nobody has in memory. The autosave tick always refused to write it; every
/// checkpoint -- tab close, kit switch, export, clear stash, project open -- wrote
/// it anyway, a full rewrite. Each writer now asks the same question.
///
/// The state is set as adoption leaves it on `SetAside::Blocked`; that a failed
/// move gives `Blocked` is `a_recovery_file_that_cannot_be_moved_shuts_autosave_rather_than_writing`.
#[test]
fn a_blocked_recovery_file_is_written_by_no_checkpoint() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-blocked-checkpoint");
    let mut app = kit.app(&["objects/rock"]);
    // What was left at the recovery path: a real recovery database holding a
    // stashed edit, from a version this build cannot read -- one of the files
    // adoption could not take. A write would succeed, and replace its rows.
    let recovery = kit.recovery();
    save_campaign_project(
        &recovery,
        &snapshot_of(vec![overlay("tag:stashed", b"the only copy")]),
        None,
        ProjectScope::Session,
    )
    .unwrap();
    Connection::open(&recovery)
        .unwrap()
        .execute("UPDATE project SET version = 99 WHERE id = 1", [])
        .unwrap();
    let before = fs::read(&recovery).unwrap();
    app.model.kits[0].project.active =
        Some(ActiveCampaignProject::fresh(recovery.clone(), 0.0));
    app.model.kits[0].project.active.as_mut().unwrap().recovery_writable = false;
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    let untouched = |why: &str| {
        assert!(fs::read(&recovery).unwrap() == before, "{why} wrote over the unreadable recovery file");
    };

    assert_eq!(app.checkpoint_campaign_project(0, 2.0), Ok(false), "nothing was written");
    untouched("a checkpoint");
    autosave_at(&mut app, &egui::Context::default(), 10.0);
    untouched("the autosave tick");
    app.clear_campaign_stash(0, &ctx());
    untouched("clearing the stash");
    let _ = fs::remove_file(&recovery);
}

#[test]
fn clearing_the_stash_forgets_every_overlay_and_document() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-clear-stash");
    let mut app = kit.app(&["objects/rock", "objects/stone"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    app.checkpoint_campaign_project(0, 1.0).unwrap();
    assert_eq!(load_campaign_project(&kit.recovery()).unwrap().overlays.len(), 1);

    app.clear_campaign_stash(0, &ctx());

    assert_eq!(app.model.status, "Cleared 1 stashed modification");
    assert!(project(&app).overlays.is_empty());
    assert!(app.model.kits[0].parsed_tags.is_empty(), "documents dropped, dirty or not");
    assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());
    // The open tabs are asked for again, from the (absent) containers.
    for path in ["objects/rock", "objects/stone"] {
        assert!(app.model.kits[0].loading_tags.contains(&key(path)), "{path}");
    }
    pump_until(&mut app, "the reopened tabs' reads to land", |app| app.model.kits[0].loading_tags.is_empty());

    app.clear_campaign_stash(0, &ctx());
    assert_eq!(app.model.status, "Cleared this workspace's unsaved modifications");
}

/// A new tag lives only in its document, so clearing the stash takes its
/// browser row and tab with it rather than leaving a row that cannot load.
#[test]
fn clearing_the_stash_forgets_new_tags_rows() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-clear-stash-new");
    let mut app = kit.app(&["objects/rock"]);
    let package = "/Game/Tags/objects/fresh/fresh-point_physics";
    let entry = TagEntry {
        key: crate::core::tag_key::new_tag_entry_key(package),
        display_path: format!(r"objects\fresh\fresh.{GROUP}"),
        group_tag: group_tag("haloce_evolved", GROUP),
        group_name: Some(crate::core::source::intern_group_name(GROUP)),
        location: TagEntryLocation::NewContainer {
            template: crate::core::source::NewContainerTemplate::Derived { group: GROUP.to_owned() },
            package: package.to_owned(),
            group_tag: group_tag("haloce_evolved", GROUP),
        },
    };
    let new_key = entry.key.clone();
    app.register_in_memory_tag(entry, TagFile::new(definition("haloce_evolved", GROUP)).unwrap());
    assert!(app.model.entry_for_key_in(0, &new_key).is_some());

    app.clear_campaign_stash(0, &ctx());

    assert!(app.model.entry_for_key_in(0, &new_key).is_none(), "the new tag's row survived");
    assert!(!app.model.kits[0].open_tabs.contains(&new_key), "its tab was reopened");
    pump_until(&mut app, "the reopened tabs' reads to land", |app| app.model.kits[0].loading_tags.is_empty());
}

/// Write the user's own project, named, through the app's Save Project.
fn save_user_project(app: &mut Baboon, path: &Path) {
    // The project exists from the first autosave on.
    app.capture_campaign_project(0, 1.0).unwrap();
    app.model.kits[0].project.active.as_mut().unwrap().project_path = Some(path.to_path_buf());
    app.save_campaign_project_file(0, 2.0);
    assert_eq!(
        app.model.status,
        format!("Saved 1 modified tag(s) to {}", path.display())
    );
}

/// "Don't Save" on a stashing workspace deletes the stashed copy from the
/// recovery file, and never touches the `.baboon` the user saved.
#[test]
fn discarding_never_writes_the_user_s_project() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-discard");
    let mut app = kit.app(&["objects/rock"]);
    let rock = key("objects/rock");
    edit_field(&mut app, &rock, FRICTION, "0.5");
    app.checkpoint_campaign_project(0, 1.0).unwrap();
    let user = kit.root.join("mine.baboon");
    save_user_project(&mut app, &user);
    let user_bytes = fs::read(&user).unwrap();

    app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());
    let prompt = app
        .dialogs
        .get::<SaveChangesPrompt>()
        .expect("the prompt is up");
    assert!(prompt.can_stash);
    assert_eq!(prompt.stashed, 1);
    assert_eq!(prompt.stash_file.as_deref(), Some(kit.recovery().as_path()));

    let mut driver = PromptDriver::new();
    driver.click(&mut app, "Discard...");
    assert!(
        app.dialogs
            .get::<SaveChangesPrompt>()
            .unwrap()
            .confirm_discard,
        "the first click arms"
    );
    assert!(app.dialogs.get::<SaveChangesPrompt>().is_some());
    assert!(app.model.kits[0].open_tabs.contains(&rock));
    driver.click(&mut app, "Delete Stashed Edits");

    assert!(app.dialogs.get::<SaveChangesPrompt>().is_none());
    assert!(!app.model.kits[0].open_tabs.contains(&rock));
    assert!(!app.model.tag_has_stashed_overlay(0, &rock));
    assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());
    assert_eq!(fs::read(&user).unwrap(), user_bytes, "the user's project is untouched");
    assert_eq!(load_campaign_project(&user).unwrap().overlays.len(), 1);
}

/// "Stash for Mod" keeps the edit in the recovery file and closes; the
/// user's project keeps what was last saved into it.
#[test]
fn stashing_for_mod_keeps_the_edit_out_of_the_user_s_project() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-stash");
    let mut app = kit.app(&["objects/rock"]);
    let rock = key("objects/rock");
    edit_field(&mut app, &rock, FRICTION, "0.5");
    let user = kit.root.join("mine.baboon");
    save_user_project(&mut app, &user);
    let user_bytes = fs::read(&user).unwrap();
    edit_field(&mut app, &rock, FRICTION, "0.75");

    app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());
    PromptDriver::new().click(&mut app, "Stash for Mod");

    assert_eq!(
        app.model.status,
        format!(
            "Stashed for Export Mod. {} is unchanged until you save it",
            user.display()
        )
    );
    assert!(app.dialogs.get::<SaveChangesPrompt>().is_none());
    assert!(!app.model.kits[0].open_tabs.contains(&rock), "the close went ahead");
    let stashed = load_campaign_project(&kit.recovery()).unwrap();
    assert_eq!(
        friction_in(&stashed.overlays[&kit.identity("objects/rock")].bytes),
        Some(0.75)
    );
    assert_eq!(fs::read(&user).unwrap(), user_bytes);
    assert_eq!(
        friction_in(
            &load_campaign_project(&user).unwrap().overlays[&kit.identity("objects/rock")].bytes
        ),
        Some(0.5)
    );
}

/// The prompt's Save routes a container tag to the in-place overwrite rather
/// than the loose-file writer. With its container not mounted the overwrite
/// refuses before taking a lease, and the prompt stays up saying why.
#[test]
fn the_prompt_s_save_routes_a_container_tag_into_its_pak() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-prompt-save");
    let mut app = kit.app(&["objects/rock"]);
    let rock = key("objects/rock");
    edit_field(&mut app, &rock, FRICTION, "0.5");
    app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());

    PromptDriver::new().click(&mut app, "Save");

    let prompt = app
        .dialogs
        .get::<SaveChangesPrompt>()
        .expect("the prompt is up");

    assert_eq!(
        prompt.error.as_deref(),
        Some(r"Save failed: objects\rock.point_physics: Container provenance is stale")
    );
    assert!(app.mods.container_write_leases.is_empty(), "no lease was taken");
    assert!(app.model.kits[0].open_tabs.contains(&rock));
    assert!(app.model.kits[0].parsed_tags[&rock].dirty.is_set());
    assert!(fs::read_dir(&kit.root).unwrap().next().is_none(), "nothing written");
}

/// The export review lists every stashed tag, and what the writer does with
/// a selection it cannot build.
#[test]
fn the_export_review_lists_the_stash_and_refuses_what_it_cannot_write() {
    let _session = session_file_lock();
    let kit = CeKit::new("project-export");
    let mut app = kit.app(&["objects/rock"]);
    edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
    app.capture_campaign_project(0, 1.0).unwrap();
    let orphan = r"70706879:objects\gone";
    app.model.kits[0]
        .project.active
        .as_mut()
        .unwrap()
        .overlays
        .insert(
            orphan.to_owned(),
            kind_overlay(orphan, CampaignProjectTagKind::Existing, b"orphaned"),
        );

    app.review_changes();
    let review = app.dialogs.get::<ModExportDialog>().expect("the review opened");
    assert!(review.review_only);
    assert!(!kit.root.join("~mods").exists(), "a review creates nothing");

    app.export_mod();
    // The edited tag is compared with the game's copy on a worker, and is
    // not offered for export until that answers.
    let checking = |app: &Baboon| {
        app.dialogs.get::<ModExportDialog>().is_some_and(|dialog| {
            dialog.rows.iter().any(|row| row.kind == ModExportChange::Checking)
        })
    };
    assert!(checking(&app), "the edited tag starts out being checked");
    pump_until(&mut app, "the shipped check", |app| !checking(app));
    let dialog = app.dialogs.get::<ModExportDialog>().expect("the export opened");
    assert!(!dialog.review_only);
    assert_eq!(dialog.name, "mymod");
    assert_eq!(dialog.folder, kit.root.join("~mods"));
    assert!(dialog.folder.is_dir(), "the default destination is made");
    let mut rows: Vec<_> = dialog.rows.iter().collect();
    rows.sort_by(|a, b| a.identity.cmp(&b.identity));
    let rock = rows
        .iter()
        .find(|row| row.identity == kit.identity("objects/rock"))
        .expect("the edited tag");
    assert!(matches!(rock.kind, ModExportChange::Modified));
    assert!(rock.include);
    assert_eq!(rock.reason, None);
    assert_eq!(rock.display_path, r"objects\rock");
    let gone = rows.iter().find(|row| row.identity == orphan).expect("the orphan");
    assert!(matches!(gone.kind, ModExportChange::Unresolved));
    assert!(!gone.include, "an unresolved tag is not offered");
    assert_eq!(gone.reason.as_deref(), Some("not in this source"));
    assert_eq!(dialog.rows.len(), 2);

    let snapshot = app.dialogs.get::<ModExportDialog>().unwrap().snapshot.clone();
    let output = kit.root.join("~mods/mymod_P.utoc");
    let write = |app: &mut Baboon, included: &[&str], output: &Path| {
        let included = included.iter().map(|id| (*id).to_owned()).collect();
        app.write_reviewed_mod(&snapshot, &included, output, &ctx());
        app.model.status.text().to_owned()
    };
    assert_eq!(write(&mut app, &[], &output), "Nothing selected to export");
    // The tag left out is counted, not passed over in silence: a
    // selection none of which resolved says so rather than "nothing
    // selected".
    let status = write(&mut app, &[orphan], &output);
    assert!(status.starts_with("None of the 1 selected tag(s) could be resolved"), "{status}");
    // An existing tag whose container is not mounted is passed over the same
    // way (QUIRK: reported as unresolved rather than as unwritable).
    let rock_identity = kit.identity("objects/rock");
    let status = write(&mut app, &[rock_identity.as_str()], &output);
    assert!(
        status.starts_with("None of the 1 selected tag(s) could be resolved"),
        "an unmounted container's tag is passed over: {status}"
    );
    assert!(!output.exists());
    // A destination whose folder cannot be made is refused first.
    fs::write(kit.root.join("blocker"), b"").unwrap();
    let status = write(&mut app, &[rock_identity.as_str()], &kit.root.join("blocker/x.utoc"));
    assert!(status.starts_with("Could not create "), "{status}");

    // And a loose kit is not a Campaign Evolved source at all.
    let loose = LooseKit::new("project-export-loose", "halo3_mcc");
    let mut app = Baboon::for_test();
    loose.install(&mut app);
    assert_eq!(
        write(&mut app, &[rock_identity.as_str()], &loose.base.join("out/x.utoc")),
        "Export Mod is only for Campaign Evolved containers"
    );
    app.export_mod();
    assert!(app.dialogs.get::<ModExportDialog>().is_none());
    assert_eq!(app.model.status, "Export Mod is only for Campaign Evolved containers");
}

/// A Save As copy remembers which shipped tag it was copied from across
/// the project file. A project an older build wrote has no table for it,
/// and loads with no origins rather than failing.
#[test]
fn a_copy_s_origin_round_trips_through_the_project() {
    let path = unique_temp_dir("copy-origin").join("project.baboon");
    let copy = CampaignProjectOverlay {
        kind: CampaignProjectTagKind::New,
        copied_from: Some(r"6374726b:objects\props\crate".to_owned()),
        ..overlay(r"6374726b:objects\props\crate_copy", &[1, 2, 3])
    };
    let plain = overlay(r"6374726b:objects\props\barrel", &[4]);
    let snapshot = CampaignProjectSnapshot {
        game: GameId::CampaignEvolved,
        source_path: PathBuf::from("Paks"),
        selected_identity: None,
        tabs: Vec::new(),
        overlays: HashMap::from([
            (copy.identity.clone(), copy.clone()),
            (plain.identity.clone(), plain.clone()),
        ]),
        history: BTreeMap::new(),
        folders: BTreeSet::new(),
    };
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

    let loaded = load_campaign_project(&path).unwrap();
    assert_eq!(loaded.overlays[&copy.identity].copied_from, copy.copied_from);
    assert_eq!(loaded.overlays[&plain.identity].copied_from, None);

    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE overlay_origins")
        .unwrap();
    let older = load_campaign_project(&path).unwrap();
    assert_eq!(older.overlays[&copy.identity].copied_from, None);
    assert_eq!(older.overlays.len(), 2);
}

/// A stashed copy comes back wrapped in its source's `.uasset`, wherever
/// this mount put the source. With the source gone it is not restored with
/// some other tag's wrapper, which would bind it to that tag's assets.
#[test]
fn a_restored_copy_is_wrapped_in_its_source_or_not_at_all() {
    let definitions = crate::core::bundled::locate_definitions_root();
    let tag = TagFile::new(definitions.join("haloce_evolved/camera_track.json")).unwrap();
    let group_tag = tag.header.group_tag;
    let source = TagEntry {
        key: "ublock:pakchunk3:objects/props/crate".to_owned(),
        display_path: r"objects\props\crate.camera_track".to_owned(),
        group_tag,
        group_name: Some("camera_track".into()),
        location: TagEntryLocation::Container {
            container: 3,
            rel_path: "Tags/objects/props/crate-camera_track.ubulk".to_owned(),
        },
    };
    let (source_identity, ..) = campaign_entry_project_parts(&source).unwrap();
    let bytes = tag.write_to_bytes().unwrap();
    let copy = CampaignProjectOverlay {
        identity: format!(r"{group_tag:08x}:objects\props\crate_copy"),
        group_tag,
        logical_path: r"objects\props\crate_copy".to_owned(),
        kind: CampaignProjectTagKind::New,
        package: Some("/Game/Tags/objects/props/crate_copy-camera_track".to_owned()),
        digest: overlay_digest(&bytes),
        bytes: Arc::new(bytes),
        copied_from: Some(source_identity.clone()),
    };
    let mounted = |entries: Vec<TagEntry>| {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "copy origin".to_owned(),
            names: TagNameIndex::load_game(&definitions, GameId::CampaignEvolved).unwrap(),
            game: Some(GameId::CampaignEvolved),
            tree: crate::core::source::build_tree(&entries),
            group_tree: crate::core::source::build_group_tree(&entries),
            entries: entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::IoStoreContainerSet {
                root: PathBuf::from("C:/copy-origin/Paks"),
                containers: Vec::new(),
                index: Arc::new(crate::core::source::ContainerTagIndex::default()),
                packages: Arc::new(crate::core::source::ContainerPackageIndex::default()),
                shipped: Arc::new(crate::core::source::ShippedTagIndex::default()),
            }, Vec::new())
        });
        app
    };

    let app = mounted(vec![source]);
    match app.model.new_overlay_entry(0, &copy) {
        OverlayAdoption::Ready(entry, _) => match entry.location {
            TagEntryLocation::NewContainer {
                template:
                    NewContainerTemplate::Copy {
                        container,
                        rel_path,
                        source,
                    },
                ..
            } => {
                assert_eq!(container, 3, "found where this mount put it");
                assert_eq!(rel_path, "Tags/objects/props/crate-camera_track.uasset");
                assert_eq!(source, source_identity);
            }
            _ => panic!("restored without its source's wrapper"),
        },
        OverlayAdoption::Failed(reason) => panic!("not restored: {reason}"),
        _ => panic!("not restored"),
    }

    let app = mounted(Vec::new());
    match app.model.new_overlay_entry(0, &copy) {
        OverlayAdoption::Failed(reason) => {
            assert!(reason.contains("not in the mounted paks"), "{reason}")
        }
        _ => panic!("a copy without its source must not be restored"),
    }
}
/// A unique path shaped like a recovery file, so concurrent tests cannot
/// collide on it.
fn recovery_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        // Named the way `campaign_recovery_path` names it, so the assertions
        // about what survives are about a real recovery file.
        "{CAMPAIGN_RECOVERY_STEM}-{label}-{}-{}.baboon",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ))
}

/// What the app used to do with a recovery file it could not read: treat it as
/// absent, so the first autosave replaced the only copy of the user's stashed
/// edits. Now the bytes are moved out of the autosave target's way first, and
/// the path is left free for the new session.
#[test]
fn a_recovery_file_that_cannot_be_read_is_kept_rather_than_replaced() {
    let path = recovery_path("unreadable");
    let stashed = b"every stashed edit in this workspace";
    fs::write(&path, stashed).unwrap();

    // The loader really does fail on it, which is the branch that used to
    // collapse into "no recovery file".
    assert!(
        load_campaign_project_upgrading(&path).is_err(),
        "a file of junk loaded cleanly"
    );

    let kept = match set_recovery_file_aside(&path, 1_700_000_000.0) {
        SetAside::Moved(kept) => kept,
        other => panic!("a readable-path file was {other:?}"),
    };

    assert!(!path.exists(), "the autosave target still holds the old bytes");
    assert_eq!(fs::read(&kept).unwrap(), stashed, "the bytes were not kept");
    let _ = fs::remove_file(&kept);
}

/// Two failures in the same second must not stack onto one file: the second
/// set-aside would delete the first one's preserved edits.
#[test]
fn a_second_unreadable_recovery_file_does_not_clobber_the_first() {
    let path = recovery_path("twice");
    fs::write(&path, b"second").unwrap();
    let first = match set_recovery_file_aside(&path, 1_700_000_000.0) {
        SetAside::Moved(kept) => kept,
        other => panic!("{other:?}"),
    };
    fs::write(&path, b"first").unwrap();
    let second = match set_recovery_file_aside(&path, 1_700_000_000.0) {
        SetAside::Moved(kept) => kept,
        other => panic!("{other:?}"),
    };

    assert_ne!(first, second, "both were set aside to the same name");
    assert_eq!(fs::read(&first).unwrap(), b"second");
    assert_eq!(fs::read(&second).unwrap(), b"first");
    let _ = fs::remove_file(&first);
    let _ = fs::remove_file(&second);
}

/// Nothing at the path is the ordinary case — a first session — and it is not
/// a loss: autosave must stay on.
#[test]
fn an_absent_recovery_file_is_nothing_to_preserve() {
    assert!(matches!(
        set_recovery_file_aside(&recovery_path("absent"), 1.0),
        SetAside::Nothing
    ));
}

/// The finding's own scenario, end to end: a recovery file written by a newer
/// Baboon loads as an error, and the workspace that cannot read it must still
/// not lose it. The bytes go to a sibling with the same prefix, which
/// `is_campaign_recovery_file` already recognises as Baboon's own, so it is
/// never offered as a project file in the meantime.
#[test]
fn a_recovery_file_from_a_newer_version_is_preserved_not_replaced() {
    let path = recovery_path("newer");
    let snapshot = snapshot_of(vec![overlay("a", b"the only copy")]);
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
    {
        let connection = Connection::open(&path).unwrap();
        connection
            .execute("UPDATE project SET version = 99 WHERE id = 1", [])
            .unwrap();
    }

    let error = load_campaign_project_upgrading(&path)
        .expect_err("a version this build does not know loads anyway");
    assert!(error.contains("version"), "{error}");

    let kept = match set_recovery_file_aside(&path, 2.0) {
        SetAside::Moved(kept) => kept,
        other => panic!("{other:?}"),
    };
    assert!(is_campaign_recovery_file(&kept), "{kept:?} lost its identity");
    let reopened = Connection::open(&kept).unwrap();
    let rows: i64 = reopened
        .query_row("SELECT COUNT(*) FROM overlays", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 1, "the preserved file is missing its stashed overlay");

    let _ = fs::remove_file(&kept);
}

/// The one case where moving the file aside is impossible — the directory
/// will not take a rename — and the answer is to stop writing, not to gamble:
/// `Blocked` is what turns this workspace's autosave off.
// The mode bits are a unix idea; on Windows the same experiment needs a
// read-only file attribute, which is not what this path is about.
#[cfg(unix)]
#[test]
fn a_recovery_file_that_cannot_be_moved_shuts_autosave_rather_than_writing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::core::test_kits::unique_temp_path("recovery-locked");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("campaign_evolved_recovery-locked.baboon");
    fs::write(&path, b"stashed edits").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();

    let outcome = set_recovery_file_aside(&path, 1.0);
    let unwritable = std::fs::rename(&path, dir.join("moved-aside.baboon")).is_err();
    // Restore the mode before asserting, so a failure never leaves a
    // read-only directory in the temp folder for the next run to trip on.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    if !unwritable {
        // Running as root, or a file system that ignores the mode: there is
        // nothing here to check. The rename the protection relies on is
        // impossible to make fail.
        eprintln!("directory was writable despite mode 0500; skipping");
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    assert!(matches!(outcome, SetAside::Blocked), "{outcome:?}");
    assert_eq!(fs::read(&path).unwrap(), b"stashed edits", "the file was touched");
    let _ = fs::remove_dir_all(&dir);
}

/// A file that can be read *and* adopted is left exactly where it is: the
/// protection must not become a habit of moving live files.
#[test]
fn an_adoptable_recovery_file_is_left_alone() {
    let path = recovery_path("readable");
    let snapshot = snapshot_of(vec![overlay("a", b"kept")]);
    save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

    let (loaded, _) = load_campaign_project_upgrading(&path).expect("a file this wrote loads");

    assert_eq!(loaded.overlays.len(), 1);
    assert!(path.is_file(), "an adopted file was moved");
    let _ = fs::remove_file(&path);
}
