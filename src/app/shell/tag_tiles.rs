//! Tiled layout of a kit's open tags: tab groups, splits, and drag-to-rearrange.
//! It owns the editor area's layout; one pane's contents belong to `tag_pane`.

use super::*;
use crate::app::shell::frame::pane_header::centered_empty_state;
use crate::app::shell::frame::tab_paint::wheel_scroll_tab_bar;
use crate::app::editor::PendingExpand;

/// The scope a tag tile draws its pane under. It salts every widget id under
/// the pane, so the same tag shown in two tiles keeps independent scroll,
/// focus and collapse state, and it names the pane a tab's Expand All is for.
pub(in crate::app) fn tag_pane_scope(kit: KitId, tile: egui_tiles::TileId) -> String {
    format!("kit{}_tile{}", kit.0, tile.0)
}

/// A tab-strip control with the same silhouette and hover as the tabs.
fn navigation_pane_button(ui: &mut Ui, kit: KitId, view: &mut KitView, divider: bool) {
    let tooltip = if view.navigation_hidden { "Show navigation pane" } else { "Hide navigation pane" };
    let (_, rect) = ui.allocate_space(egui::vec2(32.0, 24.0));
    let response = ui.interact(rect, egui::Id::unique(("navigation_pane_toggle", kit.0)), Sense::click())
        .on_hover_text(tooltip);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tooltip));
    let fill = if response.hovered() || response.has_focus() || response.is_pointer_button_down_on() {
        context_menu_hover()
    } else { Color32::TRANSPARENT };
    crate::app::shell::frame::tab_paint::paint_connected_tab(ui, rect, fill, false, false);
    paint_button_icon_at(ui, ButtonIcon::NavigationPane,
        egui::Rect::from_center_size(response.rect.center(), Vec2::splat(16.0)), text_dark());
    if divider {
        ui.painter().vline(rect.right() - 0.5, (rect.top() + 5.0)..=(rect.bottom() - 5.0),
            Stroke::new(1.0, grid_line()));
    }
    if response.clicked() {
        view.navigation_hidden = !view.navigation_hidden;
        ui.ctx().request_repaint();
    }
}

fn page_corners(page: egui::Rect, tab: Option<&egui::Rect>) -> egui::CornerRadius {
    let mut corners = egui::CornerRadius::same(6);
    // A tab at an outer edge shares that straight side with the page.
    // Only exposed corners round off into the surrounding browser background.
    if let Some(tab) = tab {
        if tab.left() <= page.left() + 1.0 && tab.right() > page.left() { corners.nw = 0; }
        if tab.right() >= page.right() - 1.0 && tab.left() < page.right() { corners.ne = 0; }
    }
    corners
}

/// Draws a kit's tag panes for `egui_tiles` while the kit's tree is moved out
/// of its view.
///
/// Closes are collected rather than applied inline: removing a tile while
/// `egui_tiles` is walking the tree would invalidate its iteration, and a close
/// has to go through the unsaved-changes prompt anyway. They, and the tab
/// menus' other choices, are sent as commands once the walk is over.
struct TagPaneBehavior<'a, 'c, 'p> {
    cx: &'a Ctx<'c>,
    parts: &'a mut TileParts<'p>,
    inputs: &'a TileInputs,
    kit_index: usize,
    kit: KitId,
    /// Tab label and group tag for each open key, resolved in one pass before
    /// the tree is walked. `egui_tiles` asks for both once per tab per frame,
    /// and each answer used to be a linear scan of the source's entry lists --
    /// two scans per tab, ~0.4 ms a frame across six tabs of a 12,291-tag
    /// Campaign Evolved source, and worse the more tabs are open.
    tab_labels: HashMap<String, (String, Option<u32>)>,
    active_tab_rects: HashMap<egui_tiles::TileId, egui::Rect>,
    inactive_dividers: HashSet<egui_tiles::TileId>,
    primary_group: Option<egui_tiles::TileId>,
    close_requests: Vec<String>,
    /// Deferred tab context-menu choices, applied after the tree is drawn for
    /// the same reason closes are: they mutate the layout or the open set.
    reveal: Option<String>,
    /// Show the tab's tag in File Explorer. The browser's tag menu already
    /// offers this; a tab is the other place a tag is "the one you have", and
    /// reaching it through Reveal in browser first is a detour.
    reveal_in_explorer: Option<String>,
    discard: Option<String>,
    /// Tag to expand or collapse throughout, which of the two, and the pane
    /// whose tab asked.
    expand: Option<(String, PendingExpand)>,
    /// Each tab's group, as the tile ids of its members. Ids rather than
    /// keys, so drawing a frame copies no strings; the keys are read only
    /// when a close-group menu item is clicked.
    tab_groups: HashMap<egui_tiles::TileId, std::sync::Arc<[egui_tiles::TileId]>>,
    close_group: Option<(Vec<String>,Option<String>)>,
}

impl TagPaneBehavior<'_, '_, '_> {
    fn tab_close_menu(
        &mut self,
        ui: &mut Ui,
        tiles: &egui_tiles::Tiles<String>,
        key: &str,
        group: &[egui_tiles::TileId],
    ) {
        if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::CloseTab, "Close Tab").clicked() {
            self.close_requests.push(key.to_owned());
            close_menu(ui);
        }
        if crate::app::browser::context_menu_button(ui, "Close All").clicked() {
            self.close_group = Some((group_keys(tiles, group), None));
            close_menu(ui);
        }
        if crate::app::browser::context_menu_button(ui, "Close All Other Tabs").clicked() {
            self.close_group = Some((
                group_keys(tiles, group)
                    .into_iter()
                    .filter(|other| other.as_str() != key)
                    .collect(),
                Some(key.to_owned()),
            ));
            close_menu(ui);
        }
        ui.separator();
        if crate::app::browser::context_menu_button(ui, "Move to New Window").clicked() {
            self.cx.send(AppAction::MoveTabToWindow { kit: self.kit, key: key.to_owned(), to: None });
            close_menu(ui);
        }
        for (number, window) in self.inputs.windows.iter().enumerate() {
            if *window == self.inputs.window {
                continue;
            }
            if crate::app::browser::context_menu_button(ui, &format!("Move to Window {}", number + 1)).clicked() {
                self.cx.send(AppAction::MoveTabToWindow { kit: self.kit, key: key.to_owned(), to: Some(*window) });
                close_menu(ui);
            }
        }
    }
}

impl egui_tiles::Behavior<String> for TagPaneBehavior<'_, '_, '_> {
    /// egui_tiles' preview of where a dragged tab will dock, except while the
    /// pointer is off the window: released there, the tab goes to another
    /// window or a new one, and a dock zone shown here would say otherwise.
    fn paint_drag_preview(
        &self,
        visuals: &egui::Visuals,
        painter: &egui::Painter,
        parent_rect: Option<egui::Rect>,
        preview_rect: egui::Rect,
    ) {
        if pointer_outside_window(painter.ctx()) {
            return;
        }
        let preview_stroke = self.drag_preview_stroke(visuals);
        let preview_color = self.drag_preview_color(visuals);
        if let Some(parent_rect) = parent_rect {
            // Which group the tab will be dropped into.
            painter.rect_stroke(parent_rect, 1.0, preview_stroke, egui::StrokeKind::Inside);
        }
        painter.rect(preview_rect, 1.0, preview_color, preview_stroke, egui::StrokeKind::Inside);
    }

    fn tab_bar_left_ui(
        &mut self, tiles: &egui_tiles::Tiles<String>, ui: &mut Ui,
        tile_id: egui_tiles::TileId, tabs: &egui_tiles::Tabs,
    ) {
        // The Tabs container is absent from Tiles while its children draw.
        // Capture its exact membership before on_tab_button needs it.
        let members: std::sync::Arc<[egui_tiles::TileId]> = tabs.children
            .iter()
            .copied()
            .filter(|id| matches!(tiles.get(*id), Some(egui_tiles::Tile::Pane(_))))
            .collect();
        for child in &tabs.children {self.tab_groups.insert(*child, std::sync::Arc::clone(&members));}
        // Only the first (top/left) group controls this kit's navigation.
        if *self.primary_group.get_or_insert(tile_id) == tile_id {
            let divider = tabs.children.iter().find(|id| tiles.is_visible(**id))
                .is_some_and(|id| !tabs.is_active(*id));
            navigation_pane_button(ui, self.kit, &mut self.parts.views[self.kit], divider);
        }
        // The tab container is temporarily removed from Tiles while its
        // children draw, so record neighboring inactive tabs at this hook.
        let visible = tabs.children.iter().copied().filter(|id| tiles.is_visible(*id)).collect::<Vec<_>>();
        for pair in visible.windows(2) {
            if !tabs.is_active(pair[0]) && !tabs.is_active(pair[1]) {
                self.inactive_dividers.insert(pair[0]);
            }
        }
    }

    fn pane_ui(
        &mut self,
        ui: &mut Ui,
        tile_id: egui_tiles::TileId,
        pane: &mut String,
    ) -> egui_tiles::UiResponse {
        let key = pane.clone();
        ui.painter().rect_filled(ui.max_rect(), page_corners(ui.max_rect(), self.active_tab_rects.get(&tile_id)),
            ui.visuals().panel_fill);
        // As with kits: pressing inside the pane selects it, hovering does
        // not. `selected_key` is what "Save Current Tag" acts on, so passing
        // the cursor over another pane must not change the target. Sent before
        // the pane draws, so it lands before anything the pane sends.
        if ui.input(|input| input.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
            self.cx.send(EditorCommand::FocusTab {
                kit: self.kit,
                key: key.clone(),
            });
        }
        let cx = self.cx;
        let kit_index = self.kit_index;
        let parts = &mut *self.parts;
        let view = &mut parts.views[self.kit];
        // The panes that are not tags. Handled before the entry lookup,
        // because nothing in the source answers to their keys by design.
        match PaneKind::of(&key) {
            PaneKind::Folder => {
                let language = parts.audio.language.as_deref();
                draw_folder_browser_pane(cx, ui, kit_index, &key, view, language);
                return egui_tiles::UiResponse::None;
            }
            PaneKind::BitmapLibrary => {
                draw_thumbnail_library::<Bitmaps>(cx, ui, kit_index, &mut view.bitmap_browser);
                return egui_tiles::UiResponse::None;
            }
            PaneKind::ModelLibrary => {
                draw_thumbnail_library::<Models>(cx, ui, kit_index, &mut view.model_browser);
                return egui_tiles::UiResponse::None;
            }
            PaneKind::GitReview => {
                draw_git_review(cx, ui, self.kit, &mut view.git_review);
                return egui_tiles::UiResponse::None;
            }
            PaneKind::Blam => {
                draw_blam_pane(cx, ui, kit_index, &mut view.blam);
                return egui_tiles::UiResponse::None;
            }
            PaneKind::Tag => {}
        }
        // Borrowed from the model for the frame: cloning the entry here copied
        // its strings once per open pane per frame.
        let Some(entry) = cx.model.kits[kit_index].entry_for_key(&key) else {
            ui.label(RichText::new("This tag is no longer in the source").color(subtle_dark()));
            return egui_tiles::UiResponse::None;
        };

        // The scope salts every widget id under the pane, so the same tag shown
        // in two panes keeps independent scroll, focus, and collapse state
        // while both edit the one shared document.
        let scope = tag_pane_scope(self.kit, tile_id);
        let caches = self.inputs.tags.get(&(self.kit, key));
        Frame::NONE
            .inner_margin(pane_content_margin())
            .show(ui, |ui| {
                crate::app::ScrollArea::vertical()
                    .id_salt(("tag_tile", tile_id.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let inputs = PaneInputs {
                            find: &parts.search.find,
                            field_nav: parts.references.field_nav.as_ref(),
                            audio: parts.audio,
                            def_docs: caches.and_then(|caches| caches.def_docs.clone()),
                            ce_sound: caches.and_then(|caches| caches.ce_sound.clone()),
                            live_preview: None,
                        };
                        draw_tag_pane(
                            cx,
                            ui,
                            crate::app::editor::PaneTag { kit_index, entry, scope: &scope },
                            true,
                            inputs,
                            &mut parts.views[self.kit],
                            parts.editor,
                        );
                    });
            });
        egui_tiles::UiResponse::None
    }

    fn top_bar_right_ui(
        &mut self,
        _tiles: &egui_tiles::Tiles<String>,
        ui: &mut Ui,
        _tile_id: egui_tiles::TileId,
        _tabs: &egui_tiles::Tabs,
        scroll_offset: &mut f32,
    ) {
        wheel_scroll_tab_bar(ui, scroll_offset);
    }

    fn tab_title_for_pane(&mut self, pane: &String) -> egui::WidgetText {
        let kind = PaneKind::of(pane);
        if let Some(title) = kind.tool_title() {
            return RichText::new(title).color(text_dark()).into();
        }
        if kind == PaneKind::Folder {
            let label = self.parts.views[self.kit]
                .browser
                .folder_browsers
                .get(pane)
                .map(|folder| folder.label.clone())
                .unwrap_or_else(|| "Folder".to_owned());
            return RichText::new(label).color(text_dark()).into();
        }
        let label = self
            .tab_labels
            .get(pane)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| pane.clone());
        RichText::new(label).color(text_dark()).into()
    }

    fn is_tab_closable(
        &self,
        _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId,
    ) -> bool {
        true
    }

    fn on_tab_close(
        &mut self,
        tiles: &mut egui_tiles::Tiles<String>,
        tile_id: egui_tiles::TileId,
    ) -> bool {
        if let Some(egui_tiles::Tile::Pane(key)) = tiles.get(tile_id) {
            self.close_requests.push(key.clone());
        }
        // Never remove here: the close is routed through the unsaved-changes
        // prompt, which may cancel it.
        false
    }

    /// Restores the tab context menu and middle-click-to-close the hand-rolled
    /// tab rack used to carry. Both hang off the tab's own response, which is
    /// why they live here rather than in `tab_ui`.
    fn on_tab_button(
        &mut self,
        tiles: &mut egui_tiles::Tiles<String>,
        tile_id: egui_tiles::TileId,
        button_response: egui::Response,
    ) -> egui::Response {
        let Some(egui_tiles::Tile::Pane(key)) = tiles.get(tile_id) else {
            return button_response;
        };
        let key = key.clone();
        let group: std::sync::Arc<[egui_tiles::TileId]> = self.tab_groups.get(&tile_id).cloned()
            .unwrap_or_else(|| std::sync::Arc::from([tile_id]));
        // Queued exactly as the close button queues it, so a middle-click on a
        // tab with unsaved edits still raises the prompt instead of discarding
        // them. `tiles` is shared here, so the removal happens after the walk.
        if button_response.middle_clicked() {
            self.close_requests.push(key.clone());
        }
        // A folder tab takes Flat view items dropped onto it, into the folder
        // it shows.
        if let Some(pane) = self.parts.views[self.kit].browser.folder_browsers.get(&key) {
            let ctx = &button_response.ctx;
            let writable = self.cx.model.kits[self.kit_index]
                .source
                .as_ref()
                .is_some_and(|source| source.source.is_loose_folder())
                && !self.cx.model.editing_kit_is_read_only(self.kit_index);
            if let Some(action) = crate::app::browser::drag_move::drop_target(
                ctx,
                &ctx.layer_painter(button_response.layer_id),
                button_response.contains_pointer(),
                button_response.rect,
                self.kit,
                &pane.rel_path,
                writable,
            ) {
                self.cx.send(crate::app::browser::BrowserCommand::Action { kit: self.kit, action });
            }
        }
        // Clicking a tab focuses its tag, by the same rule as a press inside
        // its pane: `selected_key` is what Save and Save As act on, and a tab
        // brought forward by its title used to leave them on the tag before,
        // so Save As offered that tag's type and saved that tag.
        if button_response.clicked() {
            self.cx.send(EditorCommand::FocusTab {
                kit: self.kit,
                key: key.clone(),
            });
        }
        // Panes that are not tags take only the folder items and Close: the
        // tag menu's Reveal, Discard and Expand items have no tag to act on.
        if PaneKind::of(&key) != PaneKind::Tag {
            let tiles = &*tiles;
            context_menu(&button_response, |ui| {
                crate::app::browser::style_tag_context_menu(ui);
                if is_folder_pane_key(&key) {
                    if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::NavigationPane,"Reveal in Browser").clicked() {self.reveal=Some(key.clone());close_menu(ui);}
                    let loose=self.cx.model.kits[self.kit_index].source.as_ref().is_some_and(|source|source.source.is_loose_folder());
                    if ui.add_enabled_ui(loose,|ui|crate::app::browser::context_menu_icon_button(ui, ButtonIcon::FileExplorer,crate::app::browser::actions::folder_opener_label())).inner
                        .on_disabled_hover_text("This folder is inside a container and has no folder on disk").clicked() {self.reveal_in_explorer=Some(key.clone());close_menu(ui);}
                    ui.separator();
                }
                self.tab_close_menu(ui,tiles,&key,&group);
            });
            return button_response;
        }
        let tiles = &*tiles;
        let discardable = self
            .cx
            .model
            .tag_has_discardable_changes(self.kit_index, &key);
        context_menu(&button_response, |ui| {
            crate::app::browser::style_tag_context_menu(ui);
            if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::NavigationPane,"Reveal in Browser").clicked() {
                self.reveal = Some(key.clone());
                close_menu(ui);
            }
            if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::FileExplorer,crate::app::browser::actions::folder_opener_label()).clicked() {
                self.reveal_in_explorer = Some(key.clone());
                close_menu(ui);
            }
            ui.separator();
            // Offered for every game. For a loose kit this drops the in-memory
            // edits and re-reads the file; for a container kit it also forgets
            // what the project stashed, or the edit comes straight back.
            if ui
                .add_enabled_ui(discardable,|ui|crate::app::browser::context_menu_icon_button(ui, ButtonIcon::Undo,"Discard Unsaved Changes")).inner
                .on_disabled_hover_text("This tag has no unsaved changes")
                .clicked()
            {
                self.discard = Some(key.clone());
                close_menu(ui);
            }
            ui.separator();
            // Every container in the tag resolves its open state through one
            // place, so these reach groups, structs, blocks and arrays alike,
            // however deeply nested.
            if crate::app::browser::context_menu_button(ui,"Expand All").clicked() {
                self.expand = Some((key.clone(), PendingExpand { open: true, pane: tag_pane_scope(self.kit, tile_id) }));
                close_menu(ui);
            }
            if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::Closed,"Collapse All").clicked() {
                self.expand = Some((key.clone(), PendingExpand { open: false, pane: tag_pane_scope(self.kit, tile_id) }));
                close_menu(ui);
            }
            ui.separator();
            self.tab_close_menu(ui,tiles,&key,&group);
        });
        button_response
    }

    /// Reimplements egui_tiles' default tab so each tab can carry its tag's
    /// group icon, as the hand-rolled tab rack did. Everything else — the
    /// close button, the drag sense, the active-tab hairline — mirrors the
    /// default; only the icon and the width it needs are new.
    fn close_button_outer_size(&self) -> f32 { 20.0 }

    fn tab_ui(
        &mut self,
        tiles: &mut egui_tiles::Tiles<String>,
        ui: &mut Ui,
        id: egui::Id,
        tile_id: egui_tiles::TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        const ICON: f32 = 14.0;
        const ICON_GAP: f32 = 4.0;
        // Keep room for a dirty dot even when clean, so both the close button
        // and neighboring tabs stay put when the document changes.
        const CLOSE_GAP: f32 = 20.0;

        let pane_key = match tiles.get(tile_id) {
            Some(egui_tiles::Tile::Pane(key)) => Some(key),
            _ => None,
        };
        let group_tag = match pane_key {
            Some(key) => self.group_tag_for_key(key),
            _ => None,
        };
        let pane_kind = pane_key.map(|key| PaneKind::of(key));
        let folder_icon = pane_kind == Some(PaneKind::Folder);
        let git_icon = pane_kind == Some(PaneKind::GitReview);
        // A scenario tab's dot also shows for the resource tags its moves
        // wrote into, which its Save writes.
        let dirty = pane_key.is_some_and(|key| {
            let kit = &self.cx.model.kits[self.kit_index];
            kit.parsed_tags.get(key).is_some_and(|document| document.dirty.is_set())
                || !kit.dirty_scenario_documents_held_by(key).is_empty()
        });
        // A tag whose file was deleted: its dot shows, in red, edited or not.
        let missing = pane_key.is_some_and(|key| self.cx.model.kits[self.kit_index]
            .disk.missing_entry(key).is_some());
        let text = self.tab_title_for_tile(tiles, tile_id);
        let close_size = Vec2::splat(self.close_button_outer_size());
        let font_id = egui::TextStyle::Button.resolve(ui.style());
        let galley = text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, font_id);
        let x_margin = self.tab_title_spacing(ui.visuals());
        let icon_width = if group_tag.is_some() || folder_icon || git_icon {
            ICON + ICON_GAP
        } else {
            0.0
        };
        let width = galley.size().x
            + 2.0 * x_margin
            + icon_width
            + f32::from(state.closable) * (CLOSE_GAP + close_size.x);
        let (_, tab_rect) = ui.allocate_space(egui::vec2(width, ui.available_height()));
        if state.active { self.active_tab_rects.insert(tile_id, tab_rect); }
        let response = ui
            .interact(tab_rect, id, Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::Grab);

        if ui.is_rect_visible(tab_rect) && !state.is_being_dragged {
            let bg = if !state.active && response.hovered() {
                context_menu_hover()
            } else {
                self.tab_bg_color(ui.visuals(), tiles, tile_id, state)
            };
            // The selected tab is an extension of the page, like Find/Replace:
            // rounded above, flush below, with no outline separating the two.
            let focused = workspace_has_focus(ui.ctx()) && self.cx.model.active == self.kit_index
                && pane_key.is_some_and(|key| self.cx.model.kits[self.kit_index].current_pane.as_ref() == Some(key));
            crate::app::shell::frame::tab_paint::paint_connected_tab(ui, tab_rect, bg, state.active, focused);
            // A missing tag's tab is tinted the red of its dot, edited or not.
            if dirty || missing {
                let tint = if missing { disk_missing_icon() } else { crate::app::browser::modified_text() };
                ui.painter().rect_filled(tab_rect.shrink(2.0), 2.0, tint.gamma_multiply(0.12));
            }
            if !state.active && self.inactive_dividers.contains(&tile_id) {
                ui.painter().vline(tab_rect.right() - 0.5, (tab_rect.top() + 5.0)..=(tab_rect.bottom() - 5.0),
                    Stroke::new(1.0, grid_line()));
            }
            let inner = tab_rect.shrink(x_margin);
            if group_tag.is_some() {
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(inner.left() + ICON / 2.0, inner.center().y),
                    Vec2::splat(ICON),
                );
                let game = self.cx.model.kits[self.kit_index]
                    .source
                    .as_ref()
                    .and_then(|source| source.game);
                paint_tag_icon_at(ui, group_tag, game, icon_rect);
            } else if folder_icon {
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(inner.left() + ICON / 2.0, inner.center().y),
                    Vec2::splat(ICON),
                );
                let flat = pane_key.and_then(|key|self.parts.views[self.kit].browser.folder_browsers.get(key)).is_some_and(|pane|pane.mode==BrowserMode::Flat);
                paint_button_icon_at(ui, if flat {ButtonIcon::FolderClosed}else{ButtonIcon::FolderOpen}, icon_rect, text_dark());
            } else if git_icon {
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(inner.left() + ICON / 2.0, inner.center().y),
                    Vec2::splat(ICON),
                );
                crate::app::compare::git_review_icon(ICON).paint_at(ui, icon_rect);
            }
            let text_color = self.tab_text_color(ui.visuals(), tiles, tile_id, state);
            let text_pos = egui::Align2::LEFT_CENTER
                .align_size_within_rect(galley.size(), inner.translate(egui::vec2(icon_width, 0.0)))
                .min;
            ui.painter().galley(text_pos, galley, text_color);

            if state.closable {
                let close_rect =
                    egui::Align2::RIGHT_CENTER.align_size_within_rect(close_size, inner);
                if dirty || missing {
                    let color = if missing { disk_missing_icon() } else { crate::app::browser::modified_text() };
                    ui.painter().circle_filled(
                        egui::pos2(close_rect.left() - CLOSE_GAP * 0.5, close_rect.center().y),
                        2.0, color,
                    );
                }
                // Derived from the tab's own id, which follows the tile: an
                // auto id comes from the tab bar's counter and shifts when tabs
                // are opened, closed or reordered.
                let close_id = id.with("close");
                let close_response = ui
                    .interact(close_rect, close_id, Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Default);
                close_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Close"));
                paint_close_control(ui, &close_response);
                if close_response.clicked() && self.on_tab_close(tiles, tile_id) {
                    tiles.remove(tile_id);
                }
            }
        }

        self.on_tab_button(tiles, tile_id, response)
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            // Keep a lone pane wrapped in its tab group so it still shows a tab
            // bar to drag, close, and drop onto.
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }

    fn gap_width(&self, _style: &egui::Style) -> f32 { 5.0 }

    fn resize_stroke(&self, _style: &egui::Style, state: egui_tiles::ResizeState) -> Stroke {
        match state {
            egui_tiles::ResizeState::Idle => Stroke::NONE,
            egui_tiles::ResizeState::Hovering => Stroke::new(1.0, subtle_dark()),
            egui_tiles::ResizeState::Dragging => Stroke::new(2.0, text_dark()),
        }
    }
    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> Color32 {
        left_panel()
    }

    fn tab_bg_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            tag_tab_active()
        } else {
            Color32::TRANSPARENT
        }
    }

    fn tab_outline_stroke(
        &self, _visuals: &egui::Visuals, _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId, _state: &egui_tiles::TabState,
    ) -> Stroke {
        Stroke::NONE
    }

    fn tab_bar_hline_stroke(&self, _visuals: &egui::Visuals) -> Stroke {
        Stroke::NONE
    }

    fn tab_text_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            active_tab_text()
        } else {
            text_dark()
        }
    }
}

impl TagPaneBehavior<'_, '_, '_> {
    fn group_tag_for_key(&self, key: &str) -> Option<u32> {
        // The Bitmap Library, Model Library, and Blam! are not tags and have no
        // group icon; `Some(0)` here would reserve icon space and paint
        // whatever group zero resolves to.
        if PaneKind::of(key).is_tool() {
            return None;
        }
        self.tab_labels
            .get(key)
            .and_then(|(_, group_tag)| *group_tag)
    }
}

/// What a pane key opens: a folder, one of the tool panes, or a tag.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PaneKind {
    Folder,
    BitmapLibrary,
    ModelLibrary,
    GitReview,
    Blam,
    Tag,
}

impl PaneKind {
    fn of(key: &str) -> Self {
        match key {
            BITMAP_LIBRARY_KEY => Self::BitmapLibrary,
            MODEL_LIBRARY_KEY => Self::ModelLibrary,
            GIT_REVIEW_KEY => Self::GitReview,
            BLAM_KEY => Self::Blam,
            _ if is_folder_pane_key(key) => Self::Folder,
            _ => Self::Tag,
        }
    }

    /// The panes that are tools rather than tags or folders: the Bitmap
    /// Library, Model Library, Git Review and Blam!.
    fn is_tool(self) -> bool {
        self.tool_title().is_some()
    }

    /// A tool pane's fixed tab title; `None` for folders and tags.
    fn tool_title(self) -> Option<&'static str> {
        match self {
            Self::BitmapLibrary => Some(BITMAP_LIBRARY_TITLE),
            Self::ModelLibrary => Some(MODEL_LIBRARY_TITLE),
            Self::GitReview => Some(GIT_REVIEW_TITLE),
            Self::Blam => Some(BLAM_TITLE),
            Self::Folder | Self::Tag => None,
        }
    }
}

/// The keys of a tab group's panes, in tab order. Only the group's Tabs
/// container is held out of `tiles` while its tabs draw; the panes are there.
fn group_keys(tiles: &egui_tiles::Tiles<String>, group: &[egui_tiles::TileId]) -> Vec<String> {
    group
        .iter()
        .filter_map(|id| match tiles.get(*id) {
            Some(egui_tiles::Tile::Pane(pane)) => Some(pane.clone()),
            _ => None,
        })
        .collect()
}

/// Resolve every open pane's tab label and group tag in a single pass over
/// the source, keyed by tag key.
fn tab_labels_for_open_panes(
    kit: &Kit,
    view: &KitView,
    tree: &egui_tiles::Tree<String>,
) -> HashMap<String, (String, Option<u32>)> {
    let mut labels = HashMap::new();
    // One targeted scan per open pane. Iterating the entries instead and
    // testing each against a set of the open keys was measurably *slower*:
    // it hashes all 24,000 keys rather than comparing a few thousand that
    // mostly differ early.
    for tile in tree.tiles.tiles() {
        let egui_tiles::Tile::Pane(key) = tile else {
            continue;
        };
        if labels.contains_key(key) {
            continue;
        }
        if let Some(label) = pane_label(kit, view, key) {
            labels.insert(key.clone(), label);
        }
    }
    labels
}

/// What a pane's tab says, and the group of the tag it shows: a tool's
/// title, a folder's name, or a tag's name. `None` for a tag whose entry is
/// gone.
pub(in crate::app) fn pane_label(kit: &Kit, view: &KitView, key: &str) -> Option<(String, Option<u32>)> {
    let kind = PaneKind::of(key);
    if let Some(title) = kind.tool_title() {
        // No group, so no icon: `group_tag_for_key` reads this map, and
        // the bitmap group's icon would claim this is a bitmap tag.
        return Some((title.to_owned(), None));
    }
    if kind == PaneKind::Folder {
        let label = view
            .browser
            .folder_browsers
            .get(key)
            .map(|folder| folder.label.clone())
            .unwrap_or_else(|| "Folder".to_owned());
        return Some((label, None));
    }
    kit.entry_for_key(key).map(|entry| (tag_tab_label(entry), Some(entry.group_tag)))
}

/// The entry a tag pane shows: from the kit's source, one of its favorites
/// from outside it, or an open tag whose file is missing.
fn tag_pane_entry<'a>(kit: &'a Kit, key: &str) -> Option<&'a TagEntry> {
    kit.entry_for_key(key)
}

/// One open tag pane's caches, filled before the tiles draw.
struct TagPaneCaches {
    def_docs: Option<std::sync::Arc<DefDocs>>,
    ce_sound: Option<Arc<crate::core::source::ce_audio::CeSoundBinding>>,
}

/// What the kits' tiles draw from that only the application can work out:
/// caches the draws read but cannot fill. See [`Baboon::prepare_tiles`].
pub(in crate::app) struct TileInputs {
    tags: HashMap<(KitId, String), TagPaneCaches>,
    /// The window these tiles draw in: each kit draws its tag layout there.
    pub(in crate::app) window: WindowId,
    /// Every open window, in opening order, for the tab menu's Move to Window.
    pub(in crate::app) windows: Vec<WindowId>,
}

impl Baboon {
    /// Fill every cache the kits' tiles will read, before they draw: the
    /// browser's modified and deletable marks, folder panes (which can load a
    /// lazy folder into the source), thumbnail libraries, and each open tag's
    /// definition docs and Campaign Evolved sound binding.
    ///
    /// Every pane in every tree, not only the visible ones: a tab clicked this
    /// frame draws this frame, and each of these is cached, so what is already
    /// current costs a lookup.
    pub(in crate::app) fn prepare_tiles(&mut self, ctx: &egui::Context, window: WindowId) -> TileInputs {
        let mut inputs = TileInputs { tags: HashMap::new(), window, windows: self.windows.ids() };
        for kit_index in 0..self.model.kits.len() {
            let kit = &self.model.kits[kit_index];
            let kit_id = kit.id;
            if kit.is_empty_workspace() || self.shows_chimp_surface(kit_index) {
                continue;
            }
            self.refresh_modified_tags(kit_index);
            self.refresh_deletable_keys(kit_index);
            let keys: Vec<String> = self.views[kit_id]
                .tag_trees
                .iter()
                .flat_map(|(_, tree)| tree.tiles.tiles())
                .filter_map(|tile| match tile {
                    egui_tiles::Tile::Pane(key) => Some(key.clone()),
                    _ => None,
                })
                .collect();
            for key in keys {
                match PaneKind::of(&key) {
                    PaneKind::Folder => self.refresh_folder_browser_pane(kit_index, &key, ctx),
                    PaneKind::BitmapLibrary => self.refresh_thumbnail_library::<Bitmaps>(kit_index, ctx),
                    PaneKind::ModelLibrary => self.refresh_thumbnail_library::<Models>(kit_index, ctx),
                    PaneKind::GitReview | PaneKind::Blam => {}
                    PaneKind::Tag => {
                        let Some(group_tag) =
                            tag_pane_entry(&self.model.kits[kit_index], &key).map(|entry| entry.group_tag)
                        else {
                            continue;
                        };
                        // Borrowed, not copied out per pane per frame: what the
                        // caches need is read from the kit's entry in place.
                        let def_docs = self.def_docs_for_group(kit_index, group_tag);
                        let ce_sound = self.ce_sound_binding_for_key(kit_index, &key);
                        inputs
                            .tags
                            .insert((kit_id, key), TagPaneCaches { def_docs, ce_sound });
                    }
                }
            }
        }
        inputs
    }
}

/// A tab of `tree` dragged out of this window and released there: send it to
/// the window under the pointer, or to a new one. A drop inside the window is
/// egui_tiles' own. The pointer is still reported outside the window while a
/// button is held (the OS keeps it with the window the press began in), so its
/// position there, added to where this window is on screen, is the drop point.
fn note_tab_dropped_outside(ctx: &egui::Context, cx: &Ctx, tree: &egui_tiles::Tree<String>, kit: KitId, window: WindowId) {
    let Some(dragged) = tree.dragged_id(ctx) else {
        return;
    };
    let Some(egui_tiles::Tile::Pane(key)) = tree.tiles.get(dragged) else {
        return;
    };
    let (released, pointer, inner) = ctx.input(|input| {
        (input.pointer.any_released(), input.pointer.latest_pos(), input.viewport().inner_rect)
    });
    if !released || !pointer_outside_window(ctx) {
        return;
    }
    let at = pointer.zip(inner).map(|(pos, inner)| inner.min + pos.to_vec2());
    cx.send(AppAction::DropTabOutside { kit, key: key.clone(), from: window, at });
}

/// Whether the pointer is off this window's content: a tab dragged there
/// leaves the window when released (see [`note_tab_dropped_outside`]).
fn pointer_outside_window(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.pointer.latest_pos()).is_none_or(|pos| !ctx.content_rect().contains(pos))
}

/// Draw one kit's open tags as a tiled layout.
pub(in crate::app) fn draw_tag_tiles(
    ui: &mut Ui,
    cx: &Ctx,
    parts: &mut TileParts,
    inputs: &TileInputs,
    kit_index: usize,
) {
    let kit = cx.model.kits[kit_index].id;
    let window = inputs.window;
    if parts.views[kit].tag_trees.get(window).is_none_or(egui_tiles::Tree::is_empty) {
        // An unloaded workspace never reaches here — it shows the welcome
        // screen instead — so this is only ever "loaded, nothing open yet".
        centered_empty_state(
            ui,
            "Select a Tag (or Folder) from the browser to open it here.",
        );
        return;
    }

    // Move the tree out for the duration: the behavior draws into the view
    // the tree lives in.
    let placeholder = egui_tiles::Tree::empty(tag_tree_id(kit, window));
    let mut tree = std::mem::replace(parts.views[kit].tag_trees.entry(window), placeholder);
    note_tab_dropped_outside(ui.ctx(), cx, &tree, kit, window);
    let tab_labels = tab_labels_for_open_panes(&cx.model.kits[kit_index], &parts.views[kit], &tree);
    let mut behavior = TagPaneBehavior {
        cx,
        parts,
        inputs,
        kit_index,
        kit,
        tab_labels,
        active_tab_rects: HashMap::new(),
        inactive_dividers: HashSet::new(),
        primary_group: None,
        close_requests: Vec::new(),
        reveal: None,
        reveal_in_explorer: None,
        discard: None,
        expand: None,
        tab_groups: HashMap::new(),
        close_group: None,
    };
    if super::tab_selection::with_tab_neighbour_selection(&mut tree, |tree| tree.ui(&mut behavior, ui)) {
        ui.ctx().request_repaint();
    }
    // Only panes laid out this frame have rectangles. Paint each visible page
    // separately, so split groups keep their own frame and active-tab opening.
    for (id, tile) in tree.tiles.iter() {
        if let egui_tiles::Tile::Pane(key) = tile && let Some(rect) = tree.tiles.rect(*id) {
            let tab = behavior.active_tab_rects.get(id);
            let focused = workspace_has_focus(ui.ctx()) && cx.model.active == kit_index
                && cx.model.kits[kit_index].current_pane.as_ref() == Some(key);
            crate::app::shell::frame::tab_paint::paint_page_outline(ui, rect, page_corners(rect, tab), tab, focused);
        }
    }
    let TagPaneBehavior {
        parts,
        close_requests,
        reveal,
        reveal_in_explorer,
        discard,
        expand,
        close_group,
        ..
    } = behavior;
    parts.views[kit].tag_trees.replace(window, tree);

    // The tree owns the layout, so a drag or split there is what changes the
    // open set — re-derive it rather than the other way round.
    cx.send(EditorCommand::SyncOpenTabs { kit });
    // Everything below addresses the *active* kit: the close prompt and the
    // save paths under it resolve documents there, and `reveal_in_browser`
    // scrolls that kit's browser. These all answer a click on a tab in *this*
    // pane, so the pane's kit has to be active before they run.
    //
    // Without this, closing a tab in an unfocused pane of a split closes it
    // in the other game.
    if reveal.is_some()
        || reveal_in_explorer.is_some()
        || close_group.is_some()
        || !close_requests.is_empty()
    {
        cx.send(AppAction::FocusKit(kit));
    }
    if let Some(key) = reveal {
        cx.send(AppAction::RevealInBrowser { kit, key });
    }
    if let Some(key) = reveal_in_explorer {
        cx.send(BrowserCommand::Action {
            kit,
            action: if let Some(pane)=parts.views[kit].browser.folder_browsers.get(&key) {
                BrowserAction::OpenLooseFolderInExplorer {rel_path:pane.rel_path.clone()}
            } else {BrowserAction::OpenInExplorer(key)},
        });
    }
    if let Some(key) = discard {
        cx.send(AppAction::DiscardChanges { kit, key });
    }
    if let Some((key, pending)) = expand {
        parts.views[kit].pending_expand.insert(key, pending);
    }
    if let Some((keys,keep))=close_group {
        cx.send(AppAction::Close(PendingCloseAction::TabGroup {kit,keys,keep}));
    }
    for key in close_requests {
        cx.send(AppAction::Close(PendingCloseAction::Tab { kit, key }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_panes_are_told_apart_from_tags_and_folders() {
        for key in [BITMAP_LIBRARY_KEY, MODEL_LIBRARY_KEY, GIT_REVIEW_KEY, BLAM_KEY] {
            assert!(PaneKind::of(key).is_tool(), "{key} should take the close-only tab menu");
        }
        assert_eq!(PaneKind::of("objects\\weapons\\rifle\\assault_rifle.weapon"), PaneKind::Tag);
    }

    #[test]
    fn a_tab_groups_keys_are_read_from_its_tile_ids_in_order() {
        let mut tiles = egui_tiles::Tiles::<String>::default();
        let a = tiles.insert_pane("a".to_owned());
        let b = tiles.insert_pane("b".to_owned());
        let tabs = tiles.insert_tab_tile(vec![a, b]);
        assert_eq!(group_keys(&tiles, &[b, tabs, a]), vec!["b".to_owned(), "a".to_owned()]);
    }
}
