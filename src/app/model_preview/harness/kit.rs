//! Where a test finds a game's editing kit, and the preview of one of its
//! tags as the panel loads it.
//!
//! Every kit test asks [`kit_root`] or [`kit_source`], so a kit that is not
//! set up skips the test the same way everywhere, with a line that names the
//! variable to set. A kit's root is its `tags` folder, named by an
//! environment variable, never a path on one machine.

use crate::core::format::TagNameIndexExt as _;
use std::path::{Path, PathBuf};

use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
use crate::core::format::TagNameIndex;
use crate::core::game::GameId;
use crate::core::source::{TagEntry, TagEntryLocation, TagSource};

/// The variable that names `game`'s editing kit's `tags` folder.
fn kit_variable(game: GameId) -> &'static str {
    crate::core::test_kits::kit_var(game)
        .unwrap_or_else(|| panic!("no editing kit variable for {game:?}"))
}

/// `game`'s editing kit's `tags` folder, or `None` (saying which variable to
/// set) when its variable is unset, empty or not a folder, so the test skips.
pub(in crate::app::model_preview) fn kit_root(game: GameId) -> Option<PathBuf> {
    let variable = kit_variable(game);
    let root = std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    match root {
        Some(root) if root.is_dir() => Some(root),
        _ => {
            eprintln!("kit skipped: set {variable} to a {game:?} editing kit's tags folder");
            None
        }
    }
}

/// `game`'s editing kit as a loose-folder source, read against this
/// repository's definitions, or `None` as [`kit_root`] skips.
pub(in crate::app::model_preview) fn kit_source(game: GameId) -> Option<TagSource> {
    Some(kit_source_at(kit_root(game)?, game))
}

/// `game`'s tags folder `root` as a loose source, read with the bundled
/// definitions.
pub(in crate::app::model_preview) fn kit_source_at(root: impl Into<PathBuf>, game: GameId) -> TagSource {
    TagSource::LooseFolder {
        root: root.into(),
        game: Some(game),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    }
}

/// A reader of `game`'s kit tags by path, extension and group, as the
/// shader resolvers ask for them, read with the bundled definitions; `None`
/// as [`kit_root`] skips.
pub(in crate::app::model_preview) fn kit_read(
    game: GameId,
) -> Option<impl Fn(&str, &str, &[u8; 4]) -> Option<blam_tags::TagFile>> {
    let root = kit_root(game)?;
    let definitions = crate::core::bundled::locate_definitions_root();
    Some(move |path: &str, extension: &str, group: &[u8; 4]| {
        let file = root.join(format!("{}.{extension}", path.replace('\\', "/")));
        crate::core::source::read_tag_at_path(
            &file,
            Some(game),
            Some(&definitions),
            u32::from_be_bytes(*group),
        )
        .ok()
    })
}

/// The preview of the kit tag at `path`, as the panel loads it.
pub(in crate::app::model_preview) fn kit_preview(
    root: impl AsRef<Path>,
    game: GameId,
    path: &str,
    extension: &str,
    group: [u8; 4],
) -> ModelPreviewData {
    kit_preview_with(
        root,
        game,
        path,
        extension,
        group,
        &PreviewLoadSettings::default(),
    )
}

/// [`kit_preview`] with the panel's load settings given.
pub(in crate::app::model_preview) fn kit_preview_with(
    root: impl AsRef<Path>,
    game: GameId,
    path: &str,
    extension: &str,
    group: [u8; 4],
    settings: &PreviewLoadSettings,
) -> ModelPreviewData {
    try_kit_preview_with(root, game, path, extension, group, settings)
        .unwrap_or_else(|error| panic!("{error}"))
}

/// [`kit_preview_with`], with a tag that will not read or load as an error
/// naming it rather than a panic: a gate that covers many objects reports the
/// one that failed and goes on.
pub(in crate::app::model_preview) fn try_kit_preview_with(
    root: impl AsRef<Path>,
    game: GameId,
    path: &str,
    extension: &str,
    group: [u8; 4],
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    let root = root.as_ref();
    let definitions_root = crate::core::bundled::locate_definitions_root();
    let names = kit_names(&definitions_root, game)
        .map_err(|error| format!("{game:?} tag names: {error}"))?;
    let source = TagSource::LooseFolder {
        root: root.to_path_buf(),
        game: Some(game),
        definitions_root,
    };
    let key = format!("{path}.{extension}");
    let tag = load_referenced_tag_from_source(&source, path, extension, group)
        .map_err(|error| format!("{game:?} {key}: {error}"))?;
    let entry = kit_entry(root, path, extension, group);
    load_model_preview(&tag, &entry, &names, Some(&source), settings)
        .map_err(|error| format!("{game:?} {key}: {error}"))
}

/// `game`'s tag names under `definitions_root`, read once per test thread: a
/// sweep loads a preview per object, and each read parses the whole index.
/// A failed read is not kept, and is tried again.
pub(in crate::app::model_preview) fn kit_names(
    definitions_root: &Path,
    game: GameId,
) -> anyhow::Result<std::rc::Rc<TagNameIndex>> {
    thread_local! {
        static NAMES: std::cell::RefCell<std::collections::HashMap<(PathBuf, GameId), std::rc::Rc<TagNameIndex>>> =
            std::cell::RefCell::default();
    }
    let key = (definitions_root.to_path_buf(), game);
    if let Some(known) = NAMES.with(|names| names.borrow().get(&key).cloned()) {
        return Ok(known);
    }
    let names = std::rc::Rc::new(TagNameIndex::load_game(definitions_root, game)?);
    NAMES.with(|known| known.borrow_mut().insert(key, std::rc::Rc::clone(&names)));
    Ok(names)
}

/// The entry of the loose tag `path` with `extension` under the kit's `tags`
/// folder `root`, as the tag tree would list it.
pub(in crate::app::model_preview) fn kit_entry(
    root: &Path,
    path: &str,
    extension: &str,
    group: [u8; 4],
) -> TagEntry {
    let key = format!("{path}.{extension}");
    TagEntry {
        display_path: key.clone(),
        group_tag: u32::from_be_bytes(group),
        group_name: Some(crate::core::source::intern_group_name(extension)),
        location: TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    }
}

/// `game`'s kit as a source and the entry of its tag `rel` (`/`-separated,
/// with its extension) of `group`, as the tag tree would list it; `None` as
/// [`kit_root`] skips.
pub(in crate::app::model_preview) fn kit_tag(
    game: GameId,
    rel: &str,
    group: [u8; 4],
) -> Option<(TagSource, TagEntry)> {
    let root = kit_root(game)?;
    let (path, extension) = rel
        .rsplit_once('.')
        .unwrap_or_else(|| panic!("{rel} has no extension"));
    let entry = kit_entry(&root, path, extension, group);
    Some((kit_source_at(root, game), entry))
}

/// Every tag under `folder`, inside the kit's `tags` folder `root`, whose
/// file has `extension`: tag paths relative to `root`, `\`-separated,
/// without the extension, sorted so a sweep reads them in one order.
pub(in crate::app::model_preview) fn tags_under(
    root: &Path,
    folder: &Path,
    extension: &str,
) -> Vec<String> {
    let mut tags = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|known| known == extension) {
                let relative = path.strip_prefix(root).unwrap_or(&path).with_extension("");
                tags.push(relative.to_string_lossy().replace('/', "\\"));
            }
        }
    }
    tags.sort();
    tags
}

/// Every `extension` tag of `game`'s kit through `check`, which says what is
/// wrong with each (nothing when all is well); a check that panics fails its
/// tag. Asserts the kit held some and none failed; skips as [`kit_source`]
/// does.
pub(in crate::app::model_preview) fn sweep(
    game: GameId,
    extension: &str,
    check: impl Fn(&TagSource, &str) -> Vec<String>,
) {
    let Some(source) = kit_source(game) else {
        return;
    };
    let TagSource::LooseFolder { root, .. } = &source else {
        unreachable!("a kit is a loose folder")
    };
    let tags = tags_under(root, root, extension);
    let mut failures = Vec::new();
    for reference in &tags {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&source, reference))) {
            Ok(found) => failures.extend(found.into_iter().map(|failure| format!("{reference}: {failure}"))),
            Err(_) => failures.push(format!("{reference}: panicked")),
        }
    }
    assert!(!tags.is_empty(), "no {extension} tags in the {game:?} kit");
    assert!(
        failures.is_empty(),
        "{} of {}:\n{}",
        failures.len(),
        tags.len(),
        failures.join("\n")
    );
}
