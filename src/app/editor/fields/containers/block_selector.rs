//! The searchable block selectors a block's control and a block-index row open.

use super::*;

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
    let now = ui.ctx().cumulative_pass_nr();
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

/// Animation Player-style picker with a fixed search field and scrollable rows.
/// Labels are only built while open; filtered rows retain their block indices.
#[allow(clippy::too_many_arguments)]
pub(super) fn searchable_block_selector(
    ui: &mut Ui,
    popup_id: egui::Id,
    selected_label: &str,
    selected_index: usize,
    count: usize,
    width: f32,
    element_label: &impl Fn(usize) -> String,
) -> (egui::Response, Option<usize>, bool) {
    searchable_block_selector_with_none(
        ui,
        popup_id,
        selected_label,
        selected_index,
        count,
        width,
        element_label,
        None,
    )
}

/// `usize::MAX` represents the optional unassigned reference row.
#[allow(clippy::too_many_arguments)]
pub(super) fn searchable_block_selector_with_none(
    ui: &mut Ui,
    popup_id: egui::Id,
    selected_label: &str,
    selected_index: usize,
    count: usize,
    width: f32,
    element_label: &impl Fn(usize) -> String,
    none_label: Option<&str>,
) -> (egui::Response, Option<usize>, bool) {
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let response = picker_button(
        ui,
        popup_id,
        selected_label,
        Some(count),
        width,
        foundation_block_text(),
        count > 0 || none_label.is_some(),
    );
    let just_opened = response.clicked() && !open;
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let mut selection = None;
    // Open while its id is open in memory, as the button above toggles it;
    // left alone, a popup built from a response is always open.
    egui::Popup::from_response(&response)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup_width(ui, &response);
            let filter_id = popup_id.with("entry_search");
            // Each opening starts unfiltered, as the string pickers do: the
            // search last typed would otherwise still hide entries, and the
            // selected one would not be scrolled to.
            let mut filter = if just_opened {
                String::new()
            } else {
                ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default()
            };
            let filter_changed =
                picker_search_field(ui, &mut filter, "Search Entries", just_opened);
            ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
            ui.separator();
            let query = filter.trim().to_lowercase();
            let labels =
                popup_element_labels(ui, popup_id.with("element_labels"), count, selected_index, element_label);
            picker_results(ui, COMBO_POPUP_MAX_HEIGHT, filter_changed, |ui| {
                let mut shown = 0;
                if let Some(label) = none_label
                    && (query.is_empty() || label.to_lowercase().contains(&query))
                {
                    shown += 1;
                    let row = ui.selectable_label(selected_index == usize::MAX, label);
                    if just_opened && query.is_empty() && selected_index == usize::MAX {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        selection = Some(usize::MAX);
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
                for (index, (label, lower)) in labels.iter().enumerate() {
                    if !query.is_empty() && !lower.contains(&query) {
                        continue;
                    }
                    shown += 1;
                    let row = ui.selectable_label(index == selected_index, label.as_str());
                    if just_opened && query.is_empty() && index == selected_index {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        selection = Some(index);
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
                if shown == 0 {
                    ui.label(RichText::new("No entries match.").color(subtle_dark()));
                }
            });
        });
    (response, selection, popup_open)
}
