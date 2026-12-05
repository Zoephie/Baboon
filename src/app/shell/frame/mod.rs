//! Top-level windows, menus, dialogs, and frame composition for [`Baboon`].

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
const BROWSER_SEARCH_HEIGHT: f32 = 24.0;
const BROWSER_SEARCH_RADIUS: f32 = BROWSER_SEARCH_HEIGHT * 0.5;
const BROWSER_SEARCH_ICON_SIZE: f32 = 16.0;
const BROWSER_SEARCH_LEFT_PADDING: f32 = 4.0;
const BROWSER_SEARCH_ICON_TEXT_GAP: f32 = 8.0;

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

/// The shared browser search field. Its icon lives inside the 24-point pill so
/// the compact sidebar and a wide folder pane use exactly the same geometry.
/// `id_salt` names the box (its pane, its kit): see
/// [`browser_search_field_with_keywords`].
pub(in crate::app) fn browser_search_field(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut String,
    hint: &str,
) -> egui::Response {
    browser_search_field_with_keywords(ui, id_salt, value, &mut Vec::new(), hint, None, false)
}

/// What a search box reads to suggest keywords: the kit's keywords and the
/// shared list's spelling, colours and order.
pub(in crate::app) type KeywordReads<'a> = (
    &'a crate::core::keywords::KeywordStore,
    &'a crate::core::keyword_catalog::KeywordCatalog,
);

/// [`browser_search_field`] with keyword pills: `pills` show inside the box
/// ahead of the text, each with its own ×, and Backspace in an empty box
/// takes off the last. `keywords` gives the pills their spelling and colour;
/// with `suggest` too (the Keywords scope is on), the word being typed
/// suggests matching keywords, and picking one makes it a pill.
///
/// The box's state (focus, caret, the highlighted suggestion) is keyed by
/// `id_salt`, which must name this box among all others (its pane and kit),
/// not by where it lands in the layout. A folder pane draws its box in one of
/// two places depending on its width, and a layout-derived id dropped the text
/// being typed whenever the pane crossed that width.
pub(in crate::app) fn browser_search_field_with_keywords(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut String,
    pills: &mut Vec<String>,
    hint: &str,
    keywords: Option<KeywordReads<'_>>,
    suggest: bool,
) -> egui::Response {
    const PILL_HEIGHT: f32 = 18.0;
    const PILL_REMOVE: f32 = 16.0;
    let id = egui::Id::unique(("browser_search", id_salt));
    let width = ui.available_width().max(BROWSER_SEARCH_HEIGHT);
    let (rect, background_response) =
        ui.allocate_exact_size(Vec2::new(width, BROWSER_SEARCH_HEIGHT), Sense::hover());
    ui.painter()
        .rect_filled(rect, BROWSER_SEARCH_RADIUS, browser_search_bg());

    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(
            rect.left() + BROWSER_SEARCH_LEFT_PADDING,
            rect.center().y - BROWSER_SEARCH_ICON_SIZE * 0.5,
        ),
        Vec2::splat(BROWSER_SEARCH_ICON_SIZE),
    );
    // Muted as the hint text is.
    paint_button_icon_at(ui, ButtonIcon::SearchBar, icon_rect, text_dark().gamma_multiply(0.5));
    let icon_response = ui.interact(
        icon_rect,
        id.with("search_icon"),
        Sense::click(),
    );

    let clear_rect = egui::Rect::from_center_size(
        egui::pos2(
            rect.right() - BROWSER_SEARCH_LEFT_PADDING - BROWSER_SEARCH_ICON_SIZE * 0.5,
            rect.center().y,
        ),
        Vec2::splat(BROWSER_SEARCH_ICON_SIZE),
    );

    let edit_id = id.with("search_text");
    // Backspace in an empty box takes off the last pill, before the text
    // edit sees the key.
    let edit_focused = ui.memory(|memory| memory.has_focus(edit_id));
    let mut pills_changed = false;
    if edit_focused
        && value.is_empty()
        && !pills.is_empty()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Backspace))
    {
        pills.pop();
        pills_changed = true;
    }
    let mut x = icon_rect.right() + BROWSER_SEARCH_ICON_TEXT_GAP;
    let pill_font = FontId::proportional(12.0);
    let mut removed = None;
    let mut hidden_from = None;
    for (index, pill) in pills.iter().enumerate() {
        let (label, colour) = match keywords {
            Some((_, catalog)) => (catalog.display(pill), catalog.colour(pill)),
            None => (pill.as_str(), None),
        };
        let pill_width = crate::app::ui_kit::keyword_pill_width(
            ui.painter(),
            label,
            &pill_font,
            PILL_REMOVE + 2.0,
        );
        // Keep room for some text after the pills.
        if x + pill_width > clear_rect.left() - 60.0 {
            hidden_from = Some(index);
            break;
        }
        let pill_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - PILL_HEIGHT / 2.0),
            Vec2::new(pill_width, PILL_HEIGHT),
        );
        crate::app::ui_kit::paint_keyword_pill(ui.painter(), pill_rect, label, &pill_font, colour);
        let remove_rect = egui::Rect::from_center_size(
            egui::pos2(pill_rect.right() - PILL_REMOVE / 2.0 - 1.0, pill_rect.center().y),
            Vec2::splat(14.0),
        );
        let remove = ui
            .interact(remove_rect, id.with(("remove_pill", index)), Sense::click())
            .on_hover_text("Remove keyword from search");
        crate::app::ui_kit::paint_close_control(ui, &remove);
        if remove.clicked() {
            removed = Some(index);
        }
        x = pill_rect.right() + 4.0;
    }
    // The pills that did not fit still filter the results, so say so: a chip
    // counting them, listing them on hover.
    if let Some(from) = hidden_from {
        let label = format!("+{}", pills.len() - from);
        let chip_width = crate::app::ui_kit::keyword_pill_width(ui.painter(), &label, &pill_font, 0.0);
        let chip_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - PILL_HEIGHT / 2.0),
            Vec2::new(chip_width, PILL_HEIGHT),
        );
        crate::app::ui_kit::paint_keyword_pill(ui.painter(), chip_rect, &label, &pill_font, None);
        ui.interact(chip_rect, id.with("hidden_pills"), Sense::hover())
            .on_hover_ui(|ui| {
                ui.label("Also searching for:");
                for pill in &pills[from..] {
                    let label = keywords.map_or(pill.as_str(), |(_, catalog)| catalog.display(pill));
                    ui.label(label);
                }
            });
        x = chip_rect.right() + 4.0;
    }
    if let Some(index) = removed {
        pills.remove(index);
        pills_changed = true;
    }
    let edit_rect = egui::Rect::from_min_max(
        egui::pos2(x, rect.top()),
        egui::pos2(clear_rect.left() - BROWSER_SEARCH_ICON_TEXT_GAP, rect.bottom()),
    );
    let hint = if pills.is_empty() { hint } else { "" };
    let suggestions_id = edit_id.with("keyword_suggestions");
    // While suggestions show, Tab picks one rather than moving on.
    let suggesting = suggest && keywords.is_some() && keyword_list_holds_tab(ui, suggestions_id, value);
    let edit_response = ui.put(
        edit_rect,
        crate::app::ui_kit::singleline_text_edit(value)
            .id(edit_id)
            .lock_focus(suggesting)
            .hint_text(placeholder_text(hint))
            .text_color(text_dark())
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::same(0))
            .vertical_align(egui::Align::Center)
            .min_size(edit_rect.size()),
    );
    if icon_response.clicked() {
        edit_response.request_focus();
    }
    let mut response = background_response
        .union(icon_response)
        .union(edit_response.clone());
    if pills_changed {
        edit_response.request_focus();
        response.mark_changed();
    }
    // The word being typed suggests keywords; picking one makes it a pill.
    //
    // Only while the suggestions can act: the words it looks at are read to be turned into
    // a pill the user is on their way to typing. Every keyword-scoped pane paints this box,
    // so the old unconditional version walked the kit's keywords and the whole shared
    // catalog on every frame they were on screen (the audit's WP02b-02, with the cheap
    // probe below). Focus alone is not the gate: Enter on a highlighted suggestion and a
    // click on the list both land in a frame where the box has just lost the keyboard.
    let live = KeywordSuggestionFrame::read(ui, suggestions_id, &edit_response).live();
    let mut listed = false;
    if let Some((store, catalog)) = keywords.filter(|_| suggest && live) {
        // The longest run of typed words, at the end, that some keyword
        // matches: "to be d" can be one keyword, and "elite wi" text then
        // a keyword.
        let starts = std::iter::once(0).chain(
            value
                .char_indices()
                .filter(|(_, c)| c.is_whitespace())
                .map(|(at, c)| at + c.len_utf8()),
        );
        let mut start = value.len();
        for candidate in starts {
            let fragment = value[candidate..].trim();
            if !fragment.is_empty()
                && store.any_match(fragment, pills, catalog.keyword_names())
            {
                start = candidate;
                break;
            }
        }
        let mut word = value[start..].trim().to_owned();
        if !word.is_empty() && !word.starts_with('^') && !word.contains('|') {
            listed = true;
            let picked = draw_keyword_suggestions(
                ui,
                suggestions_id,
                &edit_response,
                rect,
                store,
                catalog,
                pills,
                &mut word,
            );
            let entered = edit_response.lost_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter));
            // Tab fills the word in: in a search box, that picks it, even
            // when the word was already typed exactly as the keyword is.
            let keyword = match picked {
                KeywordPick::Clicked(keyword) | KeywordPick::Completed(keyword) => Some(keyword),
                KeywordPick::Highlighted(keyword) if entered => Some(keyword),
                _ => None,
            };
            if let Some(keyword) = keyword {
                value.truncate(start);
                let kept = value.trim_end().len();
                value.truncate(kept);
                if !pills.contains(&keyword) {
                    pills.push(keyword);
                }
                // The list was for the word that just became a pill; left up,
                // it would hold Tab in the box for another frame.
                forget_keyword_suggestions(ui, suggestions_id);
                // The word was cut off the text, so the caret goes to the end
                // of what is left rather than staying where the word ended.
                place_caret_at_end(ui.ctx(), edit_id, value);
                edit_response.request_focus();
                response.mark_changed();
            }
        }
    }
    // No list this frame (nothing typed, a regex, an alternation, or the box
    // let go): last frame's list must not keep holding Tab in the box.
    if suggest && keywords.is_some() && !listed {
        forget_keyword_suggestions(ui, suggestions_id);
    }
    if !value.is_empty() || !pills.is_empty() {
        let clear = search_clear_control_at(
            ui,
            clear_rect,
            edit_response.id.with("clear_search"),
        );
        if clear.clicked() {
            value.clear();
            pills.clear();
            edit_response.request_focus();
            response.mark_changed();
        }
        response = response.union(clear);
    }
    ui.painter().rect_stroke(
        rect,
        BROWSER_SEARCH_RADIUS,
        pane_header_input_stroke(ui, response.hovered(), edit_response.has_focus()),
        egui::StrokeKind::Middle,
    );
    response
}

pub(in crate::app) fn browser_favorites_divider(ui: &mut Ui, favorites_visible: bool) {
    if favorites_visible {
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
    }
}

/// A tab connected to the surface below it: round above, open along the bottom.
pub(in crate::app) fn paint_connected_tab(ui: &Ui, rect: egui::Rect, fill: Color32, active: bool, focused: bool) {
    let corners = egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
    // Cover the bar's baseline with an opaque area, rather than an
    // antialiased stroke laid over another stroke at a fractional pixel.
    let filled = if active { rect.with_max_y(rect.bottom() + 1.0) } else { rect };
    ui.painter().rect_filled(filled, corners, fill);
    if active {
        // An open outline has no bottom edge to bleed through the page join.
        let r = rect.shrink(0.5);
        let radius = 3.5;
        let mut points = vec![r.left_bottom(), egui::pos2(r.left(), r.top() + radius)];
        for (center, start) in [
            (egui::pos2(r.left() + radius, r.top() + radius), std::f32::consts::PI),
            (egui::pos2(r.right() - radius, r.top() + radius), 1.5 * std::f32::consts::PI),
        ] {
            for step in 0..=6 {
                let angle = start + step as f32 * std::f32::consts::FRAC_PI_2 / 6.0;
                points.push(center + egui::vec2(angle.cos(), angle.sin()) * radius);
            }
        }
        points.push(r.right_bottom());
        let border = if focused { focused_tab_border() } else { grid_line() };
        ui.painter().add(egui::Shape::line(points, Stroke::new(1.0, border)));
    }
}

/// Leave the active tab's opening out of the page outline entirely.
pub(in crate::app) fn paint_page_outline(
    ui: &Ui, rect: egui::Rect, corners: egui::CornerRadius, tab: Option<&egui::Rect>, focused: bool,
) {
    let stroke = Stroke::new(1.0, if focused { focused_tab_border() } else { grid_line() });
    let Some(tab) = tab else {
        ui.painter().rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside);
        return;
    };
    let opening = egui::Rect::from_min_max(
        egui::pos2((tab.left() + 1.0).max(rect.left()), rect.top() - 2.0),
        egui::pos2((tab.right() - 1.0).min(rect.right()), rect.top() + 2.0),
    );
    for clip in page_outline_clips(rect, opening) {
        ui.painter().with_clip_rect(ui.clip_rect().intersect(clip.expand(0.01)))
            .rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside);
    }
}

/// Where [`paint_page_outline`] strokes the page round a tab's `opening`:
/// everything below it, and the strips of the top band either side of it.
/// The three do not overlap, so no stretch of the outline is stroked twice;
/// with a translucent theme border a doubled stretch would blend darker.
pub(in crate::app) fn page_outline_clips(rect: egui::Rect, opening: egui::Rect) -> [egui::Rect; 3] {
    [
        rect.with_min_y(opening.bottom()),
        rect.with_max_x(opening.left()).with_max_y(opening.bottom()),
        rect.with_min_x(opening.right()).with_max_y(opening.bottom()),
    ]
}

/// The tile library owns resizing; this grip only advertises the same handle.
pub(in crate::app) fn paint_kit_split_grips(ui: &Ui, tree: &egui_tiles::Tree<KitId>) {
    let root_top = tree.root().and_then(|id| tree.tiles.rect(id)).map(|rect| rect.top());
    let toolbar_bottom = window_work_area(ui.ctx()).top();
    for (id, tile) in tree.tiles.iter() {
        let egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear)) = tile else { continue };
        let Some(parent) = tree.tiles.rect(*id) else { continue };
        let rects = linear.children.iter().filter_map(|id| tree.tiles.rect(*id)).collect::<Vec<_>>();
        for pair in rects.windows(2) {
            let horizontal = linear.dir == egui_tiles::LinearDir::Horizontal;
            let center = if horizontal {
                egui::pos2((pair[0].right() + pair[1].left()) * 0.5, pair[0].center().y)
            } else {
                egui::pos2(pair[0].center().x, (pair[0].bottom() + pair[1].top()) * 0.5)
            };
            let size = if horizontal { egui::vec2(4.0, 96.0) } else { egui::vec2(96.0, 4.0) };
            // Match the tile library's full-length resize target, rather than
            // requiring the pointer to be directly over the visible grip.
            let hit_size = if horizontal {
                egui::vec2(2.0 * ui.style().interaction.resize_grab_radius_side, parent.height())
            } else {
                egui::vec2(parent.width(), 2.0 * ui.style().interaction.resize_grab_radius_side)
            };
            let hovered = ui.rect_contains_pointer(egui::Rect::from_center_size(center, hit_size));
            if horizontal && root_top.is_some_and(|top| (parent.top() - top).abs() < 0.5)
                && toolbar_bottom < parent.top()
            {
                // The workspace's top inset gives its tabs breathing room;
                // carry top-row split dividers through that inset to the toolbar.
                let mut painter = ui.painter().clone();
                painter.set_clip_rect(ui.clip_rect().with_min_y(toolbar_bottom)
                    .intersect(ui.ctx().content_rect()));
                let divider_color = if hovered && ui.input(|input| input.pointer.primary_down()) {
                    text_dark()
                } else if hovered { subtle_dark() } else { grid_line() };
                painter.vline(center.x, toolbar_bottom..=parent.top(), Stroke::new(2.0, divider_color));
            }
            let color = if hovered {
                text_strong()
            } else { subtle_dark() };
            ui.painter().rect_filled(egui::Rect::from_center_size(center, size), 2.0, color);
        }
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

/// Mouse wheel over a tile tab bar scrolls it sideways.
///
/// `egui_tiles` keeps a per-bar scroll offset and shows arrow buttons when the
/// tabs overflow, but the bar itself ignores the wheel. Vertical wheel motion
/// maps onto the horizontal offset (up = left, down = right, matching how
/// browsers treat their tab strips), and sideways wheel/touchpad motion passes
/// through directly. Called from `top_bar_right_ui`, which runs before the bar
/// clamps the offset to the content, so no clamping is needed here.
pub(in crate::app) fn wheel_scroll_tab_bar(ui: &Ui, scroll_offset: &mut f32) {
    if !ui.rect_contains_pointer(ui.max_rect()) {
        return;
    }
    let delta = ui.input(|input| input.smooth_scroll_delta);
    *scroll_offset -= delta.x + delta.y;
}

pub(in crate::app) fn editing_kit_menu_shortcuts() -> impl Iterator<Item = EditingKitShortcut> {
    EDITING_KIT_SHORTCUTS.into_iter().rev()
}

pub(in crate::app) fn visible_builtin_editing_kit_shortcuts(
    validation: &EditingKitValidationCache,
) -> Vec<EditingKitShortcut> {
    editing_kit_menu_shortcuts()
        .filter(|shortcut| validation.builtin(*shortcut).layout().is_some())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum EditingKitMenuEntry {
    // Boxed: a profile is hundreds of bytes (more on Windows), a built-in a few.
    Custom(Box<CustomEditingKitProfile>),
    BuiltIn(EditingKitShortcut),
}

pub(in crate::app) fn visible_editing_kit_menu_entries(
    profiles: &[CustomEditingKitProfile],
    validation: &EditingKitValidationCache,
) -> Vec<EditingKitMenuEntry> {
    profiles
        .iter()
        .cloned()
        .map(|profile| EditingKitMenuEntry::Custom(Box::new(profile)))
        .chain(
            visible_builtin_editing_kit_shortcuts(validation)
                .into_iter()
                .map(EditingKitMenuEntry::BuiltIn),
        )
        .collect()
}

pub(in crate::app) const EDITING_KIT_MENU_MIN_WIDTH: f32 = 240.0;
const EDITING_KIT_MENU_ICON_SIZE: f32 = 24.0;
const EDITING_KIT_MENU_HORIZONTAL_PADDING: f32 = 8.0;
const EDITING_KIT_MENU_ICON_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug)]
struct EditingKitMenuRowLayout {
    label_rect: egui::Rect,
    icon_rect: egui::Rect,
}

fn editing_kit_menu_row_layout(row_rect: egui::Rect) -> EditingKitMenuRowLayout {
    let content = row_rect.shrink2(Vec2::new(EDITING_KIT_MENU_HORIZONTAL_PADDING, 2.0));
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(
            content.left() + EDITING_KIT_MENU_ICON_SIZE * 0.5,
            content.center().y,
        ),
        Vec2::splat(EDITING_KIT_MENU_ICON_SIZE),
    );
    let label_rect = egui::Rect::from_min_max(
        egui::pos2(icon_rect.right() + EDITING_KIT_MENU_ICON_GAP, content.min.y),
        content.max,
    );
    EditingKitMenuRowLayout {
        label_rect,
        icon_rect,
    }
}

pub(in crate::app) fn editing_kit_title_text(
    ui: &Ui,
    name: &str,
    read_only: bool,
    size: f32,
    bold: bool,
) -> egui::WidgetText {
    editing_kit_title_text_with_style(ui.style(), name, read_only, size, bold)
}

pub(in crate::app) fn editing_kit_title_text_with_style(
    style: &egui::Style,
    name: &str,
    read_only: bool,
    size: f32,
    bold: bool,
) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    let mut title = RichText::new(name).size(size).color(text_dark());
    if bold {
        title = title.strong();
    }
    title.append_to(
        &mut job,
        style,
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    if read_only {
        RichText::new(" (read-only)")
            .size(size)
            .color(text_dark().gamma_multiply(0.5))
            .append_to(
                &mut job,
                style,
                egui::FontSelection::Default,
                egui::Align::Center,
            );
    }
    job.into()
}

pub(in crate::app) fn editing_kit_menu_row_with_read_only(
    ui: &mut Ui,
    label: &str,
    fallback: &str,
    texture: Option<&egui::TextureHandle>,
    default_project_icon: bool,
    enabled: bool,
    read_only: bool,
) -> egui::Response {
    let row_height = ui
        .spacing()
        .interact_size
        .y
        .max(EDITING_KIT_MENU_ICON_SIZE + 4.0);
    let response = ui.add_enabled(
        enabled,
        egui::Button::new("").min_size(Vec2::new(EDITING_KIT_MENU_MIN_WIDTH, row_height)),
    );
    // `add_enabled` disables only the button, not `ui`, so the row's own
    // `enabled` is what the accessibility tree and the paint below must read.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let layout = editing_kit_menu_row_layout(response.rect);
    // A kit that fails validation is muted like the read-only suffix, so it
    // does not look exactly like a row that can be picked.
    let text_color = if enabled { text_dark() } else { text_dark().gamma_multiply(0.5) };
    let icon_tint = if enabled { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.5) };
    let title = editing_kit_title_text(
        ui,
        label,
        read_only,
        TextStyle::Button.resolve(ui.style()).size,
        false,
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let title_position = layout.label_rect.left_center() - Vec2::new(0.0, title.size().y * 0.5);
    let label_painter = ui.painter().with_clip_rect(layout.label_rect);
    // The title's sections carry their own colours, which a plain galley
    // paint keeps; a disabled row overrides them all.
    if enabled {
        label_painter.galley(title_position, title, text_color);
    } else {
        label_painter.galley_with_override_text_color(title_position, title, text_color);
    }
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            layout.icon_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            icon_tint,
        );
    } else if default_project_icon {
        paint_button_icon_at(ui, ButtonIcon::FolderOpen, layout.icon_rect, text_color);
    } else {
        ui.painter().with_clip_rect(layout.icon_rect).text(
            layout.icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            fallback,
            egui::FontId::proportional(8.0),
            text_color,
        );
    }
    response
}

pub(in crate::app) fn terminal_line_color(severity: TerminalLineSeverity) -> Color32 {
    match severity {
        TerminalLineSeverity::Normal | TerminalLineSeverity::Summary => {
            terminal_text()
        }
        TerminalLineSeverity::Warning => terminal_warning_text(),
        TerminalLineSeverity::Error => terminal_error_text(),
        TerminalLineSeverity::Success => terminal_success_text(),
    }
}

pub(in crate::app) fn terminal_line_is_strong(severity: TerminalLineSeverity) -> bool {
    matches!(
        severity,
        TerminalLineSeverity::Error | TerminalLineSeverity::Summary
    )
}

pub(in crate::app) fn draw_index_progress_bar(ui: &mut Ui, width: f32, fraction: Option<f32>, text: &str) {
    let size = egui::vec2(width, 18.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let radius = 6.0;
    let bg = progress_track();
    let fill = progress_fill();
    ui.painter().rect_filled(rect, radius, bg);
    if let Some(fraction) = fraction {
        let fill_width = rect.width() * fraction.clamp(0.0, 1.0);
        if fill_width > 0.0 {
            let fill_rect = egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.left() + fill_width, rect.bottom()),
            );
            ui.painter().rect_filled(fill_rect, radius, fill);
        }
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::TextStyle::Small.resolve(ui.style()),
        text_dark(),
    );
}

/// The kit's game card: emblem, game name, and source path.
///
/// Fills the sidebar width with a fixed-height banner. Source paths wrap to
/// at most three lines. Break opportunities after path separators keep Windows
/// paths readable without changing the text the user sees.
/// `texture` is the banner [`Baboon::workspace_banner_texture`] resolved for
/// this game and profile; resolving it can load it, so it is done before the
/// draw. `read_only` is the kit's own answer from
/// [`Model::editing_kit_is_read_only`], the rule saving obeys, so the banner
/// can never say read-only while a save goes through, or the reverse.
pub(in crate::app) fn draw_game_banner_header(
    ui: &mut Ui,
    model: &Model,
    texture: Option<&egui::TextureHandle>,
    game: GameId,
    path_label: &str,
    profile_id: Option<&str>,
    read_only: bool,
) {
    // Borrowed when a profile names the kit, so only the fallback title is
    // formatted each frame.
    let title: std::borrow::Cow<'_, str> = profile_id
        .and_then(|id| {
            model.prefs
                .custom_editing_kit_profiles
                .iter()
                .find(|profile| profile.id == id)
                .map(|profile| std::borrow::Cow::Borrowed(profile.name.as_str()))
        })
        .unwrap_or_else(|| {
            std::borrow::Cow::Owned(format!(
                "Tags - {} ({})",
                game.display_name(),
                game_platform_label(game)
            ))
        });
    draw_kit_banner_tile(ui, &title, path_label, texture, read_only);
}

/// Used by the kit browser and the live editing-kit form preview.
pub(in crate::app) fn draw_kit_banner_tile(
    ui: &mut Ui,
    title_label: &str,
    path_label: &str,
    texture: Option<&egui::TextureHandle>,
    read_only: bool,
) {
    const EMBLEM: f32 = 72.0;
    const MARGIN: f32 = 8.0;
    const GAP: f32 = 8.0;
    const TITLE_TOP: f32 = 8.0;
    let card_width = ui.available_width();
    let text_width = (card_width - MARGIN * 2.0 - EMBLEM - GAP).max(1.0);
    let title = editing_kit_title_text(ui, title_label, read_only, 14.0, true).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_width,
        TextStyle::Body,
    );
    // Whole folders move between rows as the pane resizes, each row after
    // the first starting at a separator; only a folder wider than the row
    // breaks inside itself.
    let path_font = TextStyle::Small.resolve(ui.style());
    // Splitting re-measures every folder, and the card draws every frame for
    // each visible sidebar; the rows change only with the path, the width or
    // the font, so they are kept until one of those does.
    let rows_id = egui::Id::unique(("kit_banner_path_rows", path_label));
    let rows_key = (text_width.to_bits(), ui.ctx().pixels_per_point().to_bits(), path_font.clone());
    let cached = ui
        .data(|data| data.get_temp::<((u32, u32, FontId), String)>(rows_id))
        .filter(|(key, _)| *key == rows_key);
    let path_rows = match cached {
        Some((_, rows)) => rows,
        None => {
            let rows = ui.fonts_mut(|fonts| {
                path_rows_at_separators(path_label, text_width, |text| {
                    fonts.layout_no_wrap(text.to_owned(), path_font.clone(), Color32::WHITE).size().x
                })
            });
            ui.data_mut(|data| data.insert_temp(rows_id, (rows_key, rows.clone())));
            rows
        }
    };
    let mut path_job = egui::text::LayoutJob::default();
    RichText::new(path_rows).color(subtle_dark()).small().append_to(
        &mut path_job, ui.style(), egui::FontSelection::Style(TextStyle::Small), egui::Align::Min,
    );
    path_job.wrap.max_width = text_width;
    path_job.wrap.max_rows = 3;
    path_job.wrap.break_anywhere = true;
    let path = ui.fonts_mut(|fonts| fonts.layout_job(path_job));

    let card_height = MARGIN * 2.0 + EMBLEM;
    let (full, response) = ui.allocate_exact_size(Vec2::new(card_width, card_height), Sense::hover());
    // Formatted only while the tooltip shows, not every frame the card does.
    response.on_hover_ui(|ui| {
        ui.label(format!("{title_label}{}\n{path_label}", if read_only { " (read-only)" } else { "" }));
    });

    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, foundation_documentation_bg());
    if let Some(texture) = texture {
        painter.image(
            texture.id(),
            egui::Rect::from_min_size(full.min + Vec2::splat(MARGIN), Vec2::splat(EMBLEM)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    let text_x = full.min.x + MARGIN + EMBLEM + GAP;
    let title_y = full.min.y + MARGIN + TITLE_TOP;
    let text_painter = painter.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(text_x, title_y), full.max - Vec2::splat(MARGIN),
    ).intersect(full));
    text_painter.galley(egui::pos2(text_x, title_y), title.clone(), text_dark());
    text_painter.galley(
        egui::pos2(text_x, title_y + title.size().y),
        path,
        subtle_dark(),
    );
}

/// `path` in rows no wider than `width`, as `measure` sizes text: each row
/// after the first starts at a `\` or `/`, so folder names stay whole.
pub(in crate::app) fn path_rows_at_separators(
    path: &str,
    width: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> String {
    let mut segments = Vec::new();
    let mut start = 0;
    for (at, character) in path.char_indices() {
        if matches!(character, '\\' | '/') && at > start {
            segments.push(&path[start..at]);
            start = at;
        }
    }
    segments.push(&path[start..]);
    let mut rows = String::with_capacity(path.len() + 4);
    let mut row = String::new();
    for segment in segments {
        let joined = format!("{row}{segment}");
        if row.is_empty() || measure(&joined) <= width {
            row = joined;
        } else {
            rows.push_str(&row);
            rows.push('\n');
            segment.clone_into(&mut row);
        }
    }
    rows.push_str(&row);
    rows
}

pub(in crate::app) fn monitor_commands_for_game(game: Option<GameId>) -> &'static [&'static str] {
    game
        .map_or(&[], GameFacts::monitor_commands)
}

/// `probe`'s answer, re-asked at most once a second.
///
/// For file-system questions the UI asks every frame — is a tool there, does
/// an output exist. Each is a stat, and on a slow or network drive a stat per
/// frame is a stall per frame. A file created or deleted outside Baboon shows
/// up within the second. Keyed by `key` in egui's memory.
pub(in crate::app) fn recheck_cached<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    key: impl std::hash::Hash + std::fmt::Debug,
    probe: impl FnOnce() -> T,
) -> T {
    const RECHECK_SECONDS: f64 = 1.0;
    let key = egui::Id::unique(("recheck_cached", key));
    let now = ctx.input(|input| input.time);
    if let Some((value, checked_at)) = ctx.data(|data| data.get_temp::<(T, f64)>(key))
        && (0.0..RECHECK_SECONDS).contains(&(now - checked_at))
    {
        return value;
    }
    let value = probe();
    ctx.data_mut(|data| data.insert_temp(key, (value.clone(), now)));
    value
}

/// Whether `path` is a file, re-checked at most once a second.
pub(in crate::app) fn is_file_cached(ctx: &egui::Context, path: &std::path::Path) -> bool {
    recheck_cached(ctx, ("is_file", path), || path.is_file())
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

fn keyword_pill(
    ui: &mut Ui,
    tag_key: &str,
    keyword: &str,
    catalog: &crate::core::keyword_catalog::KeywordCatalog,
) -> bool {
    const REMOVE_WIDTH: f32 = 20.0;
    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let label = catalog.display(keyword);
    let colour = catalog.colour(keyword);
    let width = crate::app::ui_kit::keyword_pill_width(
        ui.painter(),
        label,
        &font_id,
        REMOVE_WIDTH + 4.0,
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, BUTTON_HEIGHT), Sense::hover());
    crate::app::ui_kit::paint_keyword_pill(ui.painter(), rect, label, &font_id, colour);

    // The tabs' close button, shown while the pointer is on the keyword;
    // only the button itself removes it.
    let remove_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - REMOVE_WIDTH / 2.0 - 2.0, rect.center().y),
        Vec2::splat(16.0),
    );
    let remove = ui
        .interact(
            remove_rect,
            ui.make_persistent_id(("keyword_remove", tag_key, keyword)),
            Sense::click(),
        )
        .on_hover_text("Remove keyword");
    if ui.rect_contains_pointer(rect) || remove.has_focus() {
        crate::app::ui_kit::paint_close_control(ui, &remove);
    }
    remove.clicked()
}

impl eframe::App for Baboon {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.native_clock = raw_input.time;
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.run_logic(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw_root_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A quit that never asks the window to close (macOS Cmd+Q) skips the
        // close request, which is where waiting checkpoints are otherwise flushed.
        self.flush_all_chimp_checkpoints();
        // The per-frame prefs write is throttled; whatever changed in the last
        // second would otherwise be lost.
        self.persist_prefs_if_changed();
        self.window_state.persist_now();
        self.save_keyword_sidecars();
        self.persist_session_on_exit();
    }
}

impl Baboon {
    /// One whole application frame while the window shows: what eframe runs,
    /// `App::logic` and then `App::ui`. For headless tests, which cannot
    /// build the `eframe::Frame` those take and need not, since nothing here
    /// uses one — so they drive exactly the frame the window does.
    #[cfg(test)]
    pub(crate) fn run_frame(&mut self, ui: &mut egui::Ui) {
        self.run_logic(&ui.ctx().clone());
        self.draw_root_ui(ui);
    }

    /// The part of a frame that needs no UI. eframe runs it before the UI,
    /// and on its own while the window is minimized or covered, when there is
    /// no UI pass at all; so background work keeps landing, saves keep being
    /// written and closing the window still asks first.
    pub(crate) fn run_logic(&mut self, ctx: &egui::Context) {
        // While the window is hidden egui's clock stays at the last frame
        // shown, and every timer below reads it.
        if let Some(now) = self.native_clock.take() {
            ctx.input_mut(|input| input.time = input.time.max(now));
        }
        self.window_state.observe(ctx);
        if self.dialogs.get::<FirstRunWizardState>().is_none() {
            self.process_worker_messages(ctx);
            self.check_open_tags_on_focus(ctx);
            self.check_open_tags_on_watch(ctx);
            self.run_due_git_review_refreshes(ctx);
            self.check_previews_for_unsaved_edits(ctx);
            self.expire_status(ctx);
        }
        // Raised by the previous frame, whose UI has since committed any edit
        // that was still focused, so the action sees it.
        self.run_deferred_file_action(ctx);
        self.save_keyword_sidecars();
        if self.dialogs.get::<FirstRunWizardState>().is_none() {
            // Defers the close, so the UI commits a focused edit before the
            // next frame decides whether there is anything to save.
            self.handle_app_close_request(ctx);
            self.persist_prefs_throttled(ctx.input(|input| input.time));
        }
        // A container write whose workspace closed while it was in flight left
        // a mapping released and an Unreal package mount idle. Nothing else
        // would ever put those back.
        self.sweep_container_write_leases(ctx);
        self.maybe_autosave_campaign_projects(ctx);
        // Every kit, not only one whose Chimp workspace is on screen: a
        // checkpoint waiting on a workspace the user switched away from would
        // otherwise wait until they came back.
        for kit_index in 0..self.model.kits.len() {
            self.run_due_chimp_checkpoints(kit_index, ctx);
        }
    }
}

/// Per-tag keyword chips (add via Enter/Add, remove via the chip button).
/// Keywords live in an external sidecar, not the tag binary. Adding and
/// removing are commands; the draft being typed is this pane's own.
///
/// `pane` identifies the pane drawing the bar, taken where the pane's layout
/// does not yet depend on its width. Both panes place the bar in one of two
/// spots depending on that width, so ids taken from the bar's own scope
/// changed when the pane crossed the breakpoint: the box came up empty and
/// lost the keyboard.
pub(in crate::app) fn draw_keyword_bar(cx: &Ctx, ui: &mut Ui, kit_index: usize, tag_key: &str, pane: egui::Id) {
    let kit = cx.model.kits[kit_index].id;
    let draft_id = keyword_draft_id(pane, tag_key);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new("Keywords:").color(subtle_dark()));
        let catalog = &cx.model.keyword_catalog;
        // Borrowed: the pills only read them, and the suggestions below only
        // need the tag's keywords as a set to leave out, in any order.
        let existing = cx.model.kits[kit_index].keywords.keywords(tag_key);
        let mut remove: Option<String> = None;
        for keyword in catalog.ordered_borrowed(existing) {
            if keyword_pill(ui, tag_key, keyword, catalog) {
                remove = Some(keyword.to_owned());
            }
        }
        if let Some(keyword) = remove {
            cx.send(BrowserCommand::RemoveKeyword {
                kit,
                key: tag_key.to_owned(),
                keyword,
            });
        }
        // The draft is this pane's own. It used to be one field on the app,
        // so text typed into one pane's box showed in every other pane.
        let mut draft = ui
            .data(|data| data.get_temp::<String>(draft_id))
            .unwrap_or_default();
        let suggesting = keyword_list_holds_tab(ui, draft_id, &draft);
        let keyword_field = Frame::NONE
            .fill(browser_search_bg())
            .corner_radius(egui::CornerRadius::same((BUTTON_HEIGHT / 2.0) as u8))
            .inner_margin(egui::Margin { left: 8, right: 2, top: 2, bottom: 2 })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.spacing_mut().interact_size.y = 20.0;
                ui.set_height(20.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        crate::app::ui_kit::singleline_text_edit(&mut draft)
                            .id(draft_id.with("edit"))
                            // While suggestions show, Tab fills one in rather
                            // than moving on.
                            .lock_focus(suggesting)
                            .hint_text(placeholder_text("add keyword"))
                            .desired_width(120.0)
                            .frame(egui::Frame::NONE),
                    );
                    let add_response = ui
                        .scope(|ui| {
                            ui.spacing_mut().interact_size = Vec2::splat(20.0);
                            ui.add(
                                egui::Button::new("")
                                    .min_size(Vec2::splat(20.0))
                                    .corner_radius(egui::CornerRadius::same(10)),
                            )
                        })
                        .inner;
                    let add_icon_rect = egui::Rect::from_center_size(
                        add_response.rect.center(),
                        Vec2::splat(BUTTON_ICON_SIZE),
                    );
                    paint_button_icon_at(ui, ButtonIcon::Add, add_icon_rect, text_dark());
                    let add_clicked = add_response.on_hover_text("Add keyword").clicked();
                    (resp, add_clicked)
                })
                .inner
            });
        let (resp, add_clicked) = keyword_field.inner;
        ui.painter().rect_stroke(
            keyword_field.response.rect,
            egui::CornerRadius::same((BUTTON_HEIGHT / 2.0) as u8),
            pane_header_input_stroke(
                ui,
                keyword_field.response.hovered() || resp.hovered(),
                resp.has_focus(),
            ),
            egui::StrokeKind::Middle,
        );
        let submitted = lost_focus_once(&resp) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut draft_changed = resp.changed();
        let picked = draw_keyword_suggestions(
            ui,
            draft_id,
            &resp,
            keyword_field.response.rect,
            &cx.model.kits[kit_index].keywords,
            &cx.model.keyword_catalog,
            existing,
            &mut draft,
        );
        if let KeywordPick::Completed(_) = &picked {
            // Tab filled the draft in; the caret goes after it.
            place_caret_at_end(ui.ctx(), resp.id, &draft);
            draft_changed = true;
        }
        // Enter takes the highlighted suggestion, if there is one.
        let keyword = match picked {
            KeywordPick::Clicked(keyword) => Some(keyword),
            KeywordPick::Highlighted(keyword) if submitted => Some(keyword),
            _ if add_clicked || submitted => Some(draft.clone()),
            _ => None,
        };
        if let Some(keyword) = keyword.filter(|keyword| !keyword.trim().is_empty()) {
            cx.send(BrowserCommand::AddKeyword {
                kit,
                key: tag_key.to_owned(),
                keyword,
            });
            draft.clear();
            draft_changed = true;
        }
        // Written back only when it moved, rather than every frame for every
        // open pane.
        if draft_changed {
            ui.data_mut(|data| data.insert_temp(draft_id, draft));
        }
    });
}

/// Where a pane's keyword draft for `tag_key` is kept; its text field is this
/// id's `"edit"` child.
fn keyword_draft_id(pane: egui::Id, tag_key: &str) -> egui::Id {
    pane.with(("keyword_input", tag_key))
}

/// Whether a keyword field keeps Tab for itself: only while its suggestion
/// list showed last frame and something is typed. Tab into an empty field
/// just arrives there, so the next Tab must be free to leave it.
fn keyword_list_holds_tab(ui: &Ui, draft_id: egui::Id, typed: &str) -> bool {
    !typed.trim().is_empty()
        && ui.data(|data| data.get_temp::<egui::Rect>(draft_id.with("suggestions")).is_some())
}

/// Drop a keyword field's suggestion list and its highlight.
fn forget_keyword_suggestions(ui: &Ui, draft_id: egui::Id) {
    ui.data_mut(|data| {
        data.remove::<egui::Rect>(draft_id.with("suggestions"));
        data.remove::<String>(draft_id.with("suggestion_highlight"));
    });
}

/// Put a text field's caret after the last character of `text`, the field's
/// text as the caller has just rewritten it.
fn place_caret_at_end(ctx: &egui::Context, field: egui::Id, text: &str) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, field) {
        let end = egui::text::CCursor::new(text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ctx, field);
    }
}

/// Keywords matching `typed`, leaving out `existing`: those starting with it
/// first, then those containing it, each in the user's order. Keywords used
/// only in other games are offered too, at a count of 0.
pub(in crate::app) fn keyword_suggestions(
    keywords: &crate::core::keywords::KeywordStore,
    catalog: &crate::core::keyword_catalog::KeywordCatalog,
    typed: &str,
    existing: &[String],
) -> Vec<(String, usize)> {
    let mut found =
        keywords.suggestions_with(typed, existing, usize::MAX, catalog.keyword_names());
    let typed = typed.trim().to_ascii_lowercase();
    found.sort_by_key(|(keyword, _)| (!keyword.starts_with(&typed), catalog.rank(keyword)));
    found.truncate(8);
    found
}

/// Whether a keyword field's suggestion list has anything to do this frame.
///
/// More than focus: the frames that act on the list are often the ones in which the
/// field has just given up the keyboard. Enter on a highlighted suggestion arrives as
/// `lost_focus`, and a press on the list takes the field's focus before the click lands.
/// A caller that gates work on this (the search box walks keywords to find the word to
/// suggest for) must ask the same question [`draw_keyword_suggestions`] does, or the pick
/// is lost in exactly those frames.
struct KeywordSuggestionFrame {
    focused: bool,
    /// The pointer is pressing (or releasing) on last frame's list.
    pressing_list: bool,
    /// The field gave up the keyboard to Enter this frame.
    entered: bool,
}

impl KeywordSuggestionFrame {
    fn read(ui: &Ui, draft_id: egui::Id, field: &egui::Response) -> Self {
        // The list's rect last frame: a press on it takes the field's focus
        // before the click lands, so the list stays up for that press.
        let last_rect = ui.data(|data| data.get_temp::<egui::Rect>(draft_id.with("suggestions")));
        let pressing_list = last_rect.is_some_and(|rect| {
            ui.input(|input| {
                input.pointer.interact_pos().is_some_and(|pos| rect.contains(pos))
                    && (input.pointer.any_down() || input.pointer.any_released())
            })
        });
        Self {
            focused: field.has_focus(),
            pressing_list,
            entered: field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)),
        }
    }

    fn live(&self) -> bool {
        self.focused || self.pressing_list || self.entered
    }
}

/// What the keyword suggestions gave this frame.
enum KeywordPick {
    None,
    /// Picked with the pointer: added at once.
    Clicked(String),
    /// Highlighted with the arrow keys: Enter adds it instead of the draft.
    Highlighted(String),
    /// Filled in with Tab. The draft now holds it; the caller, which owns the
    /// field's text, places the caret.
    Completed(String),
}

/// Keywords already in use that match what is being typed, listed under the
/// keyword field while it has the keyboard, so a tag gets "brute" rather
/// than a new "brutes". Up and Down highlight one, Tab fills it in, and a
/// click adds it.
fn draw_keyword_suggestions(
    ui: &mut Ui,
    draft_id: egui::Id,
    field: &egui::Response,
    field_rect: egui::Rect,
    keywords: &crate::core::keywords::KeywordStore,
    catalog: &crate::core::keyword_catalog::KeywordCatalog,
    existing: &[String],
    draft: &mut String,
) -> KeywordPick {
    let highlight_id = draft_id.with("suggestion_highlight");
    let list_id = draft_id.with("suggestions");
    let frame = KeywordSuggestionFrame::read(ui, draft_id, field);
    let entered = frame.entered;
    if !frame.live() {
        forget_keyword_suggestions(ui, draft_id);
        return KeywordPick::None;
    }
    let suggestions = keyword_suggestions(keywords, catalog, draft, existing);
    // The highlight is kept as the keyword, not its row: typing reorders the
    // list, and a kept row number would land on a keyword never chosen.
    let mut highlight = ui
        .data(|data| data.get_temp::<String>(highlight_id))
        .and_then(|keyword| suggestions.iter().position(|(listed, _)| *listed == keyword));
    if entered {
        forget_keyword_suggestions(ui, draft_id);
        return highlight.map_or(KeywordPick::None, |index| {
            KeywordPick::Highlighted(suggestions[index].0.clone())
        });
    }
    if suggestions.is_empty() {
        forget_keyword_suggestions(ui, draft_id);
        return KeywordPick::None;
    }
    let mut completed = None;
    if field.has_focus() {
        // Tab completes only once something is typed: Tab into an empty
        // field just arrives there.
        let typed = !draft.trim().is_empty();
        let (down, up, tab) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                typed && input.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
            )
        });
        let last = suggestions.len() - 1;
        if down {
            highlight = Some(highlight.map_or(0, |index| (index + 1).min(last)));
        }
        if up {
            highlight = highlight.and_then(|index| index.checked_sub(1));
        }
        if tab {
            // Fill in the highlighted one, or the best match.
            draft.clone_from(&suggestions[highlight.unwrap_or(0)].0);
            highlight = None;
            completed = Some(draft.clone());
        }
    }
    let mut clicked = None;
    let area = egui::Area::new(list_id)
        .order(egui::Order::Foreground)
        .fixed_pos(field_rect.left_bottom() + Vec2::new(-0.5, 4.0))
        .show(ui.ctx(), |ui| {
            let frame = Frame::popup(ui.style());
            // Exactly as wide as the field it hangs from, border included.
            let inner_width = (field_rect.width() - frame.total_margin().sum().x + 1.5).max(40.0);
            frame.show(ui, |ui| {
                ui.set_width(inner_width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let font = egui::TextStyle::Button.resolve(ui.style());
                for (index, (keyword, count)) in suggestions.iter().enumerate() {
                    let row = ui
                        .add(
                            egui::Button::selectable(highlight == Some(index), "")
                                .right_text(RichText::new(count.to_string()).color(subtle_dark()))
                                .min_size(Vec2::new(ui.available_width(), 24.0)),
                        )
                        .on_hover_text(format!(
                            "Used on {count} tag{} or folder{} in this kit",
                            if *count == 1 { "" } else { "s" },
                            if *count == 1 { "" } else { "s" }
                        ));
                    let label = catalog.display(keyword);
                    let colour = catalog.colour(keyword);
                    let width = crate::app::ui_kit::keyword_pill_width(ui.painter(), label, &font, 0.0);
                    let pill = egui::Rect::from_min_size(
                        egui::pos2(row.rect.left() + 4.0, row.rect.center().y - 9.0),
                        Vec2::new(width, 18.0),
                    );
                    crate::app::ui_kit::paint_keyword_pill(ui.painter(), pill, label, &font, colour);
                    if row.clicked() {
                        clicked = Some(keyword.clone());
                    }
                }
            });
        });
    ui.data_mut(|data| {
        data.insert_temp(list_id, area.response.rect);
        match highlight {
            Some(index) => {
                data.insert_temp(highlight_id, suggestions[index].0.clone());
            }
            None => data.remove::<String>(highlight_id),
        }
    });
    match (clicked, completed) {
        (Some(keyword), _) => {
            // Back to the field, for the next keyword.
            field.request_focus();
            KeywordPick::Clicked(keyword)
        }
        (None, Some(keyword)) => KeywordPick::Completed(keyword),
        (None, None) => highlight.map_or(KeywordPick::None, |index| {
            KeywordPick::Highlighted(suggestions[index].0.clone())
        }),
    }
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
