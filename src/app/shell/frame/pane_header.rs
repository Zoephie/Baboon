//! Pane headers: their shared measurements, the breadcrumb path, the empty-pane
//! state, and the scenario launchers a scenario header carries.

use super::*;

pub(in crate::app) const PANE_HEADER_ICON_SIZE: f32 = 32.0;
pub(in crate::app) const PANE_HEADER_SECTION_GAP: f32 = 20.0;
pub(in crate::app) const PANE_HEADER_ICON_TEXT_GAP: f32 = 10.0;

/// The shared loaded-workspace state for a canvas that has no open document.
pub(in crate::app) fn centered_empty_state(ui: &mut Ui, detail: &str) {
    const IMAGE_SIZE: f32 = 256.0;
    const CONTENT_HEIGHT: f32 = IMAGE_SIZE + 64.0;

    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.add_space(((ui.available_height() - CONTENT_HEIGHT) * 0.5).max(0.0));
        ui.add(
            egui::Image::from_bytes(
                "bytes://baboon_branding/empty-state.svg",
                include_root_bytes!("assets/branding/empty-state.svg").as_slice(),
            )
            .fit_to_exact_size(Vec2::splat(IMAGE_SIZE)),
        );
        ui.heading(
            RichText::new("Nothing’s Open!")
                .color(text_dark())
                .strong()
                .italics(),
        );
        ui.label(RichText::new(detail).color(subtle_dark()));
    });
}
pub(in crate::app) const PANE_HEADER_ACTION_GAP: f32 = 4.0;
pub(in crate::app) const PANE_HEADER_BOTTOM_SPACE: f32 = 20.0;
pub(in crate::app) const PANE_HEADER_WIDE_BREAKPOINT: f32 = 600.0;
const PANE_HEADER_MIN_LEFT_WIDTH: f32 = 200.0;
pub(in crate::app) const PANE_HEADER_COMMON_ACTIONS_WIDTH: f32 = 205.0;

/// Width of the title column when pane actions can remain beside it. Returning
/// `None` is the shared signal for tag and folder headers to put actions below
/// the title instead, preventing either header from overlapping at narrow
/// docked or window sizes.
pub(in crate::app) fn pane_header_inline_left_width(available: f32, action_width: f32) -> Option<f32> {
    (available >= PANE_HEADER_WIDE_BREAKPOINT).then(|| {
        (available - action_width - PANE_HEADER_SECTION_GAP).max(PANE_HEADER_MIN_LEFT_WIDTH)
    })
}

/// Border states shared by the custom search and keyword pills. Their fill is
/// intentionally stable; hover and keyboard focus use the same strokes as an
/// ordinary application text edit so the custom pill geometry does not create
/// a second input style.
pub(in crate::app) fn pane_header_input_stroke(ui: &Ui, hovered: bool, focused: bool) -> Stroke {
    if focused {
        ui.visuals().selection.stroke
    } else if hovered {
        ui.visuals().widgets.hovered.bg_stroke
    } else {
        Stroke::new(1.0_f32, foundation_input_edge())
    }
}

pub(in crate::app) fn pane_header_path_parts(display_path: &str) -> (Vec<(String, PathBuf)>, String) {
    let mut components: Vec<&str> = tag_path::segments(display_path).collect();
    let title = components.pop().unwrap_or_default().to_owned();
    let mut path = PathBuf::new();
    let breadcrumbs = components
        .into_iter()
        .map(|component| {
            path.push(component);
            (component.to_owned(), path.clone())
        })
        .collect();
    (breadcrumbs, title)
}

/// Draw clickable path segments above a pane title. A placeholder-free custom
/// row keeps the hover fill behind the text while preserving the compact tag
/// header typography.
pub(in crate::app) fn pane_header_breadcrumbs(
    ui: &mut Ui,
    breadcrumbs: &[(String, PathBuf)],
) -> Option<(PathBuf, String)> {
    if breadcrumbs.is_empty() {
        return None;
    }

    const ITEM_GAP: f32 = 2.0;
    const SEGMENT_HORIZONTAL_PADDING: f32 = 8.0;
    let mut clicked = None;
    let breadcrumb_font = FontId::proportional(11.0);
    let chevron =
        ui.painter()
            .layout_no_wrap("›".to_owned(), FontId::proportional(12.0), subtle_dark());
    let segments: Vec<_> = breadcrumbs
        .iter()
        .map(|(label, _)| {
            ui.painter()
                .layout_no_wrap(label.clone(), breadcrumb_font.clone(), subtle_dark())
        })
        .collect();
    let row_height = segments
        .iter()
        .map(|galley| galley.size().y)
        .fold(chevron.size().y, f32::max);
    let row_width = segments
        .iter()
        .map(|galley| galley.size().x + SEGMENT_HORIZONTAL_PADDING + chevron.size().x)
        .sum::<f32>()
        + ITEM_GAP * (breadcrumbs.len() * 2 - 1) as f32
        - SEGMENT_HORIZONTAL_PADDING * 0.5;
    let (row_rect, row_response) =
        ui.allocate_exact_size(Vec2::new(row_width, row_height), Sense::hover());
    // Let the first segment's hover target extend into the icon/text gap. Its
    // glyph then begins at the row origin, exactly where the title begins,
    // while retaining four points of clickable padding on either side.
    let mut x = row_rect.left() - SEGMENT_HORIZONTAL_PADDING * 0.5;

    for (index, ((label, path), galley)) in breadcrumbs.iter().zip(segments).enumerate() {
        let segment_size = Vec2::new(galley.size().x + SEGMENT_HORIZONTAL_PADDING, row_height);
        let rect = egui::Rect::from_min_size(egui::pos2(x, row_rect.top()), segment_size);
        let response = ui
            .interact(rect, row_response.id.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(4),
                menu_row_hover(),
            );
        }
        let text_position = egui::Align2::CENTER_CENTER
            .align_size_within_rect(galley.size(), rect)
            .min;
        ui.painter().galley_with_override_text_color(
            text_position,
            galley,
            if response.hovered() {
                text_dark()
            } else {
                subtle_dark()
            },
        );
        if response.clicked() {
            clicked = Some((path.clone(), label.clone()));
        }

        x = rect.right() + ITEM_GAP;
        let chevron_rect = egui::Rect::from_min_size(
            egui::pos2(x, row_rect.center().y - chevron.size().y * 0.5),
            chevron.size(),
        );
        ui.painter()
            .galley(chevron_rect.min, chevron.clone(), subtle_dark());
        x = chevron_rect.right() + ITEM_GAP;
    }
    clicked
}

pub(in crate::app) fn navigate_folder_browser(pane: &mut FolderBrowserState, path: PathBuf, label: String) {
    pane.selection.clear(); pane.selected_tag = None;
    if pane.rel_path == path {
        return;
    }
    pane.rel_path = path;
    pane.label = label;
    pane.filter.clear();
    pane.keyword_terms.clear();
    pane.cached_generation = u64::MAX;
    pane.cached_source_len = usize::MAX;
    pane.tree = TagTree::default();
    pane.group_tree = TagTree::default();
    // The Groups draw rebuilds only when this key moves; a new folder under
    // the same generation and entry count would otherwise keep the empty tree.
    pane.group_tree_for = None;
    pane.filter_cache = FilterCache::default();
    // A port's tags waiting to be selected belong to the folder the port
    // landed in. Left armed, they would replace whatever the user selected
    // on coming back to it, however much later that is.
    pane.select_when_listed = None;
}

/// Scenario-header launcher using Baboon's bundled application artwork rather
/// than the executable icon discovered for the global tools toolbar.
fn scenario_launcher_button(
    ui: &mut Ui,
    image_uri: &'static str,
    image_bytes: &'static [u8],
    label: &str,
    enabled: bool,
) -> egui::Response {
    let image = egui::Image::from_bytes(image_uri, image_bytes)
        .fit_to_exact_size(Vec2::splat(BUTTON_ICON_SIZE));
    ui.add_enabled(
        enabled,
        egui::Button::image_and_text(image, label).min_size(Vec2::new(0.0, BUTTON_HEIGHT)),
    )
}

/// The scenario header's launch buttons. `kit_index` is the workspace whose
/// pane is drawing this. Readiness is resolved against that workspace's
/// editing kit rather than the focused one, and a launch makes it active
/// first: it saves the tag and starts an external editor, neither of which
/// should follow the wrong game.
pub(in crate::app) fn draw_scenario_launcher_buttons(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    entry: &TagEntry,
) {
    let kit = cx.model.kits[kit_index].id;
    if entry.group_tag != u32::from_be_bytes(*b"scnr") {
        return;
    }
    let key = entry.key.clone();
    // Halo Combat Evolved's Sapien cannot be handed a scenario, and
    // Campaign Evolved has no Sapien at all. Neither is a button worth
    // greying out — a control that can never work reads as something the
    // user has misconfigured.
    let offers_sapien = cx.model.kit_offers_scenario_sapien(kit_index);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let tag_test_ready = cx.model.can_launch_scenario_in_tag_test(ui.ctx(), kit_index, entry);
        if scenario_launcher_button(
            ui,
            "bytes://baboon_app_icons/tag-test.png",
            include_root_bytes!("assets/App Icons/Tag Test.png"),
            "TagTest",
            tag_test_ready,
        )
        .on_hover_text("Save if needed, then launch this scenario in tag_test")
        .clicked()
        {
            cx.send(KitsCommand::LaunchScenario {
                kit,
                key: key.clone(),
                tool: ScenarioTool::TagTest,
            });
        }
        if offers_sapien {
            let sapien_ready = cx.model.can_launch_scenario_in_sapien(ui.ctx(), kit_index, entry);
            if scenario_launcher_button(
                ui,
                "bytes://baboon_app_icons/sapien.png",
                include_root_bytes!("assets/App Icons/Sapien.png"),
                "Sapien",
                sapien_ready,
            )
            .on_hover_text("Save if needed, then launch this scenario in Sapien")
            .clicked()
            {
                cx.send(KitsCommand::LaunchScenario {
                    kit,
                    key: key.clone(),
                    tool: ScenarioTool::Sapien,
                });
            }
        }
        ui.label(RichText::new("Open scenario in:").color(subtle_dark()));
    });
}
