//! SVG checkbox artwork over native layout, input and accessibility.
use super::*;

/// Retains egui's response, keyboard activation, focus, labels and mixed-state semantics.
pub(in crate::app) struct ThemedCheckbox<'a> {
    checked: &'a mut bool,
    atoms: egui::Atoms<'a>,
    indeterminate: bool,
    icon_center_x: Option<f32>,
}
impl<'a> ThemedCheckbox<'a> {
    pub fn new(checked: &'a mut bool, label: impl egui::IntoAtoms<'a>) -> Self {
        Self {
            checked,
            atoms: label.into_atoms(),
            indeterminate: false,
            icon_center_x: None,
        }
    }
    pub fn without_text(checked: &'a mut bool) -> Self {
        Self::new(checked, ())
    }
    /// Align the artwork to a shared table column without changing its hit area.
    pub fn icon_center_x(mut self, x: f32) -> Self {
        self.icon_center_x = Some(x);
        self
    }
    pub fn indeterminate(mut self, mixed: bool) -> Self {
        self.indeterminate = mixed;
        self
    }
}
impl ThemedCheckbox<'_> {
    #[allow(clippy::disallowed_methods, reason = "native interaction and accessibility under the themed artwork")]
    fn show(self, ui: &mut Ui) -> egui::Response {
        let response = native_selection_response(ui, |ui| {
            ui.add(
                egui::Checkbox::new(&mut *self.checked, self.atoms)
                    .indeterminate(self.indeterminate),
            )
        });
        if ui.is_rect_visible(response.rect) {
            let state = if self.indeterminate {
                SelectionState::Indeterminate
            } else if *self.checked {
                SelectionState::Checked
            } else {
                SelectionState::Unchecked
            };
            let hovered = response.hovered() || response.has_focus();
            let rect = egui::Rect::from_center_size(
                egui::pos2(
                    self.icon_center_x.unwrap_or(response.rect.left() + 8.0),
                    response.rect.center().y,
                ),
                Vec2::splat(16.0),
            );
            paint_selection_control(ui, rect, state, hovered);
        }
        response
    }
}

impl egui::Widget for ThemedCheckbox<'_> {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        // Icon-only checkboxes belong to a composed row or a table; that
        // owner supplies the row's padding and preserves its column placement.
        if egui::containers::menu::is_in_menu(ui)
            && self.atoms.text().is_some_and(|text| !text.is_empty())
        {
            Frame::NONE
                .inner_margin(menu_control_margin(ui))
                .show(ui, |ui| self.show(ui))
                .inner
        } else {
            self.show(ui)
        }
    }
}

/// Custom rows supply the glyph rect; their parent UI owns disabled opacity.
pub(in crate::app) fn paint_checkbox_at(ui: &Ui, rect: egui::Rect, checked: bool, hovered: bool) {
    paint_selection_control(
        ui,
        rect,
        if checked {
            SelectionState::Checked
        } else {
            SelectionState::Unchecked
        },
        hovered,
    );
}

pub(in crate::app) trait CheckboxUi {
    fn baboon_checkbox<'a>(
        &mut self,
        checked: &'a mut bool,
        label: impl egui::IntoAtoms<'a>,
    ) -> egui::Response;
}
impl CheckboxUi for Ui {
    fn baboon_checkbox<'a>(
        &mut self,
        checked: &'a mut bool,
        label: impl egui::IntoAtoms<'a>,
    ) -> egui::Response {
        self.add(ThemedCheckbox::new(checked, label))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::disallowed_methods, reason = "compare the themed wrapper with native checkbox behavior")]
    fn svg_checkbox_retains_native_layout_click_keyboard_and_disabled_behaviour() {
        for enabled in [false, true] {
            let mut results = Vec::new();
            for custom in [false, true] {
                let mut probe = crate::app::loose_fixture::ToggleProbe::new(move |ui: &mut Ui, value: &mut bool| {
                    ui.spacing_mut().icon_width = 16.0;
                    let original = ui.style().clone();
                    let response = if custom {
                        ui.add_enabled(enabled, ThemedCheckbox::new(value, "Selection"))
                    } else {
                        ui.add_enabled(enabled, egui::Checkbox::new(value, "Selection"))
                    };
                    assert_eq!(
                        ui.visuals().widgets.inactive.bg_fill,
                        original.visuals.widgets.inactive.bg_fill,
                        "checkbox styling must not leak into neighbouring controls"
                    );
                    response
                });
                let response = probe.frame(Vec::new());
                let rect = response.rect;
                let clicked = probe.click(rect.center());
                let after_click = probe.value;
                let keyboard_changed = probe.space(response.id);
                results.push((
                    rect.size(),
                    clicked.changed(),
                    after_click,
                    keyboard_changed,
                    probe.value,
                ));
            }
            assert_eq!(
                results[0], results[1],
                "custom glyph must preserve native interaction, enabled={enabled}"
            );
            assert_eq!(
                results[1].2, enabled,
                "only enabled checkboxes toggle on click"
            );
            assert_eq!(
                results[1].3, enabled,
                "only enabled checkboxes toggle with Space"
            );
        }
    }
}
