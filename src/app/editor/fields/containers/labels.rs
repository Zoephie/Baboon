//! Element labels: what a block's dropdown and header call each element.

use super::*;

#[cfg(test)]
thread_local! {
    /// How many dropdown labels this thread has built, for tests that bound it.
    pub(in crate::app) static DROPDOWN_LABELS_BUILT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The game's block-element label rules, read once per definitions folder and
/// game. `None` when the definitions can't be read, and the editor falls back
/// to its own content label. A source with no definitions folder of its own (a
/// Campaign Evolved mount, a monolithic cache) labels by the bundled
/// definitions, as the group hierarchy does, rather than labelling nothing.
pub(in crate::app) fn element_labels(
    definitions_root: Option<&std::path::Path>,
    game: Option<GameId>,
) -> Option<std::sync::Arc<blam_tags::element_label::ElementLabels>> {
    use std::sync::Arc;
    static CACHE: crate::core::game_cache::DefinitionsCache<Option<Arc<blam_tags::element_label::ElementLabels>>> =
        crate::core::game_cache::DefinitionsCache::new();
    let game = game?;
    CACHE.get(definitions_root, game, |root| {
        blam_tags::element_label::ElementLabels::load(root.join(game.as_str()))
            .map(Arc::new)
            .ok()
    })
}

/// Labels block elements as the game's own editor writes them (blam-tags
/// `element_label`), with Baboon's `N. ` prefix. Built from a
/// [`FieldEditContext`] up front, so a dropdown can label rows while the
/// context is borrowed elsewhere.
#[derive(Clone)]
pub(in crate::app) struct BlockLabeler<'a> {
    rules: Option<std::sync::Arc<blam_tags::element_label::ElementLabels>>,
    group: u32,
    root: Option<TagStruct<'a>>,
    names: &'a TagNameIndex,
}

impl<'a> BlockLabeler<'a> {
    pub(in crate::app) fn new(edit: &FieldEditContext<'a>, names: &'a TagNameIndex) -> Self {
        BlockLabeler { rules: edit.element_labels(), group: edit.group_tag, root: edit.root, names }
    }

    /// The labeller for a tag of `group` in `game`, whose root is `root`.
    pub(in crate::app) fn for_tag(
        definitions_root: Option<&std::path::Path>,
        game: Option<GameId>,
        group: u32,
        root: Option<TagStruct<'a>>,
        names: &'a TagNameIndex,
    ) -> Self {
        BlockLabeler { rules: element_labels(definitions_root, game), group, root, names }
    }

    /// The editor's label alone, for a view that shows the index itself (the
    /// block table). Without the game's rules, Baboon's own content label.
    pub(in crate::app) fn bare_label(&self, block_path: &str, block: TagBlock<'_>, index: usize) -> String {
        let Some(rules) = &self.rules else {
            let element = block.element(index);
            return element
                .and_then(|element| block_element_content_label(element, self.names))
                .unwrap_or_else(|| element.map(|element| element.name().to_owned()).unwrap_or_default());
        };
        let ctx = blam_tags::element_label::Context { group: Some(self.group) };
        self.root
            .and_then(|root| rules.label_at_in(ctx, root, block_path, index as i64))
            .unwrap_or_else(|| rules.label_in(ctx, &[], block, index as i64))
    }

    /// The label of element `index` of the block at `block_path`, prefixed
    /// with its index. The prefix is left off a label that already starts
    /// with it: the editors' fallback is `"N. <struct name>"`, and some
    /// callbacks print the index themselves. Without the game's rules,
    /// Baboon's own content label.
    pub(in crate::app) fn label(&self, block_path: &str, block: TagBlock<'_>, index: usize) -> String {
        let Some(rules) = &self.rules else {
            return block_element_dropdown_label(block.element(index), self.names, index);
        };
        #[cfg(test)]
        DROPDOWN_LABELS_BUILT.with(|count| count.set(count.get() + 1));
        let ctx = blam_tags::element_label::Context { group: Some(self.group) };
        let label = self
            .root
            .and_then(|root| rules.label_at_in(ctx, root, block_path, index as i64))
            .unwrap_or_else(|| rules.label_in(ctx, &[], block, index as i64));
        let prefix = format!("{index}. ");
        if label.starts_with(&prefix) { label } else { prefix + &label }
    }
}

pub(in crate::app) fn block_element_dropdown_label(
    element: Option<TagStruct<'_>>,
    names: &TagNameIndex,
    index: usize,
) -> String {
    #[cfg(test)]
    DROPDOWN_LABELS_BUILT.with(|count| count.set(count.get() + 1));
    let Some(element) = element else {
        return format!("{index}.");
    };
    block_element_content_label(element, names)
        .map(|label| format!("{index}. {label}"))
        .unwrap_or_else(|| format!("{index}. {}", element.name()))
}

pub(in crate::app) fn block_element_content_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    first_named_string_label(element)
        .or_else(|| first_tag_reference_label(element, names))
        .or_else(|| first_string_label(element))
        .or_else(|| first_scalar_label(element, names))
}

pub(in crate::app) fn first_tag_reference_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    for field in element.fields() {
        if field.field_type() == TagFieldType::TagReference
            && let Some(TagFieldData::TagReference(reference)) = field.value()
            && reference.group_tag_and_name.is_some()
        {
            let label =
                format_foundation_scalar_value(names, &TagFieldData::TagReference(reference));
            if !label.trim().is_empty() && label != "NONE" {
                return Some(label);
            }
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_tag_reference_label(nested, names) {
                return Some(label);
            }
    }
    None
}

pub(in crate::app) fn first_named_string_label(element: TagStruct<'_>) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        if is_name_like_field(field.name())
            && let Some(label) = field_string_label(field, parent_raw)
        {
            return Some(label);
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_named_string_label(nested) {
                return Some(label);
            }
    }

    None
}

pub(in crate::app) fn first_string_label(element: TagStruct<'_>) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        if let Some(label) = field_string_label(field, parent_raw) {
            return Some(label);
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_string_label(nested) {
                return Some(label);
            }
    }
    None
}

fn field_string_label(field: TagField<'_>, parent_raw: &[u8]) -> Option<String> {
    if !matches!(
        field.field_type(),
        TagFieldType::String | TagFieldType::LongString | TagFieldType::StringId | TagFieldType::OldStringId
    ) {
        return None;
    }
    stringish_label(&field_value_with_legacy_inline_old_string_id(field, parent_raw)?)
}

pub(in crate::app) fn first_scalar_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        // Payloads never supply a fallback label.
        if matches!(field.field_type(), TagFieldType::Data | TagFieldType::ApiInterop) {
            continue;
        }
        match field_value_with_legacy_inline_old_string_id(field, parent_raw) {
            Some(value) if scalar_is_useful_for_block_label(&value) => {
                let value = format_foundation_scalar_value(names, &value);
                if label_has_content(&value) {
                    return Some(format!("{}: {value}", clean_field_name(field.name())));
                }
            }
            _ => {}
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_scalar_label(nested, names) {
                return Some(label);
            }
    }
    None
}

pub(in crate::app) fn field_value_with_legacy_inline_old_string_id(
    field: TagField<'_>,
    parent_raw: &[u8],
) -> Option<TagFieldData> {
    if let Some(value) = field.value() {
        return Some(value);
    }
    legacy_inline_old_string_id(field, parent_raw)
        .map(|string| TagFieldData::OldStringId(StringIdData { string }))
}

pub(in crate::app) fn legacy_inline_old_string_id(
    field: TagField<'_>,
    parent_raw: &[u8],
) -> Option<String> {
    if field.field_type() != TagFieldType::OldStringId {
        return None;
    }
    let offset = field.definition().offset() as usize;
    let bytes = parent_raw.get(offset..offset + 32)?;
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    let value = std::str::from_utf8(&bytes[..end]).ok()?.trim();
    if value.is_empty() {
        return None;
    }
    if !value.bytes().all(|byte| matches!(byte, 0x20..=0x7e)) {
        return None;
    }
    Some(value.to_owned())
}

pub(in crate::app) fn is_name_like_field(name: &str) -> bool {
    let clean = clean_field_name(name).to_ascii_lowercase();
    clean == "name"
        || clean.ends_with(" name")
        || clean.contains("material")
        || clean.contains("permutation")
        || clean.contains("region")
        || clean.contains("variant")
        || clean.contains("marker")
        || clean.contains("node")
}

pub(in crate::app) fn stringish_label(value: &TagFieldData) -> Option<String> {
    let raw = match value {
        TagFieldData::String(text) | TagFieldData::LongString(text) => text.as_str(),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => id.string.as_str(),
        _ => return None,
    };
    let label = trim_formatted_value(raw);
    label_has_content(&label).then_some(label)
}

pub(in crate::app) fn scalar_is_useful_for_block_label(value: &TagFieldData) -> bool {
    matches!(
        value,
        TagFieldData::CharEnum { name: Some(_), .. }
            | TagFieldData::ShortEnum { name: Some(_), .. }
            | TagFieldData::LongEnum { name: Some(_), .. }
            | TagFieldData::CharBlockIndex(_)
            | TagFieldData::CustomCharBlockIndex(_)
            | TagFieldData::ShortBlockIndex(_)
            | TagFieldData::CustomShortBlockIndex(_)
            | TagFieldData::LongBlockIndex(_)
            | TagFieldData::CustomLongBlockIndex(_)
            | TagFieldData::CharInteger(_)
            | TagFieldData::ShortInteger(_)
            | TagFieldData::LongInteger(_)
            | TagFieldData::ByteInteger(_)
            | TagFieldData::WordInteger(_)
            | TagFieldData::DwordInteger(_)
    )
}

pub(in crate::app) fn label_has_content(label: &str) -> bool {
    let trimmed = label.trim();
    !trimmed.is_empty() && trimmed != "NONE"
}
