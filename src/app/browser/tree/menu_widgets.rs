//! Context-menu buttons, rows and hover popups the browser menus are built from.

use super::*;

/// Whether a painted hover popup may show this frame, timed as egui times its
/// own tooltips (`Tooltip::should_show_tooltip` in 0.37): not until the
/// pointer has rested for `tooltip_delay`, not after a click until the
/// pointer moves again, and at once while one was shown within
/// `tooltip_grace_time`, so moving along the rows keeps the popup up.
/// Call it only for a hovered response: showing is what starts the grace.
pub(in crate::app) fn hover_popup_due(ui: &Ui) -> bool {
    let ctx = ui.ctx();
    let interaction = ctx.global_style().interaction.clone();
    let (now, since_scroll, since_click, since_move) = ctx.input(|input| {
        (
            input.time,
            input.time_since_last_scroll(),
            input.pointer.time_since_last_click(),
            input.pointer.time_since_last_movement(),
        )
    });
    if since_scroll < interaction.tooltip_delay {
        ctx.request_repaint_after_secs(interaction.tooltip_delay - since_scroll);
        return false;
    }
    // Clicking a row and resting there should not raise its popup.
    if since_click < since_move + 0.1 {
        return false;
    }
    let shown_id = egui::Id::unique("baboon_hover_popup_shown");
    let recently_shown = ctx
        .data(|data| data.get_temp::<f64>(shown_id))
        .is_some_and(|shown| now - shown < f64::from(interaction.tooltip_grace_time));
    if !recently_shown {
        let still_for = since_scroll.min(since_move).min(since_click);
        if still_for < interaction.tooltip_delay {
            ctx.request_repaint_after_secs(interaction.tooltip_delay - still_for);
            return false;
        }
    }
    ctx.data_mut(|data| data.insert_temp(shown_id, now));
    true
}

/// Hover text for a drag source, which egui's own tooltips cannot be.
///
/// Written for egui 0.29, whose tooltip `Area` entered the hit-test: once
/// one had shown, the next press landed on the tooltip instead of the
/// widget, so a drag source under it never started its drag. egui 0.37
/// builds a text-only tooltip non-interactable (`Tooltip::show`), which
/// should let the press through, but "aim at the row, then drag" is exactly
/// how the browser rows and library cards are used, so they keep this:
/// pure painting on a Tooltip-order layer, which registers no widget and no
/// area for a press to land on whatever egui's tooltips do.
/// `control_a_bare_drag_source_sets_its_payload` pins the drag.
/// `text` is asked for only when the tooltip is drawn: every visible row
/// calls this every frame, hovered or not.
pub(in crate::app) fn hover_tooltip_beside_pointer(ui: &Ui, response: &egui::Response, text: impl FnOnce() -> String) {
    if !response.hovered() || response.dragged() || !hover_popup_due(ui) {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        response.id.with("hover_tooltip"),
    ));
    let galley = painter.layout(
        text(),
        FontId::proportional(12.5),
        text_dark(),
        360.0,
    );
    let padding = Vec2::new(7.0, 5.0);
    let mut rect = egui::Rect::from_min_size(
        pointer + Vec2::new(14.0, 18.0),
        galley.size() + padding * 2.0,
    );
    // Keep it on screen; never under the pointer, so even egui's
    // closest-widget search cannot be confused by it.
    let screen = ui.ctx().content_rect();
    if rect.right() > screen.right() {
        rect = rect.translate(Vec2::new(screen.right() - rect.right(), 0.0));
    }
    if rect.bottom() > screen.bottom() {
        rect = rect.translate(Vec2::new(0.0, -rect.height() - 24.0));
    }
    let visuals = ui.visuals();
    painter.rect(rect, 4.0, visuals.window_fill, visuals.window_stroke, egui::StrokeKind::Middle);
    painter.galley(rect.min + padding, galley, text_dark());
}

pub(in crate::app) fn context_menu_button(ui: &mut Ui, label: &str) -> egui::Response {
    let size = Vec2::new(ui.available_width().max(1.0), 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
    });

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        if response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                Stroke::NONE,
                egui::StrokeKind::Middle,
            );
        }

        let enabled = ui.is_enabled();
        let color = if enabled {
            text_dark()
        } else {
            ui.visuals().widgets.noninteractive.fg_stroke.color
        };
        let mut text_x = rect.left() + 8.0;
        if let Some(image) = context_menu_app_icon(label) {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 16.0, rect.center().y),
                Vec2::splat(16.0),
            );
            image
                .tint(if enabled {
                    Color32::WHITE
                } else {
                    // fixed: dims the icon image itself
                    Color32::from_white_alpha(90)
                })
                .paint_at(ui, icon_rect);
            text_x += 22.0;
        } else if let Some(icon) = context_menu_icon(label) {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 16.0, rect.center().y),
                Vec2::splat(16.0),
            );
            button_icon_image(ui, icon, color, 16.0).paint_at(ui, icon_rect);
            text_x += 22.0;
        }
        ui.painter().text(
            egui::pos2(text_x, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            color,
        );
    }
    response
}

pub(in crate::app::browser) fn context_menu_primary_button(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    width: f32,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        const ICON_SIZE: f32 = 16.0;
        const ICON_TEXT_GAP: f32 = 4.0;
        const VERTICAL_PADDING: f32 = 8.0;

        let font_id = FontId::proportional(12.0);
        let text_galley = ui.painter().layout_no_wrap(
            label.to_owned(),
            font_id,
            if ui.is_enabled() {
                text_dark()
            } else {
                ui.visuals().widgets.noninteractive.fg_stroke.color
            },
        );
        let button_height =
            VERTICAL_PADDING * 2.0 + ICON_SIZE + ICON_TEXT_GAP + text_galley.size().y;
        let size = Vec2::new(width, button_height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
        });

        if ui.is_rect_visible(rect) {
            let system_visuals = foundation_visuals();
            let interactive = ui.is_enabled();
            let hovered = interactive && (response.hovered() || response.has_focus());
            let pressed = interactive && response.is_pointer_button_down_on();
            let fill = if pressed {
                system_visuals.widgets.active.weak_bg_fill
            } else if hovered {
                system_visuals.widgets.hovered.weak_bg_fill
            } else if interactive {
                system_visuals.widgets.inactive.weak_bg_fill
            } else {
                system_visuals.widgets.noninteractive.weak_bg_fill
            };
            let stroke = if hovered || pressed {
                Stroke::new(1.0_f32, foundation_input_edge())
            } else {
                Stroke::NONE
            };
            ui.painter().rect(rect, 3.0, fill, stroke, egui::StrokeKind::Middle);

            let color = if interactive {
                text_dark()
            } else {
                ui.visuals().widgets.noninteractive.fg_stroke.color
            };
            if let Some(icon) = context_menu_icon(label) {
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(
                        rect.center().x,
                        rect.top() + VERTICAL_PADDING + ICON_SIZE * 0.5,
                    ),
                    Vec2::splat(ICON_SIZE),
                );
                if interactive {
                    button_icon_image(ui, icon, color, ICON_SIZE).paint_at(ui, icon_rect);
                } else {
                    paint_button_icon_at(ui, icon, icon_rect, color);
                }
            }
            let text_pos = egui::pos2(
                rect.center().x - text_galley.size().x * 0.5,
                rect.top() + VERTICAL_PADDING + ICON_SIZE + ICON_TEXT_GAP,
            );
            ui.painter().galley(text_pos, text_galley, color);
        }
        response
    })
    .inner
}

pub(super) fn context_menu_icon(label: &str) -> Option<ButtonIcon> {
    let exact = match label {
        "Reveal in Browser" => Some(ButtonIcon::NavigationPane),
        "Open Tag Folder" => Some(ButtonIcon::FolderOpen),
        "Collapse All" => Some(ButtonIcon::Closed),
        "Close Tab" => Some(ButtonIcon::CloseTab),
        "Discard Unsaved Changes" => Some(ButtonIcon::Undo),
        "Open Selected Items" => Some(ButtonIcon::Open),
        "Dump Selection to JSON..." => Some(ButtonIcon::Json),
        "Rename" => Some(ButtonIcon::Rename),
        "Duplicate" => Some(ButtonIcon::Duplicate),
        "Delete" => Some(ButtonIcon::Garbage),
        "Edit Shortcut..." => Some(ButtonIcon::Edit),
        "Remove Shortcut" => Some(ButtonIcon::Garbage),
        "Move" => Some(ButtonIcon::Move),
        "Copy To" => Some(ButtonIcon::Copy),
        "Open in File Explorer" | "Open in Finder" | "Open in File Manager" => Some(ButtonIcon::FileExplorer),
        "Add to Favorites" | "Remove from Favorites" => Some(ButtonIcon::Favourite),
        "Copy Tag Path" => Some(ButtonIcon::CopyPath),
        "Copy Folder Path" => Some(ButtonIcon::CopyPath),
        "Find Tag References..." => Some(ButtonIcon::Find),
        "Dump Tag to JSON..." => Some(ButtonIcon::Json),
        "Dump Tag References..." => Some(ButtonIcon::Doc),
        "Reimport" | "Recompile" => Some(ButtonIcon::Import),
        "Export Strings..." => Some(ButtonIcon::Export),
        _ => None,
    };
    exact.or_else(|| {
        if label.starts_with("Move to") {
            Some(ButtonIcon::Move)
        } else if label.starts_with("Copy to") {
            Some(ButtonIcon::Copy)
        } else if label.starts_with("Import ") {
            Some(ButtonIcon::Import)
        } else if label.starts_with("Port ") {
            Some(ButtonIcon::Port)
        } else if label.starts_with("Open in new tab") {
            Some(ButtonIcon::Open)
        } else if label.starts_with("New tag") {
            Some(ButtonIcon::Add)
        } else if label.starts_with("New folder") {
            Some(ButtonIcon::FolderClosed)
        } else if label.starts_with("Rename folder") {
            Some(ButtonIcon::Rename)
        } else if label.starts_with("Delete folder") {
            Some(ButtonIcon::Garbage)
        } else if label.starts_with("Dump folder") {
            Some(ButtonIcon::Json)
        } else if label.starts_with("Extract") {
            Some(ButtonIcon::Export)
        } else {
            None
        }
    })
}

/// Keep extract actions in egui's nested menu so their clicks reach the
/// browser action dispatcher before the menu closes.
pub(in crate::app::browser) fn context_menu_submenu_button(
    ui: &mut Ui,
    label: &str,
    icon: ButtonIcon,
    add_contents: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    extract_submenu_button(ui, label, icon, false, add_contents)
}

/// Header menus are right-aligned, so their children open to the left.
pub(super) fn left_opening_context_menu_submenu_button(
    ui: &mut Ui,
    label: &str,
    icon: ButtonIcon,
    add_contents: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    extract_submenu_button(ui, label, icon, true, add_contents)
}

fn extract_submenu_button(
    ui: &mut Ui,
    label: &str,
    icon: ButtonIcon,
    opens_left: bool,
    add_contents: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    let mut action = None;
    let original_visuals = ui.visuals().clone();
    let original_menu_spacing = ui.spacing().menu_spacing;
    // egui positions a nested menu at parent.right + menu_spacing. A negative
    // offset puts the header child beyond the parent's left edge, while still
    // keeping it in the native menu hierarchy for reliable click dispatch.
    if opens_left {
        let margin = Frame::menu(ui.style()).total_margin();
        let parent_width = ui.max_rect().width() + margin.left + margin.right;
        ui.spacing_mut().menu_spacing =
            -(parent_width + CONTEXT_MENU_WIDTH + original_menu_spacing);
    }
    // egui paints its own arrow. Hide just its foreground, then draw our icon,
    // label and direction-specific chevron after restoring the menu style.
    {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(Color32::TRANSPARENT);
        visuals.widgets.inactive.fg_stroke.color = Color32::TRANSPARENT;
        visuals.widgets.hovered.fg_stroke.color = Color32::TRANSPARENT;
        visuals.widgets.active.fg_stroke.color = Color32::TRANSPARENT;
        visuals.widgets.open.fg_stroke.color = Color32::TRANSPARENT;
        visuals.widgets.noninteractive.fg_stroke.color = Color32::TRANSPARENT;
    }
    let menu = ui.menu_button(RichText::new(label).color(Color32::TRANSPARENT), |ui| {
        style_tag_context_menu(ui);
        action = add_contents(ui);
    });
    *ui.visuals_mut() = original_visuals;
    ui.spacing_mut().menu_spacing = original_menu_spacing;
    paint_extract_submenu_row(ui, &menu.response, label, icon, opens_left);
    action
}

fn paint_extract_submenu_row(
    ui: &Ui,
    response: &egui::Response,
    label: &str,
    icon: ButtonIcon,
    opens_left: bool,
) {
    let color = if ui.is_enabled() {
        text_dark()
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.left() + 16.0, response.rect.center().y),
        Vec2::splat(16.0),
    );
    paint_button_icon_at(ui, icon, icon_rect, color);
    ui.painter().text(
        egui::pos2(response.rect.left() + 30.0, response.rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        color,
    );
    paint_submenu_icon(ui, response, opens_left);
}

/// By the entry's group name only. The cross-game FOURCC table names `mode`
/// and `coll` as Halo 3's render and collision models, so falling back to it
/// offered a Halo CE model or collision geometry a reimport through the
/// wrong tool verb. Without a name nothing says which group it is.
pub(super) fn supports_tag_reimport(entry: &TagEntry) -> bool {
    entry
        .group_name
        .as_deref()
        .and_then(geometry_import_verb_for_group_name)
        .is_some()
}

/// The scenario launch rows use the same bundled application artwork as the
/// tag header instead of the generic vector icon used by ordinary Open actions.
pub(super) fn context_menu_app_icon(label: &str) -> Option<egui::Image<'static>> {
    let (uri, bytes): (&'static str, &'static [u8]) = match label {
        "Open in Sapien" => (
            "bytes://baboon_app_icons/sapien.png",
            include_root_bytes!("assets/App Icons/Sapien.png"),
        ),
        "Open in Tag Test" => (
            "bytes://baboon_app_icons/tag-test.png",
            include_root_bytes!("assets/App Icons/Tag Test.png"),
        ),
        "Open in VS Code" => (
            "bytes://baboon_app_icons/vs-code.svg",
            include_root_bytes!("assets/App Icons/VS Code.svg"),
        ),
        _ => return None,
    };
    Some(egui::Image::from_bytes(uri, bytes).fit_to_exact_size(Vec2::splat(16.0)))
}

pub(in crate::app) fn context_menu_separator(ui: &mut Ui) {
    ui.add_space(3.0);
    ui.separator();
    ui.add_space(3.0);
}

// Shared geometry and interaction treatment for ordinary list menus lives in
// `ui_kit::style_list_menu`, documented there; re-exported for the browser.
pub(in crate::app) use crate::app::ui_kit::style_list_menu;

pub(in crate::app) fn style_tag_context_menu(ui: &mut Ui) {
    // `set_min_width` is not enough here: during egui's menu sizing pass the
    // full-width rows can see a larger available width and grow the popup to
    // it. Fix both bounds so the content plus the menu frame's inset and
    // stroke on each side produces a 340-point frame at 100% display scaling.
    let menu_margin = Frame::menu(ui.style()).total_margin();
    ui.set_width((CONTEXT_MENU_WIDTH - menu_margin.sum().x).max(1.0));
    style_list_menu(ui);
}
