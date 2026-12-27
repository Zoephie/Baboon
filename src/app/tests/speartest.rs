//! Tags of the 1999 Halo CE tools in the whole app: their folder opened by
//! what is in it, every group's pane drawn, references followed into group
//! folders, a model previewed and an edit saved. With `BLAM_TEST_SPEARTEST`
//! naming a folder of split tags, which is only read.

use super::*;
use crate::app::editor::reference_target_missing;
use crate::app::export::{extract_animations_for_entry, extract_geometry_for_entry};
use crate::app::model_preview::ModelShading;
use crate::app::tests::model_preview::{Drawn, PageOf};
use crate::core::source::{load_folder, scan_folder_subtree_entries, store};
use blam_tags::game::Game;
use blam_tags::tag_files::TagFilesBackend as _;

pub(super) fn kit() -> Option<PathBuf> {
    let root = crate::core::test_kits::kit_tags(GameId::HaloCeSpeartest);
    if !root.is_dir() {
        crate::core::test_kits::skip_missing("BLAM_TEST_SPEARTEST", &root);
        return None;
    }
    Some(root)
}

/// The folder at `root` as Open Folder loads it, with every tag listed.
pub(super) fn opened(root: &Path) -> LoadedSourceData {
    let definitions = locate_definitions_root();
    let shared = TagNameIndex::load_from_definitions(&definitions);
    let mut source = load_folder(root, &shared, &definitions, &[]).expect("the folder opens");
    let entries = scan_folder_subtree_entries(root, Path::new(""), &source.names).expect("a scan");
    source.entries = entries.clone().into();
    source.all_entries = entries.into();
    source
}

pub(super) fn entry(source: &LoadedSourceData, path: &str) -> TagEntry {
    source.entries.iter().find(|entry| entry.display_path == path).unwrap_or_else(|| panic!("no {path}")).clone()
}

#[test]
fn a_1999_folder_is_known_by_its_tags_and_names_them_without_their_group_folder() {
    let Some(root) = kit() else { return };
    let source = opened(&root);
    assert_eq!(source.game, Some(GameId::HaloCeSpeartest));
    assert!(source.entries.len() > 100);
    for entry in &source.entries {
        let TagEntryLocation::LooseFile(path) = &entry.location else { panic!("{} is a file", entry.key) };
        let name = store::tag_file_name(&source.source, entry);
        assert_eq!(source.source.tag_file_path(&name).as_deref(), Some(path.as_path()), "{}", entry.display_path);
        assert_eq!(source.source.tag_file_name_from_path(path), Some(name.clone()), "{}", entry.display_path);
        assert_eq!(crate::app::browser::entry_rel_path(entry), name.name, "{}", entry.display_path);
    }
}

/// The references of every tag, looked for as the reference rows do and as
/// Open does: both find the same ones, and most are there.
#[test]
fn references_are_followed_into_their_groups_folder() {
    let Some(root) = kit() else { return };
    let mut h = Harness::new();
    let source = opened(&root);
    let (names, entries) = (source.names.clone(), source.entries.shared());
    let mut wanted = HashSet::new();
    for entry in entries.iter() {
        let read = crate::app::references::read_entry_dependencies(&source.source, entry).expect("its references");
        wanted.extend(read.into_iter().map(|reference| (reference.group_tag, reference.rel_path)));
    }
    h.app.install_loaded_source(source);
    let mut found = 0;
    for (group, name) in &wanted {
        let missing = reference_target_missing(Some(&names), Some(&root), Some(GameId::HaloCeSpeartest), *group, name);
        let key = h.app.reference_entry_key(0, *group, name);
        assert_eq!(key.is_err(), missing, "{name}: {key:?}");
        if let Ok(key) = key {
            assert!(entries.iter().any(|entry| entry.key == key), "{key} is spelled as the scan spells it");
            found += 1;
        }
    }
    eprintln!("{found} of {} references found", wanted.len());
    assert!(found * 2 > wanted.len(), "{found} of {}", wanted.len());
}

#[test]
fn a_tag_of_every_group_opens_and_draws() {
    let Some(root) = kit() else { return };
    let mut h = Harness::new();
    let source = opened(&root);
    let mut groups = HashSet::new();
    let picked: Vec<TagEntry> = source.entries.iter().filter(|entry| groups.insert(entry.group_tag)).cloned().collect();
    h.app.install_loaded_source(source);
    let active = h.app.model.active;
    for entry in &picked {
        h.app.select_entry(entry.key.clone(), &h.ctx.clone());
        frames_until(&mut h, &entry.display_path, |h| h.app.model.kits[active].parsed_tags.contains_key(&entry.key));
        fixture::expand_all(&mut h.app, &entry.key);
        h.idle(4);
        let name = crate::core::tag_path::name(&entry.display_path);
        assert!(h.painted_contains(name), "{} is on screen", entry.display_path);
        assert!(!h.app.model.kits[active].parsed_tags[&entry.key].dirty.is_set(), "{}", entry.display_path);
        h.app.kit_and_view(active).drop_document(&entry.key);
    }
    eprintln!("{} groups drawn", picked.len());
}

/// An edit is saved over the tag's own file, in a copy of one group's folder,
/// and reads back.
#[test]
fn an_edited_tag_saves_in_place() {
    let Some(kit) = kit() else { return };
    let root = smoke::bases::temp_dir("speartest-save");
    std::fs::create_dir(root.join("models")).unwrap();
    std::fs::copy(kit.join("models").join("cyborg"), root.join("models").join("cyborg")).unwrap();
    let before = std::fs::read(root.join("models").join("cyborg")).unwrap();

    let mut h = Harness::new();
    let source = opened(&root);
    assert_eq!(source.game, Some(GameId::HaloCeSpeartest));
    let entry = entry(&source, r"models\cyborg");
    h.app.install_loaded_source(source);
    h.app.select_entry(entry.key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the model", |h| h.app.model.kits[0].parsed_tags.contains_key(&entry.key));

    let document = h.app.model.kits[0].parsed_tags.get_mut(&entry.key).unwrap();
    let committed = document.test_edit(|tag| {
        let (block, count) = tag
            .root()
            .fields()
            .find_map(|field| field.as_block().filter(|block| !block.is_empty()).map(|block| (field.name().to_owned(), block.len())))
            .expect("a block with elements");
        blam_tags::tag_files::tag_group_editing::delete_block_element(tag, &block, count - 1);
    });
    h.app.commit_documents(0, vec![(entry.key.clone(), committed)]);
    let output = h.app.save_tag_by_key(&entry.key).expect("it saves");
    assert_eq!(output, root.join("models").join("cyborg"));
    let after = std::fs::read(&output).unwrap();
    assert!(after.len() < before.len(), "one element less: {} then {}", before.len(), after.len());
    let kit = h.app.model.kits[0].source.as_ref().unwrap();
    crate::core::source::read_entry(&kit.source, &entry).expect("the saved tag reads back");

    let files: Vec<_> = std::fs::read_dir(root.join("models")).unwrap().flatten().map(|file| file.file_name()).collect();
    assert_eq!(files, ["cyborg"]);
}

#[test]
fn a_model_and_its_animations_are_extracted_for_every_tools_version() {
    let Some(root) = kit() else { return };
    let source = opened(&root);
    let model = entry(&source, r"models\cyborg");
    let animations = entry(&source, r"models.animations\cyborg");
    for target in [Game::Halo1, Game::Halo2, Game::Halo3] {
        let out = smoke::bases::temp_dir("speartest-extract");
        let said = extract_geometry_for_entry(&source.source, &model, &out, target).expect("its geometry");
        eprintln!("{said}");
        let said = extract_animations_for_entry(&source.source, &animations, &out, target).expect("its animations");
        eprintln!("{said}");
        let files = walkdir::WalkDir::new(&out).into_iter().flatten().filter(|file| file.file_type().is_file());
        let extensions: HashSet<String> =
            files.filter_map(|file| Some(file.path().extension()?.to_str()?.to_ascii_lowercase())).collect();
        assert!(extensions.contains("jms") && extensions.iter().any(|extension| extension.starts_with("jm") && extension != "jms"), "{extensions:?}");
    }
}

/// A model on its Model Preview tab, by the 1999 game's look and the plain
/// one. `BABOON_APP_SHOTS` names a folder for pictures of the app.
#[cfg(any(target_os = "macos", windows))]
/// The page of `path`, previewed.
fn previewed(root: &Path, path: &str, shading: ModelShading) -> Option<(Drawn, PageOf)> {
    let mut drawn = Drawn::new()?;
    drawn.h.frame(Vec::new());
    drawn.h.app.model.prefs.viewport.shading = shading;
    let source = opened(root);
    // Alone: the page is found by how its path ends, as `collision models\cyborg` does.
    let entries = [entry(&source, path)];
    drawn.h.app.install_loaded_source(source);
    let key = crate::app::tests::shots::open_model_page(&mut drawn.h, &entries, path);
    let page = PageOf { kit: drawn.h.app.model.active_kit_id(), key };
    drawn.settle(&page, path);
    Some((drawn, page))
}

/// Models, an object and the tags one is made of, each with its cards.
#[test]
fn models_and_objects_preview_in_both_looks() {
    let Some(root) = kit() else { return };
    for path in [r"models\cyborg", r"models\tree tall", r"objects\npc deck chief", r"units.bipeds\c armor light", r"items.weapons\h shotgun", r"objects\c energy sword", r"objects\fuel rod rocket", r"objects\h warthog pickup", r"objects\h unit flag", r"objects\h defoliant projector", r"objects\rifle tracer"] {
        if !root.join(path.replace('\\', "/")).is_file() {
            continue;
        }
        for shading in [ModelShading::GameShaders, ModelShading::Textured] {
            let Some((mut drawn, _)) = previewed(&root, path, shading) else { return };
            assert!(!drawn.h.painted.iter().any(|text| text.contains("Every card is hidden")), "{path} has no cards");
            drawn.shoot(&format!("speartest-{}-{shading:?}", path.replace(['\\', ' '], "-")));
        }
    }
}

/// A clip of the model's animations plays, and moves it.
#[test]
fn an_animation_plays_in_the_preview() {
    let Some(root) = kit() else { return };
    let Some((mut drawn, page)) = previewed(&root, r"models\cyborg", ModelShading::GameShaders) else { return };
    let entries = page.of(&drawn.h).shown().and_then(|shown| shown.object.as_ref()).map_or(0, |object| object.entries.len());
    assert!(entries > 0, "the cyborg lists no animations");
    let decoded = |h: &Harness| page.of(h).object.animation.clip.is_some();
    page.of_mut(&mut drawn.h).object.animation.pick(Some(0));
    drawn.until("the clip decodes", decoded);
    let playback = &page.of(&drawn.h).object.animation;
    assert!(playback.playing && playback.error.is_none(), "{:?}", playback.error);
    drawn.until("the clip runs", |h| page.of(h).object.animation.time > 0.0);
    drawn.shoot("speartest-cyborg-playing");
}
