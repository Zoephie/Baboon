//! Making, copying, renaming and porting tag files of the 1999 Halo CE tools,
//! which are named by the folder they are in and by their own header. With
//! `BLAM_TEST_SPEARTEST` naming a folder of split tags; each test works on a
//! few of its tags in a temporary folder.

use super::speartest::{entry, kit, opened};
use super::*;
use crate::app::browser::bulk::BulkRequest;
use crate::app::browser::selection::BulkAction;
use crate::app::import::tags::TagImportDialog;
use crate::app::shell::LockKind;
use crate::app::tag_ops::NewTagDialog;
use crate::core::folder_merge::Choice;
use std::collections::BTreeMap;

const PICKUP: &str = "h warthog pickup";
const OBJECT: &str = r"objects\h warthog pickup";
const MODEL: &str = r"models\h warthog pickup";
const ANIMATIONS: &str = r"models.animations\h warthog pickup";

fn file(root: &Path, tag: &str) -> PathBuf {
    root.join(crate::core::tag_path::to_relative(tag))
}

/// A folder holding the pickup's object, and the model and animations it
/// references; `None` without the real tags.
fn pickup(name: &str) -> Option<PathBuf> {
    let from = kit()?;
    let root = temp_dir(name);
    for tag in [OBJECT, MODEL, ANIMATIONS] {
        std::fs::create_dir_all(file(&root, tag).parent().unwrap()).unwrap();
        std::fs::copy(file(&from, tag), file(&root, tag)).unwrap();
    }
    Some(root)
}

fn open(h: &mut Harness, root: &Path) {
    h.app.install_loaded_source(opened(root));
}

/// Every file under `root`, by its tag path.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|item| item.file_type().is_file())
        .map(|item| {
            let path = crate::core::tag_path::relative_tag_path(item.path().strip_prefix(root).unwrap());
            (path, std::fs::read(item.path()).unwrap())
        })
        .collect()
}

/// Every tag's header holds the name of its file, by which the folder is known
/// and the tools find the tag.
fn assert_headers_name_their_files(root: &Path) {
    for (path, bytes) in files(root) {
        let stored = bytes[4..36].split(|&byte| byte == 0).next().unwrap();
        assert_eq!(String::from_utf8_lossy(stored), crate::core::tag_path::name(&path), "{path}");
    }
    assert_eq!(opened(root).game, Some(GameId::HaloCeSpeartest));
}

/// The names `tag` references of `group`.
fn references(root: &Path, tag: &str, group: [u8; 4]) -> Vec<String> {
    let source = opened(root);
    crate::app::references::read_entry_dependencies(&source.source, &entry(&source, tag))
        .expect("its references")
        .into_iter()
        .filter(|reference| reference.group_tag == u32::from_be_bytes(group))
        .map(|reference| reference.rel_path)
        .collect()
}

fn settle(h: &mut Harness, what: &str) {
    frames_until(h, what, |h| h.app.tag_ops.folder_refactor.is_none());
}

/// Type `name` into the Rename or Duplicate dialog and apply it.
fn name_it(h: &mut Harness, name: &str) {
    h.app.dialogs.get_mut::<RenameTagState>().expect("the dialog is open").new_path_input = name.to_owned();
    h.app.begin_rename_tag(&h.ctx.clone());
}

#[test]
fn renaming_a_tag_renames_its_header_and_every_reference() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-rename") else { return };
    assert_eq!(references(&root, OBJECT, *b"mode"), [PICKUP]);
    open(&mut h, &root);
    let key = entry(&opened(&root), MODEL).key;
    h.app.open_rename_tag(&key);
    let state = h.app.dialogs.get::<RenameTagState>().expect("Rename opens");
    assert_eq!((state.new_path_input.as_str(), state.extension.as_str()), (PICKUP, ""));
    // A dot is part of the name.
    name_it(&mut h, "st.hog");
    settle(&mut h, "the rename");

    let paths: Vec<_> = files(&root).into_keys().collect();
    assert_eq!(paths, [ANIMATIONS, r"models\st.hog", OBJECT], "{}", h.app.model.status);
    assert_headers_name_their_files(&root);
    assert_eq!(references(&root, OBJECT, *b"mode"), ["st.hog"]);
    assert_eq!(references(&root, OBJECT, *b"antr"), [PICKUP], "the animations of that name are another tag");
    let source = h.app.model.kits[0].source.as_ref().unwrap();
    assert!(source.all_entries.iter().any(|entry| entry.display_path == r"models\st.hog"));
}

#[test]
fn a_name_or_folder_a_1999_tag_cannot_have_changes_nothing() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-refused") else { return };
    let before = files(&root);
    open(&mut h, &root);
    let model = entry(&opened(&root), MODEL);

    h.app.open_rename_tag(&model.key);
    name_it(&mut h, &"a".repeat(32));
    assert!(h.app.model.status.text().contains("at most 31 bytes"), "{}", h.app.model.status);
    assert!(h.app.dialogs.get::<RenameTagState>().is_some(), "still open, to try another name");
    h.app.dialogs.close::<RenameTagState>();

    for elsewhere in [r"units\hog", r"models\old\hog"] {
        h.app.start_tag_rename_job(root.clone(), model.clone(), elsewhere.to_owned(), LockKind::Move, "Moving tag");
        settle(&mut h, "the refused move");
        assert!(h.app.model.status.text().contains("stays in its group's folder"), "{}", h.app.model.status);
    }

    h.app.open_loose_folder_rename(Path::new("models"), "models");
    assert!(h.app.dialogs.get::<LooseFolderRenameState>().is_none());
    assert_eq!(h.app.model.status.text(), crate::core::group_folders::GROUP_FOLDER_MESSAGE);
    let stamp = h.app.model.kit_stamp();
    h.app.open_bulk_rename(BulkRequest {
        stamp,
        pane: String::new(),
        keys: vec![format!("{}models", crate::app::browser::state::FOLDER_PANE_PREFIX)],
        action: BulkAction::Rename,
        destination: None,
    });
    assert_eq!(h.app.model.status.text(), crate::core::group_folders::GROUP_FOLDER_MESSAGE);
    assert_eq!(files(&root), before);
}

/// The object can't be written, so the model keeps its name too.
#[test]
fn a_referrer_that_cannot_be_written_undoes_the_rename() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-rollback") else { return };
    let before = files(&root);
    let object = file(&root, OBJECT);
    let writable = std::fs::metadata(&object).unwrap().permissions();
    let mut locked = writable.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&object, locked).unwrap();
    open(&mut h, &root);
    let model = entry(&opened(&root), MODEL);
    h.app.start_tag_rename_job(root.clone(), model, r"models\hog".to_owned(), LockKind::Rename, "Renaming tag");
    settle(&mut h, "the rename");
    std::fs::set_permissions(&object, writable).unwrap();
    assert_eq!(files(&root), before, "{}", h.app.model.status);
}

#[test]
fn copies_hold_their_own_names() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-copies") else { return };
    open(&mut h, &root);
    let key = entry(&opened(&root), MODEL).key;

    h.app.open_duplicate_tag(&key);
    assert_eq!(h.app.dialogs.get::<RenameTagState>().unwrap().new_path_input, format!("{PICKUP}_copy"));
    name_it(&mut h, "st.copy");
    let listed = |h: &Harness| h.app.model.source().is_some_and(|source| source.entries.iter().any(|entry| entry.display_path == r"models\st.copy"));
    for _ in 0..1000 {
        if listed(&h) {
            break;
        }
        h.frame(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(listed(&h), "no duplicate: {}", h.app.model.status);

    // Into the folder it is in, so under a name of its own.
    let request = BulkRequest {
        stamp: h.app.model.kit_stamp(),
        pane: String::new(),
        keys: vec![key],
        action: BulkAction::Copy,
        destination: Some(root.join("models")),
    };
    h.app.run_browser_bulk(request, true, &h.ctx.clone());
    settle(&mut h, "the copy");

    let paths: Vec<_> = files(&root).into_keys().collect();
    let numbered = format!("{MODEL} (1)");
    assert_eq!(paths, [ANIMATIONS, MODEL, numbered.as_str(), r"models\st.copy", OBJECT], "{}", h.app.model.status);
    assert_headers_name_their_files(&root);
    assert_eq!(references(&root, OBJECT, *b"mode"), [PICKUP], "still the original's");
}

#[test]
fn save_as_names_the_copy_and_keeps_it_in_its_groups_folder() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-save-as") else { return };
    let before = files(&root);
    open(&mut h, &root);
    let key = entry(&opened(&root), MODEL).key;
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the model", |h| h.app.model.kits[0].parsed_tags.contains_key(&key));

    h.app.save_tag_as_to(&key, &root.join("objects").join("hog"));
    assert!(h.app.model.status.text().contains("stays in its group's folder"), "{}", h.app.model.status);
    h.app.save_tag_as_to(&key, &root.join("models").join("a".repeat(32)));
    assert!(h.app.model.status.text().contains("at most 31 bytes"), "{}", h.app.model.status);
    assert_eq!(files(&root), before);

    h.app.save_tag_as_to(&key, &root.join("models").join("st.saved"));
    frames_until(&mut h, "the copy", |h| h.app.model.status.text().starts_with("Saved as "));
    assert!(files(&root).contains_key(r"models\st.saved"));
    assert_headers_name_their_files(&root);
}

#[test]
fn a_new_tag_goes_in_its_groups_folder() {
    let mut h = Harness::new();
    let Some(root) = pickup("speartest-new") else { return };
    open(&mut h, &root);
    h.app.open_new_tag_dialog_in_folder(Some("models"));
    let dialog = h.app.dialogs.get_mut::<NewTagDialog>().expect("New Tag opens");
    assert_eq!(dialog.game, GameId::HaloCeSpeartest);
    assert_eq!(dialog.groups[dialog.selected_group].name, "models", "the folder is the group");
    assert_eq!(dialog.rel_path, "");
    dialog.rel_path = r"objects\hog".to_owned();
    h.app.create_new_tag();
    let dialog = h.app.dialogs.get_mut::<NewTagDialog>().expect("refused");
    assert!(dialog.error.as_deref().is_some_and(|error| error.contains("stays in its group's folder")), "{:?}", dialog.error);

    // A group with no folder yet, too.
    dialog.selected_group = dialog.groups.iter().position(|group| group.name == "units.bipeds").expect("the group");
    dialog.rel_path = "st.new".to_owned();
    h.app.create_new_tag();
    assert!(h.app.dialogs.get::<NewTagDialog>().is_none(), "{:?}", h.app.dialogs.get::<NewTagDialog>().unwrap().error);
    assert!(files(&root).contains_key(r"units.bipeds\st.new"));
    assert_headers_name_their_files(&root);
    let source = opened(&root);
    let made = entry(&source, r"units.bipeds\st.new");
    crate::core::source::read_entry(&source.source, &made).expect("the new tag reads");
}

/// Open Port Tags for the open kit on `picked`, and wait for what it is.
fn port(h: &mut Harness, picked: &Path) {
    h.app.open_port_tags_dialog(None);
    h.app.set_import_source(picked, &h.ctx.clone());
    pump_until(&mut h.app, "the source", |app| app.dialogs.get::<TagImportDialog>().is_some_and(|dialog| !dialog.resolving));
}

#[test]
fn tags_are_ported_between_1999_kits() {
    let mut h = Harness::new();
    let Some(from) = pickup("speartest-port-from") else { return };
    let to = temp_dir("speartest-port-to");
    std::fs::create_dir(to.join("models")).unwrap();
    let cyborg = r"models\cyborg";
    std::fs::copy(file(&kit().unwrap(), cyborg), file(&to, cyborg)).unwrap();
    open(&mut h, &to);

    // One tag, under another name.
    port(&mut h, &file(&from, MODEL));
    let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
    assert!(dialog.is_copy(), "{}", dialog.source_game_note);
    assert_eq!(dialog.destination_rel, MODEL);
    dialog.destination_rel = r"models\st.hog".to_owned();
    dialog.destination_touched = true;
    import(&mut h);
    assert!(files(&to).contains_key(r"models\st.hog"));
    assert_headers_name_their_files(&to);

    // Every tag, one of them already there and different.
    std::fs::copy(file(&to, r"models\st.hog"), file(&to, MODEL)).unwrap();
    port(&mut h, &from);
    import(&mut h);
    let ported = files(&to);
    let kept = format!("{MODEL}_2");
    for tag in [OBJECT, MODEL, ANIMATIONS, &kept] {
        assert!(ported.contains_key(tag), "{tag}: {:?}", ported.keys());
    }
    assert_eq!(references(&to, OBJECT, *b"mode"), [format!("{PICKUP}_2")], "the object's own model");
}

/// Check and run the port, keeping both where a tag is in the way.
fn import(h: &mut Harness) {
    h.app.check_copy_import();
    pump_until(&mut h.app, "the review", |app| !app.dialogs.get::<TagImportDialog>().unwrap().copy.checking);
    let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
    assert_eq!(dialog.error, None);
    let review = dialog.copy.review.as_mut().expect("a review");
    for index in 0..review.items.len() {
        review.choose(index, Choice::KeepBoth);
    }
    h.app.begin_tag_import();
    pump_until(&mut h.app, "the port", |app| !app.dialogs.get::<TagImportDialog>().unwrap().copy.applying);
    assert_eq!(h.app.dialogs.get::<TagImportDialog>().unwrap().error, None);
}

/// A 1999 tag's header reads as a later Halo CE tag's, so without its name to
/// tell it apart it would be copied into a Halo CE kit as it is.
#[test]
fn a_1999_tag_is_not_ported_into_another_game() {
    let mut h = Harness::new();
    let Some(from) = pickup("speartest-port-ce") else { return };
    let kit = LooseKit::new("speartest-into-ce", "haloce_mcc");
    kit.install(&mut h.app);
    port(&mut h, &file(&from, MODEL));
    let dialog = h.app.dialogs.get::<TagImportDialog>().unwrap();
    assert_eq!(dialog.source_game, GameId::HaloCeSpeartest);
    assert!(!dialog.is_copy() && !dialog.conversion_supported());
}
