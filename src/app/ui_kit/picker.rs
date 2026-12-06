//! The searchable picker: a button showing the pick and its count, which
//! toggles a popup of a search field over a list of rows. Field editors, the
//! model preview's panel, the sound player and the tag windows share it.

use super::*;
use crate::app::editor::{search_clear_control, truncate_for_cell};
use crate::app::ui_kit::style::{BUTTON_HEIGHT, placeholder_text, style_list_menu, subtle_dark};
use eframe::egui;
use eframe::egui::{Align2, Color32, RichText, ScrollArea, Sense, TextStyle, Ui, Vec2};

/// Keep the popup's outer frame exactly as wide as its selector button.
pub(in crate::app) fn picker_popup_width(ui: &mut Ui, response: &egui::Response) {
    let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
    ui.set_width((response.rect.width() - margin).max(1.0));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

/// Shared search field for entry pickers, with an inline clear control.
pub(in crate::app) fn picker_search_field(
    ui: &mut Ui,
    filter: &mut String,
    hint: &str,
    just_opened: bool,
) -> bool {
    let search = ui.add(
        crate::app::ui_kit::singleline_text_edit(filter)
            .hint_text(placeholder_text(hint))
            .desired_width(ui.available_width())
            .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
            .margin(egui::Margin {
                left: 4,
                right: 28,
                top: 2,
                bottom: 2,
            }),
    );
    let mut changed = search.changed();
    if just_opened {
        search.request_focus();
    }
    if !filter.is_empty() {
        // egui's (0.36 and later) response rect already includes the text edit's margin.
        let field_rect = search.rect;
        let clear = search_clear_control(ui, field_rect, search.id.with("clear_search"));
        if clear.clicked() {
            filter.clear();
            search.request_focus();
            changed = true;
        }
    }
    changed
}

/// Give results their own height budget instead of the popup's remembered
/// height. This lets a filtered popup grow again as the search is cleared.
pub(in crate::app) fn picker_results<R>(
    ui: &mut Ui,
    max_height: f32,
    filter_changed: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let height = max_height.min((ui.ctx().content_rect().height() - 80.0).max(32.0));
    let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let mut scroll = ScrollArea::vertical()
            .id_salt("picker_results")
            .auto_shrink([false, true])
            .max_height(height);
        if filter_changed {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll.show(ui, |ui| {
            style_list_menu(ui);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), add_contents).inner
        }).inner
    })
    .inner
}

/// Shared picker button with a muted total beside the dropdown arrow: `(…)`
/// while `count` is not yet known.
///
/// The button's id comes from `popup_id`, not from the next auto id where
/// it is drawn: a press is matched to the last frame's widgets, and an auto
/// id moves when anything before the button comes or goes, which handed
/// the click to another picker, or to none.
pub(in crate::app) fn picker_button(
    ui: &mut Ui,
    popup_id: egui::Id,
    label: &str,
    count: Option<usize>,
    width: f32,
    foreground: Color32,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .scope_builder(egui::UiBuilder::new().scope_id(popup_id.with("picker_button")), |ui| {
            if !enabled {
                ui.disable();
            }
            crate::app::ui_kit::with_open_dropdown_visuals(ui, Some(popup_id), |ui| {
                ui.add_sized(Vec2::new(width, BUTTON_HEIGHT), egui::Button::new(""))
            })
        })
        .inner;
    let foreground = if !enabled || !ui.is_enabled() {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    } else {
        foreground
    };
    let count_label = count.map_or_else(|| "(…)".to_owned(), |count| format!("({count})"));
    let count_font = TextStyle::Small.resolve(ui.style());
    let count_width = ui
        .painter()
        .layout_no_wrap(count_label.clone(), count_font.clone(), foreground)
        .size()
        .x;
    ui.painter().text(
        response.rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        truncate_for_cell(label, response.rect.width() - 42.0 - count_width),
        TextStyle::Button.resolve(ui.style()),
        foreground,
    );
    let arrow_rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.right() - 12.0, response.rect.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, ButtonIcon::Down, arrow_rect, foreground);
    let count_pos = egui::pos2(arrow_rect.left() - 5.0, response.rect.center().y);
    ui.painter().text(
        count_pos,
        Align2::RIGHT_CENTER,
        count_label,
        count_font,
        foreground.gamma_multiply(0.5),
    );
    let count_hover = ui.interact(
        egui::Rect::from_center_size(
            count_pos - egui::vec2(count_width * 0.5, 0.0),
            Vec2::new(count_width, response.rect.height()),
        ),
        popup_id.with("entry_count"),
        Sense::hover(),
    );
    if count_hover.hovered() {
        count_hover.on_hover_text(count.map_or_else(
            || "Not listed yet".to_owned(),
            |count| format!("{count} entries"),
        ));
    }
    response
}

/// A searchable picker's button: what [`picker_button`] draws.
#[derive(Clone, Copy)]
pub(in crate::app) struct PickerButton<'a> {
    /// The popup's id, from a stable salt (never an auto id or the label);
    /// the button's id and the search text's key are derived from it.
    pub(in crate::app) popup_id: egui::Id,
    pub(in crate::app) label: &'a str,
    pub(in crate::app) count: Option<usize>,
    pub(in crate::app) width: f32,
    pub(in crate::app) foreground: Color32,
    pub(in crate::app) enabled: bool,
}

/// What a searchable picker's popup shows around its rows.
#[derive(Clone, Copy)]
pub(in crate::app) struct PickerSearch<'a> {
    /// The search text is kept in temp data under `popup_id.with(salt)`.
    pub(in crate::app) salt: &'static str,
    pub(in crate::app) hint: &'a str,
    /// The tallest the rows grow before they scroll.
    pub(in crate::app) max_height: f32,
    /// Shown when no row is shown.
    pub(in crate::app) empty: &'a str,
    /// Whether each opening starts unfiltered rather than with the search
    /// last typed.
    pub(in crate::app) clear_on_open: bool,
}

/// What a searchable picker's rows are drawn against: the search, and
/// whether the popup opened this frame.
pub(in crate::app) struct PickerRows {
    pub(in crate::app) popup_id: egui::Id,
    /// The search as typed.
    pub(in crate::app) filter: String,
    /// The search trimmed and lowercased, once for every row.
    pub(in crate::app) query: String,
    pub(in crate::app) just_opened: bool,
}

impl PickerRows {
    /// Whether `text` matches the search: everything matches an empty one.
    pub(in crate::app) fn matches(&self, text: &str) -> bool {
        self.query.is_empty() || text.to_lowercase().contains(&self.query)
    }

    /// [`Self::matches`] for text already lowercased.
    pub(in crate::app) fn matches_lower(&self, lower: &str) -> bool {
        self.query.is_empty() || lower.contains(&self.query)
    }

    /// Settle a drawn row: on the opening frame of an unfiltered list the
    /// selected row scrolls into view, and a click closes the popup. Returns
    /// whether it was picked.
    pub(in crate::app) fn pick(&self, ui: &Ui, row: &egui::Response, selected: bool) -> bool {
        if self.just_opened && self.query.is_empty() && selected {
            row.scroll_to_me(Some(egui::Align::Center));
        }
        if row.clicked() {
            egui::Popup::close_id(ui.ctx(), self.popup_id);
            return true;
        }
        false
    }
}

/// What a searchable picker did this frame.
pub(in crate::app) struct PickerOutput<T> {
    /// The button's response.
    pub(in crate::app) response: egui::Response,
    /// The row picked, if one was.
    pub(in crate::app) choice: Option<T>,
    /// Whether the popup was open as it drew (before a pick closed it), which
    /// [`crate::app::ui_kit::wheel::dropdown_wheel_delta`] takes so an open list's wheel scrolls it.
    pub(in crate::app) popup_open: bool,
}

/// The popup under a picker's `response`, open while `popup_id` is open in
/// memory: the search field, then `rows` in a scroll area of their own, then
/// `search.empty` when `rows` reports showing none. `rows` returns the row
/// picked, if any, and how many rows it showed.
pub(in crate::app) fn picker_popup<T>(
    response: &egui::Response,
    popup_id: egui::Id,
    just_opened: bool,
    search: PickerSearch<'_>,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> Option<T> {
    popup_with_search(response, popup_id, just_opened, search, true, rows)
}

/// [`picker_popup`], its search field (and the separator under it) left out
/// unless `searchable`: the rows are then drawn against an empty search.
fn popup_with_search<T>(
    response: &egui::Response,
    popup_id: egui::Id,
    just_opened: bool,
    search: PickerSearch<'_>,
    searchable: bool,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> Option<T> {
    let mut choice = None;
    // Open while its id is open in memory, as the button toggles it; left
    // alone, a popup built from a response is always open.
    egui::Popup::from_response(response)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup_width(ui, response);
            let mut filter = String::new();
            let mut changed = false;
            if searchable {
                let filter_id = popup_id.with(search.salt);
                if !(search.clear_on_open && just_opened) {
                    filter = ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default();
                }
                changed = picker_search_field(ui, &mut filter, search.hint, just_opened);
                ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
                ui.separator();
            }
            let query = filter.trim().to_lowercase();
            let context = PickerRows { popup_id, filter, query, just_opened };
            picker_results(ui, search.max_height, changed, |ui| {
                let (picked, shown) = rows(ui, &context);
                if shown == 0 {
                    ui.label(RichText::new(search.empty).color(subtle_dark()));
                }
                choice = picked;
            });
        });
    choice
}

/// A picker: [`picker_button`], which toggles a [`picker_popup`] under it.
pub(in crate::app) fn searchable_picker<T>(
    ui: &mut Ui,
    button: PickerButton<'_>,
    search: PickerSearch<'_>,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> PickerOutput<T> {
    picker_searchable_when(ui, button, search, true, rows)
}

/// [`searchable_picker`] whose popup shows its search field only while
/// `searchable`: a list that never scrolls is read whole, with nothing to
/// search.
pub(in crate::app) fn picker_searchable_when<T>(
    ui: &mut Ui,
    button: PickerButton<'_>,
    search: PickerSearch<'_>,
    searchable: bool,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> PickerOutput<T> {
    let PickerButton { popup_id, label, count, width, foreground, enabled } = button;
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let response = picker_button(ui, popup_id, label, count, width, foreground, enabled);
    let just_opened = response.clicked() && !open;
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let choice = popup_with_search(&response, popup_id, just_opened, search, searchable, rows);
    PickerOutput { response, choice, popup_open }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ui_kit::style::{context_menu_hover, foundation_style, text_dark};

    /// Two pickers, a widget before the first coming and going: each
    /// keeps its button's id, so a press on the last frame's widgets is
    /// still its own when released. An auto id moved with the widget
    /// before it, and the second picker took the first's.
    #[test]
    fn a_picker_buttons_id_holds_when_a_widget_before_it_comes_or_goes() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut ids = Vec::new();
        for extra in [true, false] {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                if extra {
                    let _ = ui.button("extra");
                }
                let first = picker_button(ui, egui::Id::unique("first picker"), "a", Some(1), 120.0, text_dark(), true);
                let second = picker_button(ui, egui::Id::unique("second picker"), "b", Some(1), 120.0, text_dark(), true);
                ids.push((first.id, second.id));
            });
        }
        assert_eq!(ids[0], ids[1], "the buttons' ids moved");
        assert_ne!(ids[0].0, ids[0].1);
    }

    /// A searchable picker drawn in a nested row keeps its button's id when
    /// a widget before it comes or goes, and matches its rows on the
    /// trimmed, lowercased search.
    #[test]
    fn a_searchable_pickers_id_holds_in_a_nested_row() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut ids = Vec::new();
        for extra in [true, false] {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                ui.horizontal(|ui| {
                    if extra {
                        let _ = ui.button("extra");
                    }
                    let picked = searchable_picker(
                        ui,
                        PickerButton {
                            popup_id: egui::Id::unique("nested picker"),
                            label: "a",
                            count: Some(1),
                            width: 120.0,
                            foreground: text_dark(),
                            enabled: true,
                        },
                        PickerSearch { salt: "search", hint: "search", max_height: 100.0, empty: "none", clear_on_open: false },
                        |_, _| (None::<usize>, 0),
                    );
                    ids.push(picked.response.id);
                });
            });
        }
        assert_eq!(ids[0], ids[1], "the picker's id moved");
        let rows = PickerRows {
            popup_id: egui::Id::unique("rows"),
            filter: " Mat ".to_owned(),
            query: "mat".to_owned(),
            just_opened: false,
        };
        assert!(rows.matches("Material") && !rows.matches("shader"));
        assert!(rows.matches_lower("material"));
    }

    #[test]
    fn searchable_picker_rows_fill_the_list_width() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            ui.set_width(320.0);
            picker_results(ui, 180.0, false, |ui| {
                let available = ui.available_width();
                for (selected, label) in [(false, "<None>"), (true, "0. minor"), (false, "1. another entry")] {
                    let row = ui.selectable_label(selected, label);
                    assert!((row.rect.width() - available).abs() < 1.0,
                        "{label}: row width {} must fill list width {available}", row.rect.width());
                    assert!(row.rect.height() >= 28.0, "pickers share the standard menu row height");
                }
                assert_eq!(ui.visuals().widgets.hovered.weak_bg_fill, context_menu_hover());
            });
        });
    }
}
