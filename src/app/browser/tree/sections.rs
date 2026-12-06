//! The Favorites section and the browser navigation sections.

use super::*;

/// What the Favorites section draws and how: [`draw_favorites`]' inputs.
#[derive(Clone, Copy)]
pub(in crate::app) struct Favorites<'a> {
    /// The favourite tags.
    pub(in crate::app) entries: &'a [TagEntry],
    /// The folder browser's entries, which a favourite folder's Extract
    /// menu walks.
    pub(in crate::app) folder_entries: &'a [TagEntry],
    pub(in crate::app) tags_root: Option<&'a Path>,
    pub(in crate::app) selected: Option<&'a str>,
    pub(in crate::app) filter: &'a str,
    pub(in crate::app) show_prefixes: bool,
    pub(in crate::app) double_click_to_open: bool,
    pub(in crate::app) favorite_keys: &'a HashSet<String>,
    pub(in crate::app) search_scope: BrowserSearchScope,
    pub(in crate::app) keywords: &'a std::collections::BTreeMap<String, Vec<String>>,
    pub(in crate::app) game: Option<GameId>,
}

pub(in crate::app) fn draw_favorites(
    ui: &mut Ui,
    favorites: Favorites<'_>,
) -> (Option<BrowserAction>, bool) {
    let Favorites {
        entries,
        folder_entries,
        tags_root,
        selected,
        filter,
        show_prefixes,
        double_click_to_open,
        favorite_keys,
        search_scope,
        keywords,
        game,
    } = favorites;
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
                if context_menu_icon_button(ui, ButtonIcon::Json, "Dump folder to JSON...").clicked() {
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
            let row_action = draw_entry_row(ui, entry, EntryRow {
                selected,
                show_prefixes,
                double_click_to_open,
                favorite_keys: Some(favorite_keys),
                reserve_disclosure: true,
                game,
                ..EntryRow::default()
            });
            if action.is_none() {
                action = row_action;
            }
        }
    });
    (action, true)
}

pub(super) fn show_favorites_section<R>(ui: &mut Ui, add_body: impl FnOnce(&mut Ui) -> R) -> egui::Response {
    show_browser_navigation_section(ui, "browser_favorites", "Favorites",
        ButtonIcon::FavouriteFilled, favourite_star(), add_body)
}

/// Bind the sidebar's collapsing headers to explicit preferences instead of
/// egui's transient widget memory, retaining normal collapse animations.
pub(in crate::app::browser) fn with_browser_section_state<R>(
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
