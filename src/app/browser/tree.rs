//! Browser tree, list, context-menu, and entry presentation.
//! It owns tag-browser filtering and presentation; source discovery, document loading, and edit application belong elsewhere.

use super::*;

pub(in crate::app) fn browser_open_requested(
    response: &egui::Response,
    double_click_to_open: bool,
) -> bool {
    if !plain_click(response) { return false; }
    if double_click_to_open {
        response.double_clicked()
    } else {
        response.clicked()
    }
}

/// Whether a click on a browser row carries none of the modifiers that make
/// it a select-only click (Ctrl, Cmd, Shift). Folder and group headers open
/// and toggle only on a plain click, as tag rows open.
pub(in crate::app) fn plain_click(response: &egui::Response) -> bool {
    !response.ctx.input(|input| input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift)
}

/// Shortcut rows launch tools rather than selecting tags, so Ctrl does not
/// reserve their click for browser selection.
pub(super) fn browser_shortcut_open_requested(response: &egui::Response, double_click_to_open: bool) -> bool {
    if double_click_to_open { response.double_clicked() } else { response.clicked() }
}

pub(in crate::app) const CONTEXT_MENU_WIDTH: f32 = 340.0;

/// A pending "reveal in tree" request threaded through the tree draw: it force-
/// opens the folder nodes along `remaining` (ancestor labels not yet descended)
/// and scrolls the matching leaf into view: the tag keyed `key`, or, for a
/// `folder` reveal, the folder labelled `key`, which is shown but not opened.
/// One-shot — cleared by the caller after the frame.
#[derive(Clone, Copy)]
pub(in crate::app) struct Reveal<'a> {
    pub(in crate::app) key: &'a str,
    pub(in crate::app) remaining: &'a [String],
    pub(in crate::app) folder: bool,
}

impl<'a> Reveal<'a> {
    /// True when this node's label is the next ancestor to descend into.
    /// Without case, as `is_current_folder` compares: a pane's or a
    /// favourite's path can be spelled differently from the tree.
    fn matches_node(self, label: &str) -> bool {
        self.remaining.first().is_some_and(|next| next.eq_ignore_ascii_case(label))
    }

    /// The reveal to forward to a matching node's children (one segment shorter).
    fn descend(self) -> Reveal<'a> {
        Reveal {
            key: self.key,
            remaining: self.remaining.get(1..).unwrap_or(&[]),
            folder: self.folder,
        }
    }

    /// The leaf key to scroll, but only once all ancestors have been descended
    /// (i.e. this node directly contains the target entry).
    fn leaf_key(self) -> Option<&'a str> {
        (self.remaining.is_empty() && !self.folder).then_some(self.key)
    }

    /// True when this node is the folder being revealed.
    fn is_target_folder(self, label: &str) -> bool {
        self.folder && self.remaining.is_empty() && self.key.eq_ignore_ascii_case(label)
    }
}

fn reveal_align_id() -> egui::Id {
    egui::Id::unique("browser_reveal_align")
}

/// How this frame's reveal scrolls its target into view: centred for an
/// explicit "Reveal in browser", or only as far as it takes for the reveal
/// that follows the current tab, so a click on a row already in view does
/// not move the tree.
pub(in crate::app) fn set_reveal_align(ctx: &egui::Context, align: Option<egui::Align>) {
    ctx.data_mut(|data| data.insert_temp(reveal_align_id(), align));
}

fn reveal_align(ui: &Ui) -> Option<egui::Align> {
    ui.data(|data| data.get_temp(reveal_align_id())).unwrap_or(Some(egui::Align::Center))
}

/// Build the reference-input string for a tag entry — `"fourcc:back\\slash"`
/// (group four-CC + extension-less backslash path) — matching the format
/// [`choose_tag_reference_input`] produces, for use as a drag payload.
pub(in crate::app) fn entry_reference_input(entry: &TagEntry) -> String {
    format_tag_reference_input(entry.group_tag, &entry_rel_path(entry))
}

/// An entry's tag path without its group extension: `objects\props\crate`.
pub(in crate::app) fn entry_rel_path(entry: &TagEntry) -> String {
    tag_path::without_extension(&entry.display_path).to_owned()
}

/// A path on disk as this host spells it. A root the user typed can mix
/// separators on Windows; shown, it should not. Tag paths are shown as they
/// are, never through this.
pub(in crate::app) fn native_display_path(path: &str) -> String {
    let separator = std::path::MAIN_SEPARATOR.to_string();
    path.replace(['\\', '/'], &separator)
}

/// The file an entry is on disk, for a drag that may leave Baboon and land
/// on Sapien. Cache and container tags have none.
pub(in crate::app) fn entry_loose_file(entry: &TagEntry) -> Option<PathBuf> {
    match &entry.location {
        TagEntryLocation::LooseFile(path) => Some(path.clone()),
        _ => None,
    }
}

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

pub(super) fn context_menu_primary_button(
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

fn context_menu_icon(label: &str) -> Option<ButtonIcon> {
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
pub(super) fn context_menu_submenu_button(
    ui: &mut Ui,
    label: &str,
    icon: ButtonIcon,
    add_contents: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    extract_submenu_button(ui, label, icon, false, add_contents)
}

/// Header menus are right-aligned, so their children open to the left.
fn left_opening_context_menu_submenu_button(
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
fn supports_tag_reimport(entry: &TagEntry) -> bool {
    entry
        .group_name
        .as_deref()
        .and_then(geometry_import_verb_for_group_name)
        .is_some()
}

/// The scenario launch rows use the same bundled application artwork as the
/// tag header instead of the generic vector icon used by ordinary Open actions.
fn context_menu_app_icon(label: &str) -> Option<egui::Image<'static>> {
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

/// Full-width submenu row for the tag's format-specific extraction actions.
/// Kept out of the primary action strip because it is a menu trigger, not a
/// direct command.
fn tag_extract_menu_button(
    ui: &mut Ui,
    entry: &TagEntry,
    open_left: bool,
) -> Option<BrowserAction> {
    // The stock submenu owns the click lifecycle; paint our icon over its row
    // to match the other context-menu actions.
    let contents = |ui: &mut Ui| {
        let mut action = None;
        ui.set_min_width(280.0);
        if supports_tag_geometry_extraction(entry)
            && context_menu_button(ui, "Extract model geometry").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_bsp_geometry_extraction(entry.group_tag)
            && context_menu_button(ui, "Extract BSP geometry").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_scenario_geometry_extraction(entry.group_tag)
            && context_menu_button(ui, "Extract level geometry (one file per BSP)").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_particle_geometry_extraction(entry.group_tag)
            && context_menu_button(ui, "Extract particle geometry (JMI + one JMS per object)")
                .clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_animation_extraction(entry, browser_game(ui))
            && context_menu_button(ui, "Extract animations").clicked()
        {
            action = Some(BrowserAction::ExtractAnimation(entry.key.clone()));
            close_menu(ui);
        }
        if supports_tag_import_info_extraction(entry)
            && context_menu_button(ui, "Extract import-info").clicked()
        {
            action = Some(BrowserAction::ExtractImportInfo(entry.key.clone()));
            close_menu(ui);
        }
        if is_bitmap_tag(entry)
            && context_menu_button(ui, "Extract bitmap images...").clicked()
        {
            action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
            close_menu(ui);
        }
        if is_bitmap_tag(entry)
            && browser_game_keeps_bitmap_sources(ui)
            && context_menu_button(ui, "Extract bitmap source...")
                .on_hover_text(BITMAP_SOURCE_HOVER)
                .clicked()
        {
            action = Some(BrowserAction::ExtractBitmapSource(entry.key.clone()));
            close_menu(ui);
        }
        if crate::app::editor::is_sound_group(entry.group_tag) {
            let language = browser_sound_language(ui);
            let localized = sound_may_have_languages(&entry.display_path);
            let extract_label = if localized {
                format!("Extract sounds ({language})")
            } else {
                "Extract sounds".to_owned()
            };
            if context_menu_button(ui, &extract_label).clicked() {
                action = Some(BrowserAction::ExtractSound {
                    keys: vec![entry.key.clone()],
                    all_languages: false,
                });
                close_menu(ui);
            }
            if localized {
                let available = browser_sound_available_languages(ui);
                let suffix = available.map_or_else(String::new, |count| format!(" ×{count}"));
                let response = ui
                    .add_enabled_ui(available != Some(0), |ui| {
                        context_menu_button(
                            ui,
                            &format!("Extract sounds (All Available Languages){suffix}"),
                        )
                    })
                    .inner
                    .on_disabled_hover_text(
                        "No localized sound banks are installed; shared SFX can still be extracted",
                    );
                if response.clicked() {
                    action = Some(BrowserAction::ExtractSound {
                        keys: vec![entry.key.clone()],
                        all_languages: true,
                    });
                    close_menu(ui);
                }
            }
        }
        if crate::app::editor::is_material_shader_tag(entry)
            && context_menu_button(ui, "Extract source shaders...").clicked()
        {
            action = Some(BrowserAction::ExtractMaterialShaderSources(
                entry.key.clone(),
            ));
            close_menu(ui);
        }
        if is_hlsl_include_tag(entry)
            && context_menu_button(ui, "Extract HLSL include...").clicked()
        {
            action = Some(BrowserAction::ExtractHlslIncludeSource(entry.key.clone()));
            close_menu(ui);
        }
        action
    };
    if open_left {
        left_opening_context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    } else {
        context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    }
}

fn entry_filename_lower(entry: &TagEntry) -> String {
    tag_path::name(&entry.display_path).to_ascii_lowercase()
}

/// How long a column sort's order is reused. Its dates and sizes come from
/// a cache that refreshes on the same interval, so a newer order could not
/// differ sooner.
const TABLE_ORDER_REUSE: std::time::Duration = std::time::Duration::from_secs(2);

/// Reorder a node's entry indices for display. `Natural` borrows the input with
/// no allocation; `Name`/`Type` and column sorts are sorted once and kept
/// until the folder's rows, their names or the sort change.
fn ordered_indices<'a>(
    ui: &Ui,
    indices: &'a [usize],
    entries: &[TagEntry],
    sort: BrowserSort,
) -> std::borrow::Cow<'a, [usize]> {
    use std::borrow::Cow;
    use std::hash::{Hash, Hasher};
    let table = table_sort_signature(ui);
    if table.is_none() && sort == BrowserSort::Natural {
        return Cow::Borrowed(indices);
    }
    // Hashing the rows is far cheaper than sorting them, which allocated a
    // lowercased name per row for every expanded folder every frame. The
    // names are part of the key, so a rename in place sorts again.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (sort, table).hash(&mut hasher);
    for &index in indices {
        index.hash(&mut hasher);
        if let Some(entry) = entries.get(index) {
            entry.display_path.hash(&mut hasher);
            entry.group_tag.hash(&mut hasher);
        }
    }
    let signature = hasher.finish();
    // One shared map, keyed by the signature itself and emptied when it grows
    // past the folders one screen can show, so orders of trees long rebuilt
    // do not pile up in egui's memory.
    type Orders = std::sync::Arc<std::sync::Mutex<HashMap<u64, (std::time::Instant, Vec<usize>)>>>;
    let orders = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Orders>(egui::Id::unique("browser_ordered_indices")).clone()
    });
    let mut orders = orders.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((at, order)) = orders.get(&signature)
        && (table.is_none() || at.elapsed() < TABLE_ORDER_REUSE)
    {
        return Cow::Owned(order.clone());
    }
    let order = ordered_indices_uncached(ui, indices, entries, sort);
    if orders.len() >= ORDERED_INDICES_KEPT {
        orders.clear();
    }
    orders.insert(signature, (std::time::Instant::now(), order.clone()));
    Cow::Owned(order)
}

/// How many folder orders [`ordered_indices`] keeps before starting over.
const ORDERED_INDICES_KEPT: usize = 256;

/// [`ordered_indices`], worked out from scratch.
fn ordered_indices_uncached(
    ui: &Ui,
    indices: &[usize],
    entries: &[TagEntry],
    sort: BrowserSort,
) -> Vec<usize> {
    use std::borrow::Cow;
    if let Some(indices) = table_order_entries(ui, indices, entries) {
        return indices;
    }
    let order: Cow<'_, [usize]> = match sort {
        BrowserSort::Natural => Cow::Borrowed(indices),
        // `sort_by_cached_key`, not `sort_by`: the key is a freshly lowercased
        // String, and computing it inside the comparator meant two allocations
        // per comparison -- ~9,000 of them per frame for a 600-entry folder,
        // repeated for every expanded folder. Cached, it is one per entry.
        BrowserSort::Name => {
            let mut sorted = indices.to_vec();
            sorted.sort_by_cached_key(|&index| entry_filename_lower(&entries[index]));
            Cow::Owned(sorted)
        }
        BrowserSort::Type => {
            let mut sorted = indices.to_vec();
            sorted.sort_by_cached_key(|&index| type_sort_key(&entries[index]));
            Cow::Owned(sorted)
        }
    };
    order.into_owned()
}

/// The order a folder level's children draw in. Every open level asks each
/// frame, so the natural order is a range rather than a fresh `Vec`, and a
/// sorted one compares labels in place rather than lowercasing each.
fn ordered_child_indices(ui: &Ui, children: &[TagTreeNode], sort: BrowserSort) -> ChildOrder {
    if let Some(indices) = table_order_folders(ui, children) {
        return ChildOrder::Listed(indices.into_iter());
    }
    if matches!(sort, BrowserSort::Natural) {
        return ChildOrder::Natural(0..children.len());
    }
    let mut indices: Vec<usize> = (0..children.len()).collect();
    indices.sort_by(|&a, &b| {
        let lower = |index: usize| children[index].label.bytes().map(|byte| byte.to_ascii_lowercase());
        lower(a).cmp(lower(b))
    });
    ChildOrder::Listed(indices.into_iter())
}

/// [`ordered_child_indices`]' answer.
enum ChildOrder {
    Natural(std::ops::Range<usize>),
    Listed(std::vec::IntoIter<usize>),
}

impl Iterator for ChildOrder {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Self::Natural(range) => range.next(),
            Self::Listed(indices) => indices.next(),
        }
    }
}

type FolderChevronCutouts = std::sync::Arc<std::sync::Mutex<Vec<egui::Rect>>>;

fn folder_chevron_cutouts_id() -> egui::Id {
    egui::Id::unique("browser_folder_chevron_cutouts")
}

/// Start a fresh collection for this tree. Descendant chevrons register their
/// rectangles here so an ancestor guide can be drawn as real line segments
/// around them instead of covering the guide with a background-colored patch.
///
/// The sidebar also starts one each frame: its section headers push chevrons
/// too, and on a frame that draws no tree (indexing, searching, no results)
/// nothing else would clear them, so the list grew with every repaint.
pub(super) fn begin_folder_chevron_collection(ui: &Ui) {
    ui.data_mut(|data| {
        data.insert_temp(
            folder_chevron_cutouts_id(),
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<egui::Rect>::new())),
        )
    });
}

fn folder_chevron_cutouts(ui: &Ui) -> Option<FolderChevronCutouts> {
    ui.data(|data| data.get_temp::<FolderChevronCutouts>(folder_chevron_cutouts_id()))
}

fn guide_segments_around_cutouts(
    x: f32,
    top: f32,
    bottom: f32,
    cutouts: &[egui::Rect],
    stroke: Stroke,
) -> Vec<egui::Shape> {
    let mut gaps: Vec<(f32, f32)> = cutouts
        .iter()
        .filter(|rect| rect.left() <= x && x <= rect.right())
        .map(|rect| {
            (
                (rect.top() - 1.0).max(top),
                (rect.bottom() + 1.0).min(bottom),
            )
        })
        .filter(|(gap_top, gap_bottom)| gap_top < gap_bottom)
        .collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut shapes = Vec::with_capacity(gaps.len() + 1);
    let mut cursor = top;
    for (gap_top, gap_bottom) in gaps {
        if cursor < gap_top {
            shapes.push(egui::Shape::line_segment(
                [egui::pos2(x, cursor), egui::pos2(x, gap_top)],
                stroke,
            ));
        }
        cursor = cursor.max(gap_bottom);
    }
    if cursor < bottom {
        shapes.push(egui::Shape::line_segment(
            [egui::pos2(x, cursor), egui::pos2(x, bottom)],
            stroke,
        ));
    }
    shapes
}

/// Folder-label ancestors of a tag's display path (filename removed).
pub(in crate::app) fn ancestor_labels(display_path: &str) -> Vec<String> {
    let mut segments: Vec<String> =
        tag_path::segments(display_path).map(str::to_owned).collect();
    segments.pop(); // drop the filename
    segments
}

/// How a tree's folders decide whether they are open.
#[derive(Clone, Copy)]
pub(in crate::app) enum FolderOpening<'a> {
    /// As the user left them. `Some(false)` closes every folder first: View
    /// → Collapse All. `Some(true)`, opening every folder, has no menu item
    /// any more; only tests ask for it.
    Remembered(Option<bool>),
    /// Every folder open: tests that measure a whole tree.
    #[cfg_attr(not(test), expect(dead_code, reason = "only tests draw a whole tree open"))]
    AllOpen,
    /// A search's results, open as their [`SearchFolders`] say. Kept apart
    /// from the remembered state, which clearing the search shows again.
    Search(&'a SearchFolders),
}

impl FolderOpening<'_> {
    /// Moves whenever folders may have opened or closed without being drawn.
    fn revision(self, ui: &Ui) -> u64 {
        match self {
            FolderOpening::Remembered(_) => open_requests(ui).iter().map(|request| request.serial).max().unwrap_or(0),
            FolderOpening::AllOpen => 1 << 63,
            FolderOpening::Search(folders) => (1 << 62) | folders.revision(),
        }
    }
}

/// Collapse All on a whole tree (`""`) or on one folder (`root`, from its
/// menu or an Alt-click on its arrow). Requests only ever close in the app:
/// `open` is true only in tests. Applied to each folder beneath the root the
/// first time it is drawn afterwards, so lazily loaded folders follow too.
///
/// A tree keeps every request not yet covered by a newer one. With one slot,
/// a second request replaced the first before the folders under a closed
/// folder had been drawn to take it, and they never collapsed.
#[derive(Clone)]
struct OpenRequest {
    root: String,
    open: bool,
    serial: u64,
}

fn open_request_scope_id() -> egui::Id {
    egui::Id::unique("browser_open_request_scope")
}

fn open_request_serial_id() -> egui::Id {
    egui::Id::unique("browser_open_request_serial")
}

/// Start drawing a tree: its open requests are kept under its own id.
fn begin_open_requests(ui: &Ui, open_all: Option<bool>) {
    let scope = ui.scope_id().with("browser_open_requests");
    ui.data_mut(|data| data.insert_temp(open_request_scope_id(), scope));
    if let Some(open) = open_all {
        push_open_request(ui, String::new(), open);
    }
}

/// How many uncovered requests a tree keeps; the oldest goes past this.
const MAX_OPEN_REQUESTS: usize = 32;

fn push_open_request(ui: &Ui, root: String, open: bool) {
    ui.data_mut(|data| {
        let Some(scope) = data.get_temp::<egui::Id>(open_request_scope_id()) else {
            return;
        };
        let serial = data.get_temp_mut_or_default::<u64>(open_request_serial_id());
        *serial += 1;
        let serial = *serial;
        let requests = data.get_temp_mut_or_default::<Vec<OpenRequest>>(scope);
        // One beneath the new root is decided by the new one wherever it
        // would have applied.
        requests.retain(|request| !key_is_beneath(&request.root, &root));
        requests.push(OpenRequest { root, open, serial });
        if requests.len() > MAX_OPEN_REQUESTS {
            requests.remove(0);
        }
    });
}

fn open_requests(ui: &Ui) -> Vec<OpenRequest> {
    ui.data(|data| {
        data.get_temp::<egui::Id>(open_request_scope_id())
            .and_then(|scope| data.get_temp::<Vec<OpenRequest>>(scope))
            .unwrap_or_default()
    })
}

/// The newest request whose root holds `path`: the one that decides it.
fn open_request_for(ui: &Ui, path: &Path) -> Option<OpenRequest> {
    let key = search_node_key(path);
    open_requests(ui)
        .into_iter()
        .filter(|request| key_is_beneath(&key, &request.root))
        .max_by_key(|request| request.serial)
}

/// Whether search key `key` is `root` or beneath it; `""` holds everything.
fn key_is_beneath(key: &str, root: &str) -> bool {
    crate::app::kits::loading::scope_contains(root, key)
}

/// What a folder header needs to know to open: from a search, or from the
/// remembered state with any pending open request.
#[derive(Clone, Copy)]
struct HeaderOpening<'a> {
    default_open: bool,
    force_open: bool,
    /// The node's path, which keys open requests and search state.
    path: &'a Path,
    search: Option<&'a SearchFolders>,
}

impl<'a> HeaderOpening<'a> {
    fn new(opening: FolderOpening<'a>, path: &'a Path, filter: &str, force_open: bool) -> Self {
        HeaderOpening {
            default_open: matches!(opening, FolderOpening::AllOpen) || !filter.is_empty(),
            force_open,
            path,
            search: match opening {
                FolderOpening::Search(folders) => Some(folders),
                _ => None,
            },
        }
    }

    fn state_id(self, ui: &Ui, id_source: &str) -> egui::Id {
        let id = ui.make_persistent_id(id_source);
        if self.search.is_some() { id.with("search_results") } else { id }
    }

    /// Load the header's open state and apply what this opening says.
    fn load(self, ui: &Ui, id: egui::Id) -> egui::collapsing_header::CollapsingState {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            self.default_open,
        );
        if let Some(folders) = self.search {
            state.set_open(folders.is_open(self.path));
        } else if let Some(request) = open_request_for(ui, self.path) {
            let applied = id.with("open_request");
            if ui.data(|data| data.get_temp::<u64>(applied)) != Some(request.serial) {
                state.set_open(request.open);
                ui.data_mut(|data| data.insert_temp(applied, request.serial));
            }
        }
        if self.force_open {
            // A search's folders take their open state from `SearchFolders`
            // every frame, so a reveal opening one is recorded there too;
            // otherwise the next frame closes it under the row just revealed.
            if let Some(folders) = self.search
                && !folders.is_open(self.path)
            {
                folders.toggle(self.path, true, false);
            }
            state.set_open(true);
        }
        state
    }

    /// After drawing: a click that opened or closed the header, with Alt
    /// held, opens or closes everything inside it too.
    fn after_toggle(self, ui: &Ui, was_open: bool, now_open: bool) {
        if was_open == now_open {
            return;
        }
        // Alt-closing closes everything inside too. There is no opening
        // everything: in a big kit that loads and draws every folder at
        // once, and the app stops answering.
        let everything = !now_open && ui.input(|input| input.modifiers.alt);
        if let Some(folders) = self.search {
            folders.toggle(self.path, now_open, everything);
        } else if everything {
            push_open_request(ui, search_node_key(self.path), now_open);
        }
    }

    fn count(self) -> Option<usize> {
        self.search.and_then(|folders| folders.count(self.path))
    }
}

/// Collapse All for one folder and everything inside it.
fn subtree_open_menu_items(ui: &mut Ui, path: &Path, search: Option<&SearchFolders>) {
    if context_menu_button(ui, "Collapse All").clicked() {
        match search {
            Some(folders) => folders.toggle(path, false, true),
            None => push_open_request(ui, search_node_key(path), false),
        }
        close_menu(ui);
    }
}

/// `filter` narrows what is drawn; pass `""` for a tree that is already
/// filtered. A non-empty `filter` opens folders, as [`FolderOpening::AllOpen`]
/// does: a pre-filtered tree is drawn with its search's own opening instead.
pub(in crate::app) fn draw_tree(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    begin_folder_chevron_collection(ui);
    begin_open_requests(ui, match opening {
        FolderOpening::Remembered(open_all) => open_all,
        _ => None,
    });
    let mut clicked = None;
    if !folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    let child_sort = if groups_mode {
        BrowserSort::Natural
    } else {
        sort
    };
    for index in ordered_child_indices(ui, &tree.children, child_sort) {
        let node = &tree.children[index];
        let action = draw_tree_node(
            ui,
            node,
            entries,
            selected,
            filter,
            opening,
            show_prefixes,
            double_click_to_open,
            groups_mode,
            reveal,
            sort,
            folders_before_tags,
            favorite_keys,
            is_container,
            game,
        );
        clicked = clicked.or(action);
    }
    if folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    // Last, so it covers whatever the tree left over. Groups mode is excluded
    // for the same reason the folder menu is: a group node's path is a label,
    // not a folder, and there is no root to author into.
    if is_container && !groups_mode {
        let action = draw_container_root_target(ui);
        clicked = clicked.or(action);
    }
    clicked
}

/// Draw a loose folder tree whose folders load as they open. Drawing reads
/// the tree and changes nothing: an open folder not yet loaded shows as
/// loading and has its path pushed onto `load_requests`, for
/// [`load_lazy_folders`] to load once the frame's drawing is over.
pub(in crate::app) fn draw_tree_lazy(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
    open_all: Option<bool>,
) -> Option<BrowserAction> {
    begin_folder_chevron_collection(ui);
    begin_open_requests(ui, open_all);
    let mut clicked = None;
    if !folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    for index in ordered_child_indices(ui, &tree.children, sort) {
        let node = &tree.children[index];
        let action = draw_tree_node_lazy(
            ui,
            node,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            load_requests,
            reveal,
            sort,
            folders_before_tags,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    if folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    clicked
}

/// What a folder block's height depends on besides the open state of the
/// folders in it: the tree, the query and the view options. A height cached
/// under one key is never reused under another.
struct FolderLayoutKey<'a> {
    node: &'a TagTreeNode,
    entries: &'a [TagEntry],
    filter: &'a str,
    /// [`FolderOpening::revision`].
    opening: u64,
    folders_before_tags: bool,
    groups_mode: bool,
}

impl FolderLayoutKey<'_> {
    fn hash(&self, ui: &Ui) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::ptr::from_ref(self.node).hash(&mut hasher);
        self.node.entries.len().hash(&mut hasher);
        self.node.children.len().hash(&mut hasher);
        self.entries.as_ptr().hash(&mut hasher);
        self.entries.len().hash(&mut hasher);
        self.filter.hash(&mut hasher);
        self.opening.hash(&mut hasher);
        self.folders_before_tags.hash(&mut hasher);
        self.groups_mode.hash(&mut hasher);
        // The source generation the tree was built for. The addresses above
        // alone can be reused by a later rebuild with the same lengths (a move
        // that keeps every count), which would reuse a stale height.
        ui.data(|data| data.get_temp::<u64>(tree_generation_id())).hash(&mut hasher);
        let spacing = ui.spacing();
        spacing.interact_size.y.to_bits().hash(&mut hasher);
        spacing.item_spacing.y.to_bits().hash(&mut hasher);
        spacing.indent.to_bits().hash(&mut hasher);
        ui.ctx().pixels_per_point().to_bits().hash(&mut hasher);
        hasher.finish()
    }
}

fn tree_generation_id() -> egui::Id {
    egui::Id::unique("browser_tree_generation")
}

/// Note the source generation the tree about to be drawn was built for, so a
/// folder block's cached height is never reused across a rebuild.
pub(super) fn note_tree_generation(ui: &Ui, generation: u64) {
    ui.data_mut(|data| data.insert_temp(tree_generation_id(), generation));
}

fn folder_animation_counter_id() -> egui::Id {
    egui::Id::unique("browser_folder_animations")
}

/// Count a folder whose open/close animation is mid-way. A block whose
/// drawing saw one measured a height that is about to change, so it is not
/// cached.
fn note_folder_animation(ui: &Ui, state: &egui::collapsing_header::CollapsingState) {
    let openness = state.openness(ui.ctx());
    if openness > 0.0 && openness < 1.0 {
        ui.data_mut(|data| {
            *data.get_temp_mut_or_default::<u64>(folder_animation_counter_id()) += 1
        });
    }
}

fn folder_animations(ui: &Ui) -> u64 {
    ui.data(|data| {
        data.get_temp::<u64>(folder_animation_counter_id())
            .unwrap_or_default()
    })
}

/// Draw one folder (header and open body) through `draw`, unless the height
/// it had the last time it was drawn puts all of it outside the clip rect:
/// then reserve that height and draw nothing.
///
/// A folder's contents change while it is skipped only through the source
/// (New Folder inserts into the tree in place, a refresh rebuilds it), and
/// every such change moves the kit generation the key hashes; anything else
/// needs the folder on screen. Everything it depends on is in `key`, a
/// [`FolderLayoutKey`] hash.
/// A folder row's text: its name, after `[folder] ` when prefixes are shown.
/// Borrowed when there is no prefix, as each visible folder asks every frame.
fn prefixed_folder_label(label: &str, show_prefixes: bool) -> std::borrow::Cow<'_, str> {
    if show_prefixes {
        std::borrow::Cow::Owned(format!("[folder] {label}"))
    } else {
        std::borrow::Cow::Borrowed(label)
    }
}

fn with_folder_block_skipping(
    ui: &mut Ui,
    id_source: &str,
    key: u64,
    on_path: bool,
    draw: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    let id = ui
        .make_persistent_id(id_source)
        .with("browser_folder_block");
    let spacing = ui.spacing().item_spacing.y;
    if !on_path
        && !browser_navigation_building(ui) && browser_navigation_target(ui).is_none()
        && tree_skips_rows()
        && let Some((cached_key, height)) = ui.data(|data| data.get_temp::<(u64, f32)>(id))
        && cached_key == key
        && height > spacing
    {
        let rect =
            egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height));
        if !ui.is_rect_visible(rect) {
            ui.allocate_space(Vec2::new(0.0, height - spacing));
            return None;
        }
    }
    let top = ui.cursor().top();
    let animations = folder_animations(ui);
    let clicked = draw(ui);
    let height = ui.cursor().top() - top;
    if folder_animations(ui) == animations {
        ui.data_mut(|data| data.insert_temp(id, (key, height)));
    } else {
        ui.data_mut(|data| data.remove::<(u64, f32)>(id));
    }
    clicked
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_tree_node_lazy(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    if !filter.is_empty() && !lazy_node_matches(node, entries, filter) {
        return None;
    }
    let on_path = reveal.is_some_and(|reveal| reveal.matches_node(&node.label));
    let is_target = reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label));
    let layout_key = FolderLayoutKey {
        node,
        entries,
        filter,
        opening: FolderOpening::Remembered(None).revision(ui),
        folders_before_tags,
        groups_mode: false,
    }
    .hash(ui);
    with_folder_block_skipping(ui, &node.label, layout_key, on_path || is_target, |ui| {
        draw_tree_node_lazy_block(
            ui,
            node,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            load_requests,
            reveal,
            on_path,
            sort,
            folders_before_tags,
            favorite_keys,
            game,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_tree_node_lazy_block(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    on_path: bool,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let inner_reveal = on_path.then(|| reveal.expect("on_path implies reveal").descend());
    let mut clicked = None;
    let folder_label = prefixed_folder_label(&node.label, show_prefixes);
    let response = show_folder_tree_header(
        ui,
        &node.label,
        &folder_label,
        folder_label_color(ui, node),
        HeaderOpening::new(FolderOpening::Remembered(None), &node.rel_path, filter, on_path),
        is_current_folder(selected, &node.rel_path),
        Some(&node.rel_path),
        |ui| {
            if !node.entries_loaded {
                load_requests.push(node.rel_path.clone());
                ui.label(RichText::new("Loading…").color(subtle_dark()).small());
            }
            let leaf_key = inner_reveal.and_then(Reveal::leaf_key);
            if !folders_before_tags {
                let action = draw_entry_list(
                    ui,
                    &node.entries,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    leaf_key,
                    sort,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
            for index in ordered_child_indices(ui, &node.children, sort) {
                let child = &node.children[index];
                let action = draw_tree_node_lazy(
                    ui,
                    child,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    load_requests,
                    inner_reveal,
                    sort,
                    folders_before_tags,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
            if folders_before_tags {
                let action = draw_entry_list(
                    ui,
                    &node.entries,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    leaf_key,
                    sort,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
        },
    );
    if reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label)) {
        response.scroll_to_me(reveal_align(ui));
    }
    paint_folder_columns(ui, response.rect, None, Some(&node.rel_path));
    hover_tooltip_beside_pointer(ui, &response, || tag_path::relative_tag_path(&node.rel_path));
    context_menu(&response, |ui| {
        style_tag_context_menu(ui);
        let favorited = browser_favorite_folders(ui).map(|folders| {
            folders
                .iter()
                .any(|path| paths_match_case_insensitive(path, &node.rel_path))
        });
        // A folder tab draws this tree too, and offers its subfolders in a new
        // tab as the indexed tree beside it does.
        if let Some(action) = loose_folder_primary_menu_items(
            ui,
            &node.rel_path,
            &node.label,
            favorited,
            browser_is_folder_pane(ui),
            |ui| folder_extract_menu_button(ui, node, entries, false, false),
        ) {
            clicked = Some(action);
        }
        if let Some(action) = loose_folder_location_menu_items(ui, &node.rel_path, None) {
            clicked = Some(action);
        }
        context_menu_separator(ui);
        if context_menu_button(ui, "Dump folder to JSON...").clicked() {
            clicked = Some(BrowserAction::DumpLooseFolderJson {
                rel_path: node.rel_path.clone(),
                label: node.label.clone(),
            });
            close_menu(ui);
        }
        context_menu_separator(ui);
        subtree_open_menu_items(ui, &node.rel_path, None);
    });
    if response.double_clicked() && plain_click(&response) {
        clicked = Some(BrowserAction::OpenFolderBrowser {
            rel_path: node.rel_path.clone(),
            label: node.label.clone(),
            open_in_new_tab: false,
        });
    }
    clicked
}

pub(in crate::app) fn draw_tree_node(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    if !filter.is_empty() && !node_matches(node, entries, filter) {
        return None;
    }
    let on_path = reveal.is_some_and(|reveal| reveal.matches_node(&node.label));
    let is_target = reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label));
    let layout_key = FolderLayoutKey {
        node,
        entries,
        filter,
        opening: opening.revision(ui),
        folders_before_tags,
        groups_mode,
    };
    let layout_key = layout_key.hash(ui);
    with_folder_block_skipping(ui, &node.label, layout_key, on_path || is_target, |ui| {
        draw_tree_node_block(
            ui,
            node,
            entries,
            selected,
            filter,
            opening,
            show_prefixes,
            double_click_to_open,
            groups_mode,
            reveal,
            on_path,
            sort,
            folders_before_tags,
            favorite_keys,
            is_container,
            game,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_tree_node_block(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    on_path: bool,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let inner_reveal = on_path.then(|| reveal.expect("on_path implies reveal").descend());
    let mut clicked = None;
    let body = |ui: &mut Ui| {
        let leaf_key = inner_reveal.and_then(Reveal::leaf_key);
        if !folders_before_tags {
            let action = draw_entry_list(
                ui,
                &node.entries,
                entries,
                selected,
                filter,
                show_prefixes,
                double_click_to_open,
                leaf_key,
                sort,
                favorite_keys,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
        for index in ordered_child_indices(ui, &node.children, sort) {
            let child = &node.children[index];
            let action = draw_tree_node(
                ui,
                child,
                entries,
                selected,
                filter,
                opening,
                show_prefixes,
                double_click_to_open,
                groups_mode,
                inner_reveal,
                sort,
                folders_before_tags,
                favorite_keys,
                is_container,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
        if folders_before_tags {
            let action = draw_entry_list(
                ui,
                &node.entries,
                entries,
                selected,
                filter,
                show_prefixes,
                double_click_to_open,
                leaf_key,
                sort,
                favorite_keys,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
    };
    let header_opening = HeaderOpening::new(opening, &node.rel_path, filter, on_path);
    let header_response = if groups_mode {
        show_group_tree_header(
            ui,
            &node.label,
            folder_label_color(ui, node),
            show_prefixes,
            header_opening,
            body,
        )
    } else {
        let folder_label = prefixed_folder_label(&node.label, show_prefixes);
        show_folder_tree_header(
            ui,
            &node.label,
            &folder_label,
            folder_label_color(ui, node),
            header_opening,
            is_current_folder(selected, &node.rel_path),
            Some(&node.rel_path),
            body,
        )
    };
    if reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label)) {
        header_response.scroll_to_me(reveal_align(ui));
    }
    if !groups_mode {
        paint_folder_columns(ui, header_response.rect, None, Some(&node.rel_path));
        hover_tooltip_beside_pointer(ui, &header_response, || tag_path::relative_tag_path(&node.rel_path));
    }
    context_menu(&header_response, |ui| {
        if let Some(action) = draw_folder_context_menu_contents(ui, node, entries, groups_mode, is_container, favorite_keys) { clicked = Some(action); }
        context_menu_separator(ui);
        subtree_open_menu_items(ui, &node.rel_path, header_opening.search);
    });
    if !groups_mode && header_response.double_clicked() && plain_click(&header_response) {
        clicked = Some(BrowserAction::OpenFolderBrowser {
            rel_path: node.rel_path.clone(),
            label: node.label.clone(),
            open_in_new_tab: false,
        });
    }
    clicked
}


/// Shared by hierarchical and flat folder rows; callers supply a node whose
/// entry indices address the supplied list.
pub(super) fn draw_folder_context_menu_contents(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    groups_mode: bool,
    is_container: bool,
    favorite_keys: Option<&HashSet<String>>,
) -> Option<BrowserAction> {
    let mut clicked = None;
    style_tag_context_menu(ui);
    if !groups_mode && favorite_keys.is_some() {
        let favorited = browser_favorite_folders(ui).map(|folders| {
            folders
                .iter()
                .any(|path| paths_match_case_insensitive(path, &node.rel_path))
        });
        if let Some(action) = loose_folder_primary_menu_items(
            ui,
            &node.rel_path,
            &node.label,
            favorited,
            browser_is_folder_pane(ui),
            |ui| folder_extract_menu_button(ui, node, entries, false, false),
        ) {
            clicked = Some(action);
        }
        if let Some(action) = loose_folder_location_menu_items(ui, &node.rel_path, None) {
            clicked = Some(action);
        }
        context_menu_separator(ui);
    }
    // Campaign Evolved folder authoring (Folders mode only — in Groups mode
    // the node path is a group label, not a folder).
    if is_container && !groups_mode {
        let folder_rel = tag_path::relative_tag_path(&node.rel_path);
        let folder_rel = (!folder_rel.is_empty()).then_some(folder_rel);
        if let Some(action) = container_authoring_menu_items(ui, folder_rel.clone()) {
            clicked = Some(action);
        }
        // Rename and Delete are offered only for a folder the user made and
        // nothing has landed in. Once a tag is inside, the folder is
        // expressed by the container's own directory index, and moving it
        // means rewriting every tag beneath it — a container write, not a
        // workspace edit, and not what this menu does.
        if let Some(rel) = folder_rel.filter(|_| folder_is_pending_and_empty(node)) {
            if context_menu_button(ui, "Rename folder...").clicked() {
                clicked = Some(BrowserAction::RenameContainerFolder { rel: rel.clone() });
                close_menu(ui);
            }
            if context_menu_button(ui, "Delete folder").clicked() {
                clicked = Some(BrowserAction::DeleteContainerFolder { rel });
                close_menu(ui);
            }
        }
        context_menu_separator(ui);
    }

    // Loose folders receive this from the shared primary menu above;
    // indexed/cache folders have no Favorites context, but their browser
    // path is still useful on the clipboard.
    if !groups_mode && favorite_keys.is_none() {
        if context_menu_button(ui, "Copy Folder Path").clicked() {
            clicked = Some(BrowserAction::CopyFolderPath(node.rel_path.clone()));
            close_menu(ui);
        }
        context_menu_separator(ui);
    }

    // Counted for the label, every frame the menu is open; the keys are
    // gathered only on the click. Both come from the folder's whole scope,
    // the one Extract and the cache import act on, not a search's pruned node.
    let catalog = operation_entries(ui);
    let scope = FolderMenuScope::new(node, entries, catalog.as_deref().map(Vec::as_slice), groups_mode);
    let tag_count = scope.tag_count();
    if tag_count == 0 {
        ui.label(RichText::new("No tags in this folder").color(subtle_dark()));
    } else if context_menu_button(ui, &format!("Dump folder to JSON... ({tag_count})"))
        .clicked()
    {
        clicked = Some(BrowserAction::DumpLoadedFolderJson(scope.tag_keys()));
        close_menu(ui);
    }

    // Monolithic caches only. The tags in one are big-endian and read-only,
    // so the way out of a cache is a conversion into a kit rather than a copy
    // — and the destination is the kit's tags root, because a cache tag has
    // to land at its own path for every reference to it to resolve.
    if !groups_mode {
        let cache_tags = scope.cache_tag_count();
        if cache_tags > 0
            && context_menu_button(ui, &format!("Import into editing kit... ({cache_tags})"))
                .on_hover_text(
                    "Convert this folder to little-endian tags in an open editing kit, \
                     at the same paths, pulling in whatever they reference",
                )
                .clicked()
        {
            clicked = Some(BrowserAction::ImportCacheFolderIntoKit {
                prefix: folder_display_path(node),
            });
            close_menu(ui);
        }
    }

    // A group node is not a real folder, so only Folders mode may offer a
    // raw container-folder extraction. Type-specific bulk exports remain
    // valid in either view, matching their previous availability.
    if (groups_mode || favorite_keys.is_none())
        && let Some(action) =
            folder_extract_menu_button(ui, node, entries, is_container && !groups_mode, groups_mode)
    {
        clicked = Some(action);
    }
    clicked
}

/// The tags one folder row's menu counts and acts on.
///
/// A search draws a pruned tree, so its node holds only the matching tags,
/// while Extract on a loose source and the cache import act on every tag
/// under the folder's path. Counting the node made one menu offer
/// "Dump folder... (3)" beside "Extract Bitmaps... (40)", and an import
/// labelled (3) opened for hundreds. In Folders mode every item therefore
/// takes the kit's whole catalogue beneath the folder's path, the scope the
/// actions themselves use. Groups mode keeps the node: its path is a group
/// label, not a folder.
struct FolderMenuScope<'a> {
    node: &'a TagTreeNode,
    entries: &'a [TagEntry],
    /// The kit's catalogue and the folder split for matching against it,
    /// when the menu counts by path.
    catalog: Option<(&'a [TagEntry], Vec<String>)>,
}

impl<'a> FolderMenuScope<'a> {
    fn new(
        node: &'a TagTreeNode,
        entries: &'a [TagEntry],
        catalog: Option<&'a [TagEntry]>,
        groups_mode: bool,
    ) -> Self {
        let catalog = catalog
            .filter(|_| !groups_mode)
            .map(|catalog| (catalog, crate::core::source::folder_prefix(&node.rel_path)));
        Self { node, entries, catalog }
    }

    fn beneath(&self) -> Option<impl Iterator<Item = &'a TagEntry> + '_> {
        self.catalog.as_ref().map(|(catalog, prefix)| {
            let catalog: &'a [TagEntry] = catalog;
            catalog
                .iter()
                .filter(move |entry| crate::core::source::entry_beneath_prefix(entry, prefix))
        })
    }

    fn tag_count(&self) -> usize {
        match self.beneath() {
            Some(entries) => entries.count(),
            None => count_tag_keys(self.node, self.entries),
        }
    }

    fn tag_keys(&self) -> Vec<String> {
        match self.beneath() {
            Some(entries) => entries.map(|entry| entry.key.clone()).collect(),
            None => collect_tag_keys(self.node, self.entries),
        }
    }

    /// Counted with the predicate the import dialog filters by, on the
    /// prefix the menu sends, so the label is the number the dialog opens with.
    fn cache_tag_count(&self) -> usize {
        match &self.catalog {
            Some((catalog, _)) => {
                let prefix = folder_display_path(self.node);
                catalog
                    .iter()
                    .filter(|entry| crate::app::import::conversion::cache_entry_is_under(entry, &prefix))
                    .count()
            }
            None => count_cache_tags(self.node, self.entries),
        }
    }
}

/// Whether two paths name the same place without case: component by
/// component, so a separator spelled either way on Windows still matches.
pub(in crate::app) fn paths_match_case_insensitive(a: &Path, b: &Path) -> bool {
    a.components().count() == b.components().count()
        && a.components()
            .zip(b.components())
            .all(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Browser-only presentation hint. The extractor verifies this precisely by
/// resolving permutations against `sfx.fsb`; the conventional dialogue tree
/// lets menus avoid offering redundant language actions before a tag is read.
fn sound_may_have_languages(display_path: &str) -> bool {
    display_path.to_ascii_lowercase().contains(r"sound\dialog\")
}

/// Collect the folder-wide export commands beneath one row. Keeping this
/// shared between the lazy loose-folder tree and fully indexed sources makes
/// menus share complete descendant counts and support raw container extraction.
fn folder_extract_menu_button(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    include_container_tags: bool,
    groups_mode: bool,
) -> Option<BrowserAction> {
    let label = folder_display_path(node);
    // A group node holds its own entries, from a group tree built for the
    // view that draws it (a folder tab's beneath the tab's folder) and from
    // the complete index Groups view waits for. Matched by group over the
    // kit-wide catalogue instead, a folder tab's group counted and extracted
    // the whole kit's tags of that type.
    if browser_loose_source(ui) && !groups_mode {
        let catalog = operation_entries(ui);
        let entries = catalog.as_deref().map(Vec::as_slice).unwrap_or(entries);
        // A loose source has one canonical loaded-entry list shared by the sidebar,
        // favorites, and every folder pane. Filter that list by path instead of trusting
        // whichever lazy tree happens to be drawing this menu, otherwise the same folder
        // reports different counts in different views.
        let scan = ExtractScan {
            entries,
            folder: &node.rel_path,
            group: None,
            include_container_tags,
        };
        folder_extract_menu(ui, &label, include_container_tags, false, || {
            Extractables::Scan(scan)
        })
    } else {
        folder_extract_menu(ui, &label, include_container_tags, false, || {
            Extractables::Collected {
                entries,
                keys: collect_node_extractable_keys(node, entries, include_container_tags),
            }
        })
    }
}

/// Root-tree counterpart used by a folder tab header. A [`TagTree`] has the
/// same entry/child shape as a folder node but deliberately carries no label,
/// so the pane supplies the path used by raw-container extraction.
pub(in crate::app) fn folder_tree_extract_menu_button(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    label: &str,
    rel_path: &Path,
    include_container_tags: bool,
    open_left: bool,
) -> Option<BrowserAction> {
    let catalog = operation_entries(ui);
    let entries = if browser_loose_source(ui) {
        catalog.as_deref().map(Vec::as_slice).unwrap_or(entries)
    } else {
        entries
    };
    if browser_loose_source(ui) {
        let scan = ExtractScan {
            entries,
            folder: rel_path,
            group: None,
            include_container_tags,
        };
        folder_extract_menu(ui, label, include_container_tags, open_left, || {
            Extractables::Scan(scan)
        })
    } else {
        folder_extract_menu(ui, label, include_container_tags, open_left, || {
            Extractables::Collected {
                entries,
                keys: collect_tree_extractable_keys(tree, entries, include_container_tags),
            }
        })
    }
}

/// Which of the Extract submenu's items a click picked -- the only moment its keys are
/// wanted, because the submenu lists counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtractKind {
    ContainerTags,
    Bitmaps,
    Sounds,
    MaterialShaders,
    HlslIncludes,
}

/// Which Extract items one entry belongs to: a bit per kind, so the counting pass and the
/// click pass ask the same question and cannot drift apart.
const EXTRACT_CONTAINER: u8 = 1 << 0;
const EXTRACT_BITMAP: u8 = 1 << 1;
const EXTRACT_SOUND: u8 = 1 << 2;
const EXTRACT_SHADER: u8 = 1 << 3;
const EXTRACT_HLSL: u8 = 1 << 4;

fn extractable_mask(entry: &TagEntry, include_container_tags: bool) -> u8 {
    let mut mask = 0;
    if include_container_tags && matches!(entry.location, TagEntryLocation::Container { .. }) {
        mask |= EXTRACT_CONTAINER;
    }
    if is_bitmap_tag(entry) {
        mask |= EXTRACT_BITMAP;
    }
    if crate::app::editor::is_sound_group(entry.group_tag) {
        mask |= EXTRACT_SOUND;
    }
    if crate::app::editor::is_material_shader_tag(entry) {
        mask |= EXTRACT_SHADER;
    }
    if is_hlsl_include_tag(entry) {
        mask |= EXTRACT_HLSL;
    }
    mask
}

impl ExtractKind {
    /// In the order the submenu lists its items.
    const ALL: [ExtractKind; 5] = [
        Self::ContainerTags,
        Self::Bitmaps,
        Self::Sounds,
        Self::MaterialShaders,
        Self::HlslIncludes,
    ];

    fn bit(self) -> u8 {
        match self {
            Self::ContainerTags => EXTRACT_CONTAINER,
            Self::Bitmaps => EXTRACT_BITMAP,
            Self::Sounds => EXTRACT_SOUND,
            Self::MaterialShaders => EXTRACT_SHADER,
            Self::HlslIncludes => EXTRACT_HLSL,
        }
    }
}

/// Container, bitmap, sound, material shader and HLSL include keys, in that order.
#[cfg(test)]
type ExtractKeyLists = (Vec<String>, Vec<String>, Vec<String>, Vec<String>, Vec<String>);

/// Every Extract item's keys for a loose source in one call, as they used to arrive from a
/// single collector. Production code never wants all five: the submenu shows counts and a
/// click ships one kind, so `ExtractScan::keys` answers that alone and `ExtractScan::counts`
/// builds none. Tests of *membership* keep the one-call shape.
#[cfg(test)]
fn collect_loaded_extractable_keys(
    entries: &[TagEntry],
    folder: &Path,
    include_container_tags: bool,
) -> ExtractKeyLists {
    let keys = ExtractScan {
        entries,
        folder,
        group: None,
        include_container_tags,
    }
    .all_keys();
    (
        keys.container,
        keys.bitmap,
        keys.sound,
        keys.material_shader,
        keys.hlsl_include,
    )
}

/// What the Extract submenu lists: how many tags of each kind the folder can ship, plus the
/// two facts about its sounds that the sound items' labels read.
struct ExtractCounts {
    container: usize,
    bitmap: usize,
    sound: usize,
    material_shader: usize,
    hlsl_include: usize,
    /// A sound below the folder whose dialogue tree may have per-language files.
    localized_sounds: bool,
    /// A sound below the folder that does not: shared SFX.
    shared_sounds: bool,
}

impl ExtractCounts {
    fn none() -> Self {
        Self {
            container: 0,
            bitmap: 0,
            sound: 0,
            material_shader: 0,
            hlsl_include: 0,
            localized_sounds: false,
            shared_sounds: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.container == 0
            && self.bitmap == 0
            && self.sound == 0
            && self.material_shader == 0
            && self.hlsl_include == 0
    }

    fn add(&mut self, kind: ExtractKind) {
        match kind {
            ExtractKind::ContainerTags => self.container += 1,
            ExtractKind::Bitmaps => self.bitmap += 1,
            ExtractKind::Sounds => self.sound += 1,
            ExtractKind::MaterialShaders => self.material_shader += 1,
            ExtractKind::HlslIncludes => self.hlsl_include += 1,
        }
    }
}

/// The five key lists, for the paths that collect them up front.
#[derive(Clone, Default)]
struct ExtractableKeys {
    container: Vec<String>,
    bitmap: Vec<String>,
    sound: Vec<String>,
    material_shader: Vec<String>,
    hlsl_include: Vec<String>,
}

impl ExtractableKeys {
    fn push(&mut self, kind: ExtractKind, key: String) {
        match kind {
            ExtractKind::ContainerTags => self.container.push(key),
            ExtractKind::Bitmaps => self.bitmap.push(key),
            ExtractKind::Sounds => self.sound.push(key),
            ExtractKind::MaterialShaders => self.material_shader.push(key),
            ExtractKind::HlslIncludes => self.hlsl_include.push(key),
        }
    }

    fn counts(&self) -> ExtractCounts {
        ExtractCounts {
            container: self.container.len(),
            bitmap: self.bitmap.len(),
            sound: self.sound.len(),
            material_shader: self.material_shader.len(),
            hlsl_include: self.hlsl_include.len(),
            ..ExtractCounts::none()
        }
    }

    fn take(&mut self, kind: ExtractKind) -> Vec<String> {
        match kind {
            ExtractKind::ContainerTags => std::mem::take(&mut self.container),
            ExtractKind::Bitmaps => std::mem::take(&mut self.bitmap),
            ExtractKind::Sounds => std::mem::take(&mut self.sound),
            ExtractKind::MaterialShaders => std::mem::take(&mut self.material_shader),
            ExtractKind::HlslIncludes => std::mem::take(&mut self.hlsl_include),
        }
    }
}

/// A loose source's Extract submenu: the whole loaded catalogue, filtered by folder -- or by
/// group, in Groups mode. The path is split once per pass, and a keyword's key is built for
/// nothing at all: an entry's membership is tested in place.
struct ExtractScan<'a> {
    entries: &'a [TagEntry],
    folder: &'a Path,
    /// Groups mode: the node's type label, matched per entry instead of as a path.
    group: Option<&'a str>,
    include_container_tags: bool,
}

impl<'a> ExtractScan<'a> {
    fn beneath(&self, entry: &TagEntry, prefix: &[String]) -> bool {
        match self.group {
            // The label is what the node was filed under, so comparing it without building
            // it is the difference between one pass over the catalogue and one `String` per
            // entry per frame (the audit's WP04c-01).
            Some(label) => crate::core::source::entry_in_group_label(entry, label),
            None => crate::core::source::entry_beneath_prefix(entry, prefix),
        }
    }

    /// One pass over the entries this scan holds, each with the kinds it belongs to: shared
    /// by the counting and the collecting forms so they cannot drift apart.
    fn for_each(&self, mut visit: impl FnMut(&TagEntry, u8)) {
        // The folder is one path however many entries it holds, and the submenu asks this
        // per frame it is open: splitting it per entry was a `String` and a `Vec` each.
        let prefix = crate::core::source::folder_prefix(self.folder);
        for entry in self.entries.iter().filter(|entry| self.beneath(entry, &prefix)) {
            visit(entry, extractable_mask(entry, self.include_container_tags));
        }
    }

    /// One pass, no keys: the submenu draws its labels from the counts.
    fn counts(&self) -> ExtractCounts {
        let mut counts = ExtractCounts::none();
        self.for_each(|entry, mask| {
            for kind in ExtractKind::ALL {
                if mask & kind.bit() == 0 {
                    continue;
                }
                counts.add(kind);
                if kind == ExtractKind::Sounds {
                    if sound_may_have_languages(&entry.display_path) {
                        counts.localized_sounds = true;
                    } else {
                        counts.shared_sounds = true;
                    }
                }
            }
        });
        counts
    }

    /// The keys of one kind, for the item that was clicked.
    fn keys(&self, kind: ExtractKind) -> Vec<String> {
        let mut keys = Vec::new();
        self.for_each(|entry, mask| {
            if mask & kind.bit() != 0 {
                keys.push(extract_key(entry));
            }
        });
        keys
    }

    /// Every kind's keys in one pass, for the tests that check which entry landed in which
    /// list: production asks for the clicked kind alone.
    #[cfg(test)]
    fn all_keys(&self) -> ExtractableKeys {
        let mut keys = ExtractableKeys::default();
        self.for_each(|entry, mask| {
            for kind in ExtractKind::ALL {
                if mask & kind.bit() != 0 {
                    keys.push(kind, extract_key(entry));
                }
            }
        });
        keys
    }
}

/// Where an Extract submenu gets what it shows.
enum Extractables<'a> {
    /// A loose source: filter the shared catalogue. Counting is per frame the submenu is
    /// open, so it builds no keys; the keys for whichever one item is clicked are collected
    /// then. Before this, opening a folder's context menu on a loose source cloned every
    /// matching key out of the whole catalogue -- and in Groups mode cloned every whole
    /// entry into a list first -- on every frame it stayed open.
    Scan(ExtractScan<'a>),
    /// Keys collected up front, from a container tree's node or from a selection.
    Collected {
        entries: &'a [TagEntry],
        keys: ExtractableKeys,
    },
}

impl<'a> Extractables<'a> {
    fn counts(&self) -> ExtractCounts {
        match self {
            Self::Scan(scan) => scan.counts(),
            Self::Collected { entries, keys } => {
                let mut counts = keys.counts();
                let collected: HashSet<&str> = keys.sound.iter().map(String::as_str).collect();
                for entry in entries.iter().filter(|e| collected.contains(e.key.as_str())) {
                    if sound_may_have_languages(&entry.display_path) {
                        counts.localized_sounds = true;
                    } else {
                        counts.shared_sounds = true;
                    }
                }
                counts
            }
        }
    }

    fn keys(&mut self, kind: ExtractKind) -> Vec<String> {
        match self {
            Self::Scan(scan) => scan.keys(kind),
            Self::Collected { keys, .. } => keys.take(kind),
        }
    }
}

/// The Extract submenu itself. `source` is built, and so the folder is scanned, only while
/// the submenu draws: egui runs a submenu's contents when it is open and nothing otherwise,
/// so right-clicking a folder no longer walks the catalogue at all -- previously that scan
/// ran on every frame the *folder's* menu was open, whether or not Extract was ever reached.
fn folder_extract_menu<'a>(
    ui: &mut Ui,
    label: &str,
    include_container_tags: bool,
    open_left: bool,
    source: impl FnOnce() -> Extractables<'a>,
) -> Option<BrowserAction> {
    let contents = |ui: &mut Ui| {
        let mut source = source();
        let counts = source.counts();
        folder_extract_contents(ui, &mut source, &counts, label, include_container_tags)
    };
    if open_left {
        left_opening_context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    } else {
        context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    }
}

pub(super) fn folder_extract_menu_from_keys(
    ui: &mut Ui,
    entries: &[TagEntry],
    label: &str,
    container_keys: Vec<String>,
    bitmap_keys: Vec<String>,
    sound_keys: Vec<String>,
    material_shader_keys: Vec<String>,
    hlsl_include_keys: Vec<String>,
    include_container_tags: bool,
    open_left: bool,
) -> Option<BrowserAction> {
    let keys = ExtractableKeys {
        container: container_keys,
        bitmap: bitmap_keys,
        sound: sound_keys,
        material_shader: material_shader_keys,
        hlsl_include: hlsl_include_keys,
    };
    folder_extract_menu(ui, label, include_container_tags, open_left, move || {
        Extractables::Collected { entries, keys }
    })
}

/// The keys of every Extract item for one lazy tree node and its descendants.
fn collect_node_extractable_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
    include_container_tags: bool,
) -> ExtractableKeys {
    ExtractableKeys {
        container: if include_container_tags { collect_container_tag_keys(node, entries) } else { Default::default() },
        bitmap: collect_bitmap_keys(node, entries),
        sound: collect_sound_keys(node, entries),
        material_shader: collect_material_shader_keys(node, entries),
        hlsl_include: collect_hlsl_include_keys(node, entries),
    }
}

/// [`collect_node_extractable_keys`]' counterpart for a root tree, which holds entry indices
/// rather than a folder path.
fn collect_tree_extractable_keys(
    tree: &TagTree,
    entries: &[TagEntry],
    include_container_tags: bool,
) -> ExtractableKeys {
    let mut keys = ExtractableKeys::default();
    for &entry_index in &tree.entries {
        let Some(entry) = entries.get(entry_index) else {
            continue;
        };
        let mask = extractable_mask(entry, include_container_tags);
        for kind in ExtractKind::ALL {
            if mask & kind.bit() != 0 {
                keys.push(kind, extract_key(entry));
            }
        }
    }
    for child in &tree.children {
        if include_container_tags {
            collect_container_tag_keys_into(child, entries, &mut keys.container);
        }
        collect_bitmap_keys_into(child, entries, &mut keys.bitmap);
        collect_sound_keys_into(child, entries, &mut keys.sound);
        collect_material_shader_keys_into(child, entries, &mut keys.material_shader);
        collect_hlsl_include_keys_into(child, entries, &mut keys.hlsl_include);
    }
    keys
}

// How many keys the Extract paths cloned, per thread, under `cfg(test)` only: the submenu
// shows counts, so the answer while a menu is merely open has to be zero (the audit's
// WP04c-01).
#[cfg(test)]
thread_local! {
    static EXTRACT_KEY_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::app) fn extract_key_clones() -> usize {
    EXTRACT_KEY_CLONES.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn extract_key(entry: &TagEntry) -> String {
    #[cfg(test)]
    EXTRACT_KEY_CLONES.with(|clones| clones.set(clones.get() + 1));
    entry.key.clone()
}

/// What the Extract submenu offers, in the order it offers it, with the counts the scan
/// produced. A click asks [`Extractables::keys`] for the kind it shipped.
fn folder_extract_contents(
    ui: &mut Ui,
    source: &mut Extractables<'_>,
    counts: &ExtractCounts,
    label: &str,
    include_container_tags: bool,
) -> Option<BrowserAction> {
    style_tag_context_menu(ui);
    let mut action = None;
    if !extraction_catalog_complete(ui) {
        let scanning = browser_entries_scanning(ui);
        let response = ui
            .add_enabled_ui(!scanning, |ui| context_menu_button(ui, "Load Folder"))
            .inner
            .on_hover_text("Load the workspace tag list so Extract includes every tag beneath the selected folders, including unopened subfolders. This does not open editor tabs.");
        if response.clicked() {
            action = Some(BrowserAction::LoadFolderExtractables {
                rel_path: PathBuf::new(),
                label: "Tags".into(),
            });
            close_menu(ui);
        }
        if scanning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading...");
            });
        }
        return action;
    }
    if counts.is_empty() {
        ui.label(RichText::new("No Extractable Tags").color(subtle_dark()));
        return None;
    }
    if include_container_tags && counts.container > 0 {
        let count = counts.container;
        let response = ui
            .add_enabled_ui(count > 0, |ui| {
                context_menu_button(ui, &format!("Extract Tags to Folder... ({count})"))
            })
            .inner
            .on_hover_text(
                "Write every tag this folder ships to a folder on disk, laid out like an \
         editing kit",
            );
        if response.clicked() {
            action = Some(BrowserAction::ExtractContainerFolderTags {
                label: label.to_owned(),
                keys: source.keys(ExtractKind::ContainerTags),
            });
            close_menu(ui);
        }
    }

    let bitmap_count = counts.bitmap;
    if bitmap_count > 0 {
        let bitmap_response = ui
            .add_enabled_ui(bitmap_count > 0, |ui| {
                context_menu_button(ui, &format!("Extract Bitmaps... ({bitmap_count})"))
            })
            .inner;
        if bitmap_response.clicked() {
            action = Some(BrowserAction::ExtractBitmapFolder(
                source.keys(ExtractKind::Bitmaps),
            ));
            close_menu(ui);
        }
        if browser_game_keeps_bitmap_sources(ui) {
            let source_response = ui
                .add_enabled_ui(bitmap_count > 0, |ui| {
                    context_menu_button(ui, &format!("Extract Bitmap Sources... ({bitmap_count})"))
                })
                .inner
                .on_hover_text(BITMAP_SOURCE_HOVER);
            if source_response.clicked() {
                action = Some(BrowserAction::ExtractBitmapSourceFolder(
                    source.keys(ExtractKind::Bitmaps),
                ));
                close_menu(ui);
            }
        }
    }
    let sound_count = counts.sound;
    if sound_count > 0 {
        let language = browser_sound_language(ui);
        // The scan that counted the sounds answered these two on the way past, which is what
        // used to be done by building a set of the sound keys and looking each one's entry
        // up again from the catalogue.
        let has_localized_sounds = counts.localized_sounds;
        let has_shared_sounds = counts.shared_sounds;
        let selected_label = if has_localized_sounds {
            format!("Extract Sounds ({language}) ({sound_count})")
        } else {
            format!("Extract Sounds ({sound_count})")
        };
        let sound_response = ui
            .add_enabled_ui(sound_count > 0, |ui| {
                context_menu_button(ui, &selected_label)
            })
            .inner
            .on_hover_text(format!(
                "Extract {} from {sound_count} sound tag(s){}",
                if has_localized_sounds {
                    format!("the last-selected language ({language})")
                } else {
                    "shared audio".to_owned()
                },
                if has_localized_sounds && has_shared_sounds {
                    "; shared SFX are extracted once"
                } else {
                    ""
                }
            ));
        if sound_response.clicked() {
            action = Some(BrowserAction::ExtractSound {
                keys: source.keys(ExtractKind::Sounds),
                all_languages: false,
            });
            close_menu(ui);
        }
        let available_languages = browser_sound_available_languages(ui);
        let language_suffix =
            available_languages.map_or_else(String::new, |count| format!(" ×{count}"));
        // Shared SFX have no meaningful language fan-out.
        if has_localized_sounds {
            let all_sound_response = ui
        .add_enabled_ui(
            sound_count > 0 && available_languages != Some(0),
            |ui| {
                context_menu_button(
                    ui,
                    &format!(
                        "Extract Sounds (All Available Languages) ({sound_count}){language_suffix}"
                    ),
                )
            },
        )
        .inner
        .on_hover_text(
            "Extract every installed language from localized tags; shared SFX are extracted once",
        );
            if all_sound_response.clicked() {
                action = Some(BrowserAction::ExtractSound {
                    keys: source.keys(ExtractKind::Sounds),
                    all_languages: true,
                });
                close_menu(ui);
            }
        }
    }
    let shader_count = counts.material_shader;
    if shader_count > 0 {
        let shader_response = ui
            .add_enabled_ui(shader_count > 0, |ui| {
                context_menu_button(
                    ui,
                    &format!("Extract Material Shader Sources... ({shader_count})"),
                )
            })
            .inner;
        if shader_response.clicked() {
            action = Some(BrowserAction::ExtractMaterialShaderSourceFolder(
                source.keys(ExtractKind::MaterialShaders),
            ));
            close_menu(ui);
        }
    }
    let hlsl_count = counts.hlsl_include;
    if hlsl_count > 0 {
        let hlsl_response = ui
            .add_enabled_ui(hlsl_count > 0, |ui| {
                context_menu_button(ui, &format!("Extract HLSL Includes... ({hlsl_count})"))
            })
            .inner;
        if hlsl_response.clicked() {
            action = Some(BrowserAction::ExtractHlslIncludeFolder(
                source.keys(ExtractKind::HlslIncludes),
            ));
            close_menu(ui);
        }
    }
    action
}

/// The leading actions shared by loose folders wherever they appear. Keeping
/// this sequence in one place prevents Favorites, the sidebar, and folder tabs
/// from silently losing different commands as the menu evolves.
pub(in crate::app) fn loose_folder_primary_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    label: &str,
    favorited: Option<bool>,
    open_in_new_tab: bool,
    extract: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    let mut action = loose_folder_transfer_menu_items(ui, rel_path, label);
    if let Some(favorited) = favorited
        && context_menu_button(
            ui,
            if favorited {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            },
        )
        .clicked()
        {
            action = Some(BrowserAction::ToggleFolderFavorite(rel_path.to_path_buf()));
            close_menu(ui);
        }
    if open_in_new_tab
        && context_menu_button(ui, "Open in new tab").clicked() {
            action = Some(BrowserAction::OpenFolderBrowser {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
                open_in_new_tab: true,
            });
            close_menu(ui);
        }
    if favorited.is_some() || open_in_new_tab {
        context_menu_separator(ui);
    }
    if let Some(import) = loose_folder_import_menu_item(ui, rel_path) {
        action = Some(import);
    }
    if let Some(extract) = extract(ui) {
        action = Some(extract);
    }
    context_menu_separator(ui);
    action
}

/// The folder opener and Copy Folder Path, shared by every loose-folder menu.
/// The opener is the action the tag menu offers, aimed at the folder: a
/// browser folder maps straight onto a directory under the tags root, so
/// there is nothing to resolve beyond joining the two. `tags_root` binds it
/// to the root the row was drawn from, when the row knows it.
fn loose_folder_location_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    tags_root: Option<&Path>,
) -> Option<BrowserAction> {
    let mut action = None;
    if context_menu_button(ui, crate::app::browser::actions::folder_opener_label()).clicked() {
        action = Some(BrowserAction::OpenLooseFolderInExplorer {
            rel_path: tags_root.map_or_else(|| rel_path.to_path_buf(), |root| root.join(rel_path)),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "Copy Folder Path").clicked() {
        action = Some(BrowserAction::CopyFolderPath(rel_path.to_path_buf()));
        close_menu(ui);
    }
    action
}

/// The destination-changing actions shared by every loose-folder menu: the
/// sidebar, a docked folder browser, and that browser's header.
pub(in crate::app) fn loose_folder_transfer_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    label: &str,
) -> Option<BrowserAction> {
    const GAP: f32 = 4.0;
    let width = (ui.available_width() - GAP * 3.0) / 4.0;
    let enabled = !rel_path.as_os_str().is_empty();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        if context_menu_primary_button(ui, "Rename", enabled, width)
            .on_hover_text("Rename this folder and update every reference to the tags inside it")
            .clicked()
        {
            action = Some(BrowserAction::RenameLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Move", enabled, width).clicked() {
            action = Some(BrowserAction::MoveLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Copy To", enabled, width).clicked() {
            action = Some(BrowserAction::CopyLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Delete", enabled, width)
            .on_hover_text("Delete this folder after reviewing its tags and outside references")
            .clicked()
        {
            action = Some(BrowserAction::DeleteLooseFolder { rel_path: rel_path.to_path_buf() });
        }
    });
    if action.is_some() {
        close_menu(ui);
    }
    context_menu_separator(ui);
    action
}

fn loose_folder_import_menu_item(ui: &mut Ui, rel_path: &Path) -> Option<BrowserAction> {
    // Import is intentionally not Expert-gated: bringing content in from
    // another kit is a primary folder operation and reviews before writing.
    if !rel_path.as_os_str().is_empty()
        && let Some(copy) = copy_to_another_kit_menu_item(ui, rel_path)
    {
        return Some(copy);
    }
    if context_menu_button(ui, "Port tags here...")
        .on_hover_text(
            "Bring in tags from another kit or a download: this game's are copied as they \
             are, and another game's are converted",
        )
        .clicked()
    {
        close_menu(ui);
        return Some(BrowserAction::ImportTagsIntoLooseFolder {
            rel_path: rel_path.to_path_buf(),
        });
    }
    None
}

/// Port to Another Kit, for a loose folder (`rel_path` in the tags folder)
/// or tag (its file).
fn copy_to_another_kit_menu_item(ui: &mut Ui, rel_path: &Path) -> Option<BrowserAction> {
    if context_menu_button(ui, "Port to Another Kit...")
        .on_hover_text(
            "Copy this into another kit, converted if that kit is for another game, after \
             reviewing what it already has",
        )
        .clicked()
    {
        close_menu(ui);
        return Some(BrowserAction::CopyToAnotherKit {
            rel_path: rel_path.to_path_buf(),
        });
    }
    None
}

/// Colour for a folder row: marked when anything beneath it carries edits that
/// are not written into the game, so the workspace can be scanned top-down for
/// where the modifications actually are.
fn folder_label_color(ui: &Ui, node: &TagTreeNode) -> Color32 {
    match browser_modified_tags(ui) {
        Some(modified) if modified.subtree_has_modified(node) => modified_text(),
        // A folder the user made that nothing has landed in yet is not in any
        // pak, so it is drawn as the intention it is rather than as content.
        _ if folder_is_pending_and_empty(node) => subtle_dark(),
        _ => text_dark(),
    }
}

/// The Campaign Evolved authoring items, shared by a folder's context menu and
/// by the browser's empty space.
///
/// `folder_rel` is `None` at the container root. Shared so the two cannot offer
/// different sets: the root gained these only after the fact, and a second copy
/// is how it would quietly fall behind again.
pub(super) fn container_authoring_menu_items(
    ui: &mut Ui,
    folder_rel: Option<String>,
) -> Option<BrowserAction> {
    let mut clicked = None;
    if context_menu_button(ui, "New tag here...").clicked() {
        clicked = Some(BrowserAction::NewTagInFolder {
            folder_rel: folder_rel.clone(),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "Import tag here...").clicked() {
        clicked = Some(BrowserAction::ImportTagInFolder {
            folder_rel: folder_rel.clone(),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "New folder here...").clicked() {
        clicked = Some(BrowserAction::NewContainerFolder {
            parent_rel: folder_rel,
        });
        close_menu(ui);
    }
    clicked
}

/// Claim the browser's empty space below the tree so the container *root* can be
/// right-clicked.
///
/// Without this the root is unreachable. Every authoring menu hangs off a tree
/// node, and a real node's `rel_path` is never empty — so `folder_rel: None`,
/// which is the whole representation of "the container root", had no way to be
/// produced by any gesture.
fn draw_container_root_target(ui: &mut Ui) -> Option<BrowserAction> {
    // Fills the empty area when the tree is short — the usual case, since
    // folders start collapsed — and stays a right-clickable strip under the last
    // row when the tree is long enough to have scrolled past the viewport.
    let size = Vec2::new(
        ui.available_width(),
        ui.available_size_before_wrap().y.max(24.0),
    );
    let (_, response) = ui.allocate_exact_size(size, Sense::click());
    let mut clicked = None;
    context_menu(&response, |ui| {
        style_tag_context_menu(ui);
        // Right-clicking blank space is ambiguous about what it acts on, so the
        // menu says.
        ui.label(RichText::new("Container root").color(subtle_dark()).small());
        context_menu_separator(ui);
        clicked = container_authoring_menu_items(ui, None);
    });
    clicked
}

/// Whether this node exists only because the user asked for it and still holds
/// nothing — the one kind of folder the browser offers to rename or delete.
///
/// Emptiness is read from the tree rather than stored, so a folder that gains a
/// tag stops being editable this way on the very next rebuild without anything
/// having to remember to clear a flag.
pub(in crate::app) fn folder_is_pending_and_empty(node: &TagTreeNode) -> bool {
    node.pending && node.entries.is_empty() && node.children.is_empty()
}

fn group_tree_label_parts(label: &str) -> (&str, &str) {
    label
        .rsplit_once(' ')
        .map_or(("", label), |(name, fourcc)| (name, fourcc))
}

fn show_group_tree_header<R>(
    ui: &mut Ui,
    label: &str,
    label_color: Color32,
    show_prefixes: bool,
    opening: HeaderOpening,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let id = opening.state_id(ui, label);
    let mut state = opening.load(ui, id);
    let was_open = state.is_open();
    note_folder_animation(ui, &state);

    let (name, fourcc) = group_tree_label_parts(label);
    let (response, toggle_clicked) =
        show_full_width_browser_row(ui, id.with("header"), Sense::click(), false, |ui| {
            let toggle = state.show_toggle_button(ui, folder_chevron_icon);
            let toggle_clicked = toggle.clicked();
            let mut content = toggle;
            let display_name = if show_prefixes && !name.is_empty() {
                format!("[folder] {name}")
            } else if show_prefixes {
                "[folder]".to_owned()
            } else {
                name.to_owned()
            };
            if !display_name.is_empty() {
                content = content.union(ui.label(RichText::new(display_name).color(label_color)));
            }
            let badge = Frame::NONE
                .fill(group_badge_fill())
                .stroke(Stroke::new(1.0_f32, group_badge_edge()))
                .corner_radius(egui::CornerRadius::same(4))
                // A 6 by 1 inset: egui counts the stroke as padding.
                .inner_margin(egui::Margin::symmetric(5, 0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(fourcc)
                            .monospace()
                            .color(group_badge_text()),
                    )
                })
                .response;
            let mut content = content.union(badge);
            if let Some(count) = opening.count() {
                content = content.union(search_count_label(ui, count));
            }
            (content, toggle_clicked)
        });
    // The row's click covers its arrow, so the row opens and closes the
    // group, as a folder's does.
    if response.clicked() && !toggle_clicked && plain_click(&response) {
        state.toggle(ui);
    }
    opening.after_toggle(ui, was_open, state.is_open());
    state.show_body_indented(&response, ui, add_body);
    response
}

/// How many search matches a folder or group holds, muted after its name.
fn search_count_label(ui: &mut Ui, count: usize) -> egui::Response {
    ui.label(RichText::new(count.to_string()).color(subtle_dark()))
}

const BROWSER_TREE_ICON_SIZE: f32 = 16.0;
const BROWSER_GUIDE_ICON_OFFSET: f32 = -2.0;

/// The chevron lives in egui's disclosure column, while its parent guide lives
/// beneath the semantic icon that follows that column. Shift the chevron's
/// standardized icon slot so those two centers coincide at the next depth.
fn browser_chevron_center_offset(ui: &Ui) -> f32 {
    ui.spacing().item_spacing.x + BROWSER_TREE_ICON_SIZE * 0.5 + BROWSER_GUIDE_ICON_OFFSET
        - ui.spacing().indent * 0.5
}

fn browser_chevron_slot(ui: &Ui, response: &egui::Response) -> egui::Rect {
    egui::Rect::from_center_size(
        response.rect.center() + Vec2::new(browser_chevron_center_offset(ui), 0.0),
        Vec2::splat(BROWSER_TREE_ICON_SIZE),
    )
}

/// Draw an expanded header body with its guide beneath the header's semantic
/// icon rather than beneath the disclosure chevron. Descendant chevrons become
/// real gaps in the line, keeping this independent of the panel background.
fn show_relocated_browser_tree_body<R>(
    ui: &mut Ui,
    state: &mut egui::collapsing_header::CollapsingState,
    response: &egui::Response,
    icon_center_x: f32,
    add_body: impl FnOnce(&mut Ui) -> R,
) {
    let guide_x = icon_center_x + BROWSER_GUIDE_ICON_OFFSET;
    let guide_shape = ui.painter().add(egui::Shape::Noop);
    let draw_guide = ui.visuals().indent_has_left_vline;
    let cutouts = folder_chevron_cutouts(ui);
    let cutout_start = cutouts
        .as_ref()
        .and_then(|cutouts| cutouts.lock().ok().map(|cutouts| cutouts.len()))
        .unwrap_or(0);

    // Suppress only this indentation's stock guide. Restore the preference on
    // its child UI before drawing the body so deeper folders still draw theirs.
    ui.visuals_mut().indent_has_left_vline = false;
    let body = state.show_body_indented(response, ui, |ui| {
        ui.visuals_mut().indent_has_left_vline = draw_guide;
        add_body(ui)
    });
    ui.visuals_mut().indent_has_left_vline = draw_guide;
    if draw_guide && let Some(body) = body {
        let painter = ui.painter();
        use egui::emath::GuiRounding as _;
        let pixels_per_point = painter.pixels_per_point();
        let rounded_top = egui::pos2(guide_x, body.response.rect.top())
            .round_to_pixel_center(pixels_per_point);
        let rounded_bottom = egui::pos2(guide_x, body.response.rect.bottom() - 2.0)
            .round_to_pixel_center(pixels_per_point);
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        // Read under the lock rather than copied out: every open folder asks
        // for its descendants' chevrons each frame.
        let guide = |descendants: &[egui::Rect]| {
            guide_segments_around_cutouts(rounded_top.x, rounded_top.y, rounded_bottom.y, descendants, stroke)
        };
        let segments = match cutouts.as_ref().and_then(|cutouts| cutouts.lock().ok()) {
            Some(cutouts) => guide(cutouts.get(cutout_start..).unwrap_or_default()),
            None => guide(&[]),
        };
        painter.set(guide_shape, egui::Shape::Vec(segments));
    }
}

/// `id_source` is the folder's name, never its displayed label: the label
/// gains a `[folder]` prefix when prefixes are shown, and keying the open
/// state on it made toggling "Show prefixes" forget every expanded folder.
#[allow(clippy::too_many_arguments)]
fn show_folder_tree_header<R>(
    ui: &mut Ui,
    id_source: &str,
    label: &str,
    label_color: Color32,
    opening: HeaderOpening,
    current: bool,
    folder_path: Option<&Path>,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    #[cfg(test)]
    TREE_ROWS_LAID_OUT.with(|count| count.set(count.get() + 1));
    let id = opening.state_id(ui, id_source);
    let mut state = opening.load(ui, id);
    let was_open = state.is_open();
    note_folder_animation(ui, &state);

    let (response, (toggle_clicked, guide_x)) =
        show_full_width_browser_row(ui, id.with("header"), Sense::click(), current, |ui| {
            let toggle = state.show_toggle_button(ui, folder_chevron_icon);
            let toggle_clicked = toggle.clicked();
            let (icon_rect, icon_response) =
                ui.allocate_exact_size(Vec2::splat(BROWSER_TREE_ICON_SIZE), Sense::hover());
            let (icon, color) = if state.is_open() {
                (ButtonIcon::FolderOpen, open_folder_icon())
            } else {
                (ButtonIcon::FolderClosed, disclosure_triangle_blue())
            };
            paint_button_icon_at(ui, icon, icon_rect, color);
            let name = egui::Label::new(RichText::new(label).color(label_color));
            let name = if folder_table_active(ui) {
                name.truncate()
            } else {
                name
            };
            let mut content = icon_response.union(ui.add(name));
            if let Some(count) = opening.count() {
                content = content.union(search_count_label(ui, count));
            }
            (
                toggle.union(content),
                (toggle_clicked, icon_rect.center().x),
            )
        });
    #[cfg(test)]
    TREE_ROW_TOPS.with(|tops| {
        tops.borrow_mut()
            .push((id_source.to_owned(), response.rect.top()))
    });
    if let Some(path) = folder_path {
        register_browser_folder(ui, response.id, Some(id), path, id_source, state.is_open());
        // The bare folder name, not the displayed label: with prefixes shown
        // the label starts with the group prefix, and type-ahead matches the
        // start of the name.
        let pane_key = folder_pane_key(path);
        register_browser_name(ui, &pane_key, id_source);
        if select_browser_tag(ui, &response, &pane_key) {
            paint_browser_selection_border(ui, response.rect);
        }
        // In a folder tab's Tree view, a place to drop Flat view items.
        super::drag_move::tree_folder_target(ui, response.rect, path);
    }
    if response.clicked() && !toggle_clicked && plain_click(&response) {
        state.toggle(ui);
    }
    opening.after_toggle(ui, was_open, state.is_open());
    let navigation_open = state.is_open();
    show_relocated_browser_tree_body(ui, &mut state, &response, guide_x, |ui| {
        if folder_path.is_some() { push_browser_parent(ui, response.id, navigation_open); }
        let result = add_body(ui);
        if folder_path.is_some() { pop_browser_parent(ui); }
        result
    });
    response
}

/// Tags and folders share one borderless row highlight: transient while a
/// row is hovered or focused, and lasting on the `current` row, the tag or
/// folder whose tab the user is on, as an editor's explorer marks the active
/// file.
pub(super) fn browser_row_hover_shape(
    ui: &Ui,
    response: &egui::Response,
    row_rect: egui::Rect,
    current: bool,
) -> Option<egui::Shape> {
    let visuals = ui.style().interact_selectable(response, false);
    let fill = if current {
        ui.visuals().selection.bg_fill.gamma_multiply(0.5)
    } else if response.hovered() || response.highlighted() || response.has_focus() {
        context_menu_hover()
    } else {
        return None;
    };
    Some(egui::Shape::rect_filled(
        row_rect.expand(visuals.expansion),
        visuals.corner_radius,
        fill,
    ))
}

/// Whether `selected` names the folder at `rel_path`: the current tab is a
/// folder pane showing it.
fn is_current_folder(selected: Option<&str>, rel_path: &std::path::Path) -> bool {
    selected
        .and_then(|key| key.strip_prefix(FOLDER_PANE_PREFIX))
        .is_some_and(|path| path.eq_ignore_ascii_case(&tag_path::relative_tag_path(rel_path)))
}

/// Allocate one browser row whose interaction and hover fill span all
/// available horizontal space. `add_content` returns the response for the
/// visible controls plus any state the caller needs after drawing.
fn show_full_width_browser_row<R>(
    ui: &mut Ui,
    id: egui::Id,
    sense: Sense,
    current: bool,
    add_content: impl FnOnce(&mut Ui) -> (egui::Response, R),
) -> (egui::Response, R) {
    let available_row = ui.available_rect_before_wrap();
    let background = ui.painter().add(egui::Shape::Noop);
    let row = ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            let clip = folder_name_clip(ui);
            if clip != ui.clip_rect() {
                ui.set_max_width((clip.right() - ui.cursor().left()).max(0.0));
                ui.set_clip_rect(clip);
            }
            add_content(ui)
        },
    );
    let (content, inner) = row.inner;
    let row_rect = egui::Rect::from_min_max(
        egui::pos2(available_row.left(), row.response.rect.top()),
        egui::pos2(available_row.right(), row.response.rect.bottom()),
    );
    let response = ui.interact(row_rect, id, sense).union(content);
    if let Some(shape) = browser_row_hover_shape(ui, &response, row_rect, current) {
        ui.painter().set(background, shape);
    }
    (response, inner)
}

pub(in crate::app) fn collect_tag_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_tag_keys_into(node, entries, &mut keys);
    keys
}

/// Every tag key under a whole folder tree: its own tags, then each
/// subfolder's.
pub(in crate::app) fn collect_tree_tag_keys(tree: &TagTree, entries: &[TagEntry]) -> Vec<String> {
    let mut keys: Vec<String> = tree
        .entries
        .iter()
        .filter_map(|&index| entries.get(index))
        .map(|entry| entry.key.clone())
        .collect();
    for child in &tree.children {
        collect_tag_keys_into(child, entries, &mut keys);
    }
    keys
}

/// How many tags [`collect_tag_keys`] would list, without cloning a key.
pub(in crate::app) fn count_tag_keys(node: &TagTreeNode, entries: &[TagEntry]) -> usize {
    node.entries.iter().filter(|&&index| index < entries.len()).count()
        + node
            .children
            .iter()
            .map(|child| count_tag_keys(child, entries))
            .sum::<usize>()
}

pub(in crate::app) fn collect_tag_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index) {
            keys.push(entry.key.clone());
        }
    }
    for child in &node.children {
        collect_tag_keys_into(child, entries, keys);
    }
}

/// A folder node's tag path for display. Falls back to the node's own label
/// for a node with no relative path, so the root still names itself in a
/// confirmation.
fn folder_display_path(node: &TagTreeNode) -> String {
    let rel = tag_path::relative_tag_path(&node.rel_path);
    if rel.is_empty() {
        node.label.clone()
    } else {
        rel
    }
}

/// Keys beneath `node` for tags the container actually ships.
///
/// Deliberately narrower than [`collect_tag_keys`]: the extraction reads each
/// tag's shipped payload back out of the mounted `.ucas`, so an entry authored
/// in this session has nothing to read and is silently skipped by the worker.
/// Counting those would put a number in the menu that the run then fails to
/// deliver, so they are excluded here and the label reports what will be written.
pub(in crate::app) fn collect_container_tag_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_container_tag_keys_into(node, entries, &mut keys);
    keys
}

fn collect_container_tag_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && matches!(entry.location, TagEntryLocation::Container { .. }) {
                keys.push(entry.key.clone());
            }
    }
    for child in &node.children {
        collect_container_tag_keys_into(child, entries, keys);
    }
}

/// How many tags beneath `node` come out of a monolithic cache.
///
/// Only the count is wanted, not the keys: the import filters the cache by name
/// prefix on the worker thread, so carrying a list of thousands of keys through
/// a context menu would be work done twice. The number is what the menu says.
pub(in crate::app) fn count_cache_tags(node: &TagTreeNode, entries: &[TagEntry]) -> usize {
    let mut count = node
        .entries
        .iter()
        .filter_map(|&index| entries.get(index))
        .filter(|entry| matches!(entry.location, TagEntryLocation::Monolithic { .. }))
        .count();
    for child in &node.children {
        count += count_cache_tags(child, entries);
    }
    count
}

pub(in crate::app) fn collect_bitmap_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_bitmap_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_bitmap_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && is_bitmap_tag(entry) {
                keys.push(entry.key.clone());
            }
    }
    for child in &node.children {
        collect_bitmap_keys_into(child, entries, keys);
    }
}

pub(in crate::app) fn collect_sound_keys(node: &TagTreeNode, entries: &[TagEntry]) -> Vec<String> {
    let mut keys = Vec::new();
    collect_sound_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_sound_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && crate::app::editor::is_sound_group(entry.group_tag)
        {
            keys.push(entry.key.clone());
        }
    }
    for child in &node.children {
        collect_sound_keys_into(child, entries, keys);
    }
}

pub(in crate::app) fn collect_hlsl_include_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_hlsl_include_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_material_shader_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
) -> Vec<String> {
    let mut keys = Vec::new();
    collect_material_shader_keys_into(node, entries, &mut keys);
    keys
}

pub(in crate::app) fn collect_material_shader_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && crate::app::editor::is_material_shader_tag(entry) {
                keys.push(entry.key.clone());
            }
    }
    for child in &node.children {
        collect_material_shader_keys_into(child, entries, keys);
    }
}

pub(in crate::app) fn collect_hlsl_include_keys_into(
    node: &TagTreeNode,
    entries: &[TagEntry],
    keys: &mut Vec<String>,
) {
    for &entry_index in &node.entries {
        if let Some(entry) = entries.get(entry_index)
            && is_hlsl_include_tag(entry) {
                keys.push(entry.key.clone());
            }
    }
    for child in &node.children {
        collect_hlsl_include_keys_into(child, entries, keys);
    }
}

#[cfg(test)]
thread_local! {
    /// Browser rows (tags and folder headers) this thread laid out.
    pub(in crate::app) static TREE_ROWS_LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Off lays out every row, as the tree did before it skipped any, for
    /// tests that compare the two.
    pub(super) static TREE_SKIPS_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Where each laid-out row landed: its folder label or tag key, and its top.
    pub(super) static TREE_ROW_TOPS: std::cell::RefCell<Vec<(String, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn tree_skips_rows() -> bool {
    TREE_SKIPS_ROWS.with(|skips| skips.get())
}

#[cfg(not(test))]
fn tree_skips_rows() -> bool {
    true
}

pub(in crate::app) fn draw_entry_list(
    ui: &mut Ui,
    entry_indices: &[usize],
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    sort: BrowserSort,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let ordered = ordered_indices(ui, entry_indices, entries, sort);
    let matching: std::borrow::Cow<'_, [usize]> = if filter.is_empty() {
        ordered
    } else {
        let query = ScopedSearchQuery::new(filter);
        std::borrow::Cow::Owned(
            ordered
                .iter()
                .copied()
                .filter(|&index| query.tags_only(&entries[index]))
                .collect(),
        )
    };
    // Every row is one fixed height, so the rows the clip rect can show
    // are arithmetic; the rest are reserved as one block of space each side
    // instead of being laid out one by one.
    let spacing = ui.spacing().item_spacing.y;
    let stride = ui.spacing().interact_size.y + spacing;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let count = matching.len();
    let (first, last) = if tree_skips_rows() && !browser_navigation_building(ui) {
        let first = (((clip.top() - top) / stride).floor().max(0.0) as usize).min(count);
        let last = (((clip.bottom() - top) / stride).ceil().max(0.0) as usize).clamp(first, count);
        (first, last)
    } else {
        (0, count)
    };
    // An arrow key's target scrolls only as far as it must, as a folder row
    // and the Flat view do; only a reveal centres. Treated as a reveal, each
    // press re-centred the tree, since the row then scrolled to itself with
    // the reveal's alignment too.
    let navigation_target = browser_navigation_target(ui);
    let (scroll_key, scroll_align) = match navigation_target.as_ref() {
        Some((key, _)) => (Some(key.as_str()), None),
        None => (reveal_key, reveal_align(ui)),
    };
    if let Some(scroll_key) = scroll_key
        && let Some(position) = matching
            .iter()
            .position(|&index| entries[index].key == scroll_key)
        && !(first..last).contains(&position)
    {
        let row_top = top + position as f32 * stride;
        ui.scroll_to_rect(
            egui::Rect::from_min_size(
                egui::pos2(ui.cursor().left(), row_top),
                Vec2::new(ui.available_width(), stride - spacing),
            ),
            scroll_align,
        );
    }
    if first > 0 {
        ui.allocate_space(Vec2::new(0.0, first as f32 * stride - spacing));
    }
    let mut clicked = None;
    for &entry_index in &matching[first..last] {
        let action = draw_entry(
            ui,
            &entries[entry_index],
            selected,
            show_prefixes,
            double_click_to_open,
            reveal_key,
            favorite_keys,
            true,
            game,
        );
        clicked = clicked.or(action);
    }
    if last < count {
        ui.allocate_space(Vec2::new(0.0, (count - last) as f32 * stride - spacing));
    }
    clicked
}

/// Horizontal space occupied by a folder row's disclosure control and the
/// following item gap. Leaf rows reserve this same column whenever they share
/// a hierarchy with expandable folders, keeping every icon aligned even when
/// that particular row has no chevron.
fn browser_disclosure_reservation(ui: &Ui) -> f32 {
    ui.spacing().indent + ui.spacing().item_spacing.x
}

pub(in crate::app) fn draw_entry(
    ui: &mut Ui,
    entry: &TagEntry,
    selected: Option<&str>,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    favorite_keys: Option<&HashSet<String>>,
    reserve_disclosure: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    draw_entry_in(
        ui,
        entry,
        None,
        selected,
        show_prefixes,
        double_click_to_open,
        reveal_key,
        favorite_keys,
        reserve_disclosure,
        game,
    )
}

/// A row's name, after its folder path in muted text when it has one. A
/// path too long for the row loses folders from its start, so the folder
/// nearest the name stays readable.
/// The path prefix shown before a name with `room` to spare: the whole path,
/// else the longest tail of it after `…\`, else a bare `…\`, each ending in
/// a separator; `None` when not even that fits.
///
/// Every visible search row asks this every frame, so the candidates are not
/// all built and laid out in turn. Each segment is measured once and the
/// first tail that fits is estimated from their widths; the estimate is
/// then checked against real layouts, stepping either way until the first
/// tail that truly fits is found, so the choice is the one laying out every
/// candidate would make.
fn shown_path_suffix(segments: &[&str], room: f32, measure: impl Fn(&str) -> f32) -> Option<String> {
    let candidate = |skip: usize| -> String {
        match skip {
            0 => format!("{}\\", segments.join("\\")),
            skip if skip < segments.len() => format!("…\\{}\\", segments[skip..].join("\\")),
            _ => "…\\".to_owned(),
        }
    };
    // Candidates run from the whole path (0) to the bare ellipsis (len).
    let last = segments.len();
    let separator = measure("\\");
    let ellipsis = measure("…\\");
    let widths: Vec<f32> = segments.iter().map(|segment| measure(segment)).collect();
    let estimate = |skip: usize| -> f32 {
        let tail: f32 = widths[skip.min(last)..].iter().map(|width| width + separator).sum();
        // `…\` already ends in the separator the bare ellipsis needs.
        if skip == 0 { tail } else { tail + ellipsis }
    };
    let fits = |skip: usize| measure(&candidate(skip)) <= room;
    let mut skip = (0..=last).find(|&skip| estimate(skip) <= room).unwrap_or(last);
    // Back while the one before fits as well, then on until one does.
    while skip > 0 && fits(skip - 1) {
        skip -= 1;
    }
    while skip <= last && !fits(skip) {
        skip += 1;
    }
    (skip <= last).then(|| candidate(skip))
}

pub(in crate::app) fn path_and_name_job(
    ui: &Ui,
    path: Option<&str>,
    name: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    if let Some(path) = path.filter(|path| !path.is_empty()) {
        let measure = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), color)
                .size()
                .x
        };
        let room = width - measure(name);
        let segments: Vec<&str> = path
            .trim_end_matches(tag_path::SEPARATOR)
            .split(tag_path::SEPARATOR)
            .collect();
        // With no suffix that fits, a bare `…\` is shown only if it fits too:
        // the name is the part that has to stay readable, and a prefix
        // squeezed in beside a name already too wide takes its room.
        let shown = shown_path_suffix(&segments, room, measure);
        if let Some(shown) = shown {
            job.append(
                &shown,
                0.0,
                egui::TextFormat::simple(font.clone(), subtle_dark()),
            );
        }
    }
    job.append(name, 0.0, egui::TextFormat::simple(font, color));
    job.wrap.max_width = width.max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    job
}

/// [`draw_entry`] for a search result listed away from its folder: `path`
/// leads its name, and its menu can open that folder.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_entry_in(
    ui: &mut Ui,
    entry: &TagEntry,
    path: Option<&str>,
    selected: Option<&str>,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    favorite_keys: Option<&HashSet<String>>,
    reserve_disclosure: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let leaf_label = tag_path::name(&entry.display_path);
    // Every visible row runs this each frame (the list draws only the rows on
    // screen), so what a row allocates waits until it is needed: the payload
    // until a drag starts, the path until the row is hovered, the label until
    // it is drawn.
    #[cfg(test)]
    TREE_ROWS_LAID_OUT.with(|count| count.set(count.get() + 1));
    let row_size = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
    let (row_rect, _) = ui.allocate_exact_size(row_size, Sense::hover());
    let response = ui.interact(row_rect, ui.make_persistent_id(("browser_tag", &entry.key)), Sense::click_and_drag());
    let browser_selected = select_browser_tag(ui, &response, &entry.key);
    register_browser_name(ui,&entry.key,tag_path::name(&entry.display_path));
    #[cfg(test)]
    TREE_ROW_TOPS.with(|tops| tops.borrow_mut().push((entry.key.clone(), row_rect.top())));
    if response.hovered() {
        // Not `on_hover_text`: an egui tooltip would block the very drag this
        // row exists to start. See `hover_tooltip_beside_pointer`.
        let hover_label = &entry.display_path;
        // Only a hovered row asks for its thumbnail. Every bitmap row laid
        // out used to, which read and decoded every bitmap in an expanded
        // folder.
        match is_bitmap_group(entry.group_tag)
            .then(|| bitmap_hover_texture(ui, entry))
            .flatten()
        {
            Some(Some(texture)) => {
                paint_bitmap_hover_preview(ui, &response, &texture, hover_label)
            }
            // Keep the path tooltip while the preview is loading, and for
            // empty/unsupported bitmaps whose failed decode is cached.
            _ => hover_tooltip_beside_pointer(ui, &response, || hover_label.clone()),
        }
    }
    // The row is a drag source: drag it onto a tag-reference cell to set the
    // reference. Payload is our `DraggedTagRef` (what the ref-cell + shader-row
    // drop targets expect); the row paints a tag icon + a cursor drag-preview.
    // egui takes the payload only on the frame the drag starts.
    // In Flat view the drag carries the selection, to move it onto a folder;
    // a single tag still sets references.
    if response.drag_started() {
        let tag = DraggedTagRef::from_entry(entry, super::selection::drag_kit(ui));
        if !super::drag_move::start(ui, &response, &entry.key, Some(tag.clone())) {
            response.dnd_set_drag_payload(tag);
        }
    }
    if reveal_key == Some(entry.key.as_str()) {
        response.scroll_to_me(reveal_align(ui));
    }
    if ui.is_rect_visible(row_rect) {
        if let Some(shape) = browser_row_hover_shape(ui, &response, row_rect, selected == Some(entry.key.as_str())) {
            ui.painter().add(shape);
        }
        let icon_size = 16.0;
        // Folder headers begin with egui's disclosure column followed by the
        // normal horizontal item gap. Reserve the same blank space for leaves
        // so folder and tag icons form one clean vertical column.
        let disclosure_offset = if reserve_disclosure {
            browser_disclosure_reservation(ui)
        } else {
            0.0
        } + flat_row_content_inset(ui);
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(
                row_rect.left() + disclosure_offset + icon_size * 0.5,
                row_rect.center().y,
            ),
            Vec2::splat(icon_size),
        );
        paint_tag_icon_at(ui, Some(entry.group_tag), game, icon_rect);
        let label = if show_prefixes {
            format!("[tag] {leaf_label}")
        } else {
            leaf_label.to_owned()
        };
        let label_left = row_rect.left() + disclosure_offset + icon_size + 5.0;
        let label_clip = folder_name_clip(ui).intersect(row_rect);
        let color = match browser_modified_tags(ui) {
            Some(modified) if modified.contains_key(&entry.key) => modified_text(),
            _ => text_dark(),
        };
        let job = path_and_name_job(
            ui,
            path,
            &label,
            FontId::proportional(12.5),
            color,
            (label_clip.right() - label_left - 4.0).max(0.0),
        );
        let galley = ui.painter().layout_job(job);
        let label_pos = egui::pos2(label_left, row_rect.center().y - galley.size().y * 0.5);
        ui.painter().with_clip_rect(label_clip).galley(label_pos, galley, color);
        paint_folder_columns(ui, row_rect, Some(entry), None);
        if browser_selected {
            paint_browser_selection_border(ui, row_rect);
        }
    }
    // A Flat view drag names what it carries in its own drag label.
    if response.dragged()
        && !egui::DragAndDrop::has_payload_of_type::<super::drag_move::DraggedItems>(ui.ctx())
        && let Some(pointer_pos) = ui.ctx().pointer_interact_pos()
    {
        egui::Area::new(ui.make_persistent_id(("tag_tree_drag_preview", &entry.key)))
            .order(egui::Order::Tooltip)
            // A fast drag can outrun the preview's stale position and put the
            // pointer inside it; interactable, it would then block the drop
            // target's hit-test at release.
            .interactable(false)
            .fixed_pos(pointer_pos + Vec2::new(12.0, 12.0))
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new(leaf_label).color(text_dark()));
            });
    }
    let open_requested = browser_open_requested(&response, double_click_to_open);
    let mut action = open_requested.then(|| BrowserAction::Select(entry.key.clone()));
    context_menu(&response, |ui| {
        if let Some(menu_action) = draw_tag_context_menu_contents(ui, entry, favorite_keys, false, false) {
            action = Some(menu_action);
        }
        if path.is_some() {
            context_menu_separator(ui);
            if open_tag_folder_menu_item(ui) {
                action = Some(BrowserAction::OpenTagFolder(entry.key.clone()));
            }
        }
    });
    action
}

/// "Open Tag Folder", for a search result shown away from its folder.
pub(in crate::app) fn open_tag_folder_menu_item(ui: &mut Ui) -> bool {
    let clicked = context_menu_button(ui, "Open Tag Folder")
        .on_hover_text("Open the folder this tag is in, in a new folder tab, with the tag selected.")
        .clicked();
    if clicked {
        close_menu(ui);
    }
    clicked
}

/// Record which browser owns the selection a click just made: the folder
/// pane being drawn, or, from the sidebar, no pane (which also drops the
/// pane's remembered selection count).
fn claim_selection_owner(ui: &Ui) {
    let owner = browser_selection_owner_id();
    if browser_is_folder_pane(ui) {
        let drawing = ui.data(|data| data.get_temp::<(KitId, String)>(owner.with("drawing")));
        if let Some(drawing) = drawing {
            ui.data_mut(|data| data.insert_temp(owner.with("pane"), drawing));
        }
    } else {
        ui.data_mut(|data| {
            data.remove::<(KitId, String)>(owner.with("pane"));
            data.remove::<(KitId, usize, usize)>(egui::Id::unique("browser_selection_count"));
        });
    }
}

pub(in crate::app) fn select_browser_tag(ui: &Ui, response: &egui::Response, key: &str) -> bool {
    register_browser_navigation(ui, key, response.id);
    let navigated = browser_navigation_target(ui).is_some_and(|(_, id)| id == response.id);
    if response.clicked() || response.secondary_clicked() || navigated {
        claim_selection_owner(ui);
    }

    let multiple = multi_select(ui, response, key, navigated);
    if response.clicked() || response.secondary_clicked() || navigated {
        if !navigated { browser_navigation_select(ui, response.id); }
        set_browser_selected_tag(ui, Some(key.to_owned()));
        response.request_focus();
        ui.data_mut(|data| data.insert_temp(browser_selection_owner_id(), (response.id, ui.clip_rect())));
        ui.data_mut(|data| data.insert_temp(browser_selection_owner_id().with("popup"), egui::Popup::default_response_id(response)));
        ui.ctx().request_repaint();
        if navigated {
            response.scroll_to_me(None);
            browser_navigation_arrived(ui);
        }
    }
    if response.has_focus() {
        ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, egui::EventFilter {
            vertical_arrows: true, horizontal_arrows: true, escape: true, ..Default::default()
        }));
    }
    multiple.unwrap_or_else(|| browser_selected_tag_is(ui, key)) || response.context_menu_opened()
}

pub(in crate::app) fn paint_browser_selection_border(ui: &Ui, rect: egui::Rect) {
    let mut stroke = ui.visuals().selection.stroke;
    if !selection_is_active(ui) { stroke.color = stroke.color.gamma_multiply(0.4); }
    ui.painter().rect_stroke(
        rect,
        ui.visuals().widgets.hovered.corner_radius,
        stroke,
        egui::StrokeKind::Inside,
    );
}

/// What Open in VS Code does, for its tooltips.
pub(in crate::app) const OPEN_IN_VSCODE_HELP: &str = "Open this script's .hsc file from the data folder in \
    VS Code, where an extension such as Atlas can edit it.";

/// What Recompile does, for its tooltips.
pub(in crate::app) const RECOMPILE_HELP: &str = "Compile the scenario that lists this script from its data files: \
    with Tool's rebuild-scenario-scripts in the terminal on Halo 2, or by opening it in Sapien, which \
    compiles its scripts as it loads, on Halo 3, ODST and Reach.";

/// The tag menu: on a browser row when `in_tag_header` is false, else
/// behind the tag pane header's "…" button, which leaves out what the
/// header already shows as buttons.
pub(in crate::app) fn draw_tag_context_menu_contents(
    ui: &mut Ui,
    entry: &TagEntry,
    favorite_keys: Option<&HashSet<String>>,
    open_submenus_left: bool,
    in_tag_header: bool,
) -> Option<BrowserAction> {
    let mut action = None;
    style_tag_context_menu(ui);
    if multi(ui).is_some_and(|state| state.selection.keys.len() > 1) { return draw_multi_menu(ui); }

    // A cache tag's way out is a conversion, and one tag is the case where
    // the user may want it somewhere other than the path the build gave it.
    if matches!(entry.location, TagEntryLocation::Monolithic { .. })
            && context_menu_button(ui, "Import into editing kit...")
                .on_hover_text(
                    "Convert this tag to a little-endian tag in an open editing kit, at a \
                     folder you choose",
                )
                .clicked()
        {
            action = Some(BrowserAction::ImportCacheTagIntoKit {
                key: entry.key.clone(),
            });
            close_menu(ui);
        }

    let rename_enabled = supports_rename_menu(entry);
    let duplicate_enabled = supports_duplicate_menu(entry);
    let deletable = browser_deletable_keys(ui);
    let delete_enabled = supports_delete_menu(entry, deletable.as_deref());
    let extract_enabled = supports_tag_extract_menu(entry, browser_game(ui));
    let loose = matches!(entry.location, TagEntryLocation::LooseFile(_));
    // In the browser, gated on the kit being writable as the selection's
    // Copy To is. The tag header publishes no read-only flag (it reads as
    // read-only when unset), so there only the entry kind decides.
    let copy_enabled = loose && (in_tag_header || !operation_read_only(ui));
    const PRIMARY_BUTTON_GAP: f32 = 4.0;
    let primary_button_width = (ui.available_width() - PRIMARY_BUTTON_GAP * 3.0) / 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PRIMARY_BUTTON_GAP;
        if context_menu_primary_button(ui, "Rename", rename_enabled, primary_button_width).clicked()
        {
            action = Some(BrowserAction::RenameTag(entry.key.clone()));
            close_menu(ui);
        }
        if context_menu_primary_button(ui, "Move", rename_enabled, primary_button_width).clicked() {
            action = Some(BrowserAction::MoveTag(entry.key.clone()));
            close_menu(ui);
        }
        // The same Copy To as a selection's: one key, the folder picked next.
        if context_menu_primary_button(ui, "Copy To", copy_enabled, primary_button_width)
            .on_disabled_hover_text(if loose {
                "This editing kit is read-only"
            } else {
                "Only loose tags can be copied to another folder"
            })
            .clicked()
        {
            action = Some(BrowserAction::Bulk {
                pane: multi(ui).map(|state| state.pane).unwrap_or_default(),
                keys: vec![entry.key.clone()],
                action: BulkAction::Copy,
            });
            close_menu(ui);
        }
        if context_menu_primary_button(ui, "Delete", delete_enabled, primary_button_width)
            .on_disabled_hover_text(
                "Only loose tags and Campaign Evolved tags duplicated by Baboon can be deleted",
            )
            .clicked()
        {
            action = Some(BrowserAction::DeleteTag(entry.key.clone()));
            close_menu(ui);
        }
    });

    // Whole-tag operations, inline: the raw payload, and the scenario's
    // script source. Per-asset extraction lives in the Extract submenu lower
    // in the full-width command list.
    // Campaign Evolved only for the script pair: the scenario keeps its
    // original `.hsc` source, and replacing it is only meaningful where that
    // round-trip is known to hold.
    let scenario_scripts =
        is_scenario_group(entry.group_tag) && browser_game_is_campaign_evolved(ui);
    if is_embedded_tag_entry(entry) || scenario_scripts {
        context_menu_separator(ui);
        if is_embedded_tag_entry(entry) && context_menu_button(ui, "Extract raw tag...").clicked() {
            action = Some(BrowserAction::ExtractRaw(entry.key.clone()));
            close_menu(ui);
        }
        if scenario_scripts {
            if context_menu_button(ui, "Extract scripts...").clicked() {
                action = Some(BrowserAction::ExtractScenarioScripts(entry.key.clone()));
                close_menu(ui);
            }
            if context_menu_button(ui, "Import scripts...").clicked() {
                action = Some(BrowserAction::ImportScenarioScripts(entry.key.clone()));
                close_menu(ui);
            }
        }
    }

    context_menu_separator(ui);
    if let Some(favorite_keys) = favorite_keys {
        let label = if favorite_keys.contains(&entry.key) {
            "Remove from Favorites"
        } else {
            "Add to Favorites"
        };
        if context_menu_button(ui, label).clicked() {
            action = Some(BrowserAction::ToggleFavorite(entry.key.clone()));
            close_menu(ui);
        }
    }
    // Duplicate in a section of its own, below Favorites.
    if duplicate_enabled {
        if favorite_keys.is_some() {
            context_menu_separator(ui);
        }
        if context_menu_button(ui, "Duplicate").clicked() {
            action = Some(BrowserAction::DuplicateTag(entry.key.clone()));
            close_menu(ui);
        }
    }
    // Whether a section sits above, to be divided from what follows.
    let section_above = favorite_keys.is_some() || duplicate_enabled;

    // The same two launches the tag pane's header offers, so a scenario can
    // be opened in the kit's tools without opening the tag first. Keep them
    // together directly below Favorites. Sapien is hidden where the kit can
    // never accept a scenario; missing executables remain visible but disabled.
    let launch = browser_scenario_launch(ui);
    if launch.supported && is_scenario_group(entry.group_tag) {
        if section_above {
            context_menu_separator(ui);
        }
        if launch.offers_sapien {
            let response = ui
                .add_enabled_ui(launch.sapien_present, |ui| {
                    context_menu_button(ui, "Open in Sapien")
                })
                .inner;
            if response.clicked() {
                action = Some(BrowserAction::LaunchScenarioInSapien(entry.key.clone()));
                close_menu(ui);
            }
            if !launch.sapien_present {
                response.on_disabled_hover_text("sapien.exe was not found in this editing kit");
            }
        }
        let response = ui
            .add_enabled_ui(launch.tag_test_present, |ui| {
                context_menu_button(ui, "Open in Tag Test")
            })
            .inner;
        if response.clicked() {
            action = Some(BrowserAction::LaunchScenarioInTagTest(entry.key.clone()));
            close_menu(ui);
        }
        if !launch.tag_test_present {
            response.on_disabled_hover_text("This kit's tag_test was not found in it");
        }
    }

    // A script tag's two tools, as its header offers them; the header's own
    // menu leaves them to its buttons.
    // Only where the script tools work (Halo 2, 3, ODST, Reach): elsewhere
    // both items were offered enabled and only refused with a status line.
    let script_tag = is_script_group(entry.group_tag)
        && !in_tag_header
        && crate::core::script_tags::supports_script_tags(browser_game(ui));
    if launch.supported && script_tag {
        if section_above {
            context_menu_separator(ui);
        }
        let blocked = crate::app::kits::script_tools::vscode_unavailable(
            ui.ctx(),
            browser_data_root(ui).as_deref(),
            &entry.display_path,
        );
        let response = ui
            .add_enabled_ui(blocked.is_none(), |ui| context_menu_button(ui, "Open in VS Code"))
            .inner
            .on_hover_text(OPEN_IN_VSCODE_HELP);
        if response.clicked() {
            action = Some(BrowserAction::OpenScriptInVsCode(entry.key.clone()));
            close_menu(ui);
        }
        if let Some(blocked) = blocked {
            response.on_disabled_hover_text(blocked);
        }
        if context_menu_button(ui, "Recompile")
            .on_hover_text(RECOMPILE_HELP)
            .clicked()
        {
            action = Some(BrowserAction::RecompileScript(entry.key.clone()));
            close_menu(ui);
        }
    }

    if favorite_keys.is_some() || launch.supported && (is_scenario_group(entry.group_tag) || script_tag) {
        context_menu_separator(ui);
    }
    if crate::app::editor::string_list::supports_group(entry.group_tag) {
        if context_menu_button(ui, "Export Strings...").clicked() {
            action = Some(BrowserAction::StringTransfer { key: entry.key.clone(), import: false });
            close_menu(ui);
        }
        if context_menu_button(ui, "Import Strings...").clicked() {
            action = Some(BrowserAction::StringTransfer { key: entry.key.clone(), import: true });
            close_menu(ui);
        }
    }
    if supports_tag_reimport(entry) {
        let enabled = matches!(entry.location, TagEntryLocation::LooseFile(_));
        let response = ui
            .add_enabled_ui(enabled, |ui| context_menu_button(ui, "Reimport"))
            .inner;
        if response.clicked() {
            action = Some(BrowserAction::ReimportGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if !enabled {
            response.on_disabled_hover_text("Reimport requires a loose editing-kit tag");
        }
    }
    let extract_action = ui
        .add_enabled_ui(extract_enabled, |ui| {
            tag_extract_menu_button(ui, entry, open_submenus_left)
        })
        .inner;
    if extract_action.is_some() {
        action = extract_action;
    }

    if let TagEntryLocation::LooseFile(path) = &entry.location
        && let Some(copy) = copy_to_another_kit_menu_item(ui, path)
    {
        action = Some(copy);
    }

    context_menu_separator(ui);
    if context_menu_button(ui, crate::app::browser::actions::folder_opener_label()).clicked() {
        action = Some(BrowserAction::OpenInExplorer(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_button(ui, "Copy Tag Path").clicked() {
        action = Some(BrowserAction::CopyTagName(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_button(ui, "Find Tag References...").clicked() {
        action = Some(BrowserAction::FindReferences(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_button(ui, "Explore references...").clicked() {
        action = Some(BrowserAction::ExploreReferences(entry.key.clone()));
        close_menu(ui);
    }

    context_menu_separator(ui);
    if context_menu_button(ui, "Dump Tag to JSON...").clicked() {
        action = Some(BrowserAction::DumpJson(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_button(ui, "Dump Tag References...").clicked() {
        action = Some(BrowserAction::DumpReferences(entry.key.clone()));
        close_menu(ui);
    }
    action
}

pub(in crate::app) fn draw_favorites(
    ui: &mut Ui,
    entries: &[TagEntry],
    folder_entries: &[TagEntry],
    tags_root: Option<&Path>,
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    favorite_keys: &HashSet<String>,
    search_scope: BrowserSearchScope,
    keywords: &std::collections::BTreeMap<String, Vec<String>>,
    game: Option<GameId>,
) -> (Option<BrowserAction>, bool) {
    let favorite_folders = browser_favorite_folders(ui).unwrap_or_default();
    let folder_matches = |path: &Path| {
        filter.is_empty()
            || (search_scope.folders
                && scoped_folder_matches(&tag_path::relative_tag_path(path), filter))
    };
    let entry_matches = |entry: &TagEntry| {
        scoped_entry_matches(
            entry,
            filter,
            search_scope,
            // By identity, as the snapshot is keyed: a raw loose-file key
            // never matches, and every favourite lost its keywords.
            crate::core::keywords::keywords_in(keywords, &entry.key),
        )
    };
    if !entries.iter().any(entry_matches)
        && !favorite_folders.iter().any(|path| folder_matches(path))
    {
        return (None, false);
    }
    let mut action = None;
    show_favorites_section(ui, |ui| {
        for folder in favorite_folders.iter().filter(|path| folder_matches(path)) {
            let label = folder
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| tag_path::relative_tag_path(folder));
            // Filled while its folder tab is the one open, as a tree folder
            // header and a favourite tag row are.
            let (response, icon_rect) = show_full_width_browser_row(
                ui,
                ui.make_persistent_id(("favorite_folder", folder)),
                Sense::click(),
                is_current_folder(selected, folder),
                |ui| {
                    ui.add_space(browser_disclosure_reservation(ui));
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(BROWSER_TREE_ICON_SIZE), Sense::hover());
                    (ui.label(RichText::new(&label).color(text_dark())), rect)
                },
            );
            // Paint after the row has its final geometry, as tag leaves do,
            // rather than through the nested content UI's sizing/clip state.
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(icon_rect.center().x, response.rect.center().y),
                Vec2::splat(BROWSER_TREE_ICON_SIZE),
            );
            button_icon_image(ui, ButtonIcon::FolderOpen, text_dark(), BROWSER_TREE_ICON_SIZE)
                .paint_at(ui, icon_rect);
            register_browser_folder(ui, response.id, None, folder, &label, false);
            if select_browser_tag(ui, &response, &folder_pane_key(folder)) {
                paint_browser_selection_border(ui, response.rect);
            }
            hover_tooltip_beside_pointer(ui, &response, || tag_path::relative_tag_path(folder));
            if browser_open_requested(&response, double_click_to_open) && action.is_none() {
                action = Some(BrowserAction::OpenFolderBrowser {
                    rel_path: folder.clone(),
                    label: label.clone(),
                    open_in_new_tab: false,
                });
            }
            context_menu(&response, |ui| {
                style_tag_context_menu(ui);
                if let Some(folder_action) = loose_folder_primary_menu_items(
                    ui,
                    folder,
                    &label,
                    Some(true),
                    browser_is_folder_pane(ui),
                    |ui| {
                        // Built once while the menu is open, not on every
                        // frame it is drawn: it walks every entry.
                        let id = response.id.with((
                            "favorite_extract_tree",
                            folder_entries.as_ptr() as usize,
                            folder_entries.len(),
                        ));
                        let folder_node = ui
                            .data(|data| data.get_temp::<std::sync::Arc<TagTreeNode>>(id))
                            .unwrap_or_else(|| {
                                let subtree =
                                    crate::core::source::build_tree_beneath(folder_entries, folder);
                                let node = std::sync::Arc::new(TagTreeNode {
                                    label: label.clone(),
                                    rel_path: folder.clone(),
                                    children: subtree.children,
                                    children_loaded: true,
                                    entries: subtree.entries,
                                    entries_loaded: true,
                                    pending: false,
                                });
                                ui.data_mut(|data| data.insert_temp(id, node.clone()));
                                node
                            });
                        folder_extract_menu_button(ui, &folder_node, folder_entries, false, false)
                    },
                ) {
                    action = Some(folder_action);
                }
                // Bind a favorite to the root it was rendered from. This
                // avoids resolving it against a different active workspace if
                // focus changes during the menu click.
                if let Some(folder_action) = loose_folder_location_menu_items(ui, folder, tags_root) {
                    action = Some(folder_action);
                }
                context_menu_separator(ui);
                if context_menu_button(ui, "Dump folder to JSON...").clicked() {
                    action = Some(BrowserAction::DumpLooseFolderJson {
                        rel_path: folder.clone(),
                        label: label.clone(),
                    });
                    close_menu(ui);
                }
            });
        }
        for entry in entries {
            if !entry_matches(entry) {
                continue;
            }
            let row_action = draw_entry(
                ui,
                entry,
                selected,
                show_prefixes,
                double_click_to_open,
                None,
                Some(favorite_keys),
                true,
                game,
            );
            if action.is_none() {
                action = row_action;
            }
        }
    });
    (action, true)
}

fn show_favorites_section<R>(ui: &mut Ui, add_body: impl FnOnce(&mut Ui) -> R) -> egui::Response {
    show_browser_navigation_section(ui, "browser_favorites", "Favorites",
        ButtonIcon::FavouriteFilled, favourite_star(), add_body)
}

/// Bind the sidebar's collapsing headers to explicit preferences instead of
/// egui's transient widget memory, retaining normal collapse animations.
pub(super) fn with_browser_section_state<R>(
    ui: &mut Ui,
    state: &mut crate::app::prefs::BrowserSectionState,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    let sections = ["browser_favorites", "browser_shortcuts", "browser_recents"];
    for (section, open) in sections.iter().zip([state.favorites, state.shortcuts, state.recents]) {
        let mut header = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(), ui.make_persistent_id(section), false);
        header.set_open(open);
        header.store(ui.ctx());
    }
    let result = draw(ui);
    let open = sections.map(|section| {
        egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(), ui.make_persistent_id(section), false).is_open()
    });
    [state.favorites, state.shortcuts, state.recents] = open;
    result
}

pub(in crate::app) fn show_browser_navigation_section<R>(
    ui: &mut Ui,
    id_source: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    icon: ButtonIcon,
    color: Color32,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    show_browser_navigation_section_with_add(ui, id_source, title, icon, color, false, add_body).0
}

pub(in crate::app) const SHORTCUT_ADD_RIGHT_PADDING: f32 = 16.0;

pub(in crate::app) fn show_browser_navigation_section_with_add<R>(
    ui: &mut Ui,
    id_source: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    icon: ButtonIcon,
    color: Color32,
    allow_add: bool,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> (egui::Response, bool) {
    let mut add_clicked = false;
    let header_height = if allow_add {
        ui.spacing().interact_size.y.max(ICON_BUTTON_SIZE.y)
    } else {
        ui.spacing().interact_size.y
    };
    let header_rect = egui::Rect::from_min_size(ui.next_widget_position(),
        Vec2::new(ui.available_width(), header_height));
    let hovered = ui.rect_contains_pointer(header_rect);
    let id = ui.make_persistent_id(id_source);
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let (response, (toggle_clicked, guide_x)) =
        show_full_width_browser_row(ui, id.with("header"), if allow_add { Sense::hover() } else { Sense::click() }, false, |ui| {
            ui.set_min_height(header_height);
            let toggle = state.show_toggle_button(ui, folder_chevron_icon);
            let toggle_clicked = toggle.clicked();
            let (icon_rect, icon_response) =
                ui.allocate_exact_size(Vec2::splat(BROWSER_TREE_ICON_SIZE), Sense::hover());
            paint_button_icon_at(
                ui,
                icon,
                icon_rect,
                color,
            );
            let label = ui.label(RichText::new(title).color(navigation_title_text(color)));
            let mut content = toggle.union(icon_response).union(label);
            if allow_add {
                let label_rect = egui::Rect::from_min_max(header_rect.min,
                    egui::pos2(header_rect.right() - SHORTCUT_ADD_RIGHT_PADDING - ICON_BUTTON_SIZE.x, header_rect.bottom()));
                content = content.union(ui.interact(label_rect, id.with("label_click"), Sense::click()));
                let add_rect = egui::Rect::from_min_max(
                    egui::pos2(header_rect.right() - SHORTCUT_ADD_RIGHT_PADDING - ICON_BUTTON_SIZE.x, header_rect.top()),
                    egui::pos2(header_rect.right() - SHORTCUT_ADD_RIGHT_PADDING, header_rect.bottom()),
                );
                let add_response = ui.interact(add_rect, id.with("add"), Sense::click());
                add_clicked = add_response.clicked();
                if hovered || add_response.is_pointer_button_down_on() {
                    paint_button_icon_at(ui, ButtonIcon::Add,
                        egui::Rect::from_center_size(add_rect.center(), Vec2::splat(BUTTON_ICON_SIZE)),
                        add_icon());
                }
                content = content.union(add_response.on_hover_text("Add Shortcut"));
            }
            (
                content,
                (toggle_clicked, icon_rect.center().x),
            )
        });
    if response.clicked() && !toggle_clicked && !add_clicked {
        state.toggle(ui);
    }
    show_relocated_browser_tree_body(ui, &mut state, &response, guide_x, add_body);
    (response, add_clicked)
}

/// True when the tag lives *inside* a container source (a monolithic cache or a
/// mounted UE5 IoStore pak set) rather than as a standalone loose file. These are
/// the sources for which "Extract raw tag..." is meaningful: it pulls the embedded
/// tag out to a self-describing standalone file. Loose-file tags are already on
/// disk, so they have nothing to extract.
pub(in crate::app) fn is_embedded_tag_entry(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::Monolithic { .. } | TagEntryLocation::Container { .. }
    )
}

/// Whether the tag can be renamed or moved. A loose tag moves on disk, a
/// container tag writes a renamed override container, and a brand-new container
/// tag rewrites its in-memory entry — the only way to correct a path typed into
/// the New Tag dialog. A monolithic cache tag has no writable path at all.
pub(in crate::app) fn supports_rename_menu(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::LooseFile(_)
            | TagEntryLocation::Container { .. }
            | TagEntryLocation::NewContainer { .. }
    )
}

/// Whether the context-menu duplicate has a writable on-disk provider. A
/// monolithic cache and an unsaved NewContainer have no destination bytes that
/// this action is allowed to create.
pub(in crate::app) fn supports_duplicate_menu(entry: &TagEntry) -> bool {
    matches!(
        entry.location,
        TagEntryLocation::LooseFile(_) | TagEntryLocation::Container { .. }
    )
}

/// Whether this tag may be deleted.
///
/// A loose tag is a file, so it is always offered — the delete moves it into a
/// recoverable trash folder. A container tag rewrites the game's own pak, so it
/// is offered only for copies recorded in the duplicate ledger; `deletable` is
/// that ledger, narrowed to the containers this workspace has mounted.
pub(in crate::app) fn supports_delete_menu(
    entry: &TagEntry,
    deletable: Option<&HashSet<String>>,
) -> bool {
    match &entry.location {
        TagEntryLocation::LooseFile(_) => true,
        TagEntryLocation::Container { .. } => {
            deletable.is_some_and(|keys| keys.contains(&entry.key))
        }
        TagEntryLocation::NewContainer { .. } | TagEntryLocation::Monolithic { .. } => false,
    }
}

pub(in crate::app) fn folder_chevron_icon(ui: &mut Ui, openness: f32, response: &egui::Response) {
    let slot = browser_chevron_slot(ui, response);
    let center = slot.center();
    if let Some(cutouts) = folder_chevron_cutouts(ui)
        && let Ok(mut cutouts) = cutouts.lock()
    {
        cutouts.push(slot);
    }
    crate::app::ui_kit::button_icons::paint_disclosure_chevron(ui, center, openness);
}

pub(in crate::app) fn disclosure_triangle_icon(
    ui: &mut Ui,
    open: bool,
    center: egui::Pos2,
    color: Color32,
) {
    let size = 7.0;
    let points = if open {
        vec![
            egui::pos2(center.x - size, center.y - size * 0.4),
            egui::pos2(center.x + size, center.y - size * 0.4),
            egui::pos2(center.x, center.y + size * 0.7),
        ]
    } else {
        vec![
            egui::pos2(center.x - size * 0.4, center.y - size),
            egui::pos2(center.x - size * 0.4, center.y + size),
            egui::pos2(center.x + size * 0.7, center.y),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

pub(in crate::app) fn tag_tab_label(entry: &TagEntry) -> String {
    tag_path::name(&entry.display_path).to_owned()
}

pub(in crate::app) fn tag_file_name(entry: &TagEntry) -> String {
    match tag_path::name(&entry.display_path) {
        "" => "tag".to_owned(),
        name => name.to_owned(),
    }
}

pub(in crate::app) fn tag_file_stem(entry: &TagEntry) -> String {
    Path::new(&tag_file_name(entry))
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tag")
        .to_owned()
}

/// The folder a tag's file goes in, relative to an output folder. Display
/// paths are tag paths separated by `\`, which `Path` splits only on Windows,
/// so they are split as tag paths and only then made into a host path.
pub(in crate::app) fn tag_display_parent(entry: &TagEntry) -> PathBuf {
    // A display path may be spelled with either separator (a container's
    // entries use `/`), so it is read as typed input first.
    let path = tag_path::from_input(&entry.display_path);
    tag_path::parent(&path).map(tag_path::to_relative).unwrap_or_default()
}

/// Where a tag's JSON dump goes, relative to an output folder: its tag path
/// as nested folders, with `.json` after the tag's own extension.
pub(in crate::app) fn tag_json_relative_path(entry: &TagEntry) -> PathBuf {
    tag_path::to_relative(&format!("{}.json", tag_path::from_input(&entry.display_path)))
}

/// What "Extract bitmap source" does, where its menu items offer it.
pub(in crate::app) const BITMAP_SOURCE_HOVER: &str = "Write the source image the bitmap was imported from as a \
     .tif that tool bitmaps can import again. Existing files are left alone.";

pub(in crate::app) fn is_bitmap_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"bitm")
}

pub(in crate::app) fn is_bitmap_tag(entry: &TagEntry) -> bool {
    is_bitmap_group(entry.group_tag)
        || entry.group_name.as_deref() == Some("bitmap")
        || display_path_ends_with(entry, "bitmap")
}

/// Whether an entry's file name carries `extension`, without lowercasing the whole display
/// path to find out. Three such checks run per entry in the extract scan, which runs every
/// frame a folder menu is open -- so the temporary copies went with them (WP04c-01).
///
/// Equivalent to `path.to_ascii_lowercase().ends_with(".x")`: both require the dot, both
/// fold only `A–Z`, and the extension is what follows the last one.
fn display_path_ends_with(entry: &TagEntry, extension: &str) -> bool {
    tag_path::split_extension(&entry.display_path)
        .is_some_and(|(_, tail)| tail.eq_ignore_ascii_case(extension))
}

/// A group as its FOURCC and the name its game gives it. Games reuse FOURCCs
/// and names for other groups (Halo CE's `mode` is named `model`, the name
/// every later game gives `hlmt`), so a check names both, and a tag matches
/// only when its own game agrees: an entry's `group_name` is its kit's game's
/// name for its group.
pub(in crate::app) type GameGroup = (&'static [u8; 4], &'static str);

/// Whether `group_tag`, which its game calls `name`, is one of `groups`.
/// Without a name nothing says which group a FOURCC is, so it is none of them.
pub(in crate::app) fn group_in(group_tag: u32, name: Option<&str>, groups: &[GameGroup]) -> bool {
    let Some(name) = name else {
        return false;
    };
    let fourcc = group_tag.to_be_bytes();
    groups
        .iter()
        .any(|(tag, member)| **tag == fourcc && *member == name)
}

/// Whether `entry`'s group, as its game names it, is one of `groups`.
pub(in crate::app) fn entry_group_in(entry: &TagEntry, groups: &[GameGroup]) -> bool {
    group_in(entry.group_tag, entry.group_name.as_deref(), groups)
}

/// The groups that *are* render geometry: H2+ `render_model`, Halo CE's
/// legacy `model` (`mode` there, which previews through the same path) and
/// its `gbxmodel`. Deliberately not `hlmt` — a model tag has no geometry of
/// its own, only a reference to one of these.
pub(in crate::app) const RENDER_GEOMETRY_GROUPS: &[GameGroup] = &[
    (b"mode", "render_model"),
    (b"mode", "model"),
    (b"mod2", "gbxmodel"),
];

/// Collision geometry: `collision_model`, Halo CE's `model_collision_geometry`.
pub(in crate::app) const COLLISION_GROUPS: &[GameGroup] = &[
    (b"coll", "collision_model"),
    (b"coll", "model_collision_geometry"),
];

const MODEL_GROUP: GameGroup = (b"hlmt", "model");
const PHYSICS_MODEL_GROUP: GameGroup = (b"phmo", "physics_model");

/// An entry of `group` with no name, for tests of checks that go by FOURCC.
#[cfg(test)]
pub(in crate::app) fn unnamed_entry_of(group: [u8; 4]) -> TagEntry {
    TagEntry {
        key: String::new(),
        display_path: String::new(),
        group_tag: u32::from_be_bytes(group),
        group_name: None,
        location: crate::core::source::TagEntryLocation::LooseFile(std::path::PathBuf::new()),
    }
}

pub(in crate::app) fn is_render_model_tag(entry: &TagEntry) -> bool {
    entry_group_in(entry, RENDER_GEOMETRY_GROUPS)
}

pub(in crate::app) fn is_hlsl_include_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"hlsl")
}

pub(in crate::app) fn is_hlsl_include_tag(entry: &TagEntry) -> bool {
    is_hlsl_include_group(entry.group_tag)
        || entry.group_name.as_deref() == Some("hlsl_include")
        || display_path_ends_with(entry, "hlsl_include")
}

/// The groups the animation extractor reads its graph from: the graph
/// itself, a model, Halo CE's `antr`, and any object, whose model it follows
/// (blam-tags `resolve_animation_inputs`). A render model is not one: it
/// names no animation graph, so the extractor refused it every time the menu
/// offered it. Objects are told by `game`'s group ancestry.
pub(in crate::app) fn supports_animation_extraction(entry: &TagEntry, game: Option<GameId>) -> bool {
    entry_group_in(
        entry,
        &[
            (b"jmad", "model_animation_graph"),
            MODEL_GROUP,
            (b"antr", "model_animations"),
        ],
    ) || crate::app::editor::is_object_family_group(entry.group_tag, game)
}

/// Model geometry an entry exports: a model, its render, collision or
/// physics geometry, or Halo CE's gbxmodel.
fn is_model_geometry_entry(entry: &TagEntry) -> bool {
    entry_group_in(entry, &[MODEL_GROUP, PHYSICS_MODEL_GROUP])
        || entry_group_in(entry, RENDER_GEOMETRY_GROUPS)
        || entry_group_in(entry, COLLISION_GROUPS)
}

pub(in crate::app) fn supports_tag_extract_menu(entry: &TagEntry, game: Option<GameId>) -> bool {
    let group_tag = entry.group_tag;
    supports_tag_geometry_extraction(entry)
        || supports_bsp_geometry_extraction(group_tag)
        || supports_scenario_geometry_extraction(group_tag)
        || supports_particle_geometry_extraction(group_tag)
        || supports_animation_extraction(entry, game)
        || supports_tag_import_info_extraction(entry)
        // The same predicates the folder menu counts with, so a tag known by
        // group name or extension alone is offered here what its folder's
        // "Extract Bitmaps (n)" already counted it in.
        || is_bitmap_tag(entry)
        || crate::app::editor::is_sound_group(group_tag)
        || crate::app::editor::is_material_shader_tag(entry)
        || is_hlsl_include_tag(entry)
}

pub(in crate::app) fn supports_tag_geometry_extraction(entry: &TagEntry) -> bool {
    is_model_geometry_entry(entry)
}

/// A single structure BSP exports to one ASS. Kept apart from
/// [`supports_tag_geometry_extraction`] because the menu wording differs
/// — a BSP is level geometry, not a model — and because the two land in
/// different arms of `extract_geometry_for_entry`.
pub(in crate::app) fn supports_bsp_geometry_extraction(group_tag: u32) -> bool {
    group_tag.to_be_bytes().as_slice() == b"sbsp"
}

/// A standalone mission script tag (`hsc*`).
pub(in crate::app) fn is_script_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"hsc*")
}

/// A scenario exports every BSP it references, one file each.
pub(in crate::app) fn supports_scenario_geometry_extraction(group_tag: u32) -> bool {
    group_tag.to_be_bytes().as_slice() == b"scnr"
}

/// A particle_model exports to a `.jmi` manifest plus one JMS per object
/// it was imported from — not a single file — so it gets its own wording
/// rather than joining [`supports_tag_geometry_extraction`].
pub(in crate::app) fn supports_particle_geometry_extraction(group_tag: u32) -> bool {
    blam_tags::is_particle_model_group(group_tag)
}

/// The groups that carry an import-info stream. Not the geometry list:
/// Halo CE's gbxmodel, model and collision geometry carry none, so the item
/// always failed on them.
pub(in crate::app) fn supports_tag_import_info_extraction(entry: &TagEntry) -> bool {
    entry_group_in(
        entry,
        &[
            MODEL_GROUP,
            (b"mode", "render_model"),
            (b"coll", "collision_model"),
            PHYSICS_MODEL_GROUP,
        ],
    )
}

/// Load the folders at `paths` in a lazy `tree`, adding their tags to
/// `entries`, and say what happened for the status line: every failure, ahead
/// of a later success that would otherwise hide it, or else what the last
/// load did. With
/// `group_tree`, the Groups view's tree is kept in step with them: only pass
/// it when it has nothing better, since one built from the full tag index
/// already holds every group, and rebuilding it from the handful of lazily
/// loaded entries would cut it down to the folders the user happened to
/// expand. A path no longer in the tree, or already loaded, is skipped.
pub(in crate::app) fn load_lazy_folders(
    tree: &mut TagTree,
    entries: &mut Vec<TagEntry>,
    mut group_tree: Option<&mut TagTree>,
    root: &Path,
    names: &TagNameIndex,
    paths: &[PathBuf],
) -> Option<String> {
    let mut loaded = None;
    let mut failures = Vec::new();
    for path in paths {
        let Some(node) = lazy_node_mut(&mut tree.children, path) else {
            continue;
        };
        if node.entries_loaded {
            continue;
        }
        match load_folder_node_entries(root, node, entries, names) {
            Ok(()) => {
                loaded = Some(format!("Loaded {} tag(s) from {}", node.entries.len(), node.label));
            }
            Err(error) => {
                // Marked loaded, and so left empty: an open folder that stays
                // unloaded is asked for again by every frame that draws it,
                // and each answer repaints, so a failure would retry forever.
                node.entries_loaded = true;
                failures.push(format!("{}: {error}", tag_path::relative_tag_path(&node.rel_path)));
            }
        }
    }
    // Once for the lot rather than per folder: it is built from every entry.
    if loaded.is_some()
        && let Some(group_tree) = group_tree.as_mut()
    {
        **group_tree = crate::core::source::build_group_tree(entries);
    }
    match failures.as_slice() {
        [] => loaded,
        [failure] => Some(format!("Failed to load folder {failure}")),
        _ => Some(format!("Failed to load {} folders: {}", failures.len(), failures.join("; "))),
    }
}

/// The node at `path` among `nodes` and their descendants.
fn lazy_node_mut<'a>(nodes: &'a mut [TagTreeNode], path: &Path) -> Option<&'a mut TagTreeNode> {
    for node in nodes {
        if node.rel_path == path {
            return Some(node);
        }
        if path.starts_with(&node.rel_path) {
            return lazy_node_mut(&mut node.children, path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::BrowserSort;
    use crate::app::browser::{collect_bitmap_keys, tag_json_relative_path};
    use crate::core::source::{TagEntry, TagEntryLocation, TagTree};
    use eframe::egui;
    use std::time::Instant;

    /// Every piece of text a frame painted, in paint order.
    pub(super) fn painted_texts(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// A 64-byte tag file header naming `group`, enough for a folder scan to
    /// list the file as that group's tag.
    fn tag_header(group: [u8; 4]) -> [u8; 64] {
        let mut header = [0u8; 64];
        header[48..52].copy_from_slice(&group);
        header[60..64].copy_from_slice(b"BLAM");
        header
    }

    /// A path with mixed separators is shown with this system's alone.
    #[test]
    fn displayed_paths_use_the_platform_separator() {
        let shown = native_display_path(r"C:\kit/tags\objects/example.model");
        #[cfg(windows)]
        assert_eq!(shown, r"C:\kit\tags\objects\example.model");
        #[cfg(not(windows))]
        assert_eq!(shown, "C:/kit/tags/objects/example.model");
    }

    /// A reveal finds its ancestors and its target folder whatever their
    /// letter case, as the current-folder highlight does.
    #[test]
    fn a_reveal_matches_folders_without_case() {
        let remaining = ["Objects".to_owned()];
        let reveal = Reveal { key: "Weapons", remaining: &remaining, folder: true };
        assert!(reveal.matches_node("objects"));
        assert!(!reveal.matches_node("levels"));
        let target = Reveal { key: "Weapons", remaining: &[], folder: true };
        assert!(target.is_target_folder("weapons"));
    }

    /// A second Collapse All does not cancel the first for folders that
    /// were closed (so not drawn) when the first was made.
    #[test]
    fn a_later_collapse_all_keeps_an_earlier_one_pending() {
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            begin_open_requests(ui, None);
            let objects = search_node_key(Path::new("objects"));
            let levels = search_node_key(Path::new("levels"));
            push_open_request(ui, objects, false);
            push_open_request(ui, levels, false);
            let inside = std::path::PathBuf::from("objects").join("props");
            let request = open_request_for(ui, &inside).expect("the first request still holds objects");
            assert!(!request.open);
            assert!(open_request_for(ui, Path::new("scenery")).is_none());
        });
    }

    fn named_entry(group: [u8; 4], name: &str) -> TagEntry {
        TagEntry { group_name: Some(name.to_owned()), ..unnamed_entry_of(group) }
    }

    /// A tag with no group name is not offered Reimport on its FOURCC alone:
    /// `mode` is Halo CE's model as well as Halo 3's render model.
    #[test]
    fn reimport_needs_the_group_name() {
        assert!(!supports_tag_reimport(&unnamed_entry_of(*b"mode")));
        assert!(!supports_tag_reimport(&named_entry(*b"mode", "model")));
    }

    /// The single-tag Extract menu goes by the same predicates as the folder
    /// counts: a bitmap known by its extension alone is counted in its
    /// folder's "Extract Bitmaps (n)", so it gets its own item too.
    #[test]
    fn a_tag_known_by_its_extension_enables_the_extract_menu_its_folder_counts() {
        let mut bitmap = unnamed_entry_of([0; 4]);
        bitmap.display_path = r"scenery\rock\rock_diffuse.bitmap".to_owned();
        assert!(is_bitmap_tag(&bitmap));
        assert!(supports_tag_extract_menu(&bitmap, None));
        let mut include = unnamed_entry_of([0; 4]);
        include.group_name = Some("hlsl_include".to_owned());
        assert!(supports_tag_extract_menu(&include, None));
        let mut neither = unnamed_entry_of([0; 4]);
        neither.display_path = r"scenery\rock\rock.effect".to_owned();
        assert!(!supports_tag_extract_menu(&neither, None));
    }

    /// Extract animations and Extract import info are offered only on tags
    /// the extractors accept: never a render model for animations, never
    /// Halo CE geometry for import info.
    #[test]
    fn extract_items_are_offered_only_where_they_can_succeed() {
        let reach = Some(GameId::HaloReach);
        assert!(supports_animation_extraction(&named_entry(*b"jmad", "model_animation_graph"), reach));
        assert!(supports_animation_extraction(&named_entry(*b"hlmt", "model"), reach));
        assert!(!supports_animation_extraction(&named_entry(*b"mode", "render_model"), reach));
        assert!(!supports_animation_extraction(&named_entry(*b"mode", "model"), Some(GameId::HaloCe)));
        // The extractor follows an object's model to its graph, so objects
        // are offered it; a non-object without a graph is not.
        assert!(supports_animation_extraction(&named_entry(*b"bipd", "biped"), reach));
        assert!(supports_animation_extraction(&named_entry(*b"weap", "weapon"), reach));
        assert!(!supports_animation_extraction(&named_entry(*b"effe", "effect"), reach));
        assert!(supports_tag_import_info_extraction(&named_entry(*b"mode", "render_model")));
        assert!(supports_tag_import_info_extraction(&named_entry(*b"phmo", "physics_model")));
        assert!(!supports_tag_import_info_extraction(&named_entry(*b"mod2", "gbxmodel")));
        assert!(!supports_tag_import_info_extraction(&named_entry(*b"mode", "model")));
        assert!(!supports_tag_import_info_extraction(&named_entry(*b"coll", "model_collision_geometry")));
    }

    /// A folder block's layout key changes with the source generation, so a
    /// rebuilt tree that lands at the same addresses with the same counts
    /// does not reuse a height cached for the old one.
    #[test]
    fn a_folder_layout_key_changes_with_the_source_generation() {
        let node = crate::core::source::TagTreeNode::default();
        let entries: Vec<TagEntry> = Vec::new();
        let ctx = egui::Context::default();
        let mut hashes = Vec::new();
        for generation in [1, 1, 2] {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                note_tree_generation(ui, generation);
                hashes.push(
                    FolderLayoutKey {
                        node: &node,
                        entries: &entries,
                        filter: "",
                        opening: 0,
                        folders_before_tags: false,
                        groups_mode: false,
                    }
                    .hash(ui),
                );
            });
        }
        assert_eq!(hashes[0], hashes[1], "the same tree keeps its key");
        assert_ne!(hashes[1], hashes[2], "a rebuild gets a new key");
    }

    /// A row too narrow for even its name shows the name alone: a `…\`
    /// prefix would take room from the part that has to stay readable. A
    /// wide row still leads with the path.
    #[test]
    fn a_name_wider_than_its_row_gets_no_path_prefix() {
        let ctx = egui::Context::default();
        let mut narrow = String::new();
        let mut wide = String::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let font = egui::FontId::proportional(14.0);
            let name = "an_extremely_long_tag_name_that_cannot_fit";
            narrow = path_and_name_job(ui, Some("objects\\props"), name, font.clone(), Color32::WHITE, 20.0).text;
            wide = path_and_name_job(ui, Some("objects\\props"), name, font, Color32::WHITE, 4000.0).text;
        });
        assert_eq!(narrow, "an_extremely_long_tag_name_that_cannot_fit");
        assert_eq!(wide, "objects\\props\\an_extremely_long_tag_name_that_cannot_fit");
    }
    use super::{
        Reveal, TREE_ROW_TOPS, TREE_ROWS_LAID_OUT, TREE_SKIPS_ROWS, draw_tree, draw_tree_lazy,
    };

    fn test_opening(default_open: bool, force_open: bool) -> HeaderOpening<'static> {
        HeaderOpening { default_open, force_open, path: Path::new(""), search: None }
    }


    fn extract_labels(
        complete: bool,
        scanning: bool,
        entries: &[TagEntry],
        keys: ExtractKeyLists,
    ) -> Vec<String> {
        let keys = ExtractableKeys {
            container: keys.0,
            bitmap: keys.1,
            sound: keys.2,
            material_shader: keys.3,
            hlsl_include: keys.4,
        };
        let ctx = egui::Context::default();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                set_browser_loose_source(ui, true);
                set_browser_entries_scanning(ui, scanning);
                set_operation_entries(ui, KitId(1), 1, entries, false, complete);
                let mut source = Extractables::Collected { entries, keys: keys.clone() };
                let counts = source.counts();
                folder_extract_contents(
                    ui,
                    &mut source,
                    &counts,
                    "Selected Items",
                    false,
                );
            });
        });
        painted_texts(&output)
    }

    /// One entry of the fixture below, loose on disk.
    fn fixture_entry(path: &str, group_tag: u32) -> TagEntry {
        TagEntry {
            key: format!("file:{path}"),
            display_path: path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(format!("/ek/tags/{path}"))),
        }
    }

    /// The Extract menu's fixture: a folder with direct children and a nested one, a
    /// container copy, a bitmap outside the folder, sounds of both kinds, a material shader
    /// and an HLSL include.
    fn extract_fixture() -> Vec<TagEntry> {
        let bitm = u32::from_be_bytes(*b"bitm");
        let snd = u32::from_be_bytes(*b"snd!");
        let mut entries = vec![
            fixture_entry(r"ui\a.bitmap", bitm),
            fixture_entry(r"ui\nested\b.bitmap", bitm),
            fixture_entry(r"ui\sound\dialog\s.sound", snd),
            fixture_entry(r"ui\sfx.sound", snd),
            fixture_entry(r"ui\m.material_shader", u32::from_be_bytes(*b"msdf")),
            fixture_entry(r"ui\i.hlsl", u32::from_be_bytes(*b"hlsl")),
            fixture_entry(r"other\c.bitmap", bitm),
        ];
        entries[0].group_name = Some("bitmap".to_owned());
        entries.push(TagEntry {
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: r"tags\ui\a-bitm.ubulk".to_owned(),
            },
            ..fixture_entry(r"ui\a.bitmap", bitm)
        });
        entries
    }

    /// The Extract submenu lists counts, so drawing it should not build a single key: the
    /// keys are for whichever one item is clicked. A loose source's menu used to collect all
    /// five lists -- a `String` clone per match -- on every frame the *folder's* menu was
    /// open, whether or not Extract was ever reached, and in Groups mode it cloned every
    /// whole entry of the group before filtering (the audit's WP04c-01).
    #[test]
    fn an_open_extract_menu_builds_no_keys_until_an_item_is_clicked() {
        let entries = extract_fixture();
        let scan = ExtractScan {
            entries: &entries,
            folder: Path::new("ui"),
            group: None,
            include_container_tags: true,
        };
        let clones = || extract_key_clones();
        let splits = || crate::core::source::folder_splits();

        // What the one-call collector found, which is what the submenu has to ship.
        let reference = scan.all_keys();
        let before = clones();
        let counts = scan.counts();
        assert_eq!(
            clones(),
            before,
            "counting the folder built {} keys for a submenu that shows numbers",
            clones() - before
        );
        assert_eq!(counts.container, reference.container.len());
        assert_eq!(counts.bitmap, reference.bitmap.len());
        assert_eq!(counts.sound, reference.sound.len());
        assert_eq!(counts.material_shader, reference.material_shader.len());
        assert_eq!(counts.hlsl_include, reference.hlsl_include.len());
        assert!(
            counts.localized_sounds && counts.shared_sounds,
            "the fixture holds a dialogue sound and a shared one: {:?} {:?}",
            counts.localized_sounds,
            counts.shared_sounds
        );

        // Twenty frames of the submenu: one folder split each, and no keys.
        let (before_splits, before_clones) = (splits(), clones());
        for _ in 0..20 {
            scan.counts();
        }
        assert_eq!(
            splits() - before_splits,
            20,
            "twenty passes split the folder path {} times",
            splits() - before_splits
        );
        assert_eq!(clones(), before_clones, "a counting pass built keys");

        // A click builds exactly the one kind it ships.
        for kind in ExtractKind::ALL {
            let before = clones();
            let keys = scan.keys(kind);
            let reference = match kind {
                ExtractKind::ContainerTags => &reference.container,
                ExtractKind::Bitmaps => &reference.bitmap,
                ExtractKind::Sounds => &reference.sound,
                ExtractKind::MaterialShaders => &reference.material_shader,
                ExtractKind::HlslIncludes => &reference.hlsl_include,
            };
            assert_eq!(&keys, reference, "{kind:?} ships what the collector found");
            assert_eq!(
                clones() - before,
                keys.len(),
                "collecting {kind:?} built {} keys to hand out {}",
                clones() - before,
                keys.len()
            );
        }
    }

    /// Groups mode compares a node's type label per catalogue entry: the same entries as
    /// comparing built labels, without building one, and without copying the entries.
    #[test]
    fn a_groups_mode_extract_menu_compares_labels_without_building_them() {
        let mut entries = extract_fixture();
        entries.push(fixture_entry(r"ui\rifle.weapon", u32::from_be_bytes(*b"wpn ")));
        let label = crate::core::source::group_tree_label(&entries[0]);
        let scan = ExtractScan {
            entries: &entries,
            folder: Path::new(""),
            group: Some(&label),
            include_container_tags: false,
        };
        let expected: Vec<String> = entries
            .iter()
            .filter(|entry| crate::core::source::group_tree_label(entry) == label)
            .filter(|entry| is_bitmap_tag(entry))
            .map(|entry| entry.key.clone())
            .collect();
        assert!(
            !expected.is_empty(),
            "the fixture holds an entry in the group the node names"
        );

        let labels = crate::core::source::group_label_builds();
        let clones = extract_key_clones();
        let counts = scan.counts();
        assert_eq!(
            crate::core::source::group_label_builds(),
            labels,
            "counting a group's entries built {} labels to compare against the one it is \
             looking for",
            crate::core::source::group_label_builds() - labels
        );
        assert_eq!(extract_key_clones(), clones, "counting built keys");
        let keys = scan.keys(ExtractKind::Bitmaps);
        assert_eq!(keys, expected, "the group's bitmaps, matched in place");
        assert_eq!(counts.bitmap, expected.len(), "and counted the same way");
        // The weapon in the same folder is not in this group, and says so.
        assert_eq!(counts.sound, 0, "the group is the node's own");
    }

    /// Drawing a folder's Extract *button*, with its submenu closed -- which is every frame
    /// the folder's own menu is open -- must not touch the catalogue at all.
    #[test]
    fn a_closed_extract_submenu_walks_no_entries() {
        let entries = extract_fixture();
        let node = TagTreeNode {
            label: "ui".to_owned(),
            rel_path: PathBuf::from("ui"),
            ..TagTreeNode::default()
        };
        let ctx = egui::Context::default();
        let (before_clone, before_split) = (extract_key_clones(), crate::core::source::folder_splits());
        let before_label = crate::core::source::group_label_builds();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                set_browser_loose_source(ui, true);
                set_browser_entries_scanning(ui, false);
                set_operation_entries(ui, KitId(1), 1, &entries, false, true);
                folder_extract_menu_button(ui, &node, &entries, true, false);
            });
        });
        let texts = painted_texts(&output);
        assert!(
            texts.iter().any(|text| text.trim() == "Extract"),
            "the Extract button was not painted, so the counts below prove nothing: {texts:?}"
        );
        assert_eq!(
            extract_key_clones() - before_clone,
            0,
            "one frame with the folder menu open built {} catalogue keys",
            extract_key_clones() - before_clone
        );
        assert_eq!(
            crate::core::source::folder_splits() - before_split,
            0,
            "and split the folder path {} times: the catalogue was scanned although Extract \
             was never opened",
            crate::core::source::folder_splits() - before_split
        );
        assert_eq!(crate::core::source::group_label_builds() - before_label, 0);

        // The counters do move once the submenu draws and an item is clicked.
        let scan = ExtractScan {
            entries: &entries,
            folder: Path::new("ui"),
            group: None,
            include_container_tags: true,
        };
        let before = extract_key_clones();
        let keys = scan.keys(ExtractKind::Bitmaps);
        assert!(
            !keys.is_empty() && extract_key_clones() - before == keys.len(),
            "the key counter does not count the click it is meant to count"
        );
        let before = crate::core::source::folder_splits();
        scan.counts();
        assert_eq!(crate::core::source::folder_splits() - before, 1);
    }

    #[test]
    fn extract_menu_loads_before_showing_partial_or_empty_results() {
        let keys = (vec![], vec!["partial".into()], vec![], vec![], vec![]);
        assert_eq!(extract_labels(false, false, &[], keys), ["Load Folder"]);
        let keys = (vec![], vec![], vec![], vec![], vec![]);
        assert_eq!(
            extract_labels(false, true, &[], keys.clone()),
            ["Load Folder", "Loading..."]
        );
        assert_eq!(
            extract_labels(true, false, &[], keys),
            ["No Extractable Tags"]
        );
    }

    #[test]
    fn single_and_multi_folder_extract_include_unopened_descendants_once() {
        let entry = |path: &str| TagEntry {
            key: format!("file:{path}"),
            display_path: path.into(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: None,
            location: TagEntryLocation::LooseFile(path.into()),
        };
        let entries = vec![
            entry(r"ui\a.bitmap"),
            entry(r"ui\nested\b.bitmap"),
            entry(r"other\c.bitmap"),
        ];
        let single = collect_loaded_extractable_keys(&entries, Path::new("ui"), false);
        let selected = selection_entries(
            &[
                folder_pane_key(Path::new("ui")),
                folder_pane_key(Path::new(r"ui\nested")),
            ],
            &entries,
        );
        let multi = (
            vec![],
            export_keys(BulkAction::Bitmaps, &selected),
            vec![],
            vec![],
            vec![],
        );
        assert_eq!(single.1.len(), 2);
        assert_eq!(single, multi);
        let labels = extract_labels(true, false, &entries, single);
        assert!(labels.contains(&"Extract Bitmaps... (2)".to_owned()));
        assert!(
            !labels
                .iter()
                .any(|label| label == "Load Folder" || label.contains("Sounds"))
        );
    }

    #[test]
    fn only_the_current_tab_close_command_has_a_close_icon() {
        assert_eq!(context_menu_icon("Close Tab"),Some(ButtonIcon::CloseTab));
        assert_eq!(context_menu_icon("Close All"),None);
        assert_eq!(context_menu_icon("Close All Other Tabs"),None);
    }

    #[test]
    fn favorite_precedes_import_and_extract_without_duplicate_dividers() {
        for open_in_new_tab in [false, true] {
            let ctx = egui::Context::default();
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    style_tag_context_menu(ui);
                    loose_folder_primary_menu_items(
                        ui,
                        Path::new("objects/brute"),
                        "brute",
                        Some(false),
                        open_in_new_tab,
                        |ui| {
                            context_menu_button(ui, "Extract >");
                            None
                        },
                    );
                    context_menu_button(ui, "Copy Folder Path");
                });
            });
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((text.galley.job.text.as_str(), text.pos.y)),
                    _ => None,
                })
                .collect();
            let y = |label| labels.iter().find(|(text, _)| *text == label).unwrap().1;
            assert!(y("Add to Favorites") < y("Port tags here..."));
            assert!(y("Port tags here...") < y("Extract >"));
            let separators: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, .. } if points[0].y == points[1].y => {
                        Some(points[0].y)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(separators.len(), 3, "one divider between each section");
            assert!(
                separators
                    .iter()
                    .any(|s| *s > y("Add to Favorites") && *s < y("Port tags here..."))
            );
            assert!(
                !separators
                    .iter()
                    .any(|s| *s > y("Port tags here...") && *s < y("Extract >"))
            );
        }
    }

    #[test]
    fn folder_primary_buttons_fill_the_row_and_dispatch_from_both_menus() {
        for header in [false, true] {
            for (index, label) in ["Rename", "Move", "Copy To", "Delete"].into_iter().enumerate() {
                let ctx = egui::Context::default();
                let row_width = std::cell::Cell::new(0.0);
                let frame = |events| {
                    let mut action = None;
                    let output = crate::app::run_ui_test(&ctx, 
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                style_tag_context_menu(ui);
                                ui.set_width(CONTEXT_MENU_WIDTH);
                                row_width.set(ui.available_width());
                                action = if header {
                                    loose_folder_transfer_menu_items(
                                        ui,
                                        Path::new("objects/brute"),
                                        "brute",
                                    )
                                } else {
                                    loose_folder_primary_menu_items(
                                        ui,
                                        Path::new("objects/brute"),
                                        "brute",
                                        Some(false),
                                        true,
                                        |_| None,
                                    )
                                };
                            });
                        },
                    );
                    (output, action)
                };
                let (output, _) = frame(Vec::new());
                let buttons: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.rect.height() > 40.0 && rect.rect.height() < 70.0 =>
                        {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(buttons.len(), 4);
                for button in &buttons {
                    assert!((button.width() - (row_width.get() - 12.0) / 4.0).abs() < 1.0);
                    assert_eq!(button.top(), buttons[0].top());
                }
                assert!((buttons[3].right() - buttons[0].left() - row_width.get()).abs() < 1.0);
                let pos = buttons[index].center();
                frame(vec![egui::Event::PointerMoved(pos)]);
                let event = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(vec![event(true)]);
                let (_, action) = frame(vec![event(false)]);
                assert!(
                    match (label, action) {
                        ("Rename", Some(BrowserAction::RenameLooseFolder { rel_path, .. }))
                        | ("Move", Some(BrowserAction::MoveLooseFolder { rel_path, .. }))
                        | ("Copy To", Some(BrowserAction::CopyLooseFolder { rel_path, .. }))
                        | ("Delete", Some(BrowserAction::DeleteLooseFolder { rel_path })) =>
                            rel_path == Path::new("objects/brute"),
                        _ => false,
                    },
                    "{label} did not dispatch (header={header})"
                );
            }
        }
    }

    #[test]
    fn group_tree_label_splits_friendly_name_and_fourcc() {
        assert_eq!(group_tree_label_parts("control cntl"), ("control", "cntl"));
        assert_eq!(group_tree_label_parts("bloc"), ("", "bloc"));
    }

    #[test]
    fn folder_header_hover_target_spans_the_available_row() {
        let ctx = egui::Context::default();
        let mut expected = egui::Rect::NOTHING;
        let mut actual = egui::Rect::NOTHING;
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(360.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    expected = ui.available_rect_before_wrap();
                    actual = show_folder_tree_header(
                        ui,
                        "characters",
                        "characters",
                        text_dark(),
                        test_opening(false, false),
                        false,
                        None,
                        |_| {},
                    )
                    .rect;
                });
            },
        );

        assert_eq!(actual.left(), expected.left());
        assert_eq!(actual.right(), expected.right());
    }

    #[test]
    fn favorited_folders_paint_their_icons() {
        for scale in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            let mut textures = std::collections::HashMap::new();
            egui_extras::install_image_loaders(&ctx);
            let mut output = None;
            for _ in 0..3 {
                let mut frame = ctx.run_ui(
                    egui::RawInput::default(),
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            set_browser_favorite_folders(
                                ui,
                                Some(std::sync::Arc::new(vec![
                                    PathBuf::from("objects/brute"),
                                    PathBuf::from("objects/floodcombat_brute"),
                                ])),
                            );
                            draw_favorites(
                                ui,
                                &[],
                                &[],
                                None,
                                None,
                                "",
                                false,
                                true,
                                &HashSet::new(),
                                BrowserSearchScope::default(),
                                &std::collections::BTreeMap::new(),
                                Some(GameId::Halo3),
                            );
                        });
                    },
                );
                for (id, deltas) in &frame.textures_delta.set {
                    for delta in deltas {
                        textures.insert(*id, delta.image.clone());
                    }
                }
                frame.textures_delta.clear();
                output = Some(frame);
            }
            let output = output.unwrap();
            let icons: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                        Some(mesh.calc_bounds())
                    }
                    egui::Shape::Rect(rect)
                        if rect.fill_texture_id() != egui::TextureId::default() =>
                    {
                        let egui::ImageData::Color(image) = &textures[&rect.fill_texture_id()];
                        assert!(
                            image.pixels.iter().any(|pixel| pixel.a() > 0),
                            "folder SVG has visible pixels at scale {scale}"
                        );
                        assert!(shape.clip_rect.contains_rect(rect.rect));
                        assert!((rect.rect.width() - BROWSER_TREE_ICON_SIZE).abs() < 0.01);
                        assert!((rect.rect.height() - BROWSER_TREE_ICON_SIZE).abs() < 0.01);
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                icons.len(),
                3,
                "favorites star and two folder icons: {icons:?}"
            );
            assert_eq!(
                output.shapes.iter().filter(|shape| {
                    matches!(
                        &shape.shape,
                        egui::Shape::Rect(rect)
                            if rect.fill_texture_id() != egui::TextureId::default()
                    )
                }).count(),
                2,
                "folder icons use the same image widget as the Folder view button"
            );
            for shape in &output.shapes {
                if let egui::Shape::Mesh(mesh) = &shape.shape
                    && mesh.texture_id != egui::TextureId::default() {
                        assert!(shape.clip_rect.contains_rect(mesh.calc_bounds()));
                        assert!(mesh.vertices.iter().all(|vertex| vertex.color.a() > 0));
                    }
            }
        }
    }

    #[test]
    fn favorites_header_hover_target_spans_the_available_row() {
        let ctx = egui::Context::default();
        let mut expected = egui::Rect::NOTHING;
        let mut actual = egui::Rect::NOTHING;
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(360.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    expected = ui.available_rect_before_wrap();
                    actual = show_favorites_section(ui, |_| {}).rect;
                });
            },
        );

        assert_eq!(actual.left(), expected.left());
        assert_eq!(actual.right(), expected.right());
    }

    /// Flat view items dropped onto a Tree view folder row in a folder tab or
    /// the navigation pane move into that folder; a tree drawn anywhere else
    /// (a picker, say) takes nothing.
    #[test]
    fn a_tree_folder_row_in_a_folder_tab_or_the_navigation_takes_dropped_items() {
        use super::super::drag_move::{
            DraggedItem, DraggedItems, begin_navigation_drops, end_navigation_drops, take_tree_drop,
        };
        let drop_on_row = |folder_pane: bool, navigation: bool| {
            let ctx = egui::Context::default();
            let row = std::cell::Cell::new(egui::Rect::NOTHING);
            let frame = |events: Vec<egui::Event>| {
                let _ = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(400.0, 300.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            set_browser_is_folder_pane(ui, folder_pane);
                            set_browser_loose_source(ui, true);
                            set_operation_entries(ui, KitId(1), 1, &[], false, true);
                            ui.data_mut(|data| {
                                data.insert_temp(
                                    browser_selection_owner_id().with("drawing"),
                                    (KitId(1), "pane".to_owned()),
                                )
                            });
                            if navigation {
                                begin_navigation_drops(ui, KitId(1));
                            }
                            row.set(
                                show_folder_tree_header(
                                    ui,
                                    "dest",
                                    "dest",
                                    text_dark(),
                                    test_opening(false, false),
                                    false,
                                    Some(Path::new("objects/dest")),
                                    |_| {},
                                )
                                .rect,
                            );
                            end_navigation_drops(ui);
                        });
                    },
                );
            };
            frame(Vec::new());
            egui::DragAndDrop::set_payload(
                &ctx,
                DraggedItems {
                    kit: KitId(1),
                    pane: "pane".into(),
                    items: vec![DraggedItem {
                        key: "k".into(),
                        path: r"objects\a.model".into(),
                        folder: false,
                    }],
                    tag: None,
                },
            );
            let at = row.get().center();
            frame(vec![egui::Event::PointerMoved(at)]);
            frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            // Another kit's tab or navigation leaves it for its owner.
            assert!(take_tree_drop(&ctx, KitId(2)).is_none());
            take_tree_drop(&ctx, KitId(1))
        };
        for (folder_pane, navigation) in [(true, false), (false, true)] {
            match drop_on_row(folder_pane, navigation) {
                Some(BrowserAction::DropItems {
                    keys, copy, folder, ..
                }) => {
                    assert_eq!(
                        (keys, copy, folder),
                        (vec!["k".to_owned()], false, PathBuf::from("objects/dest"))
                    );
                }
                _ => panic!("the folder row took no drop (folder tab: {folder_pane})"),
            }
        }
        assert!(
            drop_on_row(false, false).is_none(),
            "a tree elsewhere takes nothing"
        );
    }

    #[test]
    fn nested_folder_headers_keep_their_own_guides_enabled() {
        let ctx = egui::Context::default();
        let mut nested_guide_enabled = false;
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                begin_folder_chevron_collection(ui);
                show_folder_tree_header(ui, "outer", "outer", text_dark(), test_opening(true, true), false, None, |ui| {
                    nested_guide_enabled = ui.visuals().indent_has_left_vline;
                    show_folder_tree_header(ui, "inner", "inner", text_dark(), test_opening(true, true), false, None, |_| {});
                });
            });
        });

        assert!(nested_guide_enabled);
    }

    #[test]
    fn folder_guide_is_split_instead_of_painted_over() {
        let shapes = guide_segments_around_cutouts(
            10.0,
            0.0,
            40.0,
            &[egui::Rect::from_min_max(
                egui::pos2(5.0, 14.0),
                egui::pos2(15.0, 26.0),
            )],
            Stroke::new(1.0_f32, Color32::WHITE),
        );

        assert_eq!(shapes.len(), 2);
    }

    #[test]
    fn nested_chevron_center_matches_parent_icon_guide() {
        let ctx = egui::Context::default();
        let mut delta = f32::INFINITY;
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let parent_icon_center = ui.spacing().indent
                    + ui.spacing().item_spacing.x
                    + BROWSER_TREE_ICON_SIZE * 0.5;
                let nested_chevron_center = ui.spacing().indent
                    + ui.spacing().indent * 0.5
                    + browser_chevron_center_offset(ui);
                delta = nested_chevron_center - (parent_icon_center + BROWSER_GUIDE_ICON_OFFSET);
            });
        });

        assert!(delta.abs() < f32::EPSILON);
    }

    /// Expanding a folder lazily loads its tags and, when handed the Groups
    /// view's tree, rebuilds it from the lazily loaded entries. Handed the tree
    /// built from the full index, that cut Groups down to the folders the user
    /// had expanded (10 groups of halo2_mcc's 120). The browser now hands it
    /// over only when there is no full index; handed nothing, it is left alone.
    #[test]
    fn expanding_a_lazy_folder_leaves_a_full_index_group_tree_alone() {
        let root = crate::core::test_kits::unique_temp_dir("baboon-lazy-groups");
        std::fs::create_dir_all(root.join("empty_folder")).unwrap();
        let full_index = vec![TagEntry {
            key: "objects/characters/masterchief/masterchief.biped".to_owned(),
            display_path: "objects/characters/masterchief/masterchief.biped".to_owned(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: None,
            location: TagEntryLocation::LooseFile(
                root.join("objects/characters/masterchief/masterchief.biped"),
            ),
        }];
        let ancestors = vec!["empty_folder".to_owned()];

        let expand = |hand_over: bool| -> usize {
            let mut tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
            let mut entries = Vec::new();
            let mut group_tree = crate::core::source::build_group_tree(&full_index);
            assert_eq!(group_tree.children.len(), 1);
            let ctx = egui::Context::default();
            let mut requests = Vec::new();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_tree_lazy(
                        ui,
                        &tree,
                        &entries,
                        None,
                        "",
                        false,
                        false,
                        &mut requests,
                        // Reveal opens the folder, which loads it.
                        Some(Reveal {
                            key: "unused",
                            remaining: &ancestors,
                            folder: false,
                        }),
                        BrowserSort::default(),
                        true,
                        None,
                        None,
                        None,
                    );
                });
            });
            load_lazy_folders(
                &mut tree,
                &mut entries,
                hand_over.then_some(&mut group_tree),
                &root,
                &TagNameIndex::default(),
                &requests,
            );
            assert!(
                tree.children.iter().any(|node| node.entries_loaded),
                "the folder was expanded and loaded"
            );
            group_tree.children.len()
        };

        assert_eq!(
            expand(true),
            0,
            "handed over, it is rebuilt from the lazy entries (the bug's mechanism)"
        );
        assert_eq!(
            expand(false),
            1,
            "not handed over, the full-index tree keeps its groups"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// A folder tab draws the lazy tree too, so a subfolder's menu there offers
    /// "Open in new tab" as the indexed tree's does; the sidebar's does not.
    #[test]
    fn a_folder_tabs_lazy_tree_offers_its_subfolders_in_a_new_tab() {
        let root = crate::core::test_kits::unique_temp_dir("lazy-folder-new-tab");
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        for in_folder_pane in [true, false] {
            let tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
            let entries = Vec::new();
            let ctx = egui::Context::default();
            // Each frame hands back what it painted and where the first row sat.
            let frame = |events: Vec<egui::Event>| {
                let mut requests = Vec::new();
                let mut row = egui::Rect::NOTHING;
                let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        set_browser_is_folder_pane(ui, in_folder_pane);
                        row = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                        );
                        draw_tree_lazy(
                            ui, &tree, &entries, None, "", false, false, &mut requests, None,
                            BrowserSort::default(), true, None, None, None,
                        );
                    });
                });
                (output, row)
            };
            let (_, row) = frame(Vec::new());
            let pos = row.center();
            frame(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![button(true)]);
            frame(vec![button(false)]);
            let (output, _) = frame(Vec::new());
            let texts = painted_texts(&output);
            assert!(
                texts.iter().any(|text| text.trim() == "Copy Folder Path"),
                "the folder menu did not open: {texts:?}"
            );
            assert_eq!(
                texts.iter().any(|text| text.trim() == "Open in new tab"),
                in_folder_pane,
                "{texts:?}"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// A folder that fails to load is still reported when a later folder in
    /// the same batch loads fine.
    #[test]
    fn a_failed_folder_load_is_not_hidden_by_a_later_success() {
        let root = crate::core::test_kits::unique_temp_dir("lazy-folder-failure");
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::create_dir_all(root.join("zeta")).unwrap();
        let mut tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
        // Gone by the time it is expanded, so reading it fails.
        std::fs::remove_dir_all(root.join("alpha")).unwrap();
        let mut entries = Vec::new();
        let status = load_lazy_folders(
            &mut tree,
            &mut entries,
            None,
            &root,
            &TagNameIndex::default(),
            &[PathBuf::from("alpha"), PathBuf::from("zeta")],
        )
        .expect("a status");
        assert!(status.starts_with("Failed to load folder alpha"), "{status}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn disk_paths_display_with_the_host_separator() {
        let separator = std::path::MAIN_SEPARATOR;
        let expected = ["kit", "tags", "brute.model"].join(&separator.to_string());
        assert_eq!(native_display_path("kit/tags\\brute.model"), expected);
    }

    /// The Dump label counts what the click would collect.
    #[test]
    fn the_dump_count_matches_the_keys_a_click_collects() {
        let entries: Vec<TagEntry> = (0..4)
            .map(|index| TagEntry {
                key: format!("k{index}"),
                ..entry(TagEntryLocation::LooseFile(std::path::PathBuf::from("x")))
            })
            .collect();
        let node = TagTreeNode {
            entries: vec![0, 1, 9],
            children: vec![TagTreeNode { entries: vec![2, 3], ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(count_tag_keys(&node, &entries), collect_tag_keys(&node, &entries).len());
        assert_eq!(count_tag_keys(&node, &entries), 4, "an index past the list is not a tag");
    }

    /// A folder's sorted order is kept between frames, and a rename in
    /// place (same rows, new names) sorts it again rather than reusing it.
    #[test]
    fn a_kept_sort_order_follows_a_rename() {
        let named = |names: &[&str]| -> Vec<TagEntry> {
            names
                .iter()
                .map(|name| TagEntry {
                    key: (*name).to_owned(),
                    display_path: format!("objects\\{name}.model"),
                    group_tag: 0,
                    group_name: None,
                    location: TagEntryLocation::LooseFile(std::path::PathBuf::from(*name)),
                })
                .collect()
        };
        let ctx = egui::Context::default();
        let indices = vec![0, 1, 2];
        let order = |entries: &[TagEntry]| {
            let mut result = Vec::new();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                result = ordered_indices(ui, &indices, entries, BrowserSort::Name).into_owned();
            });
            result
        };
        let before = named(&["cobra", "alpha", "brute"]);
        assert_eq!(order(&before), [1, 2, 0]);
        assert_eq!(order(&before), [1, 2, 0], "the kept order");
        let renamed = named(&["cobra", "zulu", "brute"]);
        assert_eq!(order(&renamed), [2, 0, 1], "sorted again after the rename");
    }

    fn entry(location: TagEntryLocation) -> TagEntry {
        TagEntry {
            key: "test".to_owned(),
            display_path: "objects/example.model".to_owned(),
            group_tag: 0,
            group_name: None,
            location,
        }
    }

    /// The extract scan splits its folder path once, whatever it holds (WP04c-01). The
    /// folder context menu shows only counts, and it is redrawn on every frame it is open,
    /// so per-entry work in this scan is per-entry work per frame -- and the per-entry work
    /// used to include splitting the *same folder* again, plus a lowercased copy of each
    /// display path three times over.
    #[test]
    fn the_extract_scan_splits_its_folder_once() {
        let file = |path: &str, group_tag: u32| TagEntry {
            key: path.to_owned(),
            display_path: path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::LooseFile(std::path::PathBuf::from(format!(
                "/ek/tags/{path}"
            ))),
        };
        let bitmap = u32::from_be_bytes(*b"bitm");
        let mut entries: Vec<TagEntry> = (0..10)
            .map(|index| file(&format!("weapons\\b{index}.bitmap"), bitmap))
            .chain((0..20).map(|index| file(&format!("weapons\\w{index}.weapon"), 0)))
            .collect();
        // Outside the folder, and a container copy of one that is not.
        entries.push(file("characters\\other.bitmap", bitmap));
        entries.push(TagEntry {
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: r"tags\weapons\b0-bitm.ubulk".to_owned(),
            },
            ..file(r"weapons\b0.bitmap", bitmap)
        });

        let folder = std::path::Path::new("weapons");
        let before = crate::core::source::folder_splits();
        let (container, bitmaps, sounds, materials, hlsl) =
            collect_loaded_extractable_keys(&entries, folder, false);
        let splits = crate::core::source::folder_splits() - before;
        assert!(
            splits <= 1,
            "the scan split the folder path {splits} times for {} entries",
            entries.len()
        );
        assert_eq!(
            bitmaps.len(),
            11,
            "every bitmap in the folder -- the ten loose ones and the container copy -- \
             and none of the one outside it"
        );
        assert!(
            container.is_empty() && sounds.is_empty() && materials.is_empty() && hlsl.is_empty(),
            "nothing else was asked for"
        );

        // With container tags wanted, the same scan finds the container copy once --
        // proving the hoisted prefix still tests every entry.
        let (container, ..) = collect_loaded_extractable_keys(&entries, folder, true);
        assert_eq!(container.len(), 1, "the container copy of a folder bitmap");
    }

    #[test]
    fn browser_click_selects_without_opening_and_keeps_the_active_tag_distinct() {
        for pointer_button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
        for double_click in [false, true] {
        for ctrl in [false, true] {
            let ctx = egui::Context::default();
            let entry = entry(TagEntryLocation::LooseFile(PathBuf::from("example.model")));
            let mut selection = None;
            let mut row = egui::Rect::NOTHING;
            let mut frame = |events| {
                let mut action = None;
                let mut events: Vec<_> = events;
                events.insert(0, egui::Event::ModifiersChanged(if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE }));
                let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        set_browser_selected_tag(ui, selection.clone());
                        row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), ui.spacing().interact_size.y));
                        action = draw_entry(ui, &entry, Some("another-active-tag"), false, double_click, None, None, false, None);
                        selection = browser_selected_tag(ui);
                    });
                });
                (output, action, row, selection.clone())
            };
            let (_, _, row, _) = frame(Vec::new());
            let pos = row.center();
            frame(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos, button: pointer_button, pressed, modifiers: if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE },
            };
            frame(vec![button(true)]);
            let (output, action, _, selected) = frame(vec![button(false)]);
            assert_eq!(selected.as_deref(), Some(entry.key.as_str()));
            assert_eq!(matches!(action, Some(BrowserAction::Select(_))), !ctrl && !double_click && pointer_button == egui::PointerButton::Primary);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.stroke == ctx.global_style().visuals.selection.stroke
                    && rect.stroke_kind == egui::StrokeKind::Inside)));
            if double_click && pointer_button == egui::PointerButton::Primary {
                frame(vec![button(true)]);
                let (_, action, _, _) = frame(vec![button(false)]);
                assert_eq!(matches!(action, Some(BrowserAction::Select(_))), !ctrl, "modifier clicks only select");
            }
            // Selection survives leaving the row and the editor's active tag stays separate.
            let (_, action, _, selected) = frame(vec![egui::Event::PointerGone]);
            assert_eq!(selected.as_deref(), Some(entry.key.as_str()));
            assert!(action.is_none());
        }
        }
        }
    }

    #[test]
    fn browser_long_names_elide_inside_the_row_and_active_fill_is_half_opacity() {
        let ctx = egui::Context::default();
        let mut entry = entry(TagEntryLocation::LooseFile(PathBuf::from("long.model")));
        entry.display_path = format!("objects/{}.model", "long_tag_name_".repeat(20));
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(166.0, 200.0))),
            ..Default::default()
        }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.set_max_width(150.0);
                set_browser_selected_tag(ui, None);
                draw_entry(ui, &entry, Some(&entry.key), false, true, None, None, false, None);
            });
        });
        let text = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text.contains("long_tag_name") => Some(text),
            _ => None,
        }).expect("tag name was painted");
        assert!(text.galley.elided);
        assert!(text.galley.size().x <= 150.0 - 16.0 - 5.0 - 4.0);
        assert_eq!(text.galley.rows.len(), 1);
        let fill = ctx.global_style().visuals.selection.bg_fill.gamma_multiply(0.5);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == fill)));
    }

    #[test]
    fn loaded_extractables_include_direct_files_and_descendants_only() {
        let loose_entry = |path: &str, group_tag: u32| TagEntry {
            key: path.to_owned(),
            display_path: path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::LooseFile(tag_path::to_relative(path)),
        };
        let entries = vec![
            loose_entry("sound\\direct.sound", u32::from_be_bytes(*b"snd!")),
            loose_entry(
                "sound\\characters\\nested.sound",
                u32::from_be_bytes(*b"snd!"),
            ),
            loose_entry("sound\\direct.bitmap", u32::from_be_bytes(*b"bitm")),
            loose_entry("other\\unrelated.sound", u32::from_be_bytes(*b"snd!")),
        ];

        let (_, bitmaps, sounds, shaders, includes) =
            collect_loaded_extractable_keys(&entries, Path::new("sound"), false);

        assert_eq!(bitmaps, vec!["sound\\direct.bitmap"]);
        assert_eq!(
            sounds,
            vec!["sound\\direct.sound", "sound\\characters\\nested.sound"]
        );
        assert!(shaders.is_empty());
        assert!(includes.is_empty());
    }

    /// Only a hovered bitmap row asks for its preview thumbnail. Every bitmap
    /// row laid out used to, so expanding a folder read and decoded all of its
    /// bitmaps in the background, and repainted until they were done.
    #[test]
    fn only_a_hovered_bitmap_row_requests_its_thumbnail() {
        let entries: Vec<TagEntry> = (0..20)
            .map(|index| TagEntry {
                key: format!("file:bitmaps/b{index:02}.bitmap"),
                display_path: format!("b{index:02}.bitmap"),
                group_tag: u32::from_be_bytes(*b"bitm"),
                group_name: Some("bitmap".to_owned()),
                location: TagEntryLocation::LooseFile(PathBuf::from(format!("b{index:02}.bitmap"))),
            })
            .collect();
        let tree = crate::core::source::build_tree(&entries);
        let ctx = egui::Context::default();
        let requests_with_pointer_at = |pointer: Option<egui::Pos2>| {
            let mut requested = 0;
            // Twice: hover is decided from the previous frame's layout.
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(300.0, 900.0),
                    )),
                    events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..Default::default()
                };
                let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let requests = crate::app::browser::begin_bitmap_hovers(
                            ui,
                            std::sync::Arc::new(std::sync::Mutex::new(Default::default())),
                        );
                        draw_tree(
                            ui,
                            &tree,
                            &entries,
                            None,
                            "",
                            FolderOpening::Remembered(None),
                            false,
                            false,
                            false,
                            None,
                            BrowserSort::Natural,
                            false,
                            None,
                            false,
                            None,
                        );
                        requested = requests.lock().unwrap().len();
                    });
                });
            }
            requested
        };

        assert_eq!(requests_with_pointer_at(Some(egui::pos2(290.0, 890.0))), 0);
        assert_eq!(requests_with_pointer_at(Some(egui::pos2(60.0, 20.0))), 1);
    }

    /// A folder stays open when "Show prefixes" changes its label. Its open
    /// state was keyed on the label, which gains a `[folder]` prefix.
    #[test]
    fn a_folder_stays_open_when_prefixes_are_shown() {
        let ctx = egui::Context::default();
        let body_drawn = |label: &str, open_first: bool| {
            let mut drawn = false;
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if open_first {
                        let id = ui.make_persistent_id("objects");
                        let mut state =
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                id,
                                false,
                            );
                        state.set_open(true);
                        state.store(ui.ctx());
                    }
                    show_folder_tree_header(
                        ui,
                        "objects",
                        label,
                        text_dark(),
                        test_opening(false, false),
                        false,
                        None,
                        |_| {
                            drawn = true;
                        },
                    );
                });
            });
            drawn
        };

        assert!(body_drawn("objects", true), "opened");
        assert!(
            body_drawn("[folder] objects", false),
            "still open with the prefix shown"
        );
    }

    /// Draw one browser tree and report how much vertical space it left unused.
    fn unused_height_after_tree(is_container: bool, groups_mode: bool) -> f32 {
        let entries = vec![entry(TagEntryLocation::Container {
            container: 0,
            rel_path: "Tags/objects/example-hlmt.ubulk".to_owned(),
        })];
        let tree = crate::core::source::build_tree(&entries);
        let ctx = egui::Context::default();
        let mut left = 0.0;
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(300.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_tree(
                        ui,
                        &tree,
                        &entries,
                        None,
                        "",
                        FolderOpening::Remembered(None),
                        false,
                        false,
                        groups_mode,
                        None,
                        BrowserSort::Natural,
                        false,
                        None,
                        is_container,
                        None,
                    );
                    left = ui.available_size_before_wrap().y;
                });
            },
        );
        left
    }

    /// The container root has no tree node — a real node's `rel_path` is never
    /// empty — so the only way to author into it is a gesture on the browser's
    /// empty space. If that space stops being claimed, `folder_rel: None`
    /// becomes unreachable again and root-level New Tag / New Folder silently
    /// disappear, with nothing failing to say so.
    #[test]
    fn a_container_browser_claims_its_empty_space_so_the_root_is_reachable() {
        assert!(
            unused_height_after_tree(true, false) < 1.0,
            "a container tree must leave no unclaimed space below it"
        );
        // A loose folder has no container root to author into, and Groups mode
        // node paths are group labels rather than folders.
        assert!(unused_height_after_tree(false, false) > 100.0);
        assert!(unused_height_after_tree(true, true) > 100.0);
    }

    /// A tree the folder pane has already filtered is drawn with an empty
    /// query, so the query no longer opens its folders; `FolderOpening::AllOpen`
    /// does. Measured by height: an open folder lays out its tags.
    #[test]
    fn a_prefiltered_tree_opens_its_folders_when_asked() {
        let entries: Vec<TagEntry> = (0..6)
            .map(|index| TagEntry {
                key: format!("file:objects/weapons/rifle_{index}.weapon"),
                display_path: format!(r"objects\weapons\rifle_{index}.weapon"),
                group_tag: u32::from_be_bytes(*b"weap"),
                group_name: Some("weapon".to_owned()),
                location: TagEntryLocation::LooseFile(PathBuf::from(format!(
                    "objects/weapons/rifle_{index}.weapon"
                ))),
            })
            .collect();
        let tree = crate::core::source::build_tree(&entries);
        let height = |expand_folders: bool| {
            let ctx = egui::Context::default();
            let mut height = 0.0;
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let top = ui.cursor().top();
                    draw_tree(
                        ui,
                        &tree,
                        &entries,
                        None,
                        "",
                        if expand_folders { FolderOpening::AllOpen } else { FolderOpening::Remembered(None) },
                        false,
                        false,
                        false,
                        None,
                        BrowserSort::Natural,
                        false,
                        None,
                        false,
                        None,
                    );
                    height = ui.cursor().top() - top;
                });
            });
            height
        };
        let (closed, open) = (height(false), height(true));
        assert!(
            open > closed + 5.0 * 16.0,
            "expanded {open} vs collapsed {closed}: the folders did not open"
        );
    }

    /// The path popup waits for the pointer to rest, as egui's own tooltips
    /// do, then follows the pointer from row to row without waiting again,
    /// and a click hides it until the pointer moves.
    #[test]
    fn the_path_popup_waits_for_the_pointer_to_rest() {
        let ctx = egui::Context::default();
        let rows = std::cell::Cell::new([egui::Rect::NOTHING; 2]);
        let mut time = 0.0;
        let mut frame = |dt: f64, events: Vec<egui::Event>| -> Vec<String> {
            time += dt;
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(600.0, 400.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut rects = [egui::Rect::NOTHING; 2];
                        for (index, rect) in rects.iter_mut().enumerate() {
                            let (row, response) = ui.allocate_exact_size(
                                Vec2::new(240.0, 20.0),
                                Sense::click_and_drag(),
                            );
                            *rect = row;
                            hover_tooltip_beside_pointer(ui, &response, || format!("path/{index}"));
                        }
                        rows.set(rects);
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("path/") => {
                        Some(text.galley.text().to_owned())
                    }
                    _ => None,
                })
                .collect()
        };
        frame(0.0, Vec::new());
        let [first, second] = rows.get().map(|row| row.center());
        let delay = f64::from(egui::Style::default().interaction.tooltip_delay);
        // egui counts the pointer as moving only once it has a few positions
        // behind it, as a real mouse does: slide in from the empty space to
        // the right of the rows rather than jumping onto one.
        for x in [500.0, 430.0, 360.0, 290.0] {
            frame(
                0.01,
                vec![egui::Event::PointerMoved(egui::pos2(x, first.y))],
            );
        }
        assert!(
            frame(0.01, vec![egui::Event::PointerMoved(first)]).is_empty(),
            "the popup showed the moment the pointer arrived"
        );
        assert!(
            frame(delay * 0.5, Vec::new()).is_empty(),
            "the popup showed before the pointer had rested"
        );
        assert_eq!(frame(delay * 0.6, Vec::new()), ["path/0"]);
        assert_eq!(
            frame(0.01, vec![egui::Event::PointerMoved(second)]),
            ["path/1"],
            "moving to the next row while a popup is up should not wait again"
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: second,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(0.01, vec![button(true)]);
        assert!(
            frame(0.01, vec![button(false)]).is_empty(),
            "a click should hide the popup"
        );
        assert!(
            frame(delay * 2.0, Vec::new()).is_empty(),
            "resting after a click should not bring the popup back"
        );
    }

    /// Control for the regression test below: the same pointer script against
    /// a bare egui drag source, no Baboon code. Proves the synthetic events
    /// can start a drag at all, so the test below indicts `draw_entry` rather
    /// than the script.
    #[test]
    fn control_a_bare_drag_source_sets_its_payload() {
        let ctx = egui::Context::default();
        let mut source_rect = egui::Rect::NOTHING;
        let frame = |events: Vec<egui::Event>, source_rect: &mut egui::Rect| {
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(600.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(Vec2::new(240.0, 20.0), Sense::click_and_drag());
                        *source_rect = rect;
                        // The non-blocking tooltip the real rows use. Under
                        // egui 0.29 a raw `on_hover_text` here broke them: its
                        // tooltip owned the pointer's hit-test once shown, so
                        // the press never reached the row and no drag started.
                        hover_tooltip_beside_pointer(ui, &response, || "objects/example.bitmap".to_owned());
                        response.dnd_set_drag_payload(DraggedTagRef {
                            group_tag: 0,
                            input: String::new(),
                            rel_path: "control".to_owned(),
                            file_path: None,
                            kit: None,
                        });
                    });
                },
            );
        };
        frame(Vec::new(), &mut source_rect);
        let start = source_rect.center();
        frame(vec![egui::Event::PointerMoved(start)], &mut source_rect);
        frame(
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut source_rect,
        );
        frame(
            vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 40.0))],
            &mut source_rect,
        );
        frame(
            vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 80.0))],
            &mut source_rect,
        );
        assert!(
            egui::DragAndDrop::has_any_payload(&ctx),
            "even a bare egui drag source set no payload — the event script is wrong",
        );
    }

    /// Regression (user report: dragging textures into shader image fields
    /// stopped working): a browser row dragged onto a shader-style drop cell
    /// must deliver its `DraggedTagRef`. Drives the real drag source —
    /// `draw_entry` — with real pointer events, into the same
    /// TextEdit-then-hover-interact structure the shader bitmap cell uses.
    #[test]
    fn a_dragged_row_delivers_its_payload_to_a_reference_cell() {
        let bitm = TagEntry {
            key: "objects/example.bitmap".to_owned(),
            display_path: "objects/example.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(
                "C:/kit/tags/objects/example.bitmap",
            )),
        };
        let ctx = egui::Context::default();
        let mut row_rect = egui::Rect::NOTHING;
        let mut target_rect = egui::Rect::NOTHING;
        let mut hover_seen = false;
        let mut dropped: Option<String> = None;

        let frame = |events: Vec<egui::Event>,
                     row_rect: &mut egui::Rect,
                     target_rect: &mut egui::Rect,
                     hover_seen: &mut bool,
                     dropped: &mut Option<String>| {
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(600.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let row_top = ui.cursor().min;
                        draw_entry(ui, &bitm, None, false, false, None, None, true, None);
                        *row_rect = egui::Rect::from_min_size(
                            row_top,
                            Vec2::new(240.0, ui.spacing().interact_size.y),
                        );
                        ui.add_space(120.0);
                        // The shader bitmap cell's structure: a TextEdit in the
                        // cell rect, then a hover interact over the same rect
                        // asking for the payload.
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(220.0, 22.0), Sense::hover());
                        *target_rect = rect;
                        let mut text = String::new();
                        ui.put(
                            rect,
                            crate::app::ui_kit::singleline_text_edit(&mut text)
                                .hint_text(placeholder_text("(no reference)")),
                        );
                        let drop =
                            ui.interact(rect, ui.make_persistent_id("test_drop"), Sense::hover());
                        if drop.dnd_hover_payload::<DraggedTagRef>().is_some() {
                            *hover_seen = true;
                        }
                        if let Some(payload) = drop.dnd_release_payload::<DraggedTagRef>() {
                            *dropped = Some(payload.rel_path.clone());
                        }
                    });
                },
            );
        };

        // Lay out once to learn the rects, then press on the row, drag past
        // egui's drag threshold, cross onto the cell, and release there.
        frame(
            Vec::new(),
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );
        let start = row_rect.center();
        let end = target_rect.center();
        frame(
            vec![egui::Event::PointerMoved(start)],
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );
        frame(
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );
        frame(
            vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 40.0))],
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );
        frame(
            vec![egui::Event::PointerMoved(end)],
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );
        assert!(
            egui::DragAndDrop::has_any_payload(&ctx),
            "the row never set a drag payload — the drag itself is not starting",
        );
        frame(
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut row_rect,
            &mut target_rect,
            &mut hover_seen,
            &mut dropped,
        );

        assert!(
            hover_seen,
            "the drop cell never saw the drag payload while hovered",
        );
        assert_eq!(
            dropped.as_deref(),
            Some(entry_rel_path(&bitm).as_str()),
            "releasing over the cell must deliver the dragged bitmap's path",
        );
    }

    /// The value a drop writes must be one the edit applier accepts. The
    /// shader bitmap cell appends `.bitmap` to the payload's rel_path, and
    /// structural cells use the payload's `GROUP:path` input form — the bare
    /// rel_path is refused ("expected <path>.<group> or GROUP:<path>"), which
    /// is exactly the error users hit dropping a bitmap onto base_map.
    #[test]
    fn drop_payload_forms_survive_the_reference_parser() {
        use crate::app::editor::parse_tag_reference;
        let bitm = TagEntry {
            key: "objects/example.bitmap".to_owned(),
            display_path: "objects/example.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(
                "C:/kit/tags/objects/example.bitmap",
            )),
        };
        let expected = Some((u32::from_be_bytes(*b"bitm"), "objects\\example".to_owned()));

        let bare = entry_rel_path(&bitm);
        assert!(
            parse_tag_reference(&bare).is_err(),
            "a bare rel_path is not a valid reference, so no drop site may push it",
        );
        let suffixed = format!("{bare}.bitmap");
        assert_eq!(
            parse_tag_reference(&suffixed)
                .expect("suffixed form parses")
                .group_tag_and_name,
            expected,
            "the shader bitmap cell's dropped value",
        );
        assert_eq!(
            parse_tag_reference(&entry_reference_input(&bitm))
                .expect("GROUP:path form parses")
                .group_tag_and_name,
            expected,
            "the structural cell's dropped value",
        );
    }

    #[test]
    fn duplicate_menu_is_limited_to_writable_on_disk_entries() {
        assert!(supports_duplicate_menu(&entry(
            TagEntryLocation::LooseFile(PathBuf::from("objects/example.model"))
        )));
        assert!(supports_duplicate_menu(&entry(
            TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/objects/example-hlmt.ubulk".to_owned(),
            }
        )));
        assert!(!supports_duplicate_menu(&entry(
            TagEntryLocation::Monolithic {
                name: "objects/example".to_owned(),
                group_tag: 0,
            }
        )));
        assert!(!supports_duplicate_menu(&entry(
            TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/template-hlmt.uasset".to_owned(),
                },
                package: "/Game/Tags/example-hlmt".to_owned(),
                group_tag: 0,
            }
        )));
    }

    #[test]
    fn delete_menu_is_offered_for_loose_tags_and_recorded_container_copies_only() {
        let recorded =
            HashSet::from(["ublock:pakchunk240-WinGDK:Tags/copy-biped.ubulk".to_owned()]);
        let copy = TagEntry {
            key: "ublock:pakchunk240-WinGDK:Tags/copy-biped.ubulk".to_owned(),
            ..entry(TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/copy-biped.ubulk".to_owned(),
            })
        };
        let shipped = entry(TagEntryLocation::Container {
            container: 0,
            rel_path: "Tags/shipped-biped.ubulk".to_owned(),
        });

        assert!(supports_delete_menu(
            &entry(TagEntryLocation::LooseFile(PathBuf::from(
                "objects/example.model"
            ))),
            Some(&recorded)
        ));
        assert!(supports_delete_menu(&copy, Some(&recorded)));
        // A tag the game shipped is byte-for-byte as legitimate as a copy, so
        // the ledger is the only thing that may enable this.
        assert!(!supports_delete_menu(&shipped, Some(&recorded)));
        assert!(!supports_delete_menu(&copy, None));
        assert!(!supports_delete_menu(
            &entry(TagEntryLocation::Monolithic {
                name: "objects/example".to_owned(),
                group_tag: 0,
            }),
            Some(&recorded)
        ));
        assert!(!supports_delete_menu(
            &entry(TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/template-hlmt.uasset".to_owned(),
                },
                package: "/Game/Tags/example-hlmt".to_owned(),
                group_tag: 0,
            }),
            Some(&recorded)
        ));
    }

    #[test]
    fn delete_context_button_uses_the_garbage_icon() {
        assert_eq!(context_menu_icon("Delete"), Some(ButtonIcon::Garbage));
        assert_eq!(context_menu_icon("Edit Shortcut..."), Some(ButtonIcon::Edit));
        assert_eq!(context_menu_icon("Remove Shortcut"), Some(ButtonIcon::Garbage));
    }

    #[test]
    fn duplicate_context_button_uses_duplicate_asset_icon() {
        assert_eq!(context_menu_icon("Duplicate"), Some(ButtonIcon::Duplicate));
    }

    #[test]
    fn reimport_context_button_uses_import_icon() {
        assert_eq!(context_menu_icon("Reimport"), Some(ButtonIcon::Import));
    }

    #[test]
    fn folder_context_commands_have_matching_icons() {
        assert_eq!(context_menu_icon("Rename"), Some(ButtonIcon::Rename));
        assert_eq!(context_menu_icon("Copy To"), Some(ButtonIcon::Copy));
        assert_eq!(context_menu_icon("Move to..."), Some(ButtonIcon::Move));
        assert_eq!(context_menu_icon("Copy to..."), Some(ButtonIcon::Copy));
        assert_eq!(
            context_menu_icon("Copy Folder Path"),
            Some(ButtonIcon::CopyPath)
        );
        assert_eq!(
            context_menu_icon("Import tags here..."),
            Some(ButtonIcon::Import)
        );
        assert_eq!(context_menu_icon("Port tags here..."), Some(ButtonIcon::Port));
        assert_eq!(context_menu_icon("Port to Another Kit..."), Some(ButtonIcon::Port));
        assert_eq!(
            context_menu_icon("New folder here..."),
            Some(ButtonIcon::FolderClosed)
        );
        assert_eq!(
            context_menu_icon("Dump folder to JSON... (12)"),
            Some(ButtonIcon::Json)
        );
        assert_eq!(
            context_menu_icon("Extract loaded HLSL includes... (3)"),
            Some(ButtonIcon::Export)
        );
    }

    #[test]
    fn reimport_menu_matches_the_reference_field_tag_types() {
        let loose = TagEntryLocation::LooseFile(PathBuf::from(
            "objects/characters/example/example.render_model",
        ));
        for group_name in [
            "render_model",
            "collision_model",
            "physics_model",
            "model_animation_graph",
        ] {
            let candidate = TagEntry {
                group_name: Some(group_name.to_owned()),
                ..entry(loose.clone())
            };
            assert!(supports_tag_reimport(&candidate), "{group_name}");
        }

        let bitmap = TagEntry {
            group_name: Some("bitmap".to_owned()),
            ..entry(loose)
        };
        assert!(!supports_tag_reimport(&bitmap));
    }

    /// The count that decides whether a folder offers the cache import at all.
    ///
    /// Recursive, and monolithic-only: a workspace can hold a mix after a
    /// browser rebuild, and offering "import 40 tags" on a folder holding 3
    /// cache tags and 37 loose ones would promise a run that converts 3.
    #[test]
    fn a_folder_counts_only_the_cache_tags_beneath_it() {
        let entries = vec![
            entry(TagEntryLocation::Monolithic {
                name: r"objects\weapons\rifle\assault_rifle".to_owned(),
                group_tag: u32::from_be_bytes(*b"weap"),
            }),
            entry(TagEntryLocation::Monolithic {
                name: r"objects\weapons\rifle\scope\scope".to_owned(),
                group_tag: u32::from_be_bytes(*b"weap"),
            }),
            entry(TagEntryLocation::LooseFile(PathBuf::from(
                "D:/HREK/tags/objects/weapons/rifle/assault_rifle.weapon",
            ))),
        ];
        let node = |rel: &str, entries: Vec<usize>| crate::core::source::TagTreeNode {
            label: rel.rsplit('/').next().unwrap_or(rel).to_owned(),
            rel_path: PathBuf::from(rel),
            children: Vec::new(),
            children_loaded: true,
            entries,
            entries_loaded: true,
            pending: false,
        };
        let mut tree = node("objects/weapons/rifle", vec![0, 2]);
        assert_eq!(
            count_cache_tags(&tree, &entries),
            1,
            "the loose tag was counted"
        );
        tree.children
            .push(node("objects/weapons/rifle/scope", vec![1]));
        assert_eq!(
            count_cache_tags(&tree, &entries),
            2,
            "a subfolder's tags were not counted"
        );
    }

    /// A search draws a pruned node holding only the matching tags. The menu's
    /// counts and the dumped keys come from every tag under the folder's path
    /// instead, the scope Extract and the cache import act on, so one menu
    /// cannot offer "(1)" for an import that opens for two.
    #[test]
    fn a_searched_folders_menu_counts_the_whole_folder_not_the_matches() {
        let cache = |name: &str| TagEntry {
            key: name.to_owned(),
            display_path: format!("{name}.weapon"),
            ..entry(TagEntryLocation::Monolithic {
                name: name.to_owned(),
                group_tag: u32::from_be_bytes(*b"weap"),
            })
        };
        let catalog = vec![
            cache(r"objects\weapons\rifle\assault_rifle"),
            cache(r"objects\weapons\rifle\scope\scope"),
            cache(r"objects\weapons\pistol\magnum"),
        ];
        // What a search for "assault" draws: the rifle folder with one match.
        let pruned = crate::core::source::TagTreeNode {
            label: "rifle".to_owned(),
            // Built from the file system path, as a tree node's is.
            rel_path: PathBuf::from("objects/weapons/rifle"),
            children: Vec::new(),
            children_loaded: true,
            entries: vec![0],
            entries_loaded: true,
            pending: false,
        };
        let scope = FolderMenuScope::new(&pruned, &catalog, Some(&catalog), false);
        assert_eq!(scope.tag_count(), 2, "the dump counted only the matches");
        assert_eq!(
            scope.tag_keys(),
            vec![
                r"objects\weapons\rifle\assault_rifle".to_owned(),
                r"objects\weapons\rifle\scope\scope".to_owned(),
            ]
        );
        let prefix = folder_display_path(&pruned);
        let dialog = catalog
            .iter()
            .filter(|entry| crate::app::import::conversion::cache_entry_is_under(entry, &prefix))
            .count();
        assert_eq!(scope.cache_tag_count(), dialog, "the import label is not the dialog's count");
        assert_eq!(dialog, 2);
        // Groups mode keeps the node: its path is a type label, not a folder.
        let grouped = FolderMenuScope::new(&pruned, &catalog, Some(&catalog), true);
        assert_eq!(grouped.tag_count(), 1);
    }

    /// The tail chosen from segment widths is the one laying out every
    /// candidate in turn would choose, even where joining changes the width
    /// (here a separator is wider beside some segments than alone).
    #[test]
    fn the_shown_path_tail_is_the_first_that_truly_fits() {
        let segments = ["objects", "characters", "elite"];
        // Widths per character, with a joined string a little wider than
        // its parts, as kerning can make it.
        let measure = |text: &str| text.chars().count() as f32 + if text.len() > 12 { 0.5 } else { 0.0 };
        let by_layout = |room: f32| {
            (0..segments.len())
                .map(|skip| {
                    let rest = segments[skip..].join("\\");
                    if skip == 0 { format!("{rest}\\") } else { format!("…\\{rest}\\") }
                })
                .chain(std::iter::once("…\\".to_owned()))
                .find(|text| measure(text) <= room)
        };
        for room in 0..40 {
            let room = room as f32;
            assert_eq!(shown_path_suffix(&segments, room, measure), by_layout(room), "room {room}");
        }
    }

    #[test]
    fn sound_tags_are_extractable_and_collected_recursively() {
        let sound = |key: &str| TagEntry {
            key: key.to_owned(),
            display_path: format!("{key}.sound"),
            group_tag: u32::from_be_bytes(*b"snd!"),
            group_name: Some("sound".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(format!(
                "C:/kit/tags/{key}.sound"
            ))),
        };
        let entries = vec![
            sound("sound/a"),
            entry(TagEntryLocation::LooseFile(PathBuf::from(
                "C:/kit/tags/objects/not_sound.model",
            ))),
            sound("sound/sub/b"),
        ];
        let node = |rel: &str, indices: Vec<usize>| crate::core::source::TagTreeNode {
            label: rel.rsplit('/').next().unwrap_or(rel).to_owned(),
            rel_path: PathBuf::from(rel),
            children: Vec::new(),
            children_loaded: true,
            entries: indices,
            entries_loaded: true,
            pending: false,
        };
        let mut root = node("sound", vec![0, 1]);
        root.children.push(node("sound/sub", vec![2]));

        assert!(supports_tag_extract_menu(
            &crate::app::browser::unnamed_entry_of(*b"snd!"),
            None,
        ));
        assert_eq!(
            collect_sound_keys(&root, &entries),
            vec!["sound/a".to_owned(), "sound/sub/b".to_owned()]
        );
    }

    #[test]
    fn sound_menu_distinguishes_dialogue_from_shared_sfx_paths() {
        assert!(sound_may_have_languages(r"sound\dialog\combat\brute.sound"));
        assert!(!sound_may_have_languages(r"sound\visual_fx\explosion.sound"));
    }

    #[test]
    fn folder_bitmap_collector_finds_nested_bitmap_entries() {
        let entries = vec![
            TagEntry {
                key: "bitmap".into(),
                display_path: "objects/test/diffuse.bitmap".into(),
                group_tag: u32::from_be_bytes(*b"bitm"),
                group_name: Some("bitmap".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("diffuse.bitmap")),
            },
            TagEntry {
                key: "model".into(),
                display_path: "objects/test/object.model".into(),
                group_tag: u32::from_be_bytes(*b"hlmt"),
                group_name: Some("model".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("object.model")),
            },
        ];
        let node = TagTreeNode {
            label: "objects".into(),
            rel_path: PathBuf::from("objects"),
            entries: vec![],
            children: vec![TagTreeNode {
                label: "test".into(),
                rel_path: PathBuf::from("objects/test"),
                entries: vec![0, 1],
                children: vec![],
                children_loaded: true,
                entries_loaded: true,
                ..Default::default()
            }],
            children_loaded: true,
            entries_loaded: true,
            ..Default::default()
        };

        assert_eq!(collect_bitmap_keys(&node, &entries), vec!["bitmap"]);
    }

    #[test]
    fn folder_json_path_preserves_tag_extension_under_source_tree() {
        // Display paths are tag paths, separated by `\` on every host.
        let entry = TagEntry {
            key: "model".into(),
            display_path: "objects\\test\\spartans.model".into(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("spartans.model")),
        };

        assert_eq!(
            tag_json_relative_path(&entry),
            ["objects", "test", "spartans.model.json"].iter().collect::<PathBuf>()
        );
    }

    #[test]
    fn a_tags_output_folder_nests_by_its_tag_path_on_every_host() {
        let entry = TagEntry {
            key: "x".into(),
            display_path: "objects\\test\\x.bitmap".into(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("x.bitmap")),
        };
        assert_eq!(
            crate::app::browser::tag_display_parent(&entry),
            ["objects", "test"].iter().collect::<PathBuf>()
        );
        let top = TagEntry { display_path: "x.bitmap".into(), ..entry };
        assert_eq!(crate::app::browser::tag_display_parent(&top), PathBuf::new());
    }

    // The browser tree lays out only the rows it can show.
    //
    // Tag rows below or above the clip rect are reserved as one block of space,
    // and a folder that was wholly off screen is reserved at the height it had
    // when last drawn. Neither may move a row: every test here compares what the
    // viewport shows against the same frames drawn with skipping turned off,
    // which lays out every row as the tree always did.

    /// 40 top folders × 10 subfolders × 150 tags: 60,000 tags, 440 folders.
    fn synthetic_entries() -> Vec<TagEntry> {
        let mut entries = Vec::new();
        for top in 0..40 {
            for sub in 0..10 {
                for tag in 0..150 {
                    let path = format!("folder_{top:02}/sub_{sub:02}/tag_{tag:03}.biped");
                    entries.push(TagEntry {
                        key: format!("file:{path}"),
                        display_path: format!(r"folder_{top:02}\sub_{sub:02}\tag_{tag:03}.biped"),
                        group_tag: u32::from_be_bytes(*b"bipd"),
                        group_name: Some("biped".to_owned()),
                        location: TagEntryLocation::LooseFile(path.into()),
                    });
                }
            }
        }
        entries
    }

    struct Frame {
        /// The rows the viewport shows, as (label or key, top).
        visible: Vec<(String, f32)>,
        /// Every row laid out, visible or not.
        laid_out: usize,
        content_height: f32,
        /// The tops of the rows filled as the current tag or folder.
        current_rows: Vec<f32>,
    }

    /// One browser, drawn frame by frame, with skipping on or off.
    struct Browser {
        ctx: egui::Context,
        tree: TagTree,
        entries: Vec<TagEntry>,
        /// A loose folder drawn through the lazy tree, which loads each folder's
        /// tags the first time it opens. `None` draws `tree` from `entries`.
        lazy_root: Option<std::path::PathBuf>,
        skips: bool,
        time: f64,
        /// Where the previous frame put each row, for aiming a click.
        last: Vec<(String, f32)>,
        content_height: f32,
        /// The offset the last frame was drawn at. A frame given no offset
        /// holds it, rather than leaving the scroll area free to move while a
        /// click is aimed at where a row was.
        offset: f32,
        /// The current tag or folder, as the panel names it.
        selected: Option<String>,
        free_scroll: bool,
    }

    impl Browser {
        fn new(skips: bool) -> Self {
            let entries = synthetic_entries();
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
            Self {
                ctx,
                tree: crate::core::source::build_tree(&entries),
                entries,
                lazy_root: None,
                skips,
                time: 0.0,
                last: Vec::new(),
                content_height: 0.0,
                offset: 0.0,
                selected: None,
                free_scroll: false,
            }
        }

        fn frame(
            &mut self,
            offset: Option<f32>,
            filter: &str,
            events: Vec<egui::Event>,
            reveal: Option<Reveal<'_>>,
        ) -> Frame {
            self.time += 1.0 / 60.0;
            // A reveal scrolls the area itself, so its frames are left free.
            let offset = match (offset, reveal) {
                (Some(offset), _) => Some(self.resolve(offset)),
                (None, None) if !self.free_scroll => Some(self.offset),
                (None, None) => None,
                (None, Some(_)) => None,
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 800.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            TREE_SKIPS_ROWS.with(|skips| skips.set(self.skips));
            TREE_ROWS_LAID_OUT.with(|count| count.set(0));
            TREE_ROW_TOPS.with(|tops| tops.borrow_mut().clear());
            let mut viewport = egui::Rect::NOTHING;
            let mut content_height = 0.0;
            let mut shown_offset = 0.0;
            let (tree, entries, lazy_root) = (&mut self.tree, &mut self.entries, &self.lazy_root);
            let selected = self.selected.as_deref();
            let names = crate::core::format::TagNameIndex::default();
            let mut load_requests = Vec::new();
            let output = crate::app::run_ui_test(&self.ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut area = crate::app::ScrollArea::vertical();
                    if let Some(offset) = offset {
                        area = area.vertical_scroll_offset(offset);
                    }
                    let output = area.show(ui, |ui| {
                        if lazy_root.is_some() {
                            draw_tree_lazy(
                                ui,
                                tree,
                                entries,
                                selected,
                                filter,
                                false,
                                false,
                                &mut load_requests,
                                reveal,
                                BrowserSort::Natural,
                                true,
                                None,
                                None,
                                None,
                            );
                            return;
                        }
                        draw_tree(
                            ui,
                            tree,
                            entries,
                            selected,
                            filter,
                            FolderOpening::AllOpen,
                            false,
                            false,
                            false,
                            reveal,
                            BrowserSort::Natural,
                            true,
                            None,
                            false,
                            None,
                        );
                    });
                    viewport = output.inner_rect;
                    shown_offset = output.state.clamped_offset().y;
                    content_height = output.content_size.y;
                });
            });
            // What the frame asked to load, loaded once it has drawn, as the
            // browser's command does.
            if let Some(root) = lazy_root {
                super::load_lazy_folders(tree, entries, None, root, &names, &load_requests);
            }
            TREE_SKIPS_ROWS.with(|skips| skips.set(true));
            let tops = TREE_ROW_TOPS.with(|tops| std::mem::take(&mut *tops.borrow_mut()));
            let row_height = self.ctx.global_style().spacing.interact_size.y;
            let visible = tops
                .iter()
                .filter(|(_, top)| top + row_height > viewport.top() && *top < viewport.bottom())
                .cloned()
                .collect();
            self.last = tops;
            self.content_height = content_height;
            self.offset = offset.unwrap_or(shown_offset);
            let current_fill = self.ctx.global_style().visuals.selection.bg_fill.gamma_multiply(0.5);
            let current_rows = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect) if rect.fill == current_fill => Some(rect.rect.top()),
                    _ => None,
                })
                .collect();
            Frame {
                visible,
                laid_out: TREE_ROWS_LAID_OUT.with(|count| count.get()),
                content_height,
                current_rows,
            }
        }

        /// The lazy tree over `root`, every folder closed and unloaded.
        fn lazy(root: &std::path::Path, skips: bool) -> Self {
            let mut browser = Self::new(skips);
            browser.entries.clear();
            browser.tree = crate::core::source::build_folder_directory_tree(root).unwrap();
            browser.lazy_root = Some(root.to_path_buf());
            browser
        }

        fn scrolled(&mut self, offset: f32) -> Frame {
            self.frame(Some(offset), "", Vec::new(), None)
        }

        /// `END` resolved against the last frame's content height.
        fn resolve(&self, offset: f32) -> f32 {
            if offset == END {
                (self.content_height - 790.0).max(0.0)
            } else {
                offset
            }
        }

        /// Press and release on the first row labelled `label`. Returns the
        /// release frame, the one the click lands on.
        fn click_row(&mut self, label: &str) -> Frame {
            let (_, top) = self
                .last
                .iter()
                .find(|(name, _)| name == label)
                .cloned()
                .unwrap_or_else(|| panic!("no `{label}` row was laid out"));
            let pos = egui::pos2(120.0, top + 6.0);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(
                None,
                "",
                vec![egui::Event::PointerMoved(pos), button(true)],
                None,
            );
            self.frame(None, "", vec![button(false)], None)
        }
    }

    fn assert_same_view(skipping: &Frame, full: &Frame, context: &str) {
        assert!(
            !full.visible.is_empty(),
            "{context}: the viewport showed nothing"
        );
        assert_eq!(
            skipping.content_height, full.content_height,
            "{context}: skipping changed the tree's total height"
        );
        assert_eq!(
            skipping.visible, full.visible,
            "{context}: skipping moved or dropped a visible row"
        );
    }

    /// `END` is the last screenful, whatever the content height is.
    const END: f32 = f32::MAX;
    const OFFSETS: [f32; 6] = [0.0, 1234.5, 90_000.0, 250_000.0, 500_000.0, END];

    #[test]
    fn skipping_rows_shows_what_laying_out_every_row_shows() {
        let mut skipping = Browser::new(true);
        let mut full = Browser::new(false);
        for offset in OFFSETS.into_iter().chain(OFFSETS.into_iter().rev()) {
            // Twice: the first frame at an offset may still lay out folders it
            // has no height for; the second must use them.
            for pass in 0..2 {
                let context = format!("offset {offset}, frame {pass}");
                assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
            }
        }
    }

    /// 60,440 rows, of which about 40 fit in the viewport. Laid out, every one
    /// cost 18 ms a frame in a release build.
    #[test]
    fn an_expanded_tree_lays_out_only_the_rows_it_shows() {
        let mut browser = Browser::new(true);
        for offset in OFFSETS {
            browser.scrolled(offset);
            let start = Instant::now();
            let frame = browser.scrolled(offset);
            let elapsed = start.elapsed();
            eprintln!(
                "offset {offset}: {} rows laid out, {} visible, in {elapsed:?}",
                frame.laid_out,
                frame.visible.len()
            );
            assert!(
                frame.laid_out <= frame.visible.len() + 16,
                "offset {offset}: laid out {} rows to show {}",
                frame.laid_out,
                frame.visible.len()
            );
        }
    }

    /// A new query changes every folder's height, so a height cached under the
    /// old one must not be reused.
    #[test]
    fn a_new_filter_does_not_reuse_heights_from_the_old_one() {
        let mut skipping = Browser::new(true);
        let mut full = Browser::new(false);
        for offset in OFFSETS {
            skipping.scrolled(offset);
        }
        for offset in [0.0, 5_000.0, END] {
            for pass in 0..2 {
                let context = format!("filtered, offset {offset}, frame {pass}");
                assert_same_view(
                    &skipping.frame(Some(offset), "tag_01", Vec::new(), None),
                    &full.frame(Some(offset), "tag_01", Vec::new(), None),
                    &context,
                );
            }
        }
    }

    /// A folder collapsed and then scrolled away mid-animation: the heights its
    /// ancestors had while it shrank are not the heights they end with, so none
    /// of them may be cached.
    #[test]
    fn a_folder_scrolled_away_mid_animation_is_measured_again() {
        let mut skipping = Browser::new(true);
        let mut full = Browser::new(false);
        for browser in [&mut skipping, &mut full] {
            browser.scrolled(0.0);
            browser.click_row("sub_00");
            // One frame into the close animation, then scroll far past it.
            browser.frame(None, "", Vec::new(), None);
            browser.scrolled(200_000.0);
            // Let the animation finish while the folder is off screen.
            browser.time += 1.0;
        }
        for offset in [200_000.0, 0.0, 200_000.0, END] {
            assert_same_view(
                &skipping.scrolled(offset),
                &full.scrolled(offset),
                &format!("after the collapse, offset {offset}"),
            );
        }
    }

    /// Clicking a tag must not end the tree's draw early. When the rows after
    /// the clicked one went undrawn for that frame, the content came up short,
    /// the scroll area clamped its offset to fit, and the browser jumped until
    /// the clicked row sat at the bottom of the viewport.
    #[test]
    fn clicking_a_tag_draws_the_rest_of_the_tree() {
        for skips in [true, false] {
            let mut browser = Browser::new(skips);
            browser.scrolled(90_000.0);
            let before = browser.scrolled(90_000.0);
            let (label, _) = before.visible[before.visible.len() / 2].clone();
            assert!(label.starts_with("file:"), "aimed at `{label}`, not a tag");
            let clicked = browser.click_row(&label);
            let context = format!("skips {skips}, clicking `{label}`");
            assert_eq!(
                clicked.content_height, before.content_height,
                "{context}: the tree came up short on the click frame"
            );
            assert_eq!(clicked.visible, before.visible, "{context}: rows moved");
        }
    }

    /// Revealing a tag scrolls to it even when its row lies in a run that was
    /// reserved rather than laid out.
    #[test]
    fn revealing_a_skipped_tag_scrolls_it_into_view() {
        let mut browser = Browser::new(true);
        browser.scrolled(0.0);
        let key = "file:folder_30/sub_05/tag_100.biped";
        let ancestors = vec!["folder_30".to_owned(), "sub_05".to_owned()];
        let reveal = Reveal {
            key,
            remaining: &ancestors,
            folder: false,
        };
        let mut shown = false;
        for _ in 0..4 {
            let frame = browser.frame(None, "", Vec::new(), Some(reveal));
            shown = frame.visible.iter().any(|(name, _)| name == key);
        }
        assert!(shown, "the revealed tag never came into view");
    }

    /// The row of the current tag, or of the folder a folder tab shows, is
    /// filled as selected; with no tab open, no row is.
    #[test]
    fn the_current_tag_or_folder_is_highlighted() {
        let mut browser = Browser::new(true);
        let mut current = |selected: Option<String>, row: &str| {
            browser.selected = selected;
            let frame = browser.scrolled(0.0);
            let top = browser.last.iter().find(|(name, _)| name == row).map(|(_, top)| *top);
            (frame.current_rows, top)
        };
        let tag = "file:folder_00/sub_00/tag_003.biped";
        let (rows, top) = current(Some(tag.to_owned()), tag);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!((rows[0] - top.unwrap()).abs() < 2.0, "{rows:?} is not the tag's row at {top:?}");

        let folder = folder_pane_key(std::path::Path::new("folder_00/sub_00"));
        let (rows, top) = current(Some(folder), "sub_00");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!((rows[0] - top.unwrap()).abs() < 2.0, "{rows:?} is not the folder's row at {top:?}");

        let (rows, _) = current(None, tag);
        assert!(rows.is_empty(), "a row is highlighted with no tab open: {rows:?}");
    }

    /// A folder tab's reveal opens the folders above it and scrolls its row
    /// into view.
    #[test]
    fn revealing_a_folder_brings_its_row_into_view() {
        let mut browser = Browser::new(true);
        browser.scrolled(0.0);
        set_reveal_align(&browser.ctx, Some(egui::Align::Center));
        let ancestors = vec!["folder_30".to_owned()];
        let reveal = Reveal {
            key: "sub_05",
            remaining: &ancestors,
            folder: true,
        };
        let mut shown = false;
        for _ in 0..4 {
            let frame = browser.frame(None, "", Vec::new(), Some(reveal));
            // Folder rows are named by label alone; the first tag under it
            // says which `sub_05` came into view.
            shown = frame.visible.iter().any(|(name, _)| name == "file:folder_30/sub_05/tag_000.biped");
        }
        assert!(shown, "the revealed folder never came into view");
    }

    /// The reveal that follows the current tab scrolls no further than it
    /// must, so a click on a row already in view leaves the tree where it is;
    /// an explicit "Reveal in browser" centres its row.
    #[test]
    fn following_the_current_tab_leaves_a_row_in_view_where_it_is() {
        let key = "file:folder_00/sub_00/tag_020.biped";
        let ancestors = vec!["folder_00".to_owned(), "sub_00".to_owned()];
        let reveal = Reveal {
            key,
            remaining: &ancestors,
            folder: false,
        };
        let offset_after = |align| {
            let mut browser = Browser::new(true);
            let frame = browser.scrolled(0.0);
            assert!(frame.visible.iter().any(|(name, _)| name == key), "{key} starts in view");
            set_reveal_align(&browser.ctx, align);
            for _ in 0..4 {
                browser.frame(None, "", Vec::new(), Some(reveal));
            }
            browser.offset
        };
        assert_eq!(offset_after(None), 0.0, "following the tab moved a row that was in view");
        assert!(offset_after(Some(egui::Align::Center)) > 0.0, "an explicit reveal centres its row");
    }

    /// Revealing a tag in a folder the user collapsed, while that folder is off
    /// screen: the reveal opens it, so it must be drawn, not reserved at the
    /// height it had closed.
    #[test]
    fn revealing_into_a_collapsed_off_screen_folder_opens_it() {
        let mut browser = Browser::new(true);
        browser.scrolled(0.0);
        let offset = browser
            .last
            .iter()
            .find(|(name, _)| name == "folder_30")
            .map(|(_, top)| *top)
            .expect("folder_30 was laid out on the first frame");
        browser.scrolled(offset);
        browser.click_row("folder_30");
        browser.time += 1.0;
        let collapsed = browser.scrolled(0.0);
        assert!(
            !collapsed
                .visible
                .iter()
                .any(|(name, _)| name == "folder_30"),
            "folder_30 should be off screen before the reveal"
        );

        let key = "file:folder_30/sub_05/tag_100.biped";
        let ancestors = vec!["folder_30".to_owned(), "sub_05".to_owned()];
        let reveal = Reveal {
            key,
            remaining: &ancestors,
            folder: false,
        };
        let mut shown = false;
        for _ in 0..4 {
            let frame = browser.frame(None, "", Vec::new(), Some(reveal));
            shown = frame.visible.iter().any(|(name, _)| name == key);
        }
        assert!(shown, "the revealed tag never came into view");
    }

    /// The lazy tree (a loose folder with no index) skips the same way. Its
    /// folders open closed and load on first open, so each is clicked open,
    /// bottom up so the rows above keep their places.
    #[test]
    fn the_lazy_tree_skips_rows_without_moving_any() {
        let root = crate::core::test_kits::unique_temp_dir("baboon-lazy-virtualization");
        let header = tag_header(*b"bipd");
        for folder in 0..25 {
            let dir = root.join(format!("folder_{folder:02}"));
            std::fs::create_dir_all(&dir).unwrap();
            for tag in 0..80 {
                std::fs::write(dir.join(format!("tag_{tag:03}.biped")), header).unwrap();
            }
        }

        let mut skipping = Browser::lazy(&root, true);
        let mut full = Browser::lazy(&root, false);
        for browser in [&mut skipping, &mut full] {
            browser.scrolled(0.0);
            for folder in (0..25).rev() {
                browser.click_row(&format!("folder_{folder:02}"));
            }
            browser.time += 1.0;
            // A folder loads once the frame that drew it open is over, so the
            // last one clicked fills on the frame after that.
            browser.scrolled(0.0);
            browser.scrolled(0.0);
        }
        full.scrolled(END);
        let opened = full.scrolled(END);
        assert!(
            opened
                .visible
                .iter()
                // Keys are platform paths: `\` on Windows.
                .any(|(name, _)| name.replace('\\', "/").ends_with("folder_24/tag_079.biped")),
            "the last folder did not open: {:?}",
            opened.visible.last()
        );
        for offset in [0.0, 1234.5, 20_000.0, 35_000.0, END, 20_000.0, 0.0] {
            for pass in 0..2 {
                let context = format!("lazy, offset {offset}, frame {pass}");
                assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
            }
        }
        let frame = skipping.scrolled(20_000.0);
        assert!(
            frame.laid_out <= frame.visible.len() + 16,
            "laid out {} rows to show {}",
            frame.laid_out,
            frame.visible.len()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Tags removed from folders far above the viewport — a delete, or a
    /// refresh that found fewer — rebuild the tree. Heights cached for the old
    /// tree must not reserve space for rows that are gone.
    #[test]
    fn a_rebuilt_tree_does_not_reuse_heights_from_the_old_one() {
        let mut skipping = Browser::new(true);
        let mut full = Browser::new(false);
        for offset in OFFSETS {
            skipping.scrolled(offset);
        }
        for browser in [&mut skipping, &mut full] {
            browser
                .entries
                .retain(|entry| !entry.display_path.starts_with(r"folder_02\sub_03\tag_1"));
            browser.tree = crate::core::source::build_tree(&browser.entries);
        }
        for offset in [500_000.0, END] {
            for pass in 0..2 {
                let context = format!("rebuilt, offset {offset}, frame {pass}");
                assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
            }
        }
    }

    #[test]
    fn deleting_a_visible_tag_keeps_the_tree_scroll_position() {
        let mut browser = Browser::new(true);
        browser.scrolled(0.0);
        browser.scrolled(90_000.0);
        let before = browser.scrolled(90_000.0);
        let key = before.visible.iter().find(|(name, _)| name.starts_with("file:")).unwrap().0.clone();
        let offset = browser.offset;
        browser.entries.retain(|entry| entry.key != key);
        browser.tree = crate::core::source::build_tree(&browser.entries);
        browser.free_scroll = true;
        for _ in 0..4 {
            browser.frame(None, "", Vec::new(), None);
            assert!((browser.offset - offset).abs() <= 24.0, "deletion moved the scroll offset from {offset} to {}", browser.offset);
        }
    }

    #[test]
    fn deleting_a_visible_loose_tag_keeps_the_lazy_tree_scroll_position() {
        let root = crate::core::test_kits::unique_temp_dir("baboon-delete-scroll");
        let dir = root.join("objects");
        std::fs::create_dir_all(&dir).unwrap();
        let header = tag_header(*b"bipd");
        for tag in 0..100 {
            std::fs::write(dir.join(format!("tag_{tag:03}.biped")), header).unwrap();
        }
        let mut browser = Browser::lazy(&root, true);
        browser.scrolled(0.0);
        browser.click_row("objects");
        browser.time += 1.0;
        browser.scrolled(0.0);
        browser.scrolled(0.0);
        let before = browser.scrolled(900.0);
        let key = before.visible.iter().find(|(name, _)| browser.entries.iter().any(|entry| entry.key == *name)).unwrap().0.clone();
        let entry = browser.entries.iter().find(|entry| entry.key == key).unwrap();
        let TagEntryLocation::LooseFile(path) = &entry.location else { panic!("loose tag"); };
        std::fs::remove_file(path).unwrap();
        let mut source = crate::core::source::LoadedSourceData {
            label: "delete scroll".into(),
            source: TagSource::LooseFolder { root: root.clone(), game: None, definitions_root: Default::default() },
            names: Default::default(), game: None,
            entries: std::mem::take(&mut browser.entries).into(),
            tree: std::mem::take(&mut browser.tree),
            group_tree: Default::default(), all_entries: Vec::new(),
            reverse_dependencies: None, initial_tag: None,
            key_hints: Default::default(), complete_scan: false, chosen_kit_layout: None,
        };
        assert!(source.remove_entry(&key, &[]));
        browser.entries = source.entries.to_vec();
        browser.tree = source.tree;
        browser.free_scroll = true;
        let offset = browser.offset;
        let mut offsets = Vec::new();
        for _ in 0..4 {
            browser.frame(None, "", Vec::new(), None);
            offsets.push(browser.offset);
        }
        let _ = std::fs::remove_dir_all(&root);
        assert!(offsets.iter().all(|after| (after - offset).abs() <= 24.0), "deletion moved the scroll offset from {offset} to {offsets:?}");
    }
}

#[cfg(test)]
mod script_tag_menu_tests {
    use super::*;

    /// The labels the tag menu paints for `entry`.
    fn menu_labels(entry: &TagEntry, in_tag_header: bool) -> Vec<String> {
        menu_labels_drawn(entry, None, in_tag_header, None)
    }

    /// [`menu_labels`] on a browser row, with Favorites offered.
    fn menu_labels_with(entry: &TagEntry, favorites: Option<&HashSet<String>>) -> Vec<String> {
        menu_labels_drawn(entry, favorites, false, None)
    }

    fn menu_labels_drawn(
        entry: &TagEntry,
        favorites: Option<&HashSet<String>>,
        in_tag_header: bool,
        game: Option<GameId>,
    ) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                set_browser_scenario_launch(
                    ui,
                    crate::app::kits::scenario_launch::ScenarioLaunchAvailability {
                        supported: true,
                        ..Default::default()
                    },
                );
                set_browser_game(ui, game);
                let _ = draw_tag_context_menu_contents(ui, entry, favorites, false, in_tag_header);
            });
        });
        tests::painted_texts(&output)
    }

    /// A script tag's menu offers its two tools on a browser row, but not
    /// behind the tag header's "…", where they're already buttons.
    #[test]
    fn a_script_tags_tools_are_on_its_row_menu_but_not_its_header_menu() {
        let script = unnamed_entry_of(*b"hsc*");
        let row = menu_labels_drawn(&script, None, false, Some(GameId::Halo3));
        assert!(row.iter().any(|label| label == "Open in VS Code"), "{row:?}");
        assert!(row.iter().any(|label| label == "Recompile"), "{row:?}");
        // Where the script tools do not work, the row offers neither.
        let halo4 = menu_labels_drawn(&script, None, false, Some(GameId::Halo4));
        assert!(!halo4.iter().any(|label| label == "Open in VS Code" || label == "Recompile"), "{halo4:?}");
        let header = menu_labels_drawn(&script, None, true, Some(GameId::Halo3));
        assert!(!header.iter().any(|label| label == "Open in VS Code" || label == "Recompile"), "{header:?}");
        // Other tags never have them.
        let other = menu_labels(&unnamed_entry_of(*b"bipd"), false);
        assert!(!other.iter().any(|label| label == "Open in VS Code"), "{other:?}");
    }

    /// One tag's top row matches a folder's and a selection's (Rename, Move,
    /// Copy To, Delete); Duplicate is a list item below Favorites.
    #[test]
    fn a_tags_top_row_has_copy_to_and_duplicate_sits_below() {
        let labels = menu_labels(&unnamed_entry_of(*b"bipd"), false);
        let at = |name: &str| labels.iter().position(|label| label == name)
            .unwrap_or_else(|| panic!("{name} missing from {labels:?}"));
        assert!(at("Rename") < at("Move") && at("Move") < at("Copy To") && at("Copy To") < at("Delete"), "{labels:?}");
        assert!(at("Delete") < at("Duplicate"), "{labels:?}");
        let favorites = std::collections::HashSet::new();
        let labels = menu_labels_with(&unnamed_entry_of(*b"bipd"), Some(&favorites));
        let at = |name: &str| labels.iter().position(|label| label == name)
            .unwrap_or_else(|| panic!("{name} missing from {labels:?}"));
        assert!(at("Delete") < at("Add to Favorites") && at("Add to Favorites") < at("Duplicate"), "{labels:?}");
    }

    /// Clicking a tag's Copy To asks for a copy of that one key, as a
    /// selection's does; a Campaign Evolved container tag cannot be copied
    /// to a folder, so its Copy To does nothing.
    #[test]
    fn a_tags_copy_to_dispatches_a_one_key_copy_and_is_off_for_a_container_tag() {
        // Where Copy To is, found on the loose tag's menu: a disabled button
        // need not paint the same, and nothing above the row differs.
        let copy_to_at = std::cell::Cell::new(None::<egui::Pos2>);
        let click_copy_to = |entry: &TagEntry| {
            let ctx = egui::Context::default();
            crate::app::Baboon::configure_context(&ctx);
            let frame = |events| {
                let mut action = None;
                let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.set_width(CONTEXT_MENU_WIDTH);
                        // The tag header: there only the entry kind decides.
                        action = draw_tag_context_menu_contents(ui, entry, None, false, true);
                    });
                });
                (output, action)
            };
            let (output, _) = frame(Vec::new());
            let pos = *copy_to_at.get().get_or_insert_with(|| {
                // The four primary buttons are the tall rects of the top row.
                let mut buttons: Vec<egui::Rect> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.rect.height() > 40.0 && rect.rect.height() < 70.0 => Some(rect.rect),
                        _ => None,
                    })
                    .collect();
                buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
                assert_eq!(buttons.len(), 4, "Rename, Move, Copy To, Delete");
                buttons[2].center()
            });
            copy_to_at.set(Some(pos));
            frame(vec![egui::Event::PointerMoved(pos)]);
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![press(true)]);
            frame(vec![press(false)]).1
        };

        let mut loose = unnamed_entry_of(*b"bipd");
        loose.key = "file:objects/brute/brute.biped".to_owned();
        assert!(
            matches!(
                click_copy_to(&loose),
                Some(BrowserAction::Bulk { ref keys, action: BulkAction::Copy, .. }) if *keys == [loose.key.clone()]
            ),
            "a loose tag's Copy To copies that one key"
        );

        let mut container = unnamed_entry_of(*b"bipd");
        container.key = "ublock:pak:objects/brute/brute.biped".to_owned();
        container.location = crate::core::source::TagEntryLocation::Container {
            container: 0,
            rel_path: "objects/brute/brute.biped".to_owned(),
        };
        assert!(
            !matches!(click_copy_to(&container), Some(BrowserAction::Bulk { .. })),
            "a container tag's Copy To is disabled"
        );
    }

    #[test]
    fn the_script_tools_have_icons() {
        assert!(context_menu_app_icon("Open in VS Code").is_some());
        assert_eq!(context_menu_icon("Recompile"), Some(ButtonIcon::Import));
    }
}
