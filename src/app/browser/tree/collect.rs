//! Collecting and counting the tag keys under a tree node.

use super::*;

pub(in crate::app) fn collect_tag_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_tag_keys_into(node, entries, &mut keys);
    keys
}

/// Every tag key under a whole folder tree: its own tags, then each
/// subfolder's.
pub(in crate::app) fn collect_tree_tag_keys(tree: &TagTree, entries: &[TagEntry]) -> Vec<String> {
    let mut keys: Vec<String> = tree
        .entries
        .iter()
        .filter_map(|&index| entries.get(index))
        .map(|entry| entry.key.clone())
        .collect();
    for child in &tree.children {
        collect_tag_keys_into(child, entries, &mut keys);
    }
    keys
}

/// How many tags [`collect_tag_keys`] would list, without cloning a key.
pub(in crate::app) fn count_tag_keys(node: &TagTreeNode, entries: &[TagEntry]) -> usize {
    node.entries.iter().filter(|&&index| index < entries.len()).count()
        + node
            .children
            .iter()
            .map(|child| count_tag_keys(child, entries))
            .sum::<usize>()
}

/// The keys of the tags beneath `node`, depth first, that `keep` accepts.
fn collect_keys_where(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keep: &impl Fn(&TagEntry) -> bool,
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && keep(entry)
        {
            keys.push(entry.key.clone());
        }
    }
    for child in &node.children {
        collect_keys_where(child, entries, keep, keys);
    }
}

pub(in crate::app) fn collect_tag_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &|_| true, keys);
}

/// A folder node's tag path for display. Falls back to the node's own label
/// for a node with no relative path, so the root still names itself in a
/// confirmation.
pub(super) fn folder_display_path(node: &TagTreeNode) -> String {
    let rel = tag_path::relative_tag_path(&node.rel_path);
    if rel.is_empty() {
        node.label.clone()
    } else {
        rel
    }
}

/// Keys beneath `node` for tags the container actually ships.
///
/// Deliberately narrower than [`collect_tag_keys`]: the extraction reads each
/// tag's shipped payload back out of the mounted `.ucas`, so an entry authored
/// in this session has nothing to read and is silently skipped by the worker.
/// Counting those would put a number in the menu that the run then fails to
/// deliver, so they are excluded here and the label reports what will be written.
pub(in crate::app) fn collect_container_tag_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_container_tag_keys_into(node, entries, &mut keys);
    keys
}

pub(super) fn collect_container_tag_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &|entry| matches!(entry.location, TagEntryLocation::Container { .. }), keys);
}

/// How many tags beneath `node` come out of a monolithic cache.
///
/// Only the count is wanted, not the keys: the import filters the cache by name
/// prefix on the worker thread, so carrying a list of thousands of keys through
/// a context menu would be work done twice. The number is what the menu says.
pub(in crate::app) fn count_cache_tags(node: &TagTreeNode, entries: &[TagEntry]) -> usize {
    let mut count = node
        .entries
        .iter()
        .filter_map(|&index| entries.get(index))
        .filter(|entry| matches!(entry.location, TagEntryLocation::Monolithic { .. }))
        .count();
    for child in &node.children {
        count += count_cache_tags(child, entries);
    }
    count
}

pub(in crate::app) fn collect_bitmap_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_bitmap_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_bitmap_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &is_bitmap_tag, keys);
}

pub(in crate::app) fn collect_sound_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_sound_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_sound_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &|entry| crate::app::editor::is_sound_group(entry.group_tag), keys);
}

pub(in crate::app) fn collect_hlsl_include_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_hlsl_include_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_material_shader_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_material_shader_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_material_shader_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &crate::app::editor::is_material_shader_tag, keys);
}

pub(in crate::app) fn collect_hlsl_include_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    collect_keys_where(node, entries, &is_hlsl_include_tag, keys);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::filter::tests::entry;

    #[test]
    fn folder_hlsl_include_collector_finds_nested_include_entries() {
        let entries = vec![
            entry("rasterizer\\hlsl\\ssao.hlsl_include", *b"hlsl"),
            entry("rasterizer\\hlsl\\post\\tonemap.hlsl_include", *b"hlsl"),
            entry("rasterizer\\bitmaps\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let rasterizer = tree
            .children
            .iter()
            .find(|node| node.label == "rasterizer")
            .expect("rasterizer folder");

        assert_eq!(
            collect_hlsl_include_keys(rasterizer, &entries),
            vec![
                "rasterizer\\hlsl\\ssao.hlsl_include".to_owned(),
                "rasterizer\\hlsl\\post\\tonemap.hlsl_include".to_owned(),
            ]
        );
    }

    #[test]
    fn folder_material_shader_collector_finds_nested_material_shader_entries() {
        let entries = vec![
            entry(
                "shaders\\material_shaders\\decals\\base.material_shader",
                *b"mats",
            ),
            entry(
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader",
                *b"mats",
            ),
            entry("shaders\\material_shaders\\decals\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let shaders = tree
            .children
            .iter()
            .find(|node| node.label == "shaders")
            .expect("shaders folder");

        assert_eq!(
            collect_material_shader_keys(shaders, &entries),
            vec![
                "shaders\\material_shaders\\decals\\base.material_shader".to_owned(),
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader".to_owned(),
            ]
        );
    }
}
