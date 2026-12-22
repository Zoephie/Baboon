//! The level view's Layers & render card: a checkbox per layer the level has. Which layers draw, and how a
//! hidden one leaves the frame, is blam-render's (`blam_render::render::render_layer_filter`).

use eframe::egui;

use blam_render::render::render_layer_filter::{AvailableLayers, Layer, LevelLayers};
use crate::app::model_preview::panel::view_menu::{LayerAction, apply_layer_actions};
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_text_button};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::style::subtle_dark;

/// How many layers of the level `layers` hides, of those it has.
pub fn hidden_count(layers: LevelLayers, available: AvailableLayers) -> usize {
    Layer::ALL.iter().filter(|&&l| available.has(l) && !layers.shown(l)).count()
}

/// The Layers & render card's body (the object preview's View menu
/// pattern, laid out in the card): a checkbox per layer the level has,
/// grouped, VISR where the level has it, and Show every layer.
pub fn draw_layers_body(ui: &mut egui::Ui, layers: &mut LevelLayers, available: AvailableLayers) {
    let mut first = true;
    let mut click = None;
    for (group, members) in Layer::GROUPS {
        if !members.iter().any(|&l| available.has(l)) && !(group == "Camera" && available.visr) {
            continue;
        }
        if !first {
            ui.add_space(4.0);
        }
        first = false;
        ui.label(egui::RichText::new(group).color(subtle_dark()).small());
        ui.horizontal_wrapped(|ui| {
            for &layer in members.iter().filter(|&&l| available.has(l)) {
                let mut shown = layers.shown(layer);
                let checkbox = ui.baboon_checkbox(&mut shown, layer.label());
                if checkbox.clicked() {
                    click = Some((layer, LayerAction::of_click(ui.input(|input| input.modifiers))));
                }
                checkbox.on_hover_ui(|ui| {
                    ui.label(layer.hint());
                    ui.label("Alt-click: show only this one\nShift-click: hide only this one");
                });
            }
            if group == "Camera" && available.visr {
                ui.baboon_checkbox(&mut layers.visr, "VISR").on_hover_text("ODST's vision mode overlay (the game starts without it).");
            }
        });
    }
    if let Some((layer, action)) = click {
        apply_click(layers, available, layer, action);
    }
    // Counted after the checkboxes, so the frame that hides a layer offers
    // the way back.
    if hidden_count(*layers, available) > 0 {
        ui.add_space(4.0);
        if icon_text_button(ui, ButtonIcon::View, "Show every layer", true).clicked() {
            *layers = LevelLayers { visr: layers.visr, ..LevelLayers::ALL_ON };
        }
    }
}

/// What a click on `clicked`'s checkbox does to the layers the level has.
fn apply_click(layers: &mut LevelLayers, available: AvailableLayers, clicked: Layer, action: LayerAction) {
    let at = |layer: Layer| layer.bit().trailing_zeros() as usize;
    let mut shown = [true; u32::BITS as usize];
    for layer in Layer::ALL {
        shown[at(layer)] = layers.shown(layer);
    }
    let drawn: Vec<_> = Layer::ALL
        .into_iter()
        .filter(|&layer| available.has(layer))
        .map(|layer| (layer, true, if layer == clicked { action } else { LayerAction::None }))
        .collect();
    apply_layer_actions(&mut shown, &drawn, |layer, shown| &mut shown[at(layer)]);
    for layer in Layer::ALL {
        layers.set(layer, shown[at(layer)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alt leaves only the clicked layer, Shift all but it. A layer the
    /// level lacks stays as it was, for the next level that has it.
    #[test]
    fn modified_clicks_set_every_layer_the_level_has() {
        let available = AvailableLayers { mask: Layer::Sky.bit() | Layer::Objects.bit() | Layer::Fog.bit(), visr: false };
        let after = |action: LayerAction| {
            let mut layers = LevelLayers::ALL_ON.without(Layer::Fog);
            apply_click(&mut layers, available, Layer::Objects, action);
            layers
        };
        assert_eq!(after(LayerAction::Toggle), LevelLayers::ALL_ON.without(Layer::Fog).without(Layer::Objects));
        assert_eq!(after(LayerAction::Solo), LevelLayers::ALL_ON.without(Layer::Fog).without(Layer::Sky));
        assert_eq!(after(LayerAction::Exclude), LevelLayers::ALL_ON.without(Layer::Objects));
        assert!(after(LayerAction::Solo).shown(Layer::Structure));
    }

    /// The Layers & render card's body, headless: a click on a layer's
    /// checkbox hides exactly that layer, a layer the level lacks has no
    /// checkbox, and Show every layer brings it back.
    #[test]
    fn the_card_body_toggles_only_the_clicked_layer() {
        let ctx = egui::Context::default();
        let available = AvailableLayers { mask: Layer::Sky.bit() | Layer::Objects.bit() | Layer::Fog.bit(), visr: false };
        let mut layers = LevelLayers::ALL_ON;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, layers: &mut LevelLayers| {
            time += 1.0 / 60.0;
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_layers_body(ui, layers, available));
                },
            )
        };
        let output = frame(Vec::new(), &mut layers);
        let texts: Vec<String> = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect();
        assert!(texts.iter().any(|t| t == Layer::Objects.label()));
        // Control: Structure is not in the level, so it has no checkbox.
        assert!(!texts.iter().any(|t| t == Layer::Structure.label()), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Show every layer"), "nothing hidden yet");
        let objects = crate::app::text_rect(&output, Layer::Objects.label()).expect("the Objects checkbox");
        let at = objects.center();
        frame(vec![egui::Event::PointerMoved(at)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        let output = frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON.without(Layer::Objects), "only Objects went off");
        assert_eq!(hidden_count(layers, available), 1);
        let show_all = crate::app::text_rect(&output, "Show every layer").expect("offered once a layer is hidden").center();
        frame(vec![egui::Event::PointerMoved(show_all)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON);
    }
}
