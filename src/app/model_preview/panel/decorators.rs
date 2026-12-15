//! A decorator set's cards: what the set is, its types to show or hide, and
//! the patch its placements fill (`model_preview::decorators`).

use crate::app::editor::fields::BoxPart;
use crate::app::ui_kit::style::subtle_dark;
use crate::app::model_preview::decorators::{DecoratorSet, Layout};
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::render_model_markers::ModelRegionSelection;
use super::functions::setup_section;
use super::rows::{CardRows, name_cell, name_column_width, row_font};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use eframe::egui;
use eframe::egui::{RichText, Ui};

/// Past this many placements a patch takes a while to lay out, bake and draw.
const LARGE_PATCH: usize = 100_000;

/// The most placements Count takes. The patch is laid out and baked on the UI
/// thread, and its placements reserved up front, so a typed count with no
/// bound could abort the app on the allocation.
pub(in crate::app::model_preview) const MOST_PLACEMENTS: usize = 500_000;

/// The Count field. A drag lays the patch out once, where it is let go, not
/// on every frame of it: each change re-scatters and re-bakes the whole patch
/// in the draw. The dragged value is held in the field's memory meanwhile.
fn draw_count(ui: &mut Ui, count: &mut usize) -> egui::Response {
    let held = ui.scope_id().with("decorator_count_held");
    let mut value = ui.data(|data| data.get_temp::<usize>(held)).unwrap_or(*count);
    let response = ui.add(egui::DragValue::new(&mut value).range(0..=MOST_PLACEMENTS).speed(5.0));
    if response.dragged() {
        ui.data_mut(|data| data.insert_temp(held, value));
    } else {
        ui.data_mut(|data| data.remove::<usize>(held));
        if response.changed() || response.drag_stopped() {
            *count = value;
        }
    }
    response
}

/// The cards of an opened decorator set, in place of the Permutations card.
pub(in crate::app::model_preview) fn draw_decorator_cards(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
) {
    let Some(set) = data.preview.decorators.as_deref() else {
        return;
    };
    let hidden = set.types.iter().enumerate().any(|(index, _)| {
        state
            .region_selections
            .get(&type_region(set, index))
            .is_some_and(|selection| !selection.enabled)
    });
    if setup_section(ui, "Types", hidden, |ui, part| {
        if part == BoxPart::Body {
            draw_type_rows(ui, set, state);
        }
    }) {
        for index in 0..set.types.len() {
            if let Some(selection) = state.region_selections.get_mut(&type_region(set, index)) {
                selection.enabled = true;
            }
        }
    }
    let layout = &mut state.decorator_layout;
    let default = Layout::default();
    let patch_changed =
        (layout.size, layout.count, layout.seed) != (default.size, default.count, default.seed);
    if setup_section(ui, "Layout", patch_changed, |ui, part| {
        if part == BoxPart::Body {
            draw_layout_rows(ui, set, layout);
        }
    }) {
        (layout.size, layout.count, layout.seed) = (default.size, default.count, default.seed);
    }
    let distance_changed = (layout.fade, layout.level) != (default.fade, default.level);
    if setup_section(ui, "Distance", distance_changed, |ui, part| {
        if part == BoxPart::Body {
            draw_distance_rows(ui, set, layout);
        }
    }) {
        (layout.fade, layout.level) = (default.fade, default.level);
    }
    if setup_section(ui, "Lighting", layout.light != default.light, |ui, part| {
        if part == BoxPart::Body {
            draw_lighting_rows(ui, layout);
        }
    }) {
        layout.light = default.light;
    }
    if set.shader.is_some_and(|shader| shader.moves())
        && setup_section(ui, "Wind", layout.sway != default.sway, |ui, part| {
            if part == BoxPart::Body {
                draw_wind_rows(ui, set, layout);
            }
        }) {
            layout.sway = default.sway;
        }
}

/// Whether the game's fade with distance draws, and over what distances.
fn draw_distance_rows(ui: &mut Ui, set: &DecoratorSet, layout: &mut Layout) {
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        ui.baboon_checkbox(&mut layout.fade, "Fade with distance");
    });
    if let Some(detail) = &set.detail {
        draw_level_rows(ui, &mut rows, set, detail, layout);
        return;
    }
    let note = if set.halo2.is_some() {
        "Each permutation shrinks away by its fade distance: close by 8 world units, medium by 16, far by 24.".to_owned()
    } else if let Some(collection) = &set.halo_ce {
        let ranges: Vec<String> = collection
            .types
            .iter()
            .map(|kind| format!("{} {}–{}", kind.name, kind.near_fade, kind.far_fade))
            .collect();
        format!(
            "Each type fades out between its near and far fade distance: {}.",
            ranges.join(", ")
        )
    } else if let Some([start, end]) = set.fade_range {
        format!("The set dissolves between its start and end fade, {start} and {end} world units.")
    } else {
        "This set has no fade with distance.".to_owned()
    };
    ui.label(RichText::new(note).color(subtle_dark()).small());
}

/// Reach's and Halo 4's levels: each model and the range it cross-fades to
/// the next over, and the level drawn whole while the fade is off.
fn draw_level_rows(
    ui: &mut Ui,
    rows: &mut CardRows,
    set: &DecoratorSet,
    detail: &crate::app::model_preview::decorators::DetailLevels,
    layout: &mut Layout,
) {
    let name = |model: usize| {
        let path = detail.models.get(model).map_or("", String::as_str);
        let leaf = crate::core::tag_path::name(path);
        format!("{}: {leaf}", model + 1)
    };
    let width = name_column_width(ui, ["Shown level"], ui.available_width().max(1.0));
    rows.row(ui, |ui| {
        name_cell(ui, "Shown level", width);
        let shown = set.shown_level();
        ui.add_enabled_ui(!layout.fade, |ui| {
            crate::app::ui_kit::ValueComboBox::from_id_salt("decorator_shown_level")
                .selected_text(name(shown))
                .show_ui(ui, |ui| {
                    for model in 0..set.level_count() {
                        ui.selectable_value(&mut layout.level, model, name(model));
                    }
                });
        })
        .response
        .on_hover_text("The level drawn whole while the fade is off, and by Solid and Textured");
    });
    let ranges: Vec<String> = detail.slots[..=detail.last]
        .iter()
        .enumerate()
        .map(|(slot, range)| {
            let next = if slot < detail.last { format!("level {}", slot + 2) } else { "nothing".to_owned() };
            format!("{} to {next} over {}–{}", slot + 1, range.start, range.end)
        })
        .collect();
    let decimation = if detail.decimation.on { " Level 1 thins out with distance by decimation." } else { "" };
    let note = format!(
        "With the fade on, each cull block picks its level by the eye's distance, cross-faded through the game's stipple: {}.{decimation} Game Shaders only, in perspective.",
        ranges.join("; ")
    );
    ui.label(RichText::new(note).color(subtle_dark()).small());
}

/// How bright the light a level would bake into each decorator is.
fn draw_lighting_rows(ui: &mut Ui, layout: &mut Layout) {
    let width = name_column_width(ui, ["Light"], ui.available_width().max(1.0));
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        name_cell(ui, "Light", width);
        ui.add(egui::Slider::new(&mut layout.light, 0.0..=2.0).fixed_decimals(2))
            .on_hover_text("The light a level's lightmap would bake into each decorator, as a share of the preview's stand-in for it");
    });
}

/// Whether the wind (or a wavy set's waves) moves the set, and which wind.
fn draw_wind_rows(ui: &mut Ui, set: &DecoratorSet, layout: &mut Layout) {
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        ui.baboon_checkbox(&mut layout.sway, "Sway");
    });
    let note = if set.shader.is_some_and(|shader| shader.moves_in_the_wind()) {
        let wind = set
            .wind
            .as_ref()
            .map_or("none, as the globals name no default wind", |wind| {
                wind.path.as_str()
            });
        format!("The globals' default wind: {wind}")
    } else {
        "Its waves run on the preview's clock, by the set's own wavelength, speed and frequency."
            .to_owned()
    };
    ui.label(RichText::new(note).color(subtle_dark()).small());
}

fn type_region(set: &DecoratorSet, index: usize) -> String {
    crate::app::model_preview::decorators::type_name(index, &set.types[index].mesh_name)
}

/// A row per type: whether it shows, its name, and how many the patch
/// stands.
fn draw_type_rows(ui: &mut Ui, set: &DecoratorSet, state: &mut ModelPreviewState) {
    let names: Vec<String> = (0..set.types.len())
        .map(|index| type_region(set, index))
        .collect();
    let width = name_column_width(
        ui,
        names.iter().map(String::as_str),
        ui.available_width().max(1.0),
    );
    let counts = set.placed_counts();
    let mut rows = CardRows::default();
    // A still page draws the old set's types: shown, they must not add to
    // the live selections.
    let live = ui.is_enabled();
    for (index, name) in names.iter().enumerate() {
        let placed = counts.get(index).copied().unwrap_or(0);
        let drawn = set.draws_type(index);
        let fresh = || ModelRegionSelection {
            enabled: true,
            permutation: crate::app::model_preview::decorators::PERMUTATION.to_owned(),
        };
        let mut scratch;
        let selection = if live {
            state.region_selections.entry(name.clone()).or_insert_with(fresh)
        } else {
            scratch = state.region_selections.get(name).cloned().unwrap_or_else(fresh);
            &mut scratch
        };
        rows.row(ui, |ui| {
            ui.add_enabled_ui(drawn, |ui| ui.baboon_checkbox(&mut selection.enabled, ""));
            name_cell(ui, name, width);
            let count = if drawn {
                format!("{placed} placed")
            } else {
                "no mesh".to_owned()
            };
            ui.label(RichText::new(count).color(subtle_dark()).font(row_font()));
        });
    }
}

/// The patch's edge, how many it tries to stand, and its seed.
fn draw_layout_rows(ui: &mut Ui, set: &DecoratorSet, layout: &mut Layout) {
    let names = ["Patch size", "Count", "Seed"];
    let width = name_column_width(ui, names, ui.available_width().max(1.0));
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        name_cell(ui, names[0], width);
        ui.add(
            egui::DragValue::new(&mut layout.size)
                .range(0.25..=f32::MAX)
                .speed(0.1)
                .suffix(" wu"),
        )
        .on_hover_text("The patch's edge, in world units");
    });
    rows.row(ui, |ui| {
        name_cell(ui, names[1], width);
        draw_count(ui, &mut layout.count)
            .on_hover_text("How many decorators the patch tries to stand; fewer fit where types keep their distance");
        let placed = set.placed_total();
        if placed < layout.count && set.layout == *layout {
            ui.label(RichText::new(format!("{placed} fit")).color(subtle_dark()).font(row_font()));
        }
    });
    rows.row(ui, |ui| {
        name_cell(ui, names[2], width);
        ui.add(egui::DragValue::new(&mut layout.seed))
            .on_hover_text("Another seed lays another patch");
    });
    if layout.count > LARGE_PATCH {
        ui.label(
            RichText::new("A patch this large is slow to lay out and draw.")
                .color(subtle_dark())
                .small(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag on Count leaves the layout alone until it is let go, then takes
    /// the dragged value.
    #[test]
    fn count_lays_the_patch_out_where_a_drag_lets_go() {
        let ctx = egui::Context::default();
        let mut count = 250usize;
        let mut seen = Vec::new();
        let mut rect = egui::Rect::NOTHING;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, count: &mut usize, rect: &mut egui::Rect| {
            time += 1.0 / 60.0;
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        *rect = draw_count(ui, count).rect;
                    });
                },
            );
        };
        frame(Vec::new(), &mut count, &mut rect);
        let at = rect.center();
        for step in 0..3 {
            frame(vec![egui::Event::PointerMoved(at - egui::vec2(6.0 - step as f32 * 3.0, 0.0))], &mut count, &mut rect);
        }
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(at, true)], &mut count, &mut rect);
        for step in 1..=4 {
            frame(vec![egui::Event::PointerMoved(at + egui::vec2(step as f32 * 10.0, 0.0))], &mut count, &mut rect);
            seen.push(count);
        }
        let end = at + egui::vec2(40.0, 0.0);
        frame(vec![button(end, false)], &mut count, &mut rect);
        assert_eq!(seen, [250; 4], "the layout moved while the drag was held");
        assert!(count > 250, "the let-go value was not taken: {count}");
    }
}
