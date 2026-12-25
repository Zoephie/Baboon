//! Field-path traversal and search-filter preparation.

use super::*;

/// A field path with every `#ordinal` and `[element]` subscript dropped, so
/// paths that differ only in which element is selected (or in ordinal
/// spelling) name the same schema node. Borrows when there is nothing to strip.
pub(in crate::app) fn strip_node_indices(path: &str) -> std::borrow::Cow<'_, str> {
    blam_tags::tag_files::tag_field_locator::strip_indices(path, false)
}

/// Whether a tag supports filtering its field tree from Find. Shader/material
/// tags are excluded because they use the dedicated grid surface rather than
/// the block tree; every other tag (including sound tags, which have a full
/// field tree below their audition surface) supports it.
pub(in crate::app) fn supports_field_search(entry: &TagEntry, groups: &TagGroupTable) -> bool {
    !(is_material_tag(entry) || is_material_shader_tag(entry) || is_shader_tag(entry, groups))
}

/// Build the visible field set for Find's optional filter mode using the same
/// targets and matching options as the occurrence index.
pub(in crate::app) fn compute_find_field_filter(
    tag: &TagFile,
    names: &TagNameIndex,
    docs: Option<&DefDocs>,
    query: &str,
    look_in: FindLookIn,
    match_case: bool,
    whole_word: bool,
) -> FieldFilter {
    let mut walk = FindFilterWalk {
        names,
        plans: FindPlans::new(docs, query, match_case, whole_word),
        look_in,
        canon: String::new(),
        visible_paths: std::collections::HashSet::new(),
    };
    walk.collect(tag.root(), false);
    FieldFilter {
        visible_paths: walk.visible_paths,
    }
}

/// Keep showing the shader grids `occurrences` matched in `tag_key` (their paths run
/// `<struct>/@grid/...`): the filter walk reads fields, not what a grid shows, so a
/// grid whose only matches are its texts would otherwise be hidden.
pub(in crate::app) fn show_find_grid_matches(
    filter: &mut FieldFilter,
    occurrences: &[crate::app::search::FindOccurrence],
    tag_key: &str,
) {
    let mut last: Option<&str> = None;
    for hit in occurrences.iter().filter(|hit| hit.tag_key == tag_key) {
        let Some((root, _)) = hit.field_path.split_once("/@grid/") else { continue };
        // A grid's matches are consecutive: its ancestors are in once.
        if last == Some(root) {
            continue;
        }
        last = Some(root);
        let mut path = strip_node_indices(root).into_owned();
        while !path.is_empty() && !filter.visible_paths.contains(&path) {
            filter.visible_paths.insert(path.clone());
            match path.rfind('/') {
                Some(slash) => path.truncate(slash),
                None => break,
            }
        }
    }
}

/// A manual Replace pass filters by its captured cells, including fields
/// whose replacement no longer contains the query. Open their ancestors too.
pub(in crate::app) fn captured_find_field_filter(
    cells: &crate::app::search::FindMatchingCells,
    tag_key: &str,
) -> FieldFilter {
    let mut visible_paths = std::collections::HashSet::new();
    for (key, path, kind) in cells {
        if key != tag_key || kind.string_row().is_some() { continue; }
        let mut path = strip_node_indices(path).into_owned();
        while !path.is_empty() {
            visible_paths.insert(path.clone());
            if let Some(slash) = path.rfind('/') { path.truncate(slash); }
            else { break; }
        }
    }
    FieldFilter { visible_paths }
}

/// One filter walk. `canon` is the canonical path of the node being visited,
/// grown and truncated in place; every element of a block shares its
/// canonical paths, so most visits find theirs already recorded and allocate
/// nothing.
struct FindFilterWalk<'a> {
    names: &'a TagNameIndex,
    plans: FindPlans<'a>,
    look_in: FindLookIn,
    canon: String,
    visible_paths: std::collections::HashSet<String>,
}

impl FindFilterWalk<'_> {
    fn mark_visible(&mut self) {
        if !self.visible_paths.contains(self.canon.as_str()) {
            self.visible_paths.insert(self.canon.clone());
        }
    }

    fn collect(&mut self, tag_struct: TagStruct<'_>, under_matched_container: bool) -> bool {
        let plan = self.plans.plan(&tag_struct);
        let mut any = false;
        if self.look_in.includes_blocks() {
            for (index, entry) in plan.entries.iter().enumerate() {
                if !matches!(entry, DefEntry::Explanation { .. }) {
                    continue;
                }
                let matches = plan.doc_title_matches[index] || plan.doc_body_matches[index];
                if matches || under_matched_container {
                    // Same form as `documentation_path`.
                    let len = self.canon.len();
                    if len > 0 {
                        self.canon.push('/');
                    }
                    let _ = std::fmt::Write::write_fmt(
                        &mut self.canon,
                        format_args!("@documentation {index}"),
                    );
                    self.mark_visible();
                    self.canon.truncate(len);
                    any = true;
                }
            }
        }
        for (field, field_plan) in tag_struct.fields().zip(&plan.fields) {
            let parent_len = self.canon.len();
            if parent_len > 0 {
                self.canon.push('/');
            }
            self.canon.push_str(&field_plan.clean);
            let is_block = field_plan.is_block;
            let label_enabled = if is_block {
                self.look_in.includes_blocks()
            } else {
                self.look_in.includes_field_names()
            };
            let label_matches = label_enabled && field_plan.label_matches;
            let value_matches = !is_block
                && self.look_in.includes_values()
                && self.field_value_matches(&field);
            let node_matches = label_matches || value_matches;
            let child_under_matched = under_matched_container || (is_block && label_matches);
            let mut child_matches = false;

            if let Some(nested) = field.as_struct() {
                child_matches |= self.collect(nested, child_under_matched);
            } else if let Some(block) = field.as_block() {
                for index in 0..block.len() {
                    if let Some(element) = block.element(index) {
                        child_matches |= self.collect(element, child_under_matched);
                    }
                }
            } else if let Some(array) = field.as_array() {
                for index in 0..array.len() {
                    if let Some(element) = array.element(index) {
                        child_matches |= self.collect(element, child_under_matched);
                    }
                }
            }

            if node_matches || child_matches || under_matched_container {
                self.mark_visible();
            }
            self.canon.truncate(parent_len);
            any |= node_matches || child_matches;
        }
        any
    }

    fn field_value_matches(&self, field: &TagField<'_>) -> bool {
        if field.field_type() == TagFieldType::Data {
            // Find's filter has always matched the scalar summary for data.
            // The summary needs its size only, including for text data.
            return field.as_data().is_some_and(|bytes| self.plans.matches(&format!("data [{} bytes]", bytes.len())));
        }
        field.value().is_some_and(|value| self.plans.matches(&format_foundation_scalar_value(self.names, &value)))
    }
}

/// Per-pane temporary request emitted by a filtered block header. Kept under
/// the field-edit scope so split views of the same tag cannot consume each
/// other's jump.
pub(in crate::app) fn find_filter_block_jump_id(view_scope: &str, tag_key: &str) -> egui::Id {
    egui::Id::unique(("field_edit", view_scope, tag_key, "find_filter_block_jump"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::editor::clean_field_name;

    fn object_with_one_ai_properties_element() -> TagFile {
        let mut tag = TagFile::new(crate::app::test_definition_path("halo2_mcc/object.json"))
            .expect("object test definition");
        let field_index = tag
            .root()
            .fields()
            .enumerate()
            .find(|(_, field)| clean_field_name(field.name()) == "ai properties")
            .expect("object schema has ai properties")
            .0;
        tag.root_mut()
            .field_at_mut(field_index)
            .unwrap()
            .as_block_mut()
            .unwrap()
            .add_element();
        tag
    }

    #[test]
    fn matching_a_field_keeps_its_block_ancestor_visible() {
        let filter = compute_find_field_filter(
            &object_with_one_ai_properties_element(),
            &TagNameIndex::default(),
            None,
            "ai type name",
            FindLookIn {
                field_names: true,
                field_values: false,
                blocks: false,
            },
            false,
            false,
        );
        assert!(filter.visible_paths.contains("ai properties"));
        assert!(filter.visible_paths.contains("ai properties/ai type name"));
    }

    #[test]
    fn matching_a_block_keeps_its_contents_visible() {
        let filter = compute_find_field_filter(
            &object_with_one_ai_properties_element(),
            &TagNameIndex::default(),
            None,
            "ai properties",
            FindLookIn {
                field_names: false,
                field_values: false,
                blocks: true,
            },
            false,
            false,
        );
        assert!(filter.visible_paths.contains("ai properties"));
        assert!(filter.visible_paths.contains("ai properties/ai type name"));
    }

    #[test]
    fn filtering_a_binary_field_by_value_matches_its_size_summary() {
        let mut tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/bitmap.json")).unwrap();
        let field = "processed pixel data";
        tag.root_mut().field_mut(field).unwrap()
            .set(TagFieldData::Data(vec![0xAB; 1 << 20])).unwrap();
        let filter = |query: &str| {
            compute_find_field_filter(
                &tag, &TagNameIndex::default(), None, query,
                FindLookIn { field_names: false, field_values: true, blocks: false },
                false, false,
            )
        };
        assert!(filter("data [1048576 bytes]").visible_paths.contains(field));
        assert!(!filter("ABAB").visible_paths.contains(field));
    }

    #[test]
    fn documentation_body_match_is_visible_with_blocks_enabled() {
        let tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/model.json"))
            .expect("model test definition");
        let docs = build_def_docs(&crate::core::bundled::locate_definitions_root(), GameId::Halo3, "model");
        let filter = compute_find_field_filter(
            &tag,
            &TagNameIndex::default(),
            Some(&docs),
            "descending order",
            FindLookIn {
                field_names: false,
                field_values: false,
                blocks: true,
            },
            false,
            false,
        );
        assert!(
            filter
                .visible_paths
                .iter()
                .any(|path| path.starts_with("@documentation "))
        );
    }
}
