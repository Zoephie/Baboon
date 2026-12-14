//! The searchable block selectors a block's control and a block-index row open.

use super::*;
use crate::app::ui_kit::wheel::COMBO_POPUP_MAX_HEIGHT;

/// What an open block popup lists: each element's label and its lowercased
/// search text.
#[derive(Clone)]
pub(super) struct PopupElementLabels {
    last_pass: u64,
    labels: std::sync::Arc<Vec<(String, String)>>,
}

/// Every element's label for an open block popup, with its lowercased search
/// text, built when the popup opens rather than on every frame it stays open:
/// a label is a field walk or a rule evaluation, and scenario palettes and
/// placements have thousands of elements. Built again when the element count
/// changes, or when the selected element's label no longer matches (an undo
/// while the popup is up), which costs one label a frame to check.
pub(super) fn popup_element_labels(
    ui: &Ui,
    cache_id: egui::Id,
    count: usize,
    selected_index: usize,
    element_label: &impl Fn(usize) -> String,
) -> std::sync::Arc<Vec<(String, String)>> {
    let now = crate::app::ui_kit::frame_pass(ui.ctx());
    let cached = ui.data(|data| data.get_temp::<PopupElementLabels>(cache_id));
    let still_open = |cached: &PopupElementLabels| cached.last_pass + 1 >= now;
    let labels = match cached {
        Some(cached)
            if still_open(&cached)
                && cached.labels.len() == count
                && cached
                    .labels
                    .get(selected_index)
                    .is_none_or(|(label, _)| *label == element_label(selected_index)) =>
        {
            cached.labels
        }
        _ => std::sync::Arc::new(
            (0..count)
                .map(|index| {
                    let label = element_label(index);
                    let lower = label.to_lowercase();
                    (label, lower)
                })
                .collect(),
        ),
    };
    ui.data_mut(|data| {
        data.insert_temp(cache_id, PopupElementLabels { last_pass: now, labels: labels.clone() })
    });
    labels
}

/// What a block selector's button shows: the selected element's label, its
/// index, and how many elements the block holds.
#[derive(Clone, Copy)]
pub(super) struct BlockSelection<'a> {
    pub(super) label: &'a str,
    pub(super) index: usize,
    pub(super) count: usize,
}

/// Animation Player-style picker with a fixed search field and scrollable rows.
/// Labels are only built while open; filtered rows retain their block indices.
pub(super) fn searchable_block_selector(
    ui: &mut Ui,
    popup_id: egui::Id,
    selection: BlockSelection<'_>,
    width: f32,
    element_label: &impl Fn(usize) -> String,
) -> (egui::Response, Option<usize>, bool) {
    searchable_block_selector_with_none(ui, popup_id, selection, width, element_label, None)
}

/// `usize::MAX` represents the optional unassigned reference row.
pub(super) fn searchable_block_selector_with_none(
    ui: &mut Ui,
    popup_id: egui::Id,
    selection: BlockSelection<'_>,
    width: f32,
    element_label: &impl Fn(usize) -> String,
    none_label: Option<&str>,
) -> (egui::Response, Option<usize>, bool) {
    let BlockSelection { label: selected_label, index: selected_index, count } = selection;
    let picked = searchable_picker(
        ui,
        PickerButton {
            popup_id,
            label: selected_label,
            count: Some(count),
            width,
            foreground: foundation_block_text(),
            enabled: count > 0 || none_label.is_some(),
        },
        PickerSearch {
            salt: "entry_search",
            hint: "Search Entries",
            max_height: COMBO_POPUP_MAX_HEIGHT,
            empty: "No entries match.",
            // Each opening starts unfiltered, as the string pickers do: the
            // search last typed would otherwise still hide entries, and the
            // selected one would not be scrolled to.
            clear_on_open: true,
        },
        |ui, rows| {
            let labels =
                popup_element_labels(ui, popup_id.with("element_labels"), count, selected_index, element_label);
            let mut selection = None;
            let mut shown = 0;
            if let Some(label) = none_label
                && rows.matches(label)
            {
                shown += 1;
                let row = ui.selectable_label(selected_index == usize::MAX, label);
                if rows.pick(ui, &row, selected_index == usize::MAX) {
                    selection = Some(usize::MAX);
                }
            }
            for (index, (label, lower)) in labels.iter().enumerate() {
                if !rows.matches_lower(lower) {
                    continue;
                }
                shown += 1;
                let row = ui.selectable_label(index == selected_index, label.as_str());
                if rows.pick(ui, &row, index == selected_index) {
                    selection = Some(index);
                }
            }
            (selection, shown)
        },
    );
    (picked.response, picked.choice, picked.popup_open)
}
