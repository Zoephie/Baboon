//! What kind of tag an entry is, and which browser actions it supports: app-wide predicates, not tree code.

use super::*;

/// Build the reference-input string for a tag entry — `"fourcc:back\\slash"`
/// (group four-CC + extension-less backslash path) — matching the format
/// [`choose_tag_reference_input`] produces, for use as a drag payload.
pub(in crate::app) fn entry_reference_input(entry: &TagEntry) -> String {
    format_tag_reference_input(entry.group_tag, &entry_rel_path(entry))
}

/// An entry's tag path without its group extension: `objects\props\crate`,
/// or its name alone in a 1999 group folder (`cyborg` of `models\cyborg`).
pub(in crate::app) fn entry_rel_path(entry: &TagEntry) -> String {
    if let Some(name) = entry_group_folder_name(entry) {
        return name.to_owned();
    }
    tag_path::without_extension(&entry.display_path).to_owned()
}

/// The name of a tag kept in its group's folder, as references hold it;
/// `None` for every other game's tags.
pub(in crate::app) fn entry_group_folder_name(entry: &TagEntry) -> Option<&str> {
    crate::core::group_folders::name_in_group_folder(&entry.display_path, entry.group_name.as_deref()?)
}

/// A path on disk as this host spells it. A root the user typed can mix
/// separators on Windows; shown, it should not. Tag paths are shown as they
/// are, never through this.
pub(in crate::app) fn native_display_path(path: &str) -> String {
    let separator = std::path::MAIN_SEPARATOR.to_string();
    path.replace(['\\', '/'], &separator)
}

/// The file an entry is on disk, for a drag that may leave Baboon and land
/// on Sapien. Cache and container tags have none.
pub(in crate::app) fn entry_loose_file(entry: &TagEntry) -> Option<PathBuf> {
    match &entry.location {
        TagEntryLocation::LooseFile(path) => Some(path.clone()),
        _ => None,
    }
}

/// True when the tag lives *inside* a container source (a monolithic cache or a
/// mounted UE5 IoStore pak set) rather than as a standalone loose file. These are
/// the sources for which "Extract raw tag..." is meaningful: it pulls the embedded
/// tag out to a self-describing standalone file. Loose-file tags are already on
/// disk, so they have nothing to extract.
pub(in crate::app) fn is_embedded_tag_entry(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::Monolithic { .. } | TagEntryLocation::Container { .. }
    )
}

/// Whether the tag can be renamed or moved. A loose tag moves on disk, a
/// container tag writes a renamed override container, and a brand-new container
/// tag rewrites its in-memory entry — the only way to correct a path typed into
/// the New Tag dialog. A monolithic cache tag has no writable path at all.
pub(in crate::app) fn supports_rename_menu(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::LooseFile(_)
            | TagEntryLocation::Container { .. }
            | TagEntryLocation::NewContainer { .. }
    )
}

/// Whether the context-menu duplicate has a writable on-disk provider. A
/// monolithic cache and an unsaved NewContainer have no destination bytes that
/// this action is allowed to create.
pub(in crate::app) fn supports_duplicate_menu(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::LooseFile(_) | TagEntryLocation::Container { .. }
    )
}

/// Whether this tag may be deleted.
///
/// A loose tag is a file, so it is always offered — the delete moves it into a
/// recoverable trash folder. A container tag rewrites the game's own pak, so it
/// is offered only for copies recorded in the duplicate ledger; `deletable` is
/// that ledger, narrowed to the containers this workspace has mounted.
pub(in crate::app) fn supports_delete_menu(
    entry: &TagEntry,
    deletable: Option<&HashSet<String>>,
) -> bool {
    match &entry.location {
        TagEntryLocation::LooseFile(_) => true,
        TagEntryLocation::Container { .. } => {
            deletable.is_some_and(|keys| keys.contains(&entry.key))
        }
        TagEntryLocation::NewContainer { .. } | TagEntryLocation::Monolithic { .. } => false,
    }
}

pub(in crate::app) fn tag_tab_label(entry: &TagEntry) -> String {
    tag_path::name(&entry.display_path).to_owned()
}

pub(in crate::app) fn tag_file_name(entry: &TagEntry) -> String {
    match tag_path::name(&entry.display_path) {
        "" => "tag".to_owned(),
        name => name.to_owned(),
    }
}

pub(in crate::app) fn tag_file_stem(entry: &TagEntry) -> String {
    Path::new(&tag_file_name(entry))
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tag")
        .to_owned()
}

/// The folder a tag's file goes in, relative to an output folder. Display
/// paths are tag paths separated by `\`, which `Path` splits only on Windows,
/// so they are split as tag paths and only then made into a host path.
pub(in crate::app) fn tag_display_parent(entry: &TagEntry) -> PathBuf {
    // A display path may be spelled with either separator (a container's
    // entries use `/`), so it is read as typed input first.
    let path = tag_path::from_input(&entry.display_path);
    tag_path::parent(&path).map(tag_path::to_relative).unwrap_or_default()
}

/// Where a tag's JSON dump goes, relative to an output folder: its tag path
/// as nested folders, with `.json` after the tag's own extension.
pub(in crate::app) fn tag_json_relative_path(entry: &TagEntry) -> PathBuf {
    tag_path::to_relative(&format!("{}.json", tag_path::from_input(&entry.display_path)))
}

/// What "Extract bitmap source" does, where its menu items offer it.
pub(in crate::app) const BITMAP_SOURCE_HOVER: &str = "Write the source image the bitmap was imported from as a \
     .tif that tool bitmaps can import again. Existing files are left alone.";

pub(in crate::app) fn is_bitmap_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"bitm")
}

pub(in crate::app) fn is_bitmap_tag(entry: &TagEntry) -> bool {
    is_bitmap_group(entry.group_tag)
        || entry.group_name.as_deref() == Some("bitmap")
        || display_path_ends_with(entry, "bitmap")
}

/// Whether an entry's file name carries `extension`, without lowercasing the whole display
/// path to find out. Three such checks run per entry in the extract scan, which runs every
/// frame a folder menu is open -- so the temporary copies went with them (WP04c-01).
///
/// Equivalent to `path.to_ascii_lowercase().ends_with(".x")`: both require the dot, both
/// fold only `A–Z`, and the extension is what follows the last one.
fn display_path_ends_with(entry: &TagEntry, extension: &str) -> bool {
    tag_path::split_extension(&entry.display_path)
        .is_some_and(|(_, tail)| tail.eq_ignore_ascii_case(extension))
}

/// A group as its FOURCC and the name its game gives it. Games reuse FOURCCs
/// and names for other groups (Halo CE's `mode` is named `model`, the name
/// every later game gives `hlmt`), so a check names both, and a tag matches
/// only when its own game agrees: an entry's `group_name` is its kit's game's
/// name for its group.
pub(in crate::app) type GameGroup = (&'static [u8; 4], &'static str);

/// Whether `group_tag`, which its game calls `name`, is one of `groups`.
/// Without a name nothing says which group a FOURCC is, so it is none of them.
pub(in crate::app) fn group_in(group_tag: u32, name: Option<&str>, groups: &[GameGroup]) -> bool {
    let Some(name) = name else {
        return false;
    };
    let fourcc = group_tag.to_be_bytes();
    groups
        .iter()
        .any(|(tag, member)| **tag == fourcc && *member == name)
}

/// Whether `entry`'s group, as its game names it, is one of `groups`.
pub(in crate::app) fn entry_group_in(entry: &TagEntry, groups: &[GameGroup]) -> bool {
    group_in(entry.group_tag, entry.group_name.as_deref(), groups)
}

/// The groups that *are* render geometry: H2+ `render_model`, Halo CE's
/// legacy `model` (`mode` there, which previews through the same path) and
/// its `gbxmodel`. Deliberately not `hlmt` — a model tag has no geometry of
/// its own, only a reference to one of these.
pub(in crate::app) const RENDER_GEOMETRY_GROUPS: &[GameGroup] = &[
    (b"mode", "render_model"),
    (b"mode", "model"),
    (b"mode", "models"),
    (b"mod2", "gbxmodel"),
];

/// Collision geometry: `collision_model`, Halo CE's `model_collision_geometry`.
pub(in crate::app) const COLLISION_GROUPS: &[GameGroup] = &[
    (b"coll", "collision_model"),
    (b"coll", "model_collision_geometry"),
];

const MODEL_GROUP: GameGroup = (b"hlmt", "model");
const PHYSICS_MODEL_GROUP: GameGroup = (b"phmo", "physics_model");

/// An entry of `group` with no name, for tests of checks that go by FOURCC.
#[cfg(test)]
pub(in crate::app) fn unnamed_entry_of(group: [u8; 4]) -> TagEntry {
    TagEntry {
        key: String::new(),
        display_path: String::new(),
        group_tag: u32::from_be_bytes(group),
        group_name: None,
        location: crate::core::source::TagEntryLocation::LooseFile(std::path::PathBuf::new()),
    }
}

pub(in crate::app) fn is_render_model_tag(entry: &TagEntry) -> bool {
    entry_group_in(entry, RENDER_GEOMETRY_GROUPS)
}

pub(in crate::app) fn is_hlsl_include_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"hlsl")
}

pub(in crate::app) fn is_hlsl_include_tag(entry: &TagEntry) -> bool {
    is_hlsl_include_group(entry.group_tag)
        || entry.group_name.as_deref() == Some("hlsl_include")
        || display_path_ends_with(entry, "hlsl_include")
}

/// The groups the animation extractor reads its graph from: the graph
/// itself, a model, Halo CE's `antr`, and any object, whose model it follows
/// (blam-tags `resolve_animation_inputs`). A render model is not one: it
/// names no animation graph, so the extractor refused it every time the menu
/// offered it. Objects are told by `game`'s group ancestry.
pub(in crate::app) fn supports_animation_extraction(entry: &TagEntry, game: Option<GameId>) -> bool {
    entry_group_in(
        entry,
        &[
            (b"jmad", "model_animation_graph"),
            MODEL_GROUP,
            (b"antr", "model_animations"),
            (b"antr", "models.animations"),
        ],
    ) || crate::app::editor::is_object_family_group(entry.group_tag, game)
}

/// Model geometry an entry exports: a model, its render, collision or
/// physics geometry, or Halo CE's gbxmodel.
fn is_model_geometry_entry(entry: &TagEntry) -> bool {
    entry_group_in(entry, &[MODEL_GROUP, PHYSICS_MODEL_GROUP])
        || entry_group_in(entry, RENDER_GEOMETRY_GROUPS)
        || entry_group_in(entry, COLLISION_GROUPS)
}

pub(in crate::app) fn supports_tag_extract_menu(entry: &TagEntry, game: Option<GameId>) -> bool {
    let group_tag = entry.group_tag;
    supports_tag_geometry_extraction(entry)
        || supports_bsp_geometry_extraction(group_tag)
        || supports_scenario_geometry_extraction(group_tag)
        || supports_particle_geometry_extraction(group_tag)
        || supports_animation_extraction(entry, game)
        || supports_tag_import_info_extraction(entry)
        // The same predicates the folder menu counts with, so a tag known by
        // group name or extension alone is offered here what its folder's
        // "Extract Bitmaps (n)" already counted it in.
        || is_bitmap_tag(entry)
        || crate::app::editor::is_sound_group(group_tag)
        || crate::app::editor::is_material_shader_tag(entry)
        || is_hlsl_include_tag(entry)
}

pub(in crate::app) fn supports_tag_geometry_extraction(entry: &TagEntry) -> bool {
    is_model_geometry_entry(entry)
}

/// A single structure BSP exports to one ASS. Kept apart from
/// [`supports_tag_geometry_extraction`] because the menu wording differs
/// — a BSP is level geometry, not a model — and because the two land in
/// different arms of `extract_geometry_for_entry`.
pub(in crate::app) fn supports_bsp_geometry_extraction(group_tag: u32) -> bool {
    group_tag.to_be_bytes().as_slice() == b"sbsp"
}

/// A standalone mission script tag (`hsc*`).
pub(in crate::app) fn is_script_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"hsc*")
}

/// A scenario exports every BSP it references, one file each.
pub(in crate::app) fn supports_scenario_geometry_extraction(group_tag: u32) -> bool {
    group_tag.to_be_bytes().as_slice() == b"scnr"
}

/// A particle_model exports to a `.jmi` manifest plus one JMS per object
/// it was imported from — not a single file — so it gets its own wording
/// rather than joining [`supports_tag_geometry_extraction`].
pub(in crate::app) fn supports_particle_geometry_extraction(group_tag: u32) -> bool {
    blam_tags::is_particle_model_group(group_tag)
}

/// The groups that carry an import-info stream. Not the geometry list:
/// Halo CE's gbxmodel, model and collision geometry carry none, so the item
/// always failed on them.
pub(in crate::app) fn supports_tag_import_info_extraction(entry: &TagEntry) -> bool {
    entry_group_in(
        entry,
        &[
            MODEL_GROUP,
            (b"mode", "render_model"),
            (b"coll", "collision_model"),
            PHYSICS_MODEL_GROUP,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::filter::tests::entry;

    #[test]
    fn reference_input_uses_fourcc_and_backslash_path_without_extension() {
        let e = entry("objects\\weapons\\rifle\\rifle.weapon", *b"weap");
        // "weap" four-CC, backslash path, extension stripped.
        assert_eq!(
            entry_reference_input(&e),
            "weap:objects\\weapons\\rifle\\rifle"
        );
    }

    /// An entry of `group` in `game`, named as that game names it.
    fn game_entry(game: GameId, group: [u8; 4]) -> TagEntry {
        let group_tag = u32::from_be_bytes(group);
        let name = crate::app::help::bundled_group_hierarchy(Some(game))
            .name(group_tag)
            .map(crate::core::source::intern_group_name);
        assert!(
            name.is_some(),
            "{game:?} has no {}",
            String::from_utf8_lossy(&group)
        );
        TagEntry {
            key: format!("file:a.{group_tag:08x}"),
            display_path: "a".to_owned(),
            group_tag,
            group_name: name,
            location: TagEntryLocation::LooseFile(PathBuf::from("a")),
        }
    }

    #[test]
    fn tag_extract_menu_covers_every_group_with_an_asset_extractor() {
        for (game, group) in [
            (GameId::HaloReach, b"hlmt"),
            (GameId::HaloReach, b"mode"),
            (GameId::HaloCe, b"mode"),
            (GameId::HaloCe, b"mod2"),
            (GameId::HaloReach, b"coll"),
            (GameId::HaloCe, b"coll"),
            (GameId::HaloReach, b"phmo"),
            (GameId::HaloReach, b"jmad"),
            (GameId::HaloCe, b"antr"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{game:?} {}",
                String::from_utf8_lossy(group)
            );
        }
        // Per-asset extraction moved into this menu, so the button has to enable
        // for these groups too — otherwise the items are unreachable.
        for (game, group) in [
            (GameId::HaloReach, b"bitm"),
            (GameId::Halo4, b"mats"),
            (GameId::HaloReach, b"hlsl"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // Level geometry: a BSP exports one ASS, and a scenario exports one per
        // BSP it references. The scenario's *script* items still sit inline
        // rather than in this menu, but its geometry item lives here, so the
        // menu must enable for both groups.
        for group in [b"sbsp", b"scnr"] {
            assert!(
                supports_tag_extract_menu(&game_entry(GameId::HaloReach, *group), Some(GameId::HaloReach)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A particle_model exports its source JMI plus one JMS per object.
        // `pmdf` is Halo 3 / Reach / Halo 4; `PRTM` is Halo 2's unrelated
        // tag of the same name, which routes through the same menu item.
        for (game, group) in [(GameId::HaloReach, b"pmdf"), (GameId::Halo2, b"PRTM")] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A tag no extractor reads must leave it disabled. (A weapon used to
        // stand in here, but Extract animations follows an object's model.)
        assert!(!supports_tag_extract_menu(
            &game_entry(GameId::HaloReach, *b"effe"),
            Some(GameId::HaloReach),
        ));
        // A model FOURCC its game doesn't name as one, or doesn't name at all,
        // is not a model: the FOURCC alone says nothing.
        let mut renamed = game_entry(GameId::HaloReach, *b"mode");
        renamed.group_name = Some("structure_meta".into());
        assert!(!supports_tag_geometry_extraction(&renamed));
        renamed.group_name = None;
        assert!(!supports_tag_geometry_extraction(&renamed));
    }
}
