//! Top-level windows, menus, dialogs, and frame composition for [`Baboon`].
//! It owns immediate-mode presentation and request collection; tag mutation, persistence, and source I/O belong to their owning subsystems.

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
const PANE_HEADER_WIDE_BREAKPOINT: f32 = 600.0;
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
fn pane_header_input_stroke(ui: &Ui, hovered: bool, focused: bool) -> Stroke {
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
fn page_outline_clips(rect: egui::Rect, opening: egui::Rect) -> [egui::Rect; 3] {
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

fn editing_kit_menu_shortcuts() -> impl Iterator<Item = EditingKitShortcut> {
    EDITING_KIT_SHORTCUTS.into_iter().rev()
}

fn visible_builtin_editing_kit_shortcuts(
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

fn editing_kit_title_text_with_style(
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
        let existing = catalog.ordered(cx.model.kits[kit_index].keywords.keywords(tag_key));
        let mut remove: Option<String> = None;
        for keyword in &existing {
            if keyword_pill(ui, tag_key, keyword, catalog) {
                remove = Some(keyword.clone());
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
            &existing,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use crate::app::browser::{
        ContainerFolderDialog, ContentExplorer, ExtractKind, ExtractTargetPrompt,
        LooseFolderRenameState, RenameTagState, TagNameOperation,
    };
    use crate::app::chimp::{ChimpLevelExportPrompt, ChimpMeshTexturePrompt, ChimpTextureExportPrompt};
    use crate::app::documents::{ChimpDiscardPrompt, DirtyTagEntry, SaveChangesPrompt};
    use crate::app::editor::combo_box_with_scroll;
    use crate::app::editor::{
        BlockConfirm, ColorPopupWindow, FunctionPopup, FunctionPopupWindow, FunctionView,
        MaterialColorPopup, TagReferencePickerState, TagReferencePickerWindow, TsvPasteState,
        constant_function_hex,
    };
    use crate::app::export::{ContainerDumpConfirm, ContainerDumpScope};
    use crate::app::help::HelpWindow;
    use crate::app::import::{
        CacheImportDialog, CacheImportTarget, ImportMode, ImportTagDialog, PendingImport, ReplaceChoice,
    };
    use crate::app::loose_fixture::*;
    use crate::app::mods::{
        CampaignProjectSnapshot, ExportedMod, ModExportChange, ModExportDialog, ModExportRow,
        OverwriteConfirm,
    };
    use crate::app::runtime_poke::{PokeDialog, PokeDialogState};
    use crate::app::search::QueryResultsWindow;
    use crate::app::tag_ops::{ContainerDuplicateConfirm, DeleteConfirm, DeleteKind};
    use crate::core::document::value::decode_hex;
    use crate::core::source::{LoadedSourceData, TagEntry, TagEntryLocation, TagSource};
    use std::collections::{HashMap, HashSet};
    use std::time::{Duration, Instant};

    // Unit tests for top-level UI helpers.
    // It owns test-only characterization and does not participate in runtime application behavior.

    /// The sidebar's Tag Test row validates an overridden tool path on the click
    /// that would act on it, not on every frame the row is drawn (WP04b-07).
    /// The New Tag window's game list is read once, not once a frame (WP09a-03).
    /// The welcome screen's recent list resolves a kit's tags folder from the
    /// validation the app already ran, so painting the recents costs no directory walks
    /// (WP11a-01). Before this it called the checked lookup for every profile on every
    /// recent path on every frame: `is_dir`, `canonicalize` and a `read_dir`, and for a
    /// root with no `tags` folder a `WalkDir` to depth three plus a
    /// `find_first_named_directory` to depth four.
    /// The settings kit list borrows: neither the profile list nor the cached kit layouts
    /// are copied on a frame the user is not acting on (WP02c-01's allocation part -- the
    /// per-frame whole-`GuiPrefs` draft that row also names is left as its own change).
    #[test]
    fn the_settings_kit_list_copies_nothing_while_it_is_open() {
        use crate::app::prefs::state::CustomEditingKitProfile;

        let mut h = Harness::new();
        for index in 0..3 {
            h.app.model.prefs.custom_editing_kit_profiles.push(CustomEditingKitProfile {
                recovery: Default::default(),
                read_only: false,
                git_tracked: false,
                id: format!("kit-{index}"),
                name: format!("Kit {index}"),
                game: "halo3_mcc".to_owned(),
                root: std::path::PathBuf::from(format!("/kits/{index}")),
                icon: None,
                tags_folder: None,
                data_folder: None,
            });
        }
        h.app.open_settings(Some(SettingsTab::EditingKits));
        h.idle(2);
        assert!(
            h.painted.iter().any(|text| text == "Kit 0"),
            "the kit rows are not being drawn, so the count below proves nothing: {:?}",
            h.painted
        );

        let before = crate::app::kits::editing_kits::kit_layout_clones();
        h.idle(6);
        assert_eq!(
            crate::app::kits::editing_kits::kit_layout_clones(),
            before,
            "six idle frames of the settings window cloned {} kit layouts out of the cache \
             to draw three rows",
            crate::app::kits::editing_kits::kit_layout_clones() - before
        );
    }

    #[test]
    fn the_welcome_screen_does_not_validate_kit_layouts_while_it_paints() {
        use crate::app::prefs::state::CustomEditingKitProfile;

        let mut h = Harness::new();
        let root = crate::core::test_kits::unique_temp_dir("welcome-recent-validation");
        let kit = root.join("H3EK");
        let tags = kit.join("tags");
        std::fs::create_dir_all(&tags).unwrap();
        std::fs::write(tags.join("a.biped"), []).unwrap();
        let profile = CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "welcome-h3".to_owned(),
            name: "Halo 3".to_owned(),
            game: "halo3_mcc".to_owned(),
            root: kit,
            icon: None,
            tags_folder: None,
            data_folder: None,
        };
        h.app.model.prefs.custom_editing_kit_profiles.push(profile.clone());
        h.app.model.prefs.recent_folders.push(tags.join("a.biped"));

        h.idle(2);
        assert!(
            h.painted.iter().any(|text| text == "a.biped"),
            "the recent path is not being painted, so the count below proves nothing: {:?}",
            h.painted
        );
        let before = crate::app::kits::editing_kits::layout_validations();
        h.idle(6);
        assert_eq!(
            crate::app::kits::editing_kits::layout_validations(),
            before,
            "six idle frames of the welcome screen walked {} kit layouts on disk to paint \
             an icon it could read from the cache",
            crate::app::kits::editing_kits::layout_validations() - before
        );

        // The counter does count the caller that legitimately walks a kit: the status
        // refresh, which is exactly the work the draw now reads the result of.
        h.app.refresh_editing_kit_validation();
        let after_refresh = crate::app::kits::editing_kits::layout_validations();
        assert!(
            after_refresh > before,
            "nothing validates any more, which would mean the cached lookup reads from \
             thin air"
        );
        // And with a cached layout in hand, painting the same screen walks nothing.
        h.idle(4);
        assert_eq!(
            crate::app::kits::editing_kits::layout_validations(),
            after_refresh,
            "the welcome screen kept walking kit layouts even with the cache filled"
        );

        // The checked lookup is still there for the callers that need a canonicalized
        // answer once -- a command-line launch, and the legacy-preferences import that
        // has to tell two kits sharing one root apart.
        let checked = crate::app::kits::editing_kits::profile_tags_folder_checked(&profile);
        assert_eq!(
            checked.file_name().and_then(|name| name.to_str()),
            Some("tags"),
            "the checked lookup is how a launch names a kit; it still walks the root and \
             answered {checked:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_new_tag_window_does_not_rescan_definitions_while_it_is_open() {
        let mut h = Harness::new();
        h.app.open_new_tag_dialog();
        h.idle(2);
        assert!(
            h.app
                .dialogs
                .get::<crate::app::tag_ops::NewTagDialog>()
                .is_some(),
            "the window is not open, so the check below proves nothing"
        );
        let before = crate::app::documents::saving::definition_game_scans();
        h.idle(6);
        assert_eq!(
            crate::app::documents::saving::definition_game_scans(),
            before,
            "six frames of an open, idle New Tag window read the definitions folder {} \
             more times",
            crate::app::documents::saving::definition_game_scans() - before
        );
        assert!(
            !crate::app::documents::saving::available_definition_games().is_empty(),
            "and the list it stopped rebuilding is still the list"
        );
    }

    #[test]
    fn the_sidebar_validates_an_overridden_tool_path_when_it_is_clicked() {
        use crate::app::shell::shortcuts::AppShortcut;

        let kit = crate::app::loose_fixture::LooseKit::new("sidebar-tool-shortcut", "halo3_mcc");
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.app.model.prefs.double_click_to_open_tags = false;
        h.app.model.prefs.shortcut_overrides.insert(
            "builtin:tag_test".to_owned(),
            AppShortcut {
                id: "builtin:tag_test".to_owned(),
                kit: None,
                name: "Tag Test".to_owned(),
                path: kit.path("no_such_tool.exe"),
            },
        );

        // The section starts collapsed, as it does for a fresh install.
        h.idle(2);
        h.click("Shortcuts", 0);
        assert!(
            h.painted.iter().any(|text| text == "Tag Test"),
            "the row is not being drawn at all, so the check below proves nothing: {:?}",
            h.painted
        );
        let before = crate::core::app_shortcut::validation_probes();
        h.idle(5);
        assert_eq!(
            crate::core::app_shortcut::validation_probes(),
            before,
            "five idle frames asked the file system {} times whether a tool path is an \
             application, for a row that was only being drawn",
            crate::core::app_shortcut::validation_probes() - before
        );

        // The gate is still a gate: the click checks the path, and one that leads
        // nowhere is the only thing standing between this row and a launch.
        h.click("Tag Test", 0);
        assert_eq!(
            crate::core::app_shortcut::validation_probes(),
            before + 1,
            "either the click did not check the path, or every frame of the click \
             sequence checked it again"
        );
    }

    #[test]
    fn editing_kit_read_only_titles_use_a_muted_suffix_without_changing_the_name() {
        let style = foundation_style();
        for read_only in [false, true] {
            let egui::WidgetText::LayoutJob(job) =
                editing_kit_title_text_with_style(&style, "Protected kit", read_only, 14.0, true)
            else {
                panic!("expected styled title");
            };
            assert_eq!(
                job.text,
                if read_only {
                    "Protected kit (read-only)"
                } else {
                    "Protected kit"
                }
            );
            assert_eq!(job.sections[0].format.color, text_dark());
            if read_only {
                assert_eq!(
                    job.sections[1].format.color,
                    text_dark().gamma_multiply(0.5)
                );
            }
        }
        let ctx = egui::Context::default();
        ctx.set_global_style(style);
        let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                editing_kit_menu_row_with_read_only(ui, "Protected kit", "EK", None, true, true, true);
                draw_kit_banner_tile(ui, "Protected kit", "C:/Kits/Protected", None, true);
            });
        });
        assert_eq!(
            output
                .shapes
                .iter()
                .filter(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "Protected kit (read-only)"))
                .count(),
            2
        );
    }

    /// Each stretch of a page outline is stroked once: the clips round the
    /// active tab's opening share no area, and together they leave out only
    /// the opening.
    #[test]
    fn the_page_outline_clips_round_a_tab_do_not_overlap() {
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 20.0), egui::pos2(400.0, 300.0));
        let opening = egui::Rect::from_min_max(egui::pos2(41.0, 18.0), egui::pos2(119.0, 22.0));
        let clips = page_outline_clips(rect, opening);
        for (index, a) in clips.iter().enumerate() {
            for b in &clips[index + 1..] {
                let overlap = a.intersect(*b);
                assert!(
                    overlap.width() <= 0.0 || overlap.height() <= 0.0,
                    "{a:?} and {b:?} overlap in {overlap:?}, so that stretch is stroked twice"
                );
            }
        }
        let area: f32 = clips.iter().map(|clip| clip.area()).sum();
        let opening_in_rect = opening.intersect(rect);
        assert!((area + opening_in_rect.area() - rect.area()).abs() < 0.01);
    }

    /// A kit that fails validation is drawn muted, not exactly like a row that
    /// can be picked; only the hover used to tell them apart.
    #[test]
    fn a_disabled_editing_kit_menu_row_paints_muted() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        for enabled in [true, false] {
            let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    editing_kit_menu_row_with_read_only(ui, "Broken kit", "BK", None, false, enabled, false);
                });
            });
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect();
            let fallback = texts
                .iter()
                .find(|text| text.galley.text() == "BK")
                .expect("the fallback icon text is painted");
            let title = texts
                .iter()
                .find(|text| text.galley.text() == "Broken kit")
                .expect("the title is painted");
            let title_colour = title
                .override_text_color
                .unwrap_or(title.galley.job.sections[0].format.color);
            if enabled {
                assert_eq!(fallback.galley.job.sections[0].format.color, text_dark());
                assert_eq!(title_colour, text_dark());
            } else {
                assert_eq!(fallback.galley.job.sections[0].format.color, text_dark().gamma_multiply(0.5));
                assert_eq!(title_colour, text_dark().gamma_multiply(0.5));
            }
        }
    }

    #[test]
    fn kit_banner_keeps_its_height_and_caps_text_when_narrowed() {
        let title = "An editing kit with a deliberately very long descriptive title";
        let path = r"C:\Editing Kits\A Very Long Kit Name\nested\deep\more\directories\even\more\folders\with\a\particularly\long\final\directory\before\the\tags";
        for width in [140.0, 220.0, 330.0, 600.0] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut height = 0.0;
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width + 16.0, 200.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.set_width(width);
                        let top = ui.cursor().top();
                        draw_kit_banner_tile(ui, title, path, None, false);
                        height = ui.cursor().top() - top - ui.spacing().item_spacing.y;
                    });
                },
            );
            assert!(
                (height - 88.0).abs() < 0.1,
                "banner height at {width}px: {height}"
            );
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect();
            let heading = text
                .iter()
                .find(|text| text.galley.job.text == title)
                .unwrap();
            let location = text
                .iter()
                .find(|text| text.galley.job.text.replace('\n', "") == path)
                .unwrap();
            assert_eq!(heading.galley.rows.len(), 1);
            assert!(location.galley.rows.len() <= 3);
            if width == 220.0 {
                assert_eq!(location.galley.rows.len(), 3);
                assert!(location.galley.elided && heading.galley.elided);
            }
        }
    }

    /// A banner path breaks before a separator, never inside a folder name,
    /// unless the folder alone is wider than the row.
    #[test]
    fn banner_paths_break_before_separators() {
        let by_chars = |text: &str| text.chars().count() as f32;
        let path = r"C:\Program Files (x86)\Steam\steamapps\common\H2R";
        assert_eq!(
            path_rows_at_separators(path, 24.0, by_chars),
            "C:\\Program Files (x86)\n\\Steam\\steamapps\\common\n\\H2R"
        );
        assert_eq!(path_rows_at_separators(path, 200.0, by_chars), path);
        assert_eq!(path_rows_at_separators("/a/b", 1.0, by_chars), "/a\n/b");
    }

    #[test]
    fn shared_browser_buttons_use_standard_point_sizes() {
        for scale in [MIN_UI_SCALE, MAX_UI_SCALE] {
            let ctx = egui::Context::default();
            ctx.set_zoom_factor(scale);
            let mut mode_rect = egui::Rect::NOTHING;
            let mut menu_rect = egui::Rect::NOTHING;

            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(320.0, 100.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            mode_rect = selectable_icon_text_button(
                                ui,
                                ButtonIcon::FolderOpen,
                                "Folders",
                                true,
                            )
                            .rect;
                            menu_rect = icon_menu_button(ui, ButtonIcon::Sort, "Sort", |_| {}).rect;
                        });
                    });
                },
            );

            assert_eq!(mode_rect.height(), BUTTON_HEIGHT);
            assert_eq!(menu_rect.size(), ICON_BUTTON_SIZE);
        }
    }

    #[test]
    fn scrolling_dropdown_matches_button_height() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut dropdown_height = 0.0;
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(320.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    dropdown_height = combo_box_with_scroll(
                        ui,
                        crate::app::ui_kit::ValueComboBox::from_id_salt("button_height_test").selected_text("0. default"),
                        |_| {},
                    )
                    .0
                    .response
                    .rect
                    .height();
                });
            },
        );
        assert_eq!(dropdown_height, BUTTON_HEIGHT);
    }

    #[test]
    fn pane_header_breadcrumbs_accumulate_clickable_folder_paths() {
        let (breadcrumbs, title) = pane_header_path_parts(r"objects\characters\brute\brute.biped");

        assert_eq!(title, "brute.biped");
        assert_eq!(
            breadcrumbs,
            vec![
                ("objects".to_owned(), PathBuf::from("objects")),
                (
                    "characters".to_owned(),
                    PathBuf::from("objects").join("characters"),
                ),
                (
                    "brute".to_owned(),
                    PathBuf::from("objects").join("characters").join("brute"),
                ),
            ]
        );
    }

    #[test]
    fn pane_header_two_line_title_is_centered_inside_the_icon_height() {
        let ctx = egui::Context::default();
        let mut icon_rect = egui::Rect::NOTHING;
        let mut title_rect = egui::Rect::NOTHING;
        let breadcrumbs = vec![
            ("objects".to_owned(), PathBuf::from("objects")),
            (
                "characters".to_owned(),
                PathBuf::from("objects").join("characters"),
            ),
            (
                "brute".to_owned(),
                PathBuf::from("objects").join("characters").join("brute"),
            ),
        ];

        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(500.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(PANE_HEADER_ICON_SIZE), Sense::hover());
                        title_rect = ui
                            .vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                pane_header_breadcrumbs(ui, &breadcrumbs);
                                ui.label(
                                    RichText::new("brute.model")
                                        .size(15.0)
                                        .strong()
                                        .color(text_dark()),
                                );
                            })
                            .response
                            .rect;
                    });
                });
            },
        );

        assert!(title_rect.height() <= PANE_HEADER_ICON_SIZE);
        assert!((title_rect.center().y - icon_rect.center().y).abs() <= 0.5);
    }

    #[test]
    fn pane_headers_share_the_same_narrow_action_breakpoint() {
        assert_eq!(
            pane_header_inline_left_width(PANE_HEADER_WIDE_BREAKPOINT - 1.0, 205.0),
            None
        );
        assert_eq!(
            pane_header_inline_left_width(PANE_HEADER_WIDE_BREAKPOINT, 205.0),
            Some(375.0)
        );
    }

    #[test]
    fn custom_header_inputs_use_standard_hover_and_focus_strokes() {
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert_eq!(
                    pane_header_input_stroke(ui, false, false),
                    Stroke::new(1.0_f32, foundation_input_edge())
                );
                assert_eq!(
                    pane_header_input_stroke(ui, true, false),
                    ui.visuals().widgets.hovered.bg_stroke
                );
                assert_eq!(
                    pane_header_input_stroke(ui, true, true),
                    ui.visuals().selection.stroke
                );
            });
        });
    }

    #[test]
    fn editing_kit_menu_uses_each_shortcut_once_in_reverse_engine_order() {
        let games: Vec<&str> = editing_kit_menu_shortcuts()
            .map(|shortcut| shortcut.game.as_str())
            .collect();

        assert_eq!(
            games,
            vec![
                "haloce_evolved",
                "halo2amp_mcc",
                "halo4_mcc",
                "haloreach_mcc",
                "halo3odst_mcc",
                "halo3_mcc",
                "halo2_mcc",
                "haloce_mcc",
            ]
        );
        assert_eq!(
            games
                .iter()
                .map(|game| game_display_name(game))
                .collect::<Vec<_>>(),
            vec![
                "Halo: Campaign Evolved",
                "Halo 2 Anniversary Multiplayer",
                "Halo 4",
                "Halo: Reach",
                "Halo 3: ODST",
                "Halo 3",
                "Halo 2",
                "Halo: Combat Evolved",
            ]
        );
        assert_eq!(
            games.iter().copied().collect::<HashSet<_>>().len(),
            games.len()
        );
        assert_eq!(games.len(), EDITING_KIT_SHORTCUTS.len());
    }

    #[test]
    fn editing_kit_menu_filters_invalid_built_ins_without_reordering_valid_ones() {
        let root = std::env::temp_dir().join(format!(
            "baboon-visible-kits-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let h2 = root.join("h2");
        let h4 = root.join("h4");
        let invalid = root.join("h3");
        std::fs::create_dir_all(h2.join("tags")).unwrap();
        std::fs::create_dir_all(h4.join("tags")).unwrap();
        std::fs::create_dir_all(&invalid).unwrap();
        let paths = HashMap::from([
            ("halo2_mcc".to_owned(), h2),
            ("halo4_mcc".to_owned(), h4),
            ("halo3_mcc".to_owned(), invalid),
        ]);

        let validation = EditingKitValidationCache::new(&paths, &[]);
        let games = visible_builtin_editing_kit_shortcuts(&validation)
            .into_iter()
            .map(|shortcut| shortcut.game.as_str())
            .collect::<Vec<_>>();
        assert_eq!(games, vec!["halo4_mcc", "halo2_mcc"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shared_menu_entries_put_custom_profiles_first_in_creation_order() {
        let root = std::env::temp_dir().join(format!(
            "baboon-menu-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let h2 = root.join("h2");
        std::fs::create_dir_all(h2.join("tags")).unwrap();
        let profiles = vec![
            CustomEditingKitProfile {
                recovery: Default::default(),
                read_only: false,
                git_tracked: false,
                id: "one".to_owned(),
                name: "First".to_owned(),
                game: "halo3_mcc".to_owned(),
                root: root.join("temporarily-missing-one"),
                icon: None,
                tags_folder: None,
                data_folder: None,
            },
            CustomEditingKitProfile {
                recovery: Default::default(),
                read_only: false,
                git_tracked: false,
                id: "two".to_owned(),
                name: "Second".to_owned(),
                game: "haloreach_mcc".to_owned(),
                root: root.join("temporarily-missing-two"),
                icon: None,
                tags_folder: None,
                data_folder: None,
            },
        ];
        let paths = HashMap::from([("halo2_mcc".to_owned(), h2)]);
        let validation = EditingKitValidationCache::new(&paths, &profiles);
        let entries = visible_editing_kit_menu_entries(&profiles, &validation);

        assert!(matches!(
            &entries[0],
            EditingKitMenuEntry::Custom(profile) if profile.id == "one"
        ));
        assert!(matches!(
            &entries[1],
            EditingKitMenuEntry::Custom(profile) if profile.id == "two"
        ));
        assert!(matches!(
            entries[2],
            EditingKitMenuEntry::BuiltIn(shortcut) if shortcut.game == GameId::Halo2
        ));
        assert_eq!(entries.len(), 3);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn editing_kit_menu_games_have_distinct_embedded_primary_icons() {
        let mut icons: HashSet<&'static [u8]> = HashSet::new();

        for shortcut in editing_kit_menu_shortcuts() {
            let bytes = get_game_banner_bytes(Some(shortcut.game));
            let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .unwrap_or_else(|error| panic!("{} icon is not a valid PNG: {error}", shortcut.game));
            assert_eq!(
                image.width(),
                image.height(),
                "{} icon is not square",
                shortcut.game
            );
            assert!(
                image.width() >= 200,
                "{} icon is too small for DPI-aware downsampling",
                shortcut.game
            );
            assert!(
                icons.insert(bytes),
                "{} reuses another editing kit's primary icon",
                shortcut.game
            );
        }

        assert_eq!(icons.len(), EDITING_KIT_SHORTCUTS.len());
    }

    #[test]
    fn editing_kit_menu_rows_keep_icons_aligned_and_separators_outside_click_targets() {
        for scale in [MIN_UI_SCALE, MAX_UI_SCALE] {
            let ctx = egui::Context::default();
            ctx.set_zoom_factor(scale);
            let mut first_row = egui::Rect::NOTHING;
            let mut separator = egui::Rect::NOTHING;
            let mut second_row = egui::Rect::NOTHING;

            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(360.0, 160.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.set_min_width(EDITING_KIT_MENU_MIN_WIDTH);
                        first_row =
                            editing_kit_menu_row_with_read_only(ui, "Halo 4", "H4", None, false, true, false)
                                .rect;
                        separator = ui.separator().rect;
                        second_row = editing_kit_menu_row_with_read_only(
                            ui,
                            "Halo 2 Anniversary Multiplayer",
                            "H2A",
                            None,
                            false,
                            true,
                            false,
                        )
                        .rect;
                    });
                },
            );

            // Checked against what the rows painted, not the layout's own
            // arithmetic: the fallback icon text and the titles where they
            // landed.
            let painted = |needle: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if text.galley.text() == needle => {
                            Some(text.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{needle} is not painted at {scale}"))
            };
            let (first_icon, second_icon) = (painted("H4"), painted("H2A"));
            let (first_title, second_title) =
                (painted("Halo 4"), painted("Halo 2 Anniversary Multiplayer"));
            assert!(
                (first_icon.center().x - second_icon.center().x).abs() < 1.0,
                "icons {first_icon:?} and {second_icon:?} are not in one column at {scale}"
            );
            assert!(
                (first_title.left() - second_title.left()).abs() < 1.0,
                "titles {first_title:?} and {second_title:?} do not start level at {scale}"
            );
            assert!(first_row.contains(first_icon.center()) && second_row.contains(second_icon.center()));
            assert!(first_icon.right() < first_title.left(), "the icon runs into the title at {scale}");
            assert!(first_row.max.y <= separator.min.y);
            assert!(separator.max.y <= second_row.min.y);
        }
    }

    #[test]
    fn terminal_line_visuals_are_distinct_by_severity() {
        let normal = terminal_line_color(TerminalLineSeverity::Normal);
        assert_eq!(terminal_line_color(TerminalLineSeverity::Summary), normal);
        assert_ne!(terminal_line_color(TerminalLineSeverity::Warning), normal);
        assert_ne!(terminal_line_color(TerminalLineSeverity::Error), normal);
        assert_ne!(terminal_line_color(TerminalLineSeverity::Success), normal);
        assert!(terminal_line_is_strong(TerminalLineSeverity::Summary));
        assert!(terminal_line_is_strong(TerminalLineSeverity::Error));
        assert!(!terminal_line_is_strong(TerminalLineSeverity::Warning));
        assert!(!terminal_line_is_strong(TerminalLineSeverity::Success));
        assert!(!terminal_line_is_strong(TerminalLineSeverity::Normal));
    }

    #[test]
    fn monitor_commands_are_game_specific() {
        assert_eq!(
            monitor_commands_for_game(Some(GameId::Halo2)),
            &[
                "monitor-bitmaps",
                "monitor-bitmaps-data-and-tags",
                "monitor-models",
                "monitor-structures",
            ]
        );
        assert_eq!(
            monitor_commands_for_game(Some(GameId::Halo4)),
            &["monitor-bitmaps", "monitor-strings"]
        );
        assert!(monitor_commands_for_game(Some(GameId::HaloCe)).is_empty());
        assert!(monitor_commands_for_game(None).is_empty());
    }

    /// A probe the UI asks every frame is answered from memory for a second,
    /// then asked again, so a file appearing outside Baboon still shows up.
    #[test]
    fn a_rechecked_probe_runs_at_most_once_a_second() {
        let ctx = egui::Context::default();
        let probes = std::cell::Cell::new(0);
        let ask = |time: f64| {
            let mut answer = false;
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |_| {
                    answer = super::recheck_cached(&ctx, "probe", || {
                        probes.set(probes.get() + 1);
                        probes.get() > 1
                    });
                },
            );
            answer
        };
        assert!(!ask(10.0));
        assert!(
            !ask(10.5),
            "within the second: the first answer, not asked again"
        );
        assert_eq!(probes.get(), 1);
        assert!(ask(11.5), "after it: asked again, and the new answer used");
        assert_eq!(probes.get(), 2);
    }

    #[test]
    fn browser_search_clear_works_in_sidebar_and_folder_widths() {
    for width in [220.0, 720.0] {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let mut filter = "brute".to_owned();
        let frame = |filter: &mut String, events| {
            let mut response = None;
            let _ = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                                ui.cursor().min,
                                Vec2::new(width, 100.0),
                            )),
                            |ui| {
                                response = Some(browser_search_field(ui, "test_search", filter, "Search tags"));
                            },
                        );
                    });
                },
            );
            response.unwrap()
        };
        let response = frame(&mut filter, Vec::new());
        let pos = egui::pos2(response.rect.right() - 10.0, response.rect.center().y);
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut filter,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        let cleared = frame(&mut filter, vec![pointer(false)]);
        assert!(filter.is_empty());
        assert!(cleared.changed(), "clearing must notify the filter cache");
        assert!(ctx.memory(|memory| memory.focused()).is_some());
        assert!((cleared.rect.width() - response.rect.width()).abs() < 0.1);
    }
    }

    // The welcome screen's UI scale slider, driven with real pointer input.
    //
    // The slider sets the zoom factor of the window it is drawn in. Applying the
    // value while the drag was live rescaled the slider under the pointer, so the
    // handle slid away from the cursor and the scale could not be aimed at all.

    /// One frame with `events` delivered to it, standing in for the wizard: the
    /// slider edits `pending`, and the rule decides when that reaches `live`.
    fn frame(
        ctx: &egui::Context,
        pending: &mut f32,
        live: &mut f32,
        events: Vec<egui::Event>,
        pointer: Option<egui::Pos2>,
    ) -> egui::Rect {
        let mut rect = egui::Rect::NOTHING;
        let mut events = events;
        if let Some(pos) = pointer {
            events.insert(0, egui::Event::PointerMoved(pos));
        }
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(600.0, 200.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = plain_railed_slider(
                        ui,
                        egui::Slider::new(pending, MIN_UI_SCALE..=MAX_UI_SCALE).show_value(false),
                        true,
                        editor_bg(),
                    );
                    rect = response.rect;
                    if crate::app::shell::first_run::commit_ui_scale_now(&response, *pending, *live) {
                        *live = *pending;
                    }
                });
            },
        );
        rect
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    /// The reported interaction: grab the handle, drag it, let go. The window must
    /// not be rescaled until the release, however many frames the drag spans.
    #[test]
    fn the_scale_is_applied_when_the_drag_ends_not_while_it_lasts() {
        let ctx = egui::Context::default();
        let (mut pending, mut live) = (DEFAULT_UI_SCALE, DEFAULT_UI_SCALE);

        // Lay out once to learn where the slider is.
        let rect = frame(&ctx, &mut pending, &mut live, Vec::new(), None);
        assert!(rect.width() > 20.0, "the slider was laid out");

        let start = egui::pos2(rect.center().x, rect.center().y);
        frame(
            &ctx,
            &mut pending,
            &mut live,
            vec![button(start, true)],
            Some(start),
        );

        // Drag in steps, as a pointer does. Every frame that moves the value is a
        // frame that must not rescale the window.
        let mut moved = false;
        for step in 1..=4 {
            let at = egui::pos2(start.x - step as f32 * 12.0, start.y);
            let before = pending;
            frame(&ctx, &mut pending, &mut live, Vec::new(), Some(at));
            moved |= pending != before;
            assert_eq!(
                live, DEFAULT_UI_SCALE,
                "frame {step} of the drag rescaled the window mid-drag (slider {before} -> {pending})"
            );
        }
        assert!(
            moved,
            "the drag actually moved the slider — otherwise this proves nothing"
        );

        let end = egui::pos2(start.x - 48.0, start.y);
        frame(
            &ctx,
            &mut pending,
            &mut live,
            vec![button(end, false)],
            Some(end),
        );
        assert_eq!(
            live, pending,
            "releasing applies exactly the scale the user aimed at"
        );
        assert_ne!(live, DEFAULT_UI_SCALE, "and that is not where it started");
    }

    /// A click that never crosses the drag threshold still has to arrive. Waiting for
    /// a drag-stopped event that never comes would leave the slider showing a scale
    /// the window never took.
    /// Press and release are separate frames: a click lasts tens of milliseconds and
    /// the app redraws throughout. (egui moves a slider on the frames *after* the
    /// press, so a press and release collapsed into one frame moves nothing at all —
    /// that is the synthetic input being unrealistic, not the widget.)
    #[test]
    fn a_click_on_the_track_is_not_swallowed() {
        let ctx = egui::Context::default();
        let (mut pending, mut live) = (DEFAULT_UI_SCALE, DEFAULT_UI_SCALE);
        let rect = frame(&ctx, &mut pending, &mut live, Vec::new(), None);
        let at = egui::pos2(rect.left() + rect.width() * 0.85, rect.center().y);

        frame(
            &ctx,
            &mut pending,
            &mut live,
            vec![button(at, true)],
            Some(at),
        );
        frame(
            &ctx,
            &mut pending,
            &mut live,
            vec![button(at, false)],
            Some(at),
        );

        assert_ne!(pending, DEFAULT_UI_SCALE, "the click moved the slider");
        assert_eq!(live, pending, "and the window followed it");
    }

    // Reading the shipped H3 shader option tags.
    //
    // `source extern` resolves by the option name embedded in the tag, and the
    // engine panics on a name it has no variant for — deliberately, so a decode gap
    // surfaces. That made three of the H3 kit's own option tags unreadable, and in a
    // GUI an unreadable option tag is a dead process rather than a message.

    static H3_SHADERS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::tag_path("halo3_mcc", "shaders"));

    /// Every `render_method_option` in the kit must decode through the typed reader
    /// the shader grid uses. Named tags are called out because they are the ones that
    /// used to panic, and because a regression here is silent until someone opens a
    /// shader that happens to use them.
    #[test]
    fn every_shipped_h3_shader_option_decodes() {
        let root = std::path::Path::new(*H3_SHADERS);
        if !root.exists() {
            eprintln!("skipping: no H3 editing kit");
            return;
        }
        const PREVIOUSLY_PANICKING: [&str; 3] = [
            "albedo_two_change_color_anim",
            "albedo_two_change_color_chameleon",
            "illum_detail_world_space_four_cc",
        ];

        let mut decoded = 0usize;
        let mut failed: Vec<String> = Vec::new();
        let mut covered: Vec<String> = Vec::new();
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("render_method_option") {
                continue;
            }
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            // A tag that will not read or parse is reported, not skipped: a
            // corrupt option is as much a failure as one that will not decode.
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    failed.push(format!("{stem} (read: {error})"));
                    continue;
                }
            };
            let tag = match blam_tags::TagFile::read_from_bytes(&bytes) {
                Ok(tag) => tag,
                Err(error) => {
                    failed.push(format!("{stem} (parse: {error})"));
                    continue;
                }
            };
            // Caught rather than propagated: a panic here is exactly the defect, and
            // one failing tag should report itself instead of ending the test.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                blam_tags::render_method::RenderMethodOption::from_tag(&tag).is_ok()
            }));
            match outcome {
                Ok(true) => decoded += 1,
                Ok(false) => failed.push(format!("{stem} (error)")),
                Err(_) => failed.push(format!("{stem} (panic)")),
            }
            if PREVIOUSLY_PANICKING.contains(&stem.as_str()) {
                covered.push(stem);
            }
        }

        assert!(
            decoded > 100,
            "only {decoded} option tag(s) decoded — kit incomplete?"
        );
        assert!(
            failed.is_empty(),
            "{} option tag(s) failed: {failed:?}",
            failed.len()
        );
        assert_eq!(
            covered.len(),
            PREVIOUSLY_PANICKING.len(),
            "the tags this test exists for are missing from the kit: found {covered:?}"
        );
    }

    // Frame-time baselines: whole application frames, run headless.
    //
    // Every scenario drives [`Baboon::run_frame`] — the body of
    // `eframe::App::logic` then `App::ui` — on an egui context configured by
    // [`Baboon::configure_context`], exactly as the window does, then
    // tessellates the output as eframe would before handing it to the GPU. What
    // is timed is therefore the CPU side of a real frame: input, every panel,
    // the worker drain, the prefs throttle, autosave checks, and tessellation.
    // The GPU upload and draw are not (there is no GPU here).
    //
    // All data is synthetic: tags are built from this repository's own
    // `definitions/` schemas, never read from a kit, so this runs anywhere.
    //
    // Run (release is the number that matters; debug only proves it works):
    //
    // ```text
    // cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
    // ```
    //
    // Comparing against a baseline: run once on the commit to compare against
    // and once on the change, on the same machine, quiet, with the same
    // `BABOON_PERF_PPP`, appending to one CSV under two labels:
    //
    // ```text
    // BABOON_PERF_LABEL=before BABOON_PERF_CSV=perf.csv cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
    // BABOON_PERF_LABEL=after  BABOON_PERF_CSV=perf.csv cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
    // ```
    //
    // then compare rows by `scenario`: `median_ms` and `p95_ms` for time, and
    // the counter columns (rows laid out, labels built, ...) for work, which
    // do not depend on the machine and should match exactly unless the change
    // meant to alter them. A run on a loaded machine is noise; differences of
    // a few percent in time are noise anyway. A failed scenario check (the
    // state did not show what the scenario claims) fails the test; the
    // numbers of the scenarios that passed are still printed.
    //
    // Environment:
    // - `BABOON_PERF_WARMUP`  warm-up frames per scenario (default 20)
    // - `BABOON_PERF_FRAMES`  measured frames per scenario (default 120)
    // - `BABOON_PERF_ONLY`    comma-separated substrings; run only scenarios
    //   whose name contains one of them
    // - `BABOON_PERF_PPP`     pixels per point (default 1.0; 2.0 for Retina)
    // - `BABOON_PERF_CSV`     append one CSV row per scenario to this file
    // - `BABOON_PERF_LABEL`   the CSV's label column, e.g. `before` / `after`
    // - `BABOON_PERF_REAL_TAG` `game|path/in/tags`, e.g.
    //   `haloreach_mcc|levels/solo/m10/m10.scenario`: also time that tag from
    //   the kit its game's `BLAM_TEST_*` variable names (tags folder),
    //   collapsed, expanded and scrolling; skipped when unset
    //
    // Surviving a restructure: scenarios only describe *what is on screen*
    // through the [`fixture`] module below, which is the one place that knows
    // how app state is laid out (kits, documents, the terminal, caches). When
    // that layout changes, only `fixture` needs porting; scenario definitions,
    // measurement and reporting stay as they are, so before/after numbers stay
    // comparable. The layout counters are `#[cfg(test)]` thread-locals the app
    // already keeps; [`Counters`] is the one place that reads them.

    const SCREEN: egui::Vec2 = egui::vec2(1600.0, 1000.0);
    /// Inside the kit's browser side panel (330 points wide by default).
    const BROWSER_POINT: egui::Pos2 = egui::pos2(160.0, 600.0);
    /// Inside the tag pane, right of the browser.
    const PANE_POINT: egui::Pos2 = egui::pos2(1000.0, 600.0);
    /// One wheel notch, in points.
    const WHEEL_STEP: f32 = 120.0;

    // ---------------------------------------------------------------------------
    // Counters
    // ---------------------------------------------------------------------------

    /// Layout work the app reports through its `#[cfg(test)]` counters. Each is
    /// reset before a frame and read after it.
    #[derive(Clone, Copy, Default)]
    struct Counters {
        /// Browser rows (tags and folder headers) laid out.
        tree_rows: usize,
        /// Read-only function previews built.
        function_previews: usize,
        /// Block-element dropdown labels built.
        dropdown_labels: usize,
        /// Terminal output lines laid out.
        terminal_lines: usize,
        /// Shader editor models built (should be 0 once warm: it is memoized).
        shader_models: usize,
    }

    impl Counters {
        fn reset() {
            crate::app::browser::TREE_ROWS_LAID_OUT.with(|c| c.set(0));
            crate::app::editor::fields::FUNCTION_PREVIEWS_BUILT.with(|c| c.set(0));
            crate::app::editor::fields::DROPDOWN_LABELS_BUILT.with(|c| c.set(0));
            crate::app::shell::workspace::tests::LINES_BUILT.with(|c| c.set(0));
            crate::app::editor::material::SHADER_MODELS_BUILT.with(|c| c.set(0));
        }

        fn read() -> Self {
            Self {
                tree_rows: crate::app::browser::TREE_ROWS_LAID_OUT.with(std::cell::Cell::get),
                function_previews: crate::app::editor::fields::FUNCTION_PREVIEWS_BUILT
                    .with(std::cell::Cell::get),
                dropdown_labels: crate::app::editor::fields::DROPDOWN_LABELS_BUILT
                    .with(std::cell::Cell::get),
                terminal_lines: crate::app::shell::workspace::tests::LINES_BUILT
                    .with(std::cell::Cell::get),
                shader_models: crate::app::editor::material::SHADER_MODELS_BUILT.with(std::cell::Cell::get),
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Harness: one app on one headless context, driven frame by frame
    // ---------------------------------------------------------------------------

    pub(super) struct FrameSample {
        /// `ctx.run` around the app's frame.
        run: Duration,
        /// `ctx.tessellate` of that frame's shapes.
        tessellate: Duration,
        counters: Counters,
    }

    impl FrameSample {
        fn total(&self) -> Duration {
            self.run + self.tessellate
        }
    }

    pub(super) struct Harness {
        pub(super) ctx: egui::Context,
        pub(super) app: Baboon,
        /// Seconds; advanced 1/60 s a frame so animations, tooltips and the
        /// app's own throttles see time pass as they would at 60 Hz.
        time: f64,
        pixels_per_point: f32,
        /// The window, in points.
        pub(super) screen: egui::Vec2,
        /// Every text painted by the last frame, for the scenario checks.
        pub(super) painted: Vec<String>,
        /// The same texts with where they were painted, for clicking them.
        pub(super) painted_rects: Vec<(String, egui::Rect)>,
        /// What the last frame asked the platform to do.
        pub(super) commands: Vec<egui::OutputCommand>,
        /// Every texture upload since the harness began, in order, and the
        /// last frame's shapes: what [`Harness::shoot`] paints. `None`
        /// keeps neither.
        pub(super) recording: Option<Recording>,
        /// Dropped after the app (fields drop in order), so the kit lets go
        /// of its folders before they are removed.
        _temp_dirs: TempDirs,
    }

    /// What a frame needs to be painted after the fact.
    #[derive(Default)]
    pub(super) struct Recording {
        textures: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
    }

    impl Harness {
        pub(super) fn new() -> Self {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let names = TagNameIndex::load_from_definitions(&locate_definitions_root());
            // A wheel over a dropdown would otherwise cycle it, editing the tag
            // under a scroll scenario.
            let prefs = GuiPrefs { scroll_to_cycle_dropdowns: false, ..Default::default() };
            let app = Baboon::assemble(
                &ctx,
                crate::app::shell::window_state::WindowStateTracker::for_test(),
                &prefs,
                HashSet::new(),
                None,
                names,
                None,
            );
            let pixels_per_point = std::env::var("BABOON_PERF_PPP")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(1.0);
            Self {
                ctx,
                app,
                time: 0.0,
                pixels_per_point,
                screen: SCREEN,
                painted: Vec::new(),
                painted_rects: Vec::new(),
                commands: Vec::new(),
                recording: None,
                _temp_dirs: TempDirs,
            }
        }

        /// A harness that keeps what [`Harness::shoot`] needs.
        pub(super) fn recording() -> Self {
            let mut harness = Self::new();
            harness.recording = Some(Recording::default());
            harness
        }

        /// Run one whole application frame with `events`, timed.
        pub(super) fn frame(&mut self, events: Vec<egui::Event>) -> FrameSample {
            self.time += 1.0 / 60.0;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(self.pixels_per_point);
            Counters::reset();
            let app = &mut self.app;
            let started = Instant::now();
            let mut output = self.ctx.run_ui(input, |ui| app.run_frame(ui));
            let run = started.elapsed();
            let counters = Counters::read();
            // Outside the timed spans: what a shot and the checks read. The
            // copies they make are not part of a real frame, so neither span
            // may include them.
            if let Some(recording) = &mut self.recording {
                for (id, deltas) in output.textures_delta.set.drain() {
                    recording.textures.extend(deltas.into_iter().map(|delta| (id, delta)));
                }
                recording.shapes = output.shapes.clone();
                recording.pixels_per_point = output.pixels_per_point;
            }
            output.textures_delta.clear();
            self.painted_rects = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .collect();
            self.painted = self.painted_rects.iter().map(|(text, _)| text.clone()).collect();
            // Moved, as eframe hands them over, rather than copied.
            let shapes = std::mem::take(&mut output.shapes);
            let started = Instant::now();
            let primitives = self.ctx.tessellate(shapes, output.pixels_per_point);
            let tessellate = started.elapsed();
            std::hint::black_box(primitives);
            self.commands = output.platform_output.commands;
            FrameSample {
                run,
                tessellate,
                counters,
            }
        }

        fn idle(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(Vec::new());
            }
        }

        fn painted_contains(&self, needle: &str) -> bool {
            self.painted.iter().any(|text| text.contains(needle))
        }

        /// Slide onto the `nth` painting of exactly `text` over a few frames,
        /// press and release, and return everything those frames asked the
        /// platform to do.
        pub(super) fn click(&mut self, text: &str, nth: usize) -> Vec<egui::OutputCommand> {
            let rect = self
                .painted_rects
                .iter()
                .filter(|(painted, _)| painted == text)
                .nth(nth)
                .map(|(_, rect)| *rect)
                .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", self.painted));
            self.click_at(rect.center())
        }

        /// [`Self::click`], at `target`.
        pub(super) fn click_at(&mut self, target: egui::Pos2) -> Vec<egui::OutputCommand> {
            let from = target - egui::vec2(30.0, 30.0);
            let button = |pressed| egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut steps: Vec<Vec<egui::Event>> = (1..=3)
                .map(|step| vec![pointer_at(from + (target - from) * step as f32 / 3.0)])
                .collect();
            steps.extend([vec![button(true)], vec![button(false)], Vec::new()]);
            let mut commands = Vec::new();
            for events in steps {
                self.frame(events);
                commands.extend(self.commands.iter().cloned());
            }
            commands
        }

        /// Click the chevron of the container titled `title`: its title is a
        /// label, and only the chevron opens and closes it.
        pub(super) fn toggle(&mut self, title: &str) -> Vec<egui::OutputCommand> {
            let rect = self
                .painted_rects
                .iter()
                .find(|(painted, _)| painted.trim() == title)
                .map(|(_, rect)| *rect)
                .unwrap_or_else(|| panic!("{title:?} is not painted: {:?}", self.painted));
            self.click_at(crate::app::editor::header_chevron_center(rect))
        }
    }

    fn pointer_at(point: egui::Pos2) -> egui::Event {
        egui::Event::PointerMoved(point)
    }

    fn wheel(dy: f32) -> egui::Event {
        egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }
    }

    /// A wheel that scrolls down for 40 frames, then up for 40, so a long
    /// measurement neither runs out of content nor sits at one end.
    fn ping_pong_wheel(frame: usize) -> f32 {
        if (frame / 40).is_multiple_of(2) {
            -WHEEL_STEP
        } else {
            WHEEL_STEP
        }
    }

    // ---------------------------------------------------------------------------
    // Fixture: the only code that knows how app state is laid out
    // ---------------------------------------------------------------------------

    pub(super) mod fixture {
        use super::*;
        use crate::core::source::{LoadedSourceData, TagEntry, TagEntryLocation, TagSource};
        use blam_tags::render_method::{
            BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode, RenderMethod,
            RenderMethodDefinition, RenderMethodDefinitionCategory,
            RenderMethodDefinitionCategoryOption, RenderMethodOption, RenderMethodOptionParameter,
            RenderMethodParameterType,
        };
        use blam_tags::{Enum, TagFieldData, TagReferenceData, TagStructMut};

        pub(in crate::app) const GAME: &str = "halo3_mcc";

        /// `folders` × `subfolders` × `tags` loose-file entries, as
        /// `folder_NN\sub_NN\tag_NNN.biped`. The defaults (40 × 10 × 150) are
        /// the 60,000 tags the browser virtualization tests use.
        pub(in crate::app) fn synthetic_entries(
            folders: usize,
            subfolders: usize,
            tags: usize,
        ) -> Vec<TagEntry> {
            let mut entries = Vec::with_capacity(folders * subfolders * tags);
            for top in 0..folders {
                for sub in 0..subfolders {
                    for tag in 0..tags {
                        let path = format!(r"folder_{top:02}\sub_{sub:02}\tag_{tag:03}.biped");
                        entries.push(TagEntry {
                            key: entry_key(&path),
                            display_path: path.clone(),
                            group_tag: u32::from_be_bytes(*b"bipd"),
                            group_name: Some("biped".to_owned()),
                            location: TagEntryLocation::LooseFile(tag_path::to_relative(&path)),
                        });
                    }
                }
            }
            entries
        }

        /// The key of the loose file a tag path names, relative to no root.
        pub(in crate::app) fn entry_key(display_path: &str) -> String {
            crate::core::tag_key::file_entry_key(&tag_path::to_relative(display_path))
        }

        /// The browser entry for a document built in memory.
        pub(in crate::app) fn document_entry(display_path: &str, tag: &TagFile) -> TagEntry {
            TagEntry {
                key: entry_key(display_path),
                display_path: display_path.to_owned(),
                group_tag: tag.header.group_tag,
                group_name: display_path
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_owned()),
                location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
            }
        }

        /// Install `entries` as the active kit's source: an in-memory source,
        /// so the browser draws the full (non-lazy) tree and nothing is read
        /// off disk. This is the tree container and monolithic sources draw,
        /// which are the ones that reach tens of thousands of tags.
        pub(in crate::app) fn install_kit(app: &mut Baboon, entries: Vec<TagEntry>) {
            install_kit_for_game(app, entries, GAME);
        }

        pub(in crate::app) fn install_kit_for_game(
            app: &mut Baboon,
            entries: Vec<TagEntry>,
            game: &str,
        ) {
            app.install_loaded_source(LoadedSourceData {
                label: "perf".to_owned(),
                source: TagSource::SingleFile {
                    path: PathBuf::from("perf-synthetic"),
                },
                names: app.model.default_names.clone(),
                game: GameId::from_id(game),
                tree: crate::core::source::build_tree(&entries),
                group_tree: crate::core::source::build_group_tree(&entries),
                all_entries: entries.clone(),
                entries: entries.into(),
                reverse_dependencies: None,
                initial_tag: None,
                key_hints: Default::default(),
                complete_scan: true,
                chosen_kit_layout: None,
            });
            let kit = &mut app.model.kits[app.model.active];
            let view = &mut app.views[kit.id];
            view.browser.mode = BrowserMode::Folders;
        }

        /// Open `tag` in a tab, as if it had just finished loading. Its entry
        /// must already be in the kit (see [`document_entry`]).
        pub(in crate::app) fn open_document(
            app: &mut Baboon,
            display_path: &str,
            tag: TagFile,
        ) -> String {
            let key = entry_key(display_path);
            let mut kit = app.kit_and_view(app.model.active);
            kit.kit.parsed_tags.insert(key.clone(), TagDocument::clean(tag));
            kit.open_tag_pane(&key);
            key
        }

        /// The tag pane's "Expand all" for `key`, applied on its next draw.
        pub(in crate::app) fn expand_all(app: &mut Baboon, key: &str) {
            app.views[app.model.kits[app.model.active].id]
                .pending_expand
                .insert(key.to_owned(), true);
        }

        /// The browser search box's contents, as if typed.
        pub(in crate::app) fn set_filter(app: &mut Baboon, text: &str) {
            app.views[app.model.kits[app.model.active].id].browser.filter = text.to_owned();
        }

        /// "Reveal in browser": opens the tag's folders and scrolls to it.
        pub(in crate::app) fn reveal(app: &mut Baboon, key: &str) {
            app.reveal_in_browser(key);
        }

        pub(in crate::app) fn open_terminal(
            app: &mut Baboon,
            lines: impl IntoIterator<Item = String>,
        ) {
            app.views[app.model.kits[app.model.active].id].terminal.open = true;
            app.kit_tools.terminal.lines = lines.into_iter().map(TerminalLineEntry::new).collect();
            app.kit_tools.terminal.scroll_to_bottom = true;
        }

        pub(in crate::app) fn last_terminal_line(app: &Baboon) -> Option<String> {
            app.kit_tools.terminal.lines.last().map(|line| line.text.clone())
        }

        pub(in crate::app) fn terminal_line(index: usize) -> String {
            format!(
                "{index}: tool.exe: importing C:\\Halo\\tags\\objects\\weapons\\rifle_{index}\\\
             render\\rifle_{index}.render_model from data\\objects\\weapons ... done"
            )
        }

        /// A new tag of `group` from this repository's definitions.
        pub(in crate::app) fn new_tag(group: &str) -> TagFile {
            new_tag_for(GAME, group)
        }

        pub(in crate::app) fn new_tag_for(game: &str, group: &str) -> TagFile {
            TagFile::new(
                locate_definitions_root()
                    .join(game)
                    .join(format!("{group}.json")),
            )
            .unwrap_or_else(|error| panic!("{game}/{group}.json: {error:?}"))
        }

        /// A Halo CE sound whose one pitch range holds `permutations`
        /// permutations of `seconds` of inline 16-bit PCM (the schema's default
        /// compression, big-endian; mono; 22 kHz): a sine sweep, so the
        /// waveform has shape. Inline samples are what CE plays from, so the
        /// player and its waveform work with no sound bank or audio files.
        pub(in crate::app) fn synthetic_ce_sound(permutations: usize, seconds: f32) -> TagFile {
            let mut tag = new_tag_for("haloce_mcc", "sound");
            let frames = (22_050.0 * seconds) as usize;
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("pitch ranges").expect("pitch ranges");
            let mut ranges = field.as_block_mut().expect("pitch ranges is a block");
            ranges.add_element();
            let mut range = ranges.element_mut(0).expect("the pitch range");
            let mut field = range.field_path_mut("permutations").expect("permutations");
            let mut block = field.as_block_mut().expect("permutations is a block");
            for index in 0..permutations {
                block.add_element();
                let mut permutation = block.element_mut(index).expect("the permutation");
                permutation
                    .field_path_mut("name")
                    .expect("permutation name")
                    .set(TagFieldData::String(format!("perm_{index}")))
                    .expect("set the permutation name");
                let mut samples = Vec::with_capacity(frames * 2);
                for frame in 0..frames {
                    let t = frame as f32 / 22_050.0;
                    let envelope = 0.5 + 0.5 * (t * 0.7 + index as f32).sin();
                    let value = (t * (220.0 + 40.0 * index as f32) * std::f32::consts::TAU).sin()
                        * envelope
                        * 20_000.0;
                    samples.extend_from_slice(&(value as i16).to_be_bytes());
                }
                permutation
                    .field_path_mut("samples")
                    .expect("permutation samples")
                    .set(TagFieldData::Data(samples))
                    .expect("set the samples");
            }
            tag
        }

        /// Give every block in `tag_struct` `counts[0]` elements, and every
        /// block in each block's first element `counts[1]`, and so on down.
        pub(in crate::app) fn populate_blocks(
            tag_struct: &mut TagStructMut<'_>,
            counts: &[usize],
        ) -> usize {
            let Some((&count, deeper)) = counts.split_first() else {
                return 0;
            };
            let ordinals: Vec<usize> = tag_struct
                .as_ref()
                .fields()
                .filter(|field| field.as_block().is_some())
                .map(|field| field.ordinal())
                .collect();
            let mut added = 0;
            for ordinal in ordinals {
                let Some(mut field) = tag_struct.field_at_mut(ordinal) else {
                    continue;
                };
                let Some(mut block) = field.as_block_mut() else {
                    continue;
                };
                let max = block.definition().max_count().max(1) as usize;
                for _ in 0..count.min(max) {
                    block.add_element();
                    added += 1;
                }
                if let Some(mut first) = block.element_mut(0) {
                    added += populate_blocks(&mut first, deeper);
                }
            }
            added
        }

        /// A scenario whose every top-level block holds `counts[0]` elements and
        /// so on down (see [`populate_blocks`]). Returns it with its element
        /// count.
        pub(in crate::app) fn large_scenario(counts: &[usize]) -> (TagFile, usize) {
            let mut tag = new_tag("scenario");
            let added = populate_blocks(&mut tag.root_mut(), counts);
            (tag, added)
        }

        /// A shader naming a render method definition of `categories`
        /// categories, each option declaring `parameters` parameters. The
        /// definition and options are put straight into the kit's caches — where
        /// the editor finds them once loaded — so nothing is read off disk.
        /// Returns the shader; [`install_render_method`] must run after the kit
        /// is installed.
        pub(in crate::app) fn synthetic_shader(categories: usize) -> TagFile {
            let mut tag = new_tag("shader");
            {
                let mut root = tag.root_mut();
                root.field_path_mut("render_method/definition")
                    .expect("shader has render_method/definition")
                    .set(TagFieldData::TagReference(TagReferenceData {
                        group_tag_and_name: Some((
                            u32::from_be_bytes(*b"rmdf"),
                            "shaders\\perf_shader".to_owned(),
                        )),
                    }))
                    .expect("set the shader's definition");
                let mut field = root
                    .field_path_mut("render_method/options")
                    .expect("shader has render_method/options");
                let mut options = field.as_block_mut().expect("options is a block");
                for _ in 0..categories {
                    options.add_element();
                }
            }
            tag
        }

        pub(in crate::app) fn install_render_method(
            app: &mut Baboon,
            shader: &TagFile,
            categories: usize,
            options_per_category: usize,
            parameters: usize,
        ) {
            let render_method = RenderMethod::from_tag(shader).expect("synthetic shader parses");
            let kit = &mut app.model.kits[app.model.active];
            let view = &mut app.views[kit.id];
            let mut definition_categories = Vec::new();
            for category in 0..categories {
                let mut options = Vec::new();
                for option in 0..options_per_category {
                    let option_path = format!("shaders\\perf_options\\cat{category}_opt{option}");
                    options.push(RenderMethodDefinitionCategoryOption {
                        option_name: format!("option_{option}"),
                        option_path: option_path.clone(),
                        vertex_function: String::new(),
                        pixel_function: String::new(),
                    });
                    let kinds = [
                        RenderMethodParameterType::Bitmap,
                        RenderMethodParameterType::Color,
                        RenderMethodParameterType::Real,
                        RenderMethodParameterType::Int,
                        RenderMethodParameterType::Bool,
                        RenderMethodParameterType::ArgbColor,
                    ];
                    let option_parameters = (0..parameters)
                        .map(|index| RenderMethodOptionParameter {
                            parameter_name: format!("perf_param_{category}_{index}"),
                            parameter_type: Some(Enum::from_variant(kinds[index % kinds.len()])),
                            source_extern: None,
                            default_bitmap_path: String::new(),
                            default_real_value: index as f32,
                            default_int_bool_value: 0,
                            flags: 0,
                            default_filter_mode: Enum::from_variant(BitmapFilterMode::Trilinear),
                            default_comparison_function: Enum::from_variant(
                                BitmapComparisonFunction::Never,
                            ),
                            default_address_mode: Enum::from_variant(BitmapAddressMode::Wrap),
                            default_filter_mode_index: 0,
                            default_address_mode_index: 0,
                            anisotropy_amount: 0,
                            default_color: blam_tags::math::ArgbColor(0xff80_4020),
                            default_bitmap_scale: 1.0,
                            help_text: String::new(),
                        })
                        .collect();
                    view.caches.rmop_cache.insert(
                        format!("rmop:{option_path}"),
                        Some(Arc::new(RenderMethodOption {
                            parameters: option_parameters,
                            filter_mode_names: Vec::new(),
                            address_mode_names: Vec::new(),
                        })),
                    );
                }
                definition_categories.push(RenderMethodDefinitionCategory {
                    category_name: format!("perf_category_{category}"),
                    vertex_function: String::new(),
                    pixel_function: String::new(),
                    options,
                });
            }
            view.caches.rmdf_cache.insert(
                format!("rmdf:{}", render_method.definition_path),
                Some(Arc::new(RenderMethodDefinition {
                    global_options_path: String::new(),
                    categories: definition_categories,
                    shared_pixel_shaders_path: String::new(),
                    shared_vertex_shaders_path: String::new(),
                    flags: 0,
                    version: 0,
                })),
            );
        }
    }

    // ---------------------------------------------------------------------------
    // Scenarios
    // ---------------------------------------------------------------------------

    /// What one scenario puts on screen, and what each measured frame does.
    struct Scenario {
        name: &'static str,
        what: &'static str,
        /// Build the state, and settle it over as many frames as it needs. Not
        /// timed.
        setup: fn(&mut Harness),
        /// The events for measured (and warm-up) frame `index`; may also change
        /// app state, as typing or streaming output would.
        step: fn(&mut Harness, usize) -> Vec<egui::Event>,
        /// Evidence the scenario showed what it claims, from the last frame.
        /// A scenario whose setup silently drew nothing would otherwise time an
        /// empty window and report it as a baseline.
        check: fn(&Harness, &Measured) -> Result<(), String>,
    }

    const MIDDLE_TAG: &str = "folder_20\\sub_05\\tag_075.biped";

    fn no_events(_: &mut Harness, _: usize) -> Vec<egui::Event> {
        Vec::new()
    }

    fn setup_kit_60k(h: &mut Harness) {
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(40, 10, 150));
        h.idle(3);
    }

    /// The real tag `BABOON_PERF_REAL_TAG` names, as `game|path/in/tags`
    /// (`haloreach_mcc|levels/solo/m10/m10.scenario`), from the kit its game's
    /// `BLAM_TEST_*` variable points at.
    const REAL_TAG: &str = "BABOON_PERF_REAL_TAG";

    /// Load the [`REAL_TAG`] kit and open the tag in it, settled, its
    /// sections collapsed.
    fn setup_real_tag(h: &mut Harness) {
        let spec = std::env::var(REAL_TAG).unwrap_or_else(|_| panic!("{REAL_TAG} is not set"));
        let (game_id, rel) = spec
            .split_once('|')
            .unwrap_or_else(|| panic!("{REAL_TAG} should be game|path, not {spec:?}"));
        let game = GameId::from_id(game_id).unwrap_or_else(|| panic!("no game {game_id:?}"));
        let root = PathBuf::from(crate::core::test_kits::tag_path(game_id, ""));
        let names = TagNameIndex::load_game(&locate_definitions_root(), game).unwrap();
        let entries = crate::core::source::scan_folder_subtree_entries(
            &root,
            std::path::Path::new(""),
            &names,
        )
        .unwrap();
        let key = entries
            .iter()
            .find(|entry| entry.display_path == tag_path::from_input(rel))
            .unwrap_or_else(|| panic!("{rel} is not in {}", root.display()))
            .key
            .clone();
        h.app.install_loaded_source(LoadedSourceData {
            label: "perf".to_owned(),
            source: TagSource::LooseFolder {
                root,
                game: Some(game),
                definitions_root: locate_definitions_root(),
            },
            names,
            game: Some(game),
            tree: crate::core::source::build_tree(&entries),
            group_tree: crate::core::source::build_group_tree(&entries),
            all_entries: entries.clone(),
            entries: entries.into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: true,
            chosen_kit_layout: None,
        });
        // The periodic index refresh would rescan the kit mid-measurement.
        let active = h.app.model.active;
        h.app.model.kits[active].index_jobs.next_refresh_at = f64::INFINITY;
        h.idle(3);
        let ctx = h.ctx.clone();
        h.app.select_entry(key.clone(), &ctx);
        let started = Instant::now();
        while !h.app.model.kits[h.app.model.active]
            .parsed_tags
            .contains_key(&key)
        {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(5));
            assert!(
                started.elapsed().as_secs() < 120,
                "{rel} took over 2 minutes to open"
            );
        }
        h.idle(5);
    }

    /// [`setup_real_tag`] with every section expanded.
    fn setup_real_tag_expanded(h: &mut Harness) {
        setup_real_tag(h);
        let key = h.app.model.kits[h.app.model.active].open_tabs[0].clone();
        fixture::expand_all(&mut h.app, &key);
        h.idle(5);
    }

    /// The real tag's pane drew its fields.
    fn real_tag_shown(h: &Harness, _: &Measured) -> Result<(), String> {
        let open = h.app.model.kits[h.app.model.active].open_tabs.len();
        (open == 1 && h.painted.len() > 20)
            .then_some(())
            .ok_or_else(|| format!("{open} tabs open, {} texts painted", h.painted.len()))
    }

    /// Every one of the 400 subfolders opened (by revealing a tag in each, the
    /// way "Reveal in browser" does), then the middle tag revealed: 60,440 rows
    /// expanded, the viewport in the middle of them.
    fn setup_browser_expanded(h: &mut Harness) {
        setup_kit_60k(h);
        for top in 0..40 {
            for sub in 0..10 {
                // Spelled with `\` as the synthetic entries are: a `/` path
                // stays one segment, which matches only where the platform
                // happens to display `/`, so on Windows no folder opened.
                let key = fixture::entry_key(&format!(r"folder_{top:02}\sub_{sub:02}\tag_000.biped"));
                fixture::reveal(&mut h.app, &key);
                h.idle(2);
            }
        }
        fixture::reveal(&mut h.app, &fixture::entry_key(MIDDLE_TAG));
        h.idle(4);
    }

    fn setup_large_tag(h: &mut Harness) -> String {
        let (tag, _) = fixture::large_scenario(&[64, 8]);
        let path = "levels\\perf\\perf.scenario";
        let mut entries = fixture::synthetic_entries(4, 5, 50);
        entries.push(fixture::document_entry(path, &tag));
        fixture::install_kit(&mut h.app, entries);
        let key = fixture::open_document(&mut h.app, path, tag);
        h.idle(2);
        key
    }

    fn setup_large_tag_expanded(h: &mut Harness) {
        let key = setup_large_tag(h);
        fixture::expand_all(&mut h.app, &key);
        h.idle(3);
    }

    /// A field label painted once, partway down the tag pane, and where.
    fn pane_label(h: &Harness) -> (String, f32) {
        h.painted_rects
            .iter()
            .filter(|(text, rect)| {
                rect.min.x > SCREEN.x * 0.3
                    && rect.min.y > SCREEN.y * 0.4
                    && rect.min.y < SCREEN.y * 0.7
                    && text.chars().any(|c| c.is_alphabetic())
                    && h.painted.iter().filter(|other| *other == text).count() == 1
            })
            .map(|(text, rect)| (text.clone(), rect.min.y))
            .next()
            .expect("a field label in the middle of the pane")
    }

    fn label_y(h: &Harness, label: &str) -> Option<f32> {
        h.painted_rects.iter().find(|(text, _)| text == label).map(|(_, rect)| rect.min.y)
    }

    /// Cancel in Save's changed-on-disk window closes it and leaves the
    /// tag's banner, so the choice is still waiting.
    #[test]
    fn cancelling_the_disk_save_window_keeps_the_banner() {
        let mut h = Harness::new();
        loose_kit(&mut h);
        let path = loose_path(&h, r"objects\weapons\rifle\rifle.biped");
        let key = file_entry_key(&path);
        let now = DiskStamp::of_file(&path).unwrap();
        let kit = active_id(&h);
        h.app.model.kits[h.app.model.active]
            .disk
            .notices
            .insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
        h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
            kit,
            key: key.clone(),
            display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
            group_tag: crate::app::loose_fixture::group_tag(fixture::GAME, "biped"),
        });
        h.idle(3);
        assert!(h.painted_contains("Tag Changed on Disk"));

        h.click("Cancel", 0);
        h.idle(2);

        assert!(h.app.dialogs.get::<crate::app::documents::DiskSaveConfirm>().is_none());
        assert!(!h.painted_contains("Tag Changed on Disk"));
        assert!(h.app.model.kits[h.app.model.active].disk.notices.contains_key(&key));
    }

    /// The changed-on-disk banner sits above the scrolling fields: showing it
    /// moves them down by its own height and no more, and answering it puts
    /// them back. The scroll position itself is untouched.
    #[test]
    fn the_disk_banner_keeps_the_fields_scrolled_where_they_were() {
        let mut h = Harness::new();
        let key = setup_large_tag(&mut h);
        fixture::expand_all(&mut h.app, &key);
        h.idle(3);
        let over = egui::pos2(SCREEN.x * 0.6, SCREEN.y * 0.6);
        h.frame(vec![pointer_at(over)]);
        let (top_label, _) = pane_label(&h);
        for _ in 0..12 {
            h.frame(vec![pointer_at(over), wheel(-120.0)]);
        }
        h.idle(30);
        assert!(
            label_y(&h, &top_label).is_none_or(|y| y < SCREEN.y * 0.4),
            "the wheel did not scroll the pane"
        );
        let (label, before) = pane_label(&h);

        let file = temp_dir("disk-banner").join("perf.scenario");
        std::fs::write(&file, b"changed").unwrap();
        let now = DiskStamp::of_file(&file).unwrap();
        h.app.model.kits[h.app.model.active].disk.notices.insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
        h.idle(3);
        assert!(h.painted_contains("perf.scenario changed on disk. You have unsaved edits."));
        let shown = label_y(&h, &label).expect("the field stays on screen");
        let moved = shown - before;
        assert!((16.0..=48.0).contains(&moved), "the fields moved {moved} points under the banner");

        h.click("Keep My Edits", 0);
        h.idle(3);
        assert!(!h.painted_contains("changed on disk"), "the banner goes once answered");
        assert!(!h.app.model.kits[h.app.model.active].disk.notices.contains_key(&key));
        let back = label_y(&h, &label).expect("the field is still on screen");
        assert!((back - before).abs() < 1.0, "the fields return to {before}, not {back}");
    }

    /// Typing `tag_075`, deleting back to `t`, then `tag_14`: every frame is a
    /// new query, so every frame re-filters all 60,000 entries.
    const FILTER_KEYSTROKES: [&str; 16] = [
        "t", "ta", "tag", "tag_", "tag_0", "tag_07", "tag_075", "tag_07", "tag_0", "tag_", "tag", "ta",
        "tag", "tag_", "tag_1", "tag_14",
    ];

    fn scenarios() -> Vec<Scenario> {
        vec![
            Scenario {
                name: "real_tag_collapsed",
                what: "the BABOON_PERF_REAL_TAG tag open, sections collapsed, no input",
                setup: setup_real_tag,
                step: no_events,
                check: real_tag_shown,
            },
            Scenario {
                name: "real_tag_expanded",
                what: "the BABOON_PERF_REAL_TAG tag open, every section expanded, no input",
                setup: setup_real_tag_expanded,
                step: no_events,
                check: real_tag_shown,
            },
            Scenario {
                name: "real_tag_expanded_wheel",
                what: "the BABOON_PERF_REAL_TAG tag expanded, mouse wheel over the fields every frame",
                setup: setup_real_tag_expanded,
                step: |_, index| vec![pointer_at(PANE_POINT), wheel(ping_pong_wheel(index))],
                check: real_tag_shown,
            },
            Scenario {
                name: "idle_welcome",
                what: "no kit loaded; the welcome screen",
                setup: |h| h.idle(3),
                step: no_events,
                check: |h, _| {
                    (!h.painted.is_empty())
                        .then_some(())
                        .ok_or_else(|| "nothing was painted".to_owned())
                },
            },
            Scenario {
                name: "idle_kit_60k",
                what: "60,000-tag kit loaded, folders collapsed, no tabs, no input",
                setup: setup_kit_60k,
                step: no_events,
                check: |h, _| {
                    h.painted_contains("folder_00")
                        .then_some(())
                        .ok_or_else(|| "browser did not show folder_00".to_owned())
                },
            },
            Scenario {
                name: "browser_60k_expanded_static",
                what: "60,440 rows expanded, viewport at the middle, no input",
                setup: setup_browser_expanded,
                step: no_events,
                check: |h, _| {
                    h.painted_contains("tag_075")
                        .then_some(())
                        .ok_or_else(|| format!("{MIDDLE_TAG} not in view after reveal"))
                },
            },
            Scenario {
                name: "browser_60k_wheel_scroll",
                what: "60,440 rows expanded, mouse wheel over the browser every frame",
                setup: setup_browser_expanded,
                step: |_, index| vec![pointer_at(BROWSER_POINT), wheel(ping_pong_wheel(index))],
                check: |_, measured| measured.scrolled(),
            },
            Scenario {
                name: "browser_filter_typing",
                what: "60,000-tag kit, the search query changes every frame",
                setup: setup_kit_60k,
                step: |h, index| {
                    fixture::set_filter(
                        &mut h.app,
                        FILTER_KEYSTROKES[index % FILTER_KEYSTROKES.len()],
                    );
                    Vec::new()
                },
                check: |h, _| {
                    (!h.painted_contains("No matching tags") && h.painted_contains("folder_"))
                        .then_some(())
                        .ok_or_else(|| "the filtered tree showed no matches".to_owned())
                },
            },
            Scenario {
                name: "tag_pane_scenario_static",
                what: "H3 scenario, every block 64 elements (first element's blocks 8), collapsed defaults, no input",
                setup: |h| {
                    setup_large_tag(h);
                },
                step: no_events,
                check: |h, _| {
                    h.painted_contains("perf.scenario")
                        .then_some(())
                        .ok_or_else(|| "the scenario tab did not draw".to_owned())
                },
            },
            Scenario {
                name: "tag_pane_scenario_expanded_static",
                what: "same scenario after Expand All, no input",
                setup: setup_large_tag_expanded,
                step: no_events,
                check: |h, _| {
                    h.painted_contains("perf.scenario")
                        .then_some(())
                        .ok_or_else(|| "the scenario tab did not draw".to_owned())
                },
            },
            Scenario {
                name: "tag_pane_scenario_expanded_scroll",
                what: "same scenario after Expand All, mouse wheel over the pane every frame",
                setup: setup_large_tag_expanded,
                step: |_, index| vec![pointer_at(PANE_POINT), wheel(ping_pong_wheel(index))],
                check: |_, measured| measured.scrolled(),
            },
            Scenario {
                name: "shader_editor",
                what: "H3 shader: 12 categories x 4 options, 12 parameters per option (memoized model)",
                setup: |h| {
                    let shader = fixture::synthetic_shader(12);
                    let path = "shaders\\perf.shader";
                    let mut entries = fixture::synthetic_entries(4, 5, 50);
                    entries.push(fixture::document_entry(path, &shader));
                    fixture::install_kit(&mut h.app, entries);
                    fixture::install_render_method(&mut h.app, &shader, 12, 4, 12);
                    fixture::open_document(&mut h.app, path, shader);
                    Counters::reset();
                    h.idle(3);
                },
                step: no_events,
                check: |h, _| {
                    h.painted_contains("PERF_CATEGORY_0")
                        .then_some(())
                        .ok_or_else(|| "the shader grid did not draw (raw-field fallback?)".to_owned())
                },
            },
            Scenario {
                name: "sound_player_ce_inline",
                what: "Halo CE sound, 24 permutations x 10 s inline PCM, player + waveform, no input",
                setup: |h| {
                    let sound = fixture::synthetic_ce_sound(24, 10.0);
                    let path = "sound\\perf\\perf.sound";
                    let mut entries = fixture::synthetic_entries(4, 5, 50);
                    entries.push(fixture::document_entry(path, &sound));
                    fixture::install_kit_for_game(&mut h.app, entries, "haloce_mcc");
                    fixture::open_document(&mut h.app, path, sound);
                    // The idle player asks the audio worker for its waveform;
                    // give the decode time to land.
                    for _ in 0..20 {
                        h.idle(1);
                        std::thread::sleep(Duration::from_millis(25));
                    }
                },
                step: no_events,
                check: |h, _| {
                    // The clip's length is read from its inline samples: proof the
                    // player found 10 s of PCM, not an empty tag.
                    (h.painted_contains("24 permutations") && h.painted_contains("0:10.000"))
                        .then_some(())
                        .ok_or_else(|| "the sound player did not find the inline samples".to_owned())
                },
            },
            Scenario {
                name: "terminal_20k_static",
                what: "terminal open at the bottom of 20,000 lines (the app's cap), no input",
                setup: |h| {
                    fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
                    fixture::open_terminal(&mut h.app, (0..20_000).map(fixture::terminal_line));
                    h.idle(4);
                },
                step: no_events,
                check: |h, _| {
                    h.painted_contains("19999: ")
                        .then_some(())
                        .ok_or_else(|| "the last terminal line is not in view".to_owned())
                },
            },
            Scenario {
                name: "terminal_20k_streaming",
                what: "terminal at its 20,000-line cap, one new line and autoscroll every frame",
                setup: |h| {
                    fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
                    fixture::open_terminal(&mut h.app, (0..20_000).map(fixture::terminal_line));
                    h.idle(4);
                },
                step: |h, index| {
                    h.app.push_terminal_line(fixture::terminal_line(1_000_000 + index));
                    Vec::new()
                },
                check: |h, _| {
                    // Autoscroll lands a frame after the line arrives, so the
                    // newest line itself may be just below the view; one of the
                    // last few streamed ones must be in it (scroll animation trails a
                    // line-per-frame stream by ~3 lines).
                    let last = fixture::last_terminal_line(&h.app).unwrap_or_default();
                    let newest: usize = last
                        .split(':')
                        .next()
                        .and_then(|number| number.parse().ok())
                        .unwrap_or_default();
                    (newest >= 1_000_000
                        && (newest - 8..=newest).any(|n| h.painted_contains(&format!("{n}: "))))
                    .then_some(())
                    .ok_or_else(|| format!("none of the newest lines (to {newest}) is in view"))
                },
            },
        ]
    }

    // ---------------------------------------------------------------------------
    // Measurement and report
    // ---------------------------------------------------------------------------

    struct Measured {
        samples: Vec<FrameSample>,
        /// Painted text of the first and last measured frames.
        first_painted: Vec<String>,
        last_painted: Vec<String>,
    }

    impl Measured {
        /// For scroll scenarios: the view changed while measuring.
        fn scrolled(&self) -> Result<(), String> {
            (self.first_painted != self.last_painted)
                .then_some(())
                .ok_or_else(|| "the wheel did not move the view".to_owned())
        }

        fn millis(&self, of: impl Fn(&FrameSample) -> Duration) -> Vec<f64> {
            let mut values: Vec<f64> = self
                .samples
                .iter()
                .map(|sample| of(sample).as_secs_f64() * 1000.0)
                .collect();
            values.sort_by(|a, b| a.partial_cmp(b).unwrap());
            values
        }

        fn mean_counter(&self, of: impl Fn(&Counters) -> usize) -> f64 {
            let total: usize = self.samples.iter().map(|sample| of(&sample.counters)).sum();
            total as f64 / self.samples.len().max(1) as f64
        }
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len().max(1) as f64
    }

    /// Nearest-rank percentile of sorted `values`.
    fn percentile(values: &[f64], p: f64) -> f64 {
        if values.is_empty() {
            return 0.0;
        }
        let rank = ((p / 100.0) * values.len() as f64).ceil() as usize;
        values[rank.clamp(1, values.len()) - 1]
    }

    fn env_usize(name: &str, default: usize) -> usize {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    }

    fn run_scenario(scenario: &Scenario, warmup: usize, frames: usize) -> (Measured, Duration) {
        let setup_started = Instant::now();
        let mut harness = Harness::new();
        (scenario.setup)(&mut harness);
        // No hover unless a step puts the pointer somewhere: a pointer resting
        // on a field raises its tooltip after a delay, which would time the
        // tooltip rather than the scenario.
        harness.frame(vec![egui::Event::PointerGone]);
        let setup = setup_started.elapsed();
        for index in 0..warmup {
            let events = (scenario.step)(&mut harness, index);
            harness.frame(events);
        }
        let mut samples = Vec::with_capacity(frames);
        let mut first_painted = Vec::new();
        for index in 0..frames {
            let events = (scenario.step)(&mut harness, warmup + index);
            samples.push(harness.frame(events));
            if index == 0 {
                first_painted = harness.painted.clone();
            }
        }
        let measured = Measured {
            samples,
            first_painted,
            last_painted: harness.painted.clone(),
        };
        if std::env::var_os("BABOON_PERF_DUMP").is_some() {
            eprintln!(
                "[perf] {}: last frame painted {} texts: {:?}",
                scenario.name,
                harness.painted.len(),
                harness.painted
            );
        }
        if let Err(problem) = (scenario.check)(&harness, &measured) {
            panic!("{}: {problem}", scenario.name);
        }
        (measured, setup)
    }

    /// Frame-time table for every scenario. `#[ignore]`d: it takes minutes in a
    /// debug build and its numbers mean nothing there or on a busy machine.
    #[test]
    #[ignore]
    fn perf_baseline() {
        let warmup = env_usize("BABOON_PERF_WARMUP", 20);
        let frames = env_usize("BABOON_PERF_FRAMES", 120).max(1);
        let only: Vec<String> = std::env::var("BABOON_PERF_ONLY")
            .map(|value| value.split(',').map(str::trim).map(str::to_owned).collect())
            .unwrap_or_default();
        let label = std::env::var("BABOON_PERF_LABEL").unwrap_or_default();
        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let ppp = Harness::new().pixels_per_point;

        let mut rows = Vec::new();
        let mut failures = Vec::new();
        for scenario in scenarios() {
            if !only.is_empty()
                && !only
                    .iter()
                    .any(|part| scenario.name.contains(part.as_str()))
            {
                continue;
            }
            if scenario.name.starts_with("real_tag") && std::env::var_os(REAL_TAG).is_none() {
                eprintln!("[perf] {} skipped: {REAL_TAG} is not set", scenario.name);
                continue;
            }
            eprintln!("[perf] {} — {}", scenario.name, scenario.what);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_scenario(&scenario, warmup, frames)
            }));
            match result {
                Ok((measured, setup)) => rows.push((scenario.name, measured, setup)),
                Err(panic) => {
                    let message = panic
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_else(|| "panicked".to_owned());
                    eprintln!("[perf] {} FAILED: {message}", scenario.name);
                    failures.push(format!("{}: {message}", scenario.name));
                }
            }
        }

        eprintln!();
        eprintln!(
            "Baboon frame-time baseline — {profile} build, {warmup} warm-up + {frames} measured frames, \
         {}x{} points @ {ppp} ppp{}",
            SCREEN.x,
            SCREEN.y,
            if label.is_empty() {
                String::new()
            } else {
                format!(", label `{label}`")
            }
        );
        eprintln!(
            "{:<34} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} | {:>8} {:>7} {:>7} {:>7} {:>6} | {:>8}",
            "scenario",
            "frames",
            "mean",
            "median",
            "p95",
            "max",
            "run",
            "tess",
            "treeRows",
            "fnPrev",
            "ddLbl",
            "termLn",
            "shader",
            "setup s"
        );
        let csv_path = std::env::var("BABOON_PERF_CSV").ok();
        let mut csv = String::new();
        for (name, measured, setup) in &rows {
            let total = measured.millis(FrameSample::total);
            let run = measured.millis(|sample| sample.run);
            let tess = measured.millis(|sample| sample.tessellate);
            let line = format!(
                "{:<34} {:>6} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} | {:>8.1} {:>7.1} {:>7.1} {:>7.1} {:>6.2} | {:>8.1}",
                name,
                measured.samples.len(),
                mean(&total),
                percentile(&total, 50.0),
                percentile(&total, 95.0),
                total.last().copied().unwrap_or_default(),
                mean(&run),
                mean(&tess),
                measured.mean_counter(|c| c.tree_rows),
                measured.mean_counter(|c| c.function_previews),
                measured.mean_counter(|c| c.dropdown_labels),
                measured.mean_counter(|c| c.terminal_lines),
                measured.mean_counter(|c| c.shader_models),
                setup.as_secs_f64(),
            );
            eprintln!("{line}");
            let _ = writeln!(csv, "{label},{profile},{ppp},{name},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.2},{:.2},{:.2},{:.2},{:.3}",
                measured.samples.len(),
                mean(&total),
                percentile(&total, 50.0),
                percentile(&total, 95.0),
                total.last().copied().unwrap_or_default(),
                mean(&run),
                mean(&tess),
                measured.mean_counter(|c| c.tree_rows),
                measured.mean_counter(|c| c.function_previews),
                measured.mean_counter(|c| c.dropdown_labels),
                measured.mean_counter(|c| c.terminal_lines),
                measured.mean_counter(|c| c.shader_models),);
        }
        eprintln!(
            "(ms per frame; run = ctx.run around Baboon::run_frame, tess = ctx.tessellate; counters are per-frame means)"
        );
        if let Some(path) = csv_path {
            use std::io::Write;
            let exists = std::path::Path::new(&path).exists();
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .expect("open BABOON_PERF_CSV");
            if !exists {
                writeln!(
                    file,
                    "label,profile,ppp,scenario,frames,mean_ms,median_ms,p95_ms,max_ms,run_ms,tess_ms,\
                 tree_rows,function_previews,dropdown_labels,terminal_lines,shader_models"
                )
                .unwrap();
            }
            file.write_all(csv.as_bytes()).unwrap();
            eprintln!("appended to {path}");
        }
        assert!(failures.is_empty(), "scenarios failed: {failures:#?}");
    }

    // Whole-frame smoke test: every window, dialog, prompt and pane the app can
    // show, opened one at a time over a populated app and drawn through
    // [`Baboon::run_frame`] — `eframe::App::logic` then `App::ui` — for several
    // frames.
    //
    // Each case is a `base` state (a kit of some kind, or nothing) and an `open`
    // step that puts one window or pane on top of it. The case runs [`FRAMES`]
    // frames and requires every one of its `expect` strings in the last frame's
    // painted text; a panic anywhere in the frame fails it too. A window paints
    // nothing on its first frame, and one that never drew would leave its title
    // and labels unpainted, so a window that silently stayed shut fails rather
    // than passing on an empty screen.
    //
    // The expectations are themselves checked: each case also runs its `base`
    // alone, and at least one `expect` string must be missing there. An
    // expectation the base already paints (a menu label, a browser row) would
    // pass whether or not the window drew, so it is rejected.
    //
    // The cases are split across [`SHARDS`] tests, which run in parallel; each
    // runs all of its cases and reports every failure together. Run them with
    // `cargo test frame_smoke`. `BABOON_SMOKE_ONLY=name,name` runs only cases
    // whose name contains one of them; `BABOON_SMOKE_DUMP=1` (with
    // `--nocapture`) prints every case's painted text.
    //
    // All data is synthetic: tags are built from this repository's
    // `definitions/` schemas, and the loose kits are temporary folders of those
    // tags. Nothing is read from a real kit or game.
    //
    // Adding a window is one row in [`cases`]. [`every_window_has_a_smoke_case`]
    // is what notices a window without one: it reads the `Baboon` struct out of
    // `src/app/mod.rs` and every `egui::Window::new` site out of `src/app/`, and
    // requires each field shaped like window state and each file that opens a
    // window to be named by some case, or listed in [`NOT_WINDOWS`] with the
    // reason. A new `Option<…Dialog>` field, or a new file with a window in it,
    // fails that test until it has a row here.

    /// Frames each case runs after its setup. A window's first frame only
    /// measures it; the second is the first that paints; the rest let anything
    /// it asks for on its first frames (a second layout pass, a fast worker)
    /// land.
    const FRAMES: usize = 6;

    type Step = fn(&mut Harness);

    /// One smoke case: a base state, one thing opened over it, and what must be
    /// on screen.
    struct Case {
        name: &'static str,
        /// `Baboon` fields this case opens: the registry
        /// [`every_window_has_a_smoke_case`] checks the struct against.
        fields: &'static [&'static str],
        /// Files under `src/app/` whose `egui::Window::new` this case draws.
        sources: &'static [&'static str],
        base: Step,
        open: Step,
        /// Every one must be painted by the last frame, and at least one must
        /// not be painted by `base` alone.
        expect: &'static [&'static str],
    }

    const fn case(
        name: &'static str,
        fields: &'static [&'static str],
        sources: &'static [&'static str],
        base: Step,
        open: Step,
        expect: &'static [&'static str],
    ) -> Case {
        Case {
            name,
            fields,
            sources,
            base,
            open,
            expect,
        }
    }

    // ---------------------------------------------------------------------------
    // Bases
    // ---------------------------------------------------------------------------

    fn welcome(_: &mut Harness) {}

    thread_local! {
        /// Folders the current case's bases made, removed after its frames.
        static TEMP_DIRS: std::cell::RefCell<Vec<PathBuf>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = crate::core::test_kits::unique_temp_dir(name);
        TEMP_DIRS.with(|dirs| dirs.borrow_mut().push(dir.clone()));
        dir
    }

    /// Held by every [`Harness`]: removes the folders [`temp_dir`] made on
    /// this thread when the harness goes, whether its test passed, failed or
    /// panicked. Tests that build a base themselves, not only the smoke
    /// runner, used to leave them in the system's temp folder.
    pub(super) struct TempDirs;

    impl Drop for TempDirs {
        fn drop(&mut self) {
            for dir in TEMP_DIRS.with(|dirs| std::mem::take(&mut *dirs.borrow_mut())) {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    /// The perf fixture's 1,000-tag in-memory Halo 3 kit.
    fn memory_kit(h: &mut Harness) {
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
    }

    /// A loose Halo 3 editing kit in a fresh temporary folder, holding a few
    /// synthetic tags written from the definitions.
    fn loose_kit(h: &mut Harness) {
        let root = temp_dir("frame-smoke-kit").join("tags");
        for (rel, group) in [
            ("objects\\weapons\\rifle\\rifle.biped", "biped"),
            ("objects\\weapons\\rifle\\rifle.scenery", "scenery"),
            ("levels\\smoke\\smoke.scenario", "scenario"),
        ] {
            let path = root.join(tag_path::to_relative(rel));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            fixture::new_tag(group).write(&path).unwrap();
        }
        let source = crate::core::source::load_editing_kit_layout(
            root,
            "Smoke Kit".to_owned(),
            GameId::from_id(fixture::GAME).unwrap(),
            &h.app.model.default_names,
            &locate_definitions_root(),
        )
        .expect("the synthetic loose kit loads");
        h.app.install_loaded_source(source);
    }

    /// Port Tags open in the loose kit on a two-tag download, as if checked:
    /// one tag new, one replacing a tag the kit has.
    fn seed_port_review(h: &mut Harness) {
        use crate::app::import::{CopyReview, ImportSourceFacts, MissingRow, TagImportDialog};
        use crate::core::kit_import::{
            Clash, Incoming, MissingReference, ReferenceCheck,
            SourceLayout,
        };
        h.app.open_port_tags_dialog(None);
        let root = loose_root(h);
        let existing = walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(Result::ok)
            .find(|entry| entry.file_type().is_file())
            .expect("the smoke kit has a tag")
            .into_path();
        let info = crate::core::folder_merge::fingerprint(&existing).unwrap();
        let source = root.with_file_name("download");
        let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
        dialog.source_input = source.display().to_string();
        dialog.resolved_input = dialog.source_input.clone();
        dialog.source_game = dialog.target_game.clone();
        dialog.destination_rel = "objects".to_owned();
        dialog.facts = Some(ImportSourceFacts {
            path: source.clone(),
            is_folder: true,
            tag_files: 2,
            skipped_files: 0,
            detected_game: None,
            game_is_settled: false,
            stamp: 0,
            included_stamp: None,
            layout: SourceLayout {
                tags_root: source.clone(),
                picked: source.clone(),
                data: None,
            },
        });
        let incoming = |rel: &str, clash| Incoming {
            source: source.join(rel),
            rel: rel.to_owned(),
            target_rel: format!("objects\\{rel}"),
            group_tag: 0,
            clash,
        };
        dialog.copy.checked_for =
            Some((dialog.resolved_input.clone(), "objects".to_owned(), false, Default::default(), Vec::new(), Vec::new(), dialog.kit));
        dialog.copy.review = Some(CopyReview {
            lookups: Default::default(),
            items: vec![
                incoming(
                    "crate.model",
                    Clash::Differs {
                        existing,
                        incoming_info: info.clone(),
                        existing_info: info,
                    },
                ),
                incoming("barrel.model", Clash::None),
            ],
            choices: vec![Some(crate::core::folder_merge::Choice::Replace), None],
            unsaved: vec![true, false],
            apply_to_rest: false,
            references: ReferenceCheck {
                missing: vec![MissingReference {
                    expected: "objects\\gone\\gone.bitmap".to_owned(),
                    needed_by: vec!["objects\\crate.model".to_owned()],
                    in_source: true,
                }],
                expected_prefix: Some("objects\\props".to_owned()),
            },
            included: Vec::new(),
            chain: vec![
                MissingRow {
                    path: "objects\\gone\\gone.bitmap".to_owned(),
                    in_source: true,
                    direct: true,
                    needed_by: vec!["objects\\crate.model".to_owned()],
                },
                MissingRow {
                    path: "objects\\gone\\detail.bitmap".to_owned(),
                    in_source: true,
                    direct: false,
                    needed_by: vec!["objects\\gone\\gone.bitmap".to_owned()],
                },
                MissingRow {
                    path: "objects\\gone\\noise.bitmap".to_owned(),
                    in_source: false,
                    direct: false,
                    needed_by: vec!["objects\\gone\\detail.bitmap".to_owned()],
                },
            ],
            all: ["barrel.model", "crate.model"]
                .into_iter()
                .map(|rel| crate::app::import::copy_import::PickedTag { rel: rel.to_owned(), group_tag: 0 })
                .collect(),
        });
    }

    /// [`seed_port_review`] as a conversion from another game: one tag
    /// that can't be ported and one that loses two fields.
    fn seed_port_conversion(h: &mut Harness) {
        use crate::app::import::{CantPort, FieldLoss, LostField, Staged, TagImportDialog, import_sources_for};
        seed_port_review(h);
        let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
        dialog.source_game = import_sources_for(&dialog.target_game)
            .first()
            .expect("something converts into the smoke kit's game")
            .to_string();
        let picked = dialog.facts.as_ref().unwrap().path.clone();
        dialog.copy.staged = Some(Staged::for_test(
            dialog.stage_key(),
            Some(picked),
            vec![CantPort {
                path: "objects\\odd\\odd.sound_looping".to_owned(),
                why: "Target profile has no sound_looping group".to_owned(),
            }],
            vec![FieldLoss {
                path: "objects\\crate.model".to_owned(),
                fields: vec![
                    LostField {
                        path: "variants/voice".to_owned(),
                        why: "No compatible target field for block".to_owned(),
                    },
                    LostField {
                        path: "lod distances".to_owned(),
                        why: "No compatible target field for real".to_owned(),
                    },
                ],
                output: None,
            }],
        ));
        dialog.copy.staged.as_mut().unwrap().complete = 1;
    }

    /// A Halo CE character's worth of field losses into Halo 3, for the
    /// Field Losses app shot: many tags, each with a different count.
    fn many_field_losses() -> Vec<crate::app::import::FieldLoss> {
        use crate::app::import::{FieldLoss, LostField};
        let tag = |path: &str, fields: &[(&str, &str)]| FieldLoss {
            path: path.to_owned(),
            fields: fields
                .iter()
                .map(|(path, why)| LostField { path: (*path).to_owned(), why: (*why).to_owned() })
                .collect(),
            output: None,
        };
        vec![
            tag(
                "characters\\elite\\elite.biped",
                &[
                    ("flags/turns without animating", "Target flags have no \"turns_without_animating\" bit"),
                    ("flags/uses player physics", "Target flags have no \"uses_player_physics\" bit"),
                    ("flashlight velocity scale", "No compatible target field for real"),
                    ("moving turning speed", "No compatible target field for angle"),
                    ("contact points", "No compatible target field for block"),
                    ("crouching camera height", "Checked field by field for these games, and there is no place for it"),
                ],
            ),
            tag(
                "characters\\elite\\elite.model_animations",
                &[("units/weapons/ik points", "No compatible target field for block")],
            ),
            tag(
                "characters\\elite\\elite.actor_variant",
                &[
                    ("grenade velocity", "No compatible target field for real"),
                    ("major upgrade", "Target enum has no \"major\" option"),
                ],
            ),
            tag(
                "weapons\\plasma rifle\\plasma rifle.weapon",
                &[
                    ("heat recovery threshold", "No compatible target field for real"),
                    ("overheated threshold", "No compatible target field for real"),
                    ("triggers/firing effects/firing damage", "No compatible target field for tag reference"),
                    ("illumination recovery time", "Checked field by field for these games, and there is no place for it"),
                ],
            ),
            tag(
                "weapons\\plasma rifle\\bolt.projectile",
                &[
                    ("flags/oriented along velocity", "Target flags have no \"oriented_along_velocity\" bit"),
                    ("material responses/potential response", "No compatible target field for block"),
                    ("detonation started", "No compatible target field for tag reference"),
                ],
            ),
            tag(
                "effects\\impact\\plasma.effect",
                &[("locations/marker name", "No compatible target field for string id")],
            ),
            tag(
                "sound\\elite\\die.sound",
                &[
                    ("promotion sound", "No compatible target field for tag reference"),
                    ("promotion count", "No compatible target field for short"),
                ],
            ),
            tag(
                "characters\\elite\\shaders\\elite armor.shader_model",
                &[
                    ("self illumination animation", "No compatible target field for block"),
                    ("reflection bump scale", "No compatible target field for real"),
                    ("detail function", "Target enum has no \"biased_add\" option"),
                ],
            ),
        ]
    }

    /// The tags root of the [`loose_kit`] base.
    fn loose_root(h: &Harness) -> PathBuf {
        h.app.model.loaded_tags_root().expect("a loose kit is loaded")
    }

    /// The loose kit's file for the tag path `rel`, joined segment by segment
    /// as the kit's scan joins it. A `/`-separated join keeps the `/` on
    /// Windows, giving a key the scan never produces.
    fn loose_path(h: &Harness, rel: &str) -> PathBuf {
        loose_root(h).join(tag_path::to_relative(rel))
    }

    fn halo2_bitmap_kit(h: &mut Harness) {
        let root = temp_dir("frame-smoke-h2-bitmap").join("tags");
        let path = root.join(tag_path::to_relative("bitmaps\\smoke.bitmap"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        fixture::new_tag_for("halo2_mcc", "bitmap").write(&path).unwrap();
        let mut source = crate::core::source::load_editing_kit_layout(
            root.clone(),
            "Halo 2 Smoke Kit".to_owned(),
            GameId::Halo2,
            &h.app.model.default_names,
            &locate_definitions_root(),
        ).expect("the synthetic Halo 2 kit loads");
        *source.entries = crate::core::source::scan_folder_subtree_entries(
            &root, std::path::Path::new(""), &source.names,
        ).unwrap();
        source.all_entries = source.entries.to_vec();
        source.complete_scan = true;
        h.app.install_loaded_source(source);
    }

    const CE_TAG: &str = "objects\\weapons\\rifle\\rifle.weapon";

    /// A Campaign Evolved container workspace with no containers on disk: its
    /// entries are in memory, which is all the dialogs over it read.
    fn container_kit(h: &mut Harness) {
        let entries: Vec<TagEntry> = [CE_TAG, "objects\\weapons\\rifle\\rifle.model"]
            .into_iter()
            .map(|path| TagEntry {
                key: format!("ce:{path}"),
                display_path: path.to_owned(),
                group_tag: if path.ends_with(".weapon") {
                    u32::from_be_bytes(*b"weap")
                } else {
                    u32::from_be_bytes(*b"hlmt")
                },
                group_name: path.rsplit_once('.').map(|(_, ext)| ext.to_owned()),
                location: TagEntryLocation::LooseFile(path.into()),
            })
            .collect();
        let root = temp_dir("frame-smoke-paks");
        h.app.install_loaded_source(LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            source: TagSource::IoStoreContainerSet {
                root,
                containers: Vec::new(),
                index: Default::default(),
                packages: Default::default(),
                shipped: Default::default(),
            },
            names: h.app.model.default_names.clone(),
            game: Some(GameId::CampaignEvolved),
            tree: crate::core::source::build_tree(&entries),
            group_tree: crate::core::source::build_group_tree(&entries),
            all_entries: entries.clone(),
            entries: entries.into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: true,
            chosen_kit_layout: None,
        });
    }

    fn ce_key() -> String {
        format!("ce:{CE_TAG}")
    }

    fn active_id(h: &Harness) -> KitId {
        h.app.model.active_kit_id()
    }

    fn biped_key() -> String {
        fixture::entry_key("folder_00\\sub_00\\tag_000.biped")
    }

    // --- tags for the pane cases: each base lists the tag, each open opens it ---

    const SCENARIO: &str = "levels\\smoke\\smoke.scenario";

    fn scenario_tag() -> TagFile {
        fixture::large_scenario(&[2]).0
    }

    /// An in-memory kit of `game` whose browser lists `path`.
    fn pane_kit(h: &mut Harness, game: &str, path: &str, tag: &TagFile) {
        let mut entries = fixture::synthetic_entries(2, 2, 10);
        entries.push(fixture::document_entry(path, tag));
        fixture::install_kit_for_game(&mut h.app, entries, game);
    }

    fn scenario_kit(h: &mut Harness) {
        pane_kit(h, fixture::GAME, SCENARIO, &scenario_tag());
    }

    fn open_scenario(h: &mut Harness) -> String {
        fixture::open_document(&mut h.app, SCENARIO, scenario_tag())
    }

    fn shader_kit(h: &mut Harness) {
        let shader = fixture::synthetic_shader(3);
        pane_kit(h, fixture::GAME, "shaders\\smoke.shader", &shader);
        fixture::install_render_method(&mut h.app, &shader, 3, 2, 4);
    }

    fn material_tag() -> TagFile {
        fixture::new_tag_for("halo4_mcc", "material")
    }

    fn sound_tag() -> TagFile {
        fixture::synthetic_ce_sound(2, 1.0)
    }

    const STRING_TAG: &str = "ui\\smoke.multilingual_unicode_string_list";

    fn string_kit(h: &mut Harness) {
        use blam_tags::string_list::{StringListEdit, apply_string_list_edits, read_string_list};
        let mut tag = fixture::new_tag("multilingual_unicode_string_list");
        let mut entry = read_string_list(&tag).unwrap().new_entry();
        entry.id = Some("smoke_message".to_owned());
        entry.texts[0] = Some("Smoke string".to_owned());
        apply_string_list_edits(&mut tag, Some(GameId::Halo3), &[StringListEdit::Insert { at: 0, entries: vec![entry] }]).unwrap();
        pane_kit(h, fixture::GAME, STRING_TAG, &tag);
        fixture::open_document(&mut h.app, STRING_TAG, tag);
    }

    /// Exercise the actual Cut/Paste command path that requests confirmation
    /// before moving between engines with different language sets.
    fn open_string_language_warning(h: &mut Harness) {
        use crate::app::editor::string_row_clipboard::{self as clipboard, RowAction, RowCommand, RowDocument, RowRequest, PasteMode};
        let key = fixture::entry_key(STRING_TAG);
        let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
        h.app.apply_string_row_command(RowCommand {
            document: RowDocument { kit: active_id(h), key, id: doc.id },
            revision: None, confirmed: false, cut_token: None,
            request: RowRequest { action: RowAction::Copy { cut: true }, selected: [0].into_iter().collect(), language: 0, scope: "smoke".to_owned() },
        }, &h.ctx);
        let data = clipboard::active(&h.ctx).expect("the source row is cut").data.clone();
        h.app.add_kit();
        let target = fixture::new_tag_for("halo2_mcc", "multilingual_unicode_string_list");
        pane_kit(h, "halo2_mcc", STRING_TAG, &target);
        let key = fixture::open_document(&mut h.app, STRING_TAG, target);
        let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
        h.app.apply_string_row_command(RowCommand {
            document: RowDocument { kit: active_id(h), key, id: doc.id },
            revision: None, confirmed: false, cut_token: None,
            request: RowRequest { action: RowAction::Paste { mode: PasteMode::Above, data }, selected: Default::default(), language: 0, scope: "smoke".to_owned() },
        }, &h.ctx);
    }

    fn render_model_tag() -> TagFile {
        fixture::new_tag("render_model")
    }

    /// A Halo 3 light, whose function fields sit near the top of the tag.
    fn light_tag() -> TagFile {
        fixture::new_tag("light")
    }

    // ---------------------------------------------------------------------------
    // Cases
    // ---------------------------------------------------------------------------

    fn cases() -> Vec<Case> {
        let mut cases = vec![
            case(
                "bitmap_reimport_confirm",
                &["dialog:BitmapReimportConfirm"],
                &[],
                halo2_bitmap_kit,
                |h| {
                    let key = h.app.model.source().unwrap().entries[0].key.clone();
                    h.app.begin_reimport_bitmap(key, &h.ctx.clone());
                },
                &["Reimport Bitmap Folder?", "Reimport Folder", "Cancel"],
            ),
            case(
                "home_welcome_with_loaded_kit",
                &["shell.home_open"],
                &[],
                memory_kit,
                |h| { idle(h); let group = home_group(h); h.app.apply_app_action(AppAction::ShowHome { group }, &h.ctx.clone()); },
                &["Start", "Open a tags folder"],
            ),
            // --- the shell ---
            case(
                "kit_browser",
                &[],
                &[],
                welcome,
                memory_kit,
                &["folder_00", "folder_03", "search tags"],
            ),
            case(
                "terminal",
                &["kit_tools.terminal"],
                &[],
                memory_kit,
                |h| fixture::open_terminal(&mut h.app, (0..50).map(fixture::terminal_line)),
                &["Open full log", ": tool.exe: importing"],
            ),
            // --- tag panes, one per editor kind ---
            case(
                "pane_generic_fields",
                &[],
                &[],
                scenario_kit,
                |h| {
                    open_scenario(h);
                },
                &["smoke.scenario", "Skies"],
            ),
            case(
                "pane_shader",
                &[],
                &[],
                shader_kit,
                |h| {
                    fixture::open_document(
                        &mut h.app,
                        "shaders\\smoke.shader",
                        fixture::synthetic_shader(3),
                    );
                },
                &["smoke.shader", "PERF_CATEGORY_0"],
            ),
            case(
                "pane_material",
                &[],
                &[],
                |h| pane_kit(h, "halo4_mcc", "shaders\\smoke.material", &material_tag()),
                |h| {
                    fixture::open_document(&mut h.app, "shaders\\smoke.material", material_tag());
                },
                &["smoke.material"],
            ),
            case(
                "pane_sound",
                &["audio"],
                &[],
                |h| pane_kit(h, "haloce_mcc", "sound\\smoke.sound", &sound_tag()),
                |h| {
                    fixture::open_document(&mut h.app, "sound\\smoke.sound", sound_tag());
                },
                &["smoke.sound", "Sound Player", "(2)"],
            ),
            case(
                "pane_bitmap",
                &[],
                &[],
                |h| {
                    let bitmap = fixture::new_tag("bitmap");
                    pane_kit(h, fixture::GAME, "bitmaps\\smoke.bitmap", &bitmap);
                },
                |h| {
                    let bitmap = fixture::new_tag("bitmap");
                    fixture::open_document(&mut h.app, "bitmaps\\smoke.bitmap", bitmap);
                },
                &["smoke.bitmap"],
            ),
            case(
                "pane_model_preview",
                &[],
                &[],
                |h| {
                    let model = render_model_tag();
                    pane_kit(h, fixture::GAME, "objects\\smoke.render_model", &model);
                },
                |h| {
                    let model = render_model_tag();
                    let key = fixture::open_document(&mut h.app, "objects\\smoke.render_model", model);
                    let kit = &mut h.app.model.kits[h.app.model.active];
                    let view = &mut h.app.views[kit.id];
                    view.caches.model_previews.entry(key).or_default().active_tab =
                        ModelTagPanelTab::ModelPreview;
                },
                &["smoke.render_model", "Model Preview"],
            ),
            case(
                "pane_function_rows",
                &[],
                &[],
                |h| pane_kit(h, fixture::GAME, "objects\\smoke.light", &light_tag()),
                |h| {
                    let key = fixture::open_document(&mut h.app, "objects\\smoke.light", light_tag());
                    fixture::expand_all(&mut h.app, &key);
                    // The grouped input controls make the editor taller;
                    // include it beneath the light's preceding fields.
                    h.ctx.set_zoom_factor(0.75);
                },
                &["smoke.light", "Function Type"],
            ),
            // --- synthetic panes ---
            case(
                "pane_bitmap_library",
                &[],
                &[],
                memory_kit,
                |h| h.app.open_bitmap_library(),
                &["Bitmap Library", "No bitmap tags in this workspace."],
            ),
            case(
                "pane_model_library",
                &[],
                &[],
                memory_kit,
                |h| h.app.open_model_library(),
                &["Model Library", "No render model tags in this workspace."],
            ),
            case(
                "pane_git_review",
                &[],
                &[],
                loose_kit,
                |h| h.app.kit_and_view(h.app.model.active).open_tag_pane(GIT_REVIEW_KEY),
                &["Git Review", "No Git repository found"],
            ),
            case(
                "pane_blam",
                &[],
                &[],
                loose_kit,
                |h| h.app.kit_and_view(h.app.model.active).open_tag_pane(BLAM_KEY),
                &["Blam!", "No import has run yet."],
            ),
            case(
                "pane_folder",
                &[],
                &[],
                loose_kit,
                |h| {
                    let ctx = h.ctx.clone();
                    h.app.handle_browser_action(
                        BrowserAction::OpenFolderBrowser {
                            rel_path: PathBuf::from("objects/weapons/rifle"),
                            label: "rifle".to_owned(),
                            open_in_new_tab: false,
                        },
                        ctx,
                    );
                    // Flat view paints rows only after its catalogue is ready.
                    // A fixed frame count can finish before that worker under suite load.
                    h.frame(Vec::new());
                    crate::app::loose_fixture::pump_until(
                        &mut h.app,
                        "folder browser catalogue",
                        |app| app.model.kits[app.model.active].source.as_ref()
                            .is_some_and(|source| source.complete_scan),
                    );
                },
                &["rifle.biped", "rifle.scenery"],
            ),
            // --- the three tile trees, split ---
            case(
                "tiles_tag_tree_split",
                &[],
                &[],
                |h| {
                    let mut entries = fixture::synthetic_entries(2, 2, 10);
                    entries.push(fixture::document_entry(
                        "shaders\\left.shader",
                        &fixture::synthetic_shader(1),
                    ));
                    entries.push(fixture::document_entry("levels\\right.scenario", &scenario_tag()));
                    fixture::install_kit(&mut h.app, entries);
                },
                |h| {
                    fixture::open_document(
                        &mut h.app,
                        "shaders\\left.shader",
                        fixture::synthetic_shader(1),
                    );
                    let mut kit = h.app.kit_and_view(h.app.model.active);
                    let key = fixture::entry_key("levels\\right.scenario");
                    kit.kit.parsed_tags.insert(key.clone(), TagDocument::clean(scenario_tag()));
                    kit.open_tag_pane_beside(&key);
                },
                &["left.shader", "right.scenario"],
            ),
            case(
                "tiles_kit_tree_split",
                &[],
                &[],
                |h| {
                    fixture::install_kit_for_game(
                        &mut h.app,
                        fixture::synthetic_entries(2, 2, 10),
                        fixture::GAME,
                    );
                },
                |h| {
                    h.app.add_kit();
                    let entries = fixture::synthetic_entries(1, 1, 5)
                        .into_iter()
                        .map(|mut entry| {
                            entry.display_path = entry.display_path.replace("folder_", "second_");
                            entry.key = fixture::entry_key(&entry.display_path);
                            entry
                        })
                        .collect();
                    fixture::install_kit_for_game(&mut h.app, entries, "haloreach_mcc");
                    let ids: Vec<KitId> = h.app.model.kits.iter().map(|kit| kit.id).collect();
                    let mut tree = egui_tiles::Tree::empty(egui::Id::unique("smoke_kit_tree"));
                    let panes = ids.iter().map(|id| tree.tiles.insert_pane(*id)).collect();
                    tree.root = Some(tree.tiles.insert_horizontal_tile(panes));
                    h.app.kit_tree = tree;
                },
                &["folder_00", "second_00"],
            ),
            case(
                "tiles_chimp_surface",
                &[],
                &[],
                |h| {
                    h.app.model.prefs.enable_chimp = true;
                    container_kit(h);
                },
                |h| h.app.views[h.app.model.kits[h.app.model.active].id].surface = KitSurface::Chimp,
                &["The Unreal package index has not been started."],
            ),
            // --- windows over the shell ---
            case(
                "first_run_storage",
                &["dialog:FirstRunWizardState"],
                &["shell/first_run.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(FirstRunWizardState::new(None, &h.app.model.prefs))
                },
                &["Welcome to Baboon", "Installed mode (recommended)"],
            ),
            case(
                "first_run_interface",
                &["dialog:FirstRunWizardState"],
                &["shell/first_run.rs"],
                welcome,
                |h| {
                    let mut wizard = FirstRunWizardState::new(None, &h.app.model.prefs);
                    wizard.page = FirstRunPage::Interface;
                    h.app.dialogs.open(wizard);
                },
                &["Welcome to Baboon", "Updates and interface"],
            ),
            case(
                "first_run_editing_kits",
                &["dialog:FirstRunWizardState"],
                &["shell/first_run.rs"],
                welcome,
                |h| {
                    let mut wizard = FirstRunWizardState::new(None, &h.app.model.prefs);
                    wizard.page = FirstRunPage::EditingKits;
                    // Detection searches the machine for installed kits; the
                    // case is about the page, not about what is installed here.
                    wizard.editing_kit_detection_ran = true;
                    h.app.dialogs.open(wizard);
                },
                &["Welcome to Baboon", "Detected paths fill only empty entries."],
            ),
            case(
                "help_about",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::About));
                },
                &["Baboon Help", "blam-tags created by"],
            ),
            case(
                "help_doc",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::Doc));
                },
                &["Baboon Help", "Supported games"],
            ),
            case(
                "help_tutorials",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::Tutorials));
                },
                &["Baboon Help", "Watch on YouTube"],
            ),
            case(
                "help_script_doc",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::ScriptDoc));
                },
                &["Baboon Help", "Network safe"],
            ),
            case(
                "help_tag_compat",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::TagCompat));
                },
                &["Baboon Help", "Only what is lost"],
            ),
            case(
                "help_map_names",
                &["dialog:HelpWindow"],
                &["help/window.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(HelpWindow::new(&h.app.help, HelpPanelTab::MapNames));
                },
                &["Baboon Help", "The Pillar of Autumn"],
            ),
            case(
                "settings_general",
                &["dialog:SettingsWindow"],
                &["shell/settings.rs"],
                welcome,
                |h| {
                    h.app.open_settings(Some(SettingsTab::General));
                },
                &["Settings", "Session Restore"],
            ),
            case(
                "settings_editing_kits",
                &["dialog:SettingsWindow"],
                &["shell/settings.rs"],
                welcome,
                |h| {
                    h.app.open_settings(Some(SettingsTab::EditingKits));
                },
                &["Settings", "Auto Detect"],
            ),
            case(
                "settings_interface",
                &["dialog:SettingsWindow"],
                &["shell/settings.rs"],
                welcome,
                |h| {
                    h.app.open_settings(Some(SettingsTab::Interface));
                },
                // The tab's first page; its theme rows push the rest below.
                &["Settings", "Theme files"],
            ),
            case(
                "theme_editor",
                &["dialog:ThemeEditorWindow"],
                &["shell/theme_editor.rs"],
                welcome,
                |h| {
                    h.app
                        .dialogs
                        .open(super::super::ThemeEditorWindow::for_active_theme());
                },
                &["Theme Editor - Light", "background", "inherited"],
            ),
            case(
                "theme_editor_gallery",
                &["dialog:ThemeEditorWindow"],
                &["shell/theme_editor.rs"],
                welcome,
                |h| {
                    h.app.dialogs.open(
                        super::super::ThemeEditorWindow::for_active_theme().with_gallery(),
                    );
                },
                &["Theme Editor - Light", "Widgets", "Collapsing header", "inherited"],
            ),
            case(
                "settings_custom_kit_draft",
                &["dialog:CustomEditingKitDraft"],
                &["shell/settings.rs"],
                welcome,
                |h| {
                    h.app.open_settings(Some(SettingsTab::EditingKits));
                    h.app.dialogs.open(CustomEditingKitDraft::new());
                },
                &["Editing Kit Root Folder"],
            ),
            case(
                "settings_custom_kit_removal",
                &["dialog:CustomEditingKitRemoval"],
                &["shell/settings.rs"],
                welcome,
                |h| {
                    h.app.open_settings(Some(SettingsTab::EditingKits));
                    h.app.dialogs.open(CustomEditingKitRemoval {
                        id: "smoke".to_owned(),
                        name: "Smoke Kit".to_owned(),
                    });
                },
                &["Remove Editing Kit?"],
            ),
            case(
                "find",
                &["search.find", "dialog:FindWindow"],
                &["search/find_window.rs"],
                |h| {
                    scenario_kit(h);
                    open_scenario(h);
                },
                |h| {
                    h.app.open_find();
                    h.app.search.find.query = "sky".to_owned();
                },
                &["Find", "Filter Results"],
            ),
            case(
                "tool_commands",
                &["dialog:ToolCommandsUiState"],
                &["kits/tool_commands_window.rs"],
                loose_kit,
                |h| h.app.dialogs.open(ToolCommandsUiState::default()),
                &["Tool Commands"],
            ),
            case(
                "locked_replace_confirm",
                &["dialog:LockedReplaceConfirm"],
                &[],
                memory_kit,
                |h| h.app.open_locked_replace_smoke_confirm(false),
                &["Replace Normally Locked Fields?", "1 normally locked field(s)", "Replace", "Cancel"],
            ),
            case(
                "locked_replace_all_confirm",
                &["dialog:LockedReplaceConfirm"],
                &[],
                memory_kit,
                |h| h.app.open_locked_replace_smoke_confirm(true),
                &["Replace Normally Locked Fields?", "Replace All", "Cancel"],
            ),
            case(
                "locked_replace_notice",
                &["dialog:LockedReplaceNotice"],
                &[],
                memory_kit,
                |h| h.app.replace_find_matches(false, &h.ctx),
                &["Replacement Could Not Be Completed", "OK"],
            ),
            case(
                "tag_compare",
                &["dialog:TagDiffState"],
                &["compare/tag_compare.rs"],
                |h| {
                    scenario_kit(h);
                    open_scenario(h);
                },
                |h| {
                    h.app.dialogs.open(TagDiffState {
                        kit: active_id(h),
                        a_key: fixture::entry_key(SCENARIO),
                        source: TagCompareSource::OpenTag,
                        b_kit: None,
                        b_key: None,
                        b_path: None,
                        comparison_kit_root: None,
                        git_history: Default::default(),
                        error: None,
                        view: Default::default(),
                        results: None,
                        git_pending: None,
                    });
                },
                &["Compare"],
            ),
            case(
                "content_explorer",
                &["dialog:ContentExplorer"],
                &["references/explorer.rs"],
                memory_kit,
                |h| {
                    let entries = &h.app.model.kits[h.app.model.active].source.as_ref().unwrap().entries;
                    let (focus, parents) = (entries[0].clone(), entries[1..3].to_vec());
                    h.app.dialogs.open(ContentExplorer {
                        kit: active_id(h),
                        focus,
                        parents,
                        children: Vec::new(),
                        filter: String::new(),
                        index_unavailable: true,
                        back: Vec::new(),
                        forward: Vec::new(),
                        revision: 0,
                        missing_children: Vec::new(),
                    });
                },
                &["Content Explorer", "Referenced By (2)", "References (0)", "This tag references no other tags."],
            ),
            case(
                "query_results",
                &["dialog:QueryResultsWindow"],
                &["search/result_windows.rs"],
                memory_kit,
                |h| {
                    let entries = h.app.model.kits[h.app.model.active].source.as_ref().unwrap().entries[..3]
                        .to_vec();
                    h.app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                        kit: active_id(h),
                        title: "Smoke Query Results".to_owned(),
                        entries,
                        annotations: Vec::new(),
                        note: None,
                        ref_target: None,
                    }));
                },
                &["Smoke Query Results", "tag_000"],
            ),
            case(
                "field_value_search",
                &["dialog:FieldValueSearchWindow"],
                &["search/result_windows.rs"],
                loose_kit,
                |h| h.app.dialogs.open(FieldValueSearchWindow::default()),
                &["Search Field Values"],
            ),
            case(
                "tag_reference_picker",
                &["dialog:TagReferencePickerWindow"],
                &["editor/dialogs.rs"],
                container_kit,
                |h| {
                    let kit = active_id(h);
                    h.app.dialogs.open(TagReferencePickerWindow {
                        state: TagReferencePickerState {
                            tag_key: ce_key(),
                            field_path: "model".to_owned(),
                            allowed_groups: vec![u32::from_be_bytes(*b"hlmt")],
                            search: String::new(),
                            matches: Default::default(),
                        },
                        shader_switch: None,
                        opened_at: None,
                        kit,
                    });
                },
                &["Select Tag Reference"],
            ),
            case(
                "colour_popup",
                &["dialog:ColorPopupWindow"],
                &["editor/material/color_picker.rs"],
                memory_kit,
                |h| {
                    let kit = active_id(h);
                    h.app.dialogs.open(ColorPopupWindow {
                        popup: Some(MaterialColorPopup::new("Smoke Tint", 1.0, 0.5, 0.25, 1.0)),
                        kit,
                        opened_at: None,
                        live: None,
                    });
                },
                &["Color Picker"],
            ),
            case(
                "function_popup",
                &["dialog:FunctionPopupWindow"],
                &["editor/function_editor/mod.rs"],
                memory_kit,
                |h| {
                    let bytes = decode_hex(&constant_function_hex(0.5)).unwrap();
                    let view = FunctionView::from_function(TagFunction::parse(&bytes).unwrap());
                    let kit = active_id(h);
                    h.app.dialogs.open(FunctionPopupWindow {
                        popup: Some(FunctionPopup::new(
                            biped_key(),
                            "Smoke Function".to_owned(),
                            view,
                            true,
                        )),
                        kit,
                        opened_at: None,
                        live: None,
                    });
                },
                &["Smoke Function"],
            ),
            case(
                "save_changes_prompt",
                &["dialog:SaveChangesPrompt"],
                &["documents/close.rs"],
                memory_kit,
                |h| {
                    h.app.dialogs.open(SaveChangesPrompt {
                        kit: h.app.model.kits[0].id,
                        can_stash: false,
                        dirty_tags: vec![DirtyTagEntry {
                            path: "objects\\smoke.biped".to_owned(),
                            tag_id: biped_key(),
                            checked: true,
                        }],
                        pending_action: PendingCloseAction::App,
                        error: None,
                        stash_file: None,
                        stashed: 0,
                        confirm_discard: false,
                    });
                },
                &["Save Changes?", "objects\\smoke.biped"],
            ),
            case(
                "last_opened_windows",
                &["dialog:LastOpenedWindowsPrompt"],
                &["shell/session.rs"],
                welcome,
                |h| {
                    h.app.dialogs.open(LastOpenedWindowsPrompt {
                        recents_token: None,
                        kits: vec![crate::app::shell::session::LastOpenedWindowsKit {
                            checked: true,
                            source_kind: crate::app::shell::session::LastSessionSourceKind::LooseFolder,
                            source_path: PathBuf::from("/no/such/smoke/tags"),
                            game: Some(fixture::GAME.to_owned()),
                            profile_id: None,
                            profile_name: None,
                            profile_root: None,
                            source_available: false,
                            project_path: None,
                            has_stash: false,
                            browser_mode: None,
                            browser_sort: None,
                            entries: vec![crate::app::shell::session::LastOpenedWindowEntry {
                                tag: crate::app::shell::session::LastSessionTag {
                                    key: "file:/no/such/smoke.biped".to_owned(),
                                    label: "smoke.biped".to_owned(),
                                    group_tag: u32::from_be_bytes(*b"bipd"),
                                    path: None,
                                },
                                checked: false,
                                available: false,
                            }],
                            folder_entries: Vec::new(),
                            chimp_entries: Vec::new(),
                            bitmap_library_open: false,
                            model_library_open: false,
                            active_chimp_package: None,
                            was_active: true,
                        }],
                        dont_ask_again: false,
                    });
                },
                &["Restore Last Opened Windows", "smoke.biped"],
            ),
            case(
                "block_confirm",
                &["dialog:BlockConfirm"],
                &["editor/actions.rs"],
                |h| {
                    scenario_kit(h);
                    open_scenario(h);
                },
                |h| {
                    h.app.dialogs.open(BlockConfirm {
                        opened_at: None,
                        kit: Some(active_id(h)),
                        tag_key: fixture::entry_key(SCENARIO),
                        path: "skies".to_owned(),
                        kind: BlockOpKind::DeleteAll,
                        message: "Delete every smoke element?".to_owned(),
                        confirm_label: "Delete".to_owned(),
                    });
                },
                &["Confirm", "Delete every smoke element?"],
            ),
            case(
                "entry_index_wait_notice",
                &["dialog:IndexingNotice"],
                &["shell/workspace.rs"],
                memory_kit,
                |h| {
                    h.app.dialogs.open(IndexingNotice);
                    h.app.model.kits[h.app.model.active].scanning_entries = true;
                },
                &["Indexing"],
            ),
            case(
                "save_before_folder_operation",
                &["dialog:SaveBeforeFolderOperation"],
                &["tag_ops/folder_merge_review.rs"],
                loose_kit,
                |h| {
                    h.app.dialogs.open(crate::app::tag_ops::folder_merge_review::SaveBeforeFolderOperation {
                        kit: h.app.model.kit_stamp(), rel_path: "objects/props".into(), label: "props".into(), moving: true, error: None,
                    });
                },
                &["Save Before Moving or Copying", "Save All and Continue"],
            ),
            case(
                "bulk_browser_prompt", &["dialog:BulkPrompt"], &[], loose_kit,
                |h| {h.app.dialogs.open(crate::app::browser::bulk::BulkPrompt {request:crate::app::browser::bulk::BulkRequest { destination:None, stamp:h.app.model.kit_stamp(),pane:String::new(),keys:Vec::new(),action:crate::app::browser::selection::BulkAction::Open },message:"Open 10 tag tabs?".into(),saves_first:false});},
                &["Confirm Selection Action","Continue"],
            ),
            case(
                "bulk_rename_items", &["dialog:BulkRenameDialog"], &[], loose_kit,
                |h| {h.app.dialogs.open(crate::app::browser::bulk_rename::BulkRenameDialog::for_smoke(h.app.model.kit_stamp()));},
                &["Bulk Rename","Original","Rename","Replace With"],
            ),
            case(
                "folder_merge_review",
                &["tag_ops.folder_merge"],
                &[],
                loose_kit,
                |h| {
                    use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                    let (answer, _rx) = mpsc::channel();
                    h.app.tag_ops.folder_merge = Some(MergeUi {
                        control: std::sync::Arc::new(MergeControl::default()),
                        covered: None,
                        items_preview: None,
                        review: Some(MergeReview { notice: None, kind: ReviewKind::Summary {
                            source: "objects/props".into(), destination: "levels/props".into(), files: 3, conflicts: 1,
                        }, answer, apply_remaining: false }),
                    });
                },
                &["Merge Folders", "3 incoming file(s), 1 conflict(s)"],
            ),
            case(
                "bulk_delete_review",
                &["tag_ops.folder_merge"],
                &[],
                loose_kit,
                |h| {
                    use crate::app::browser::bulk_rename::RenameIcon;
                    use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                    let (answer, _rx) = mpsc::channel();
                    h.app.tag_ops.folder_merge = Some(MergeUi {
                        control: std::sync::Arc::new(MergeControl::default()),
                        covered: None,
                        items_preview: None,
                        review: Some(MergeReview { notice: None, kind: ReviewKind::Delete {
                            selected: vec![("objects/props".into(), RenameIcon::Folder), ("smoke.scenario".into(), RenameIcon::Tag(None))],
                            referrers: vec![("levels/test.scenario".into(), 0)],
                            scripts: crate::app::browser::bulk_rename::ScriptRows {
                                rows: vec![crate::app::browser::bulk_rename::ScriptRow {
                                    path: "levels/scripts/test_mission.hsc".into(),
                                    count: "2 paths".into(),
                                    problem: Some("· 1 may break".into()),
                                    tooltip: "Line 4: objects/props/crate — missing".into(),
                                }],
                                notes: vec!["These scripts won't compile until the paths are fixed.".into()],
                                checking: false,
                            },
                            game: None, tags: 4, files: 1, folders: 2,
                        }, answer, apply_remaining: false }),
                    });
                },
                &["Delete Selected Items?", "2 Items to Delete", "2 Tags Will Have Missing References", "test_mission.hsc", "2 paths", "Delete"],
            ),
            case(
                "bulk_delete_review_checking",
                &["tag_ops.folder_merge"],
                &[],
                loose_kit,
                |h| {
                    use crate::app::browser::bulk_rename::RenameIcon;
                    use crate::app::tag_ops::folder_merge_review::{ItemsPreview, MergeControl, MergeUi};
                    h.app.tag_ops.folder_merge = Some(MergeUi {
                        control: std::sync::Arc::new(MergeControl::default()),
                        covered: None,
                        review: None,
                        items_preview: Some(ItemsPreview {
                            action: crate::app::tag_ops::folder_merge_review::ItemsAction::Delete,
                            selected: vec![("objects/props".into(), RenameIcon::Folder), ("smoke.scenario".into(), RenameIcon::Tag(None))],
                            game: None,
                            covered: Some("\u{201c}crate.scenery\u{201d} moves with its folder \u{201c}props\u{201d}, which is also selected.".into()),
                        }),
                    });
                },
                &["Delete Selected Items?", "2 Items to Delete", "Checking for Missing References…", "Checking references", "Delete", "which is also selected"],
            ),
            case(
                "bulk_move_review",
                &["tag_ops.folder_merge"],
                &[],
                loose_kit,
                |h| {
                    use crate::app::browser::bulk_rename::RenameIcon;
                    use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                    let (answer, _rx) = mpsc::channel();
                    h.app.tag_ops.folder_merge = Some(MergeUi {
                        control: std::sync::Arc::new(MergeControl::default()),
                        covered: None,
                        items_preview: None,
                        review: Some(MergeReview { notice: Some("Files changed while this was open, so it was checked again: the selected items changed.".into()), kind: ReviewKind::Move {
                            selected: vec![("objects/props".into(), RenameIcon::Folder), ("smoke.scenario".into(), RenameIcon::Tag(None))],
                            referrers: vec![("levels/test.scenario".into(), 0)],
                            scripts: Default::default(),
                            game: None, destination: "levels\\props".into(), conflicts: 1,
                        }, answer, apply_remaining: false }),
                    });
                },
                &["Move Selected Items?", "props", "2 Items to Move", "1 Reference to Fix", "1 item has the same name", "Move"],
            ),
            case(
                "single_item_move_review",
                &["tag_ops.folder_merge"],
                &[],
                loose_kit,
                |h| {
                    use crate::app::browser::bulk_rename::RenameIcon;
                    use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                    let (answer, _rx) = mpsc::channel();
                    h.app.tag_ops.folder_merge = Some(MergeUi {
                        control: std::sync::Arc::new(MergeControl::default()),
                        covered: None,
                        items_preview: None,
                        review: Some(MergeReview { notice: None, kind: ReviewKind::Move {
                            selected: vec![("smoke.scenario".into(), RenameIcon::Tag(None))],
                            referrers: vec![("levels/test.scenario".into(), 0)],
                            scripts: Default::default(),
                            game: None, destination: "levels/props".into(), conflicts: 1,
                        }, answer, apply_remaining: false }),
                    });
                },
                &["Move Selected Items?", "props", "Moves this item into the folder.", "Something here has the same name", "1 Reference to Fix", "Move"],
            ),
            case(
                "folder_refactor_lock",
                &["tag_ops.folder_refactor"],
                &[],
                memory_kit,
                |h| {
                    h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                        label: "Renaming smoke to fog".to_owned(),
                        phase: "Moving files".to_owned(),
                        progress: Some(0.5),
                    });
                },
                &["Renaming smoke to fog", "Baboon is locked until the folder operation finishes."],
            ),
            case(
                "bulk_delete_check",
                &["tag_ops.folder_refactor"],
                &[],
                memory_kit,
                |h| {
                    h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                        label: crate::app::tag_ops::folder_merge_review::DELETE_REVIEW_TITLE.to_owned(),
                        phase: "Checking references".to_owned(),
                        progress: None,
                    });
                },
                &["Delete Selected Items?", "Nothing is deleted until you confirm."],
            ),
            // --- ui/dialogs/ ---
            case(
                "global_shortcut_confirmation",
                &["dialog:AddShortcutDialog"],
                &["shell/shortcuts.rs"],
                loose_kit,
                |h| {
                    let app = crate::app::shell::shortcuts::AppShortcut {
                        id: "confirmation-smoke".to_owned(), kit: None,
                        name: "Shared App".to_owned(), path: PathBuf::from("shared.exe"),
                    };
                    let key = app.key();
                    h.app.model.prefs.app_shortcuts.push(app);
                    let dialog = crate::app::shell::shortcuts::AddShortcutDialog::for_global_removal(
                        &h.app.model, h.app.model.active, &key,
                    ).unwrap();
                    h.app.dialogs.open(dialog);
                },
                &["Remove Global Shortcut", "Keep Others as Copies", "Remove From Other Kits", "Cancel"],
            ),
            case(
                "add_shortcut",
                &["dialog:AddShortcutDialog"],
                &["shell/shortcuts.rs"],
                loose_kit,
                |h| {
                    let dialog = crate::app::shell::shortcuts::AddShortcutDialog::for_kit(
                        &h.app.model,
                        h.app.model.active,
                    );
                    h.app.dialogs.open(dialog);
                },
                &["Add Shortcut", "App Name", "App Path"],
            ),
            case(
                "new_tag",
                &["dialog:NewTagDialog"],
                &["tag_ops/new_tag_window.rs"],
                loose_kit,
                |h| h.app.open_new_tag_dialog(),
                &["New Tag"],
            ),
            case(
                "delete_confirm_loose",
                &["dialog:DeleteConfirm"],
                &[],
                loose_kit,
                |h| {
                    let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                    h.app.dialogs.open(DeleteConfirm {
                        scripts: None,
                        kit: active_id(h),
                        key: file_entry_key(&path),
                        display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                        kind: DeleteKind::Loose,
                        referrers: vec!["levels\\smoke\\smoke.scenario".to_owned()],
                        referrers_unavailable: false,
                        has_unsaved_edits: true,
                    });
                },
                &["Delete Tag?", "Delete Tag", "Cancel", "smoke.scenario", "1 Tag Will Have Missing References"],
            ),
            case(
                "disk_save_confirm",
                &["dialog:DiskSaveConfirm"],
                &[],
                loose_kit,
                |h| {
                    let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                    let key = file_entry_key(&path);
                    let now = DiskStamp::of_file(&path).unwrap();
                    let kit = active_id(h);
                    h.app.model.kits[h.app.model.active]
                        .disk
                        .notices
                        .insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
                    h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
                        kit,
                        key,
                        display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                        group_tag: crate::app::loose_fixture::group_tag(fixture::GAME, "biped"),
                    });
                },
                &["Tag Changed on Disk", "Save Anyway", "Reload from Disk", "Cancel", "rifle.biped"],
            ),
            case(
                "delete_folder_confirm",
                &["dialog:DeleteFolderConfirm"],
                &[],
                loose_kit,
                |h| h.app.open_delete_folder("objects/weapons/rifle".into(), &h.ctx.clone()),
                &["Delete Folder?", "Delete Folder", "Cancel"],
            ),
            case(
                "delete_confirm_container",
                &["dialog:DeleteConfirm"],
                &[],
                container_kit,
                |h| {
                    h.app.dialogs.open(DeleteConfirm {
                        scripts: None,
                        kit: active_id(h),
                        key: ce_key(),
                        display_path: CE_TAG.to_owned(),
                        kind: DeleteKind::Container {
                            target_label: "pakchunk0-smoke".to_owned(),
                        },
                        referrers: Vec::new(),
                        referrers_unavailable: true,
                        has_unsaved_edits: false,
                    });
                },
                &["Delete from Campaign Evolved Container?", "Delete Tag", "Cancel"],
            ),
            case(
                "rename_tag",
                &["dialog:RenameTagState"],
                &["tag_ops/rename_tag_window.rs"],
                loose_kit,
                |h| {
                    let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                    h.app.dialogs.open(RenameTagState {
                        scripts: None,
                        kit: active_id(h),
                        key: file_entry_key(&path),
                        old_display: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                        extension: "biped".to_owned(),
                        operation: TagNameOperation::Rename,
                        new_path_input: "smoke_rifle".to_owned(),
                        fixed_parent: String::new(),
                        focus_input: true,
                        referrers: Vec::new(),
                        referrers_unavailable: true,
                        is_container: false,
                        is_new_container: false,
                        whole_path_editable: false,
                        in_place_pak: None,
                    });
                },
                &["Original", "smoke_rifle.biped", "Cancel"],
            ),
            case(
                "duplicate_tag",
                &["dialog:RenameTagState"],
                &["tag_ops/rename_tag_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(RenameTagState {
                        scripts: None,
                        kit: active_id(h),
                        key: ce_key(),
                        old_display: CE_TAG.to_owned(),
                        extension: "weapon".to_owned(),
                        operation: TagNameOperation::Duplicate,
                        new_path_input: "rifle_copy".to_owned(),
                        fixed_parent: "objects\\weapons\\rifle".to_owned(),
                        focus_input: true,
                        referrers: Vec::new(),
                        referrers_unavailable: true,
                        is_container: true,
                        is_new_container: false,
                        whole_path_editable: false,
                        in_place_pak: None,
                    });
                },
                &["Duplicate Tag"],
            ),
            case(
                "import_tag",
                &["dialog:ImportTagDialog"],
                &["import/import_tag_dialog.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ImportTagDialog {
                        kit: active_id(h),
                        source_path: PathBuf::from("/no/such/smoke.weapon"),
                        folder_rel: "objects\\weapons".to_owned(),
                        name: "smoke".to_owned(),
                        group_tag: u32::from_be_bytes(*b"weap"),
                        group_name: "weapon".to_owned(),
                        extension: "weapon".to_owned(),
                        tag: Some(fixture::new_tag_for("haloce_evolved", "weapon")),
                        mode: ImportMode::Native {
                            comparison: None,
                            import_anyway: false,
                        },
                        profile_verdicts: Vec::new(),
                        error: None,
                    });
                },
                &["Import Tag"],
            ),
            case(
                "import_discard_confirm",
                &["dialog:PendingImport"],
                &["import/import_tag_dialog.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(PendingImport {
                        kit: active_id(h),
                        tag: fixture::new_tag_for("haloce_evolved", "weapon"),
                        target_key: ce_key(),
                    });
                },
                &["Discard unsaved changes?"],
            ),
            case(
                "port_tags_conversion",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                seed_port_conversion,
                &[
                    "Port Tags",
                    "Engines Far Apart",
                    "Halo: Combat Evolved and Halo 3 are far apart",
                    "1 tag converts to",
                    "in full",
                    "1 tag leaves some fields behind - see Field Losses above",
                    "1 tag can't be ported, and is left out - see Can't Port above",
                    "Can't Port",
                    "Field Losses",
                ],
            ),
            case(
                "port_tags_routed",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_conversion(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    let staged = dialog.copy.staged.as_mut().unwrap();
                    for _ in 0..2 {
                        let via = vec!["halo2_mcc".to_owned()];
                        staged.routed.push(crate::app::import::Routed { output: None, via });
                    }
                },
                &["2 tags went through Halo 2 on the way, so they were converted more than once."],
            ),
            case(
                "port_tags_cant_port_tab",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_conversion(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.tab = crate::app::import::PortTab::CantPort;
                },
                &["Can't Port", "left out", "Nothing to choose"],
            ),
            case(
                "port_tags_field_losses_tab",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_conversion(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.tab = crate::app::import::PortTab::FieldLosses;
                },
                &["Field Losses", "2 fields left behind", "Nothing to choose"],
            ),
            case(
                "port_tags_review",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_review(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.tab = crate::app::import::PortTab::Conflicts;
                },
                &[
                    "Port Tags",
                    "Full Tag Compatibility",
                    "Porting 2 Tags",
                    "1 tag is already here, but has changes - see Conflicts above",
                    "Conflicts",
                    "Missing References",
                    "unsaved changes",
                    "Choose\u{2026}",
                    "Action required on Conflicts and Missing References",
                ],
            ),
            case(
                "port_tags_all_tags_tab",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                seed_port_review,
                &["All Tags", "Untick any tags", "2 of 2 ticked", "barrel.model", "already here, with changes"],
            ),
            case(
                "port_tags_missing_tab",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_review(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.tab = crate::app::import::copy_import::PortTab::MissingReferences;
                },
                &["Conflicts", "Missing References", "in the source", "Choose\u{2026}"],
            ),
            case(
                "port_tags_decide_for_each",
                &["dialog:TagImportDialog"],
                &["import/port_window.rs"],
                loose_kit,
                |h| {
                    seed_port_review(h);
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.review.as_mut().unwrap().choices = vec![None, None];
                    dialog.copy.deciding = true;
                },
                &["Conflict 1 of 1", "Incoming", "Existing", "Keep Both", "Replace"],
            ),
            case(
                "copy_to_another_kit",
                &["dialog:CopyToKitDialog"],
                &["import/into_kit.rs"],
                loose_kit,
                |h| {
                    // A configured kit of the same game that isn't open.
                    h.app.model.prefs.editing_kit_paths.insert(
                        fixture::GAME.to_owned(),
                        std::env::temp_dir().join("baboon-smoke-other-kit"),
                    );
                    h.app.dialogs.open(crate::app::import::CopyToKitDialog {
                        kit: active_id(h),
                        source: loose_root(h).join("objects"),
                        label: "objects".to_owned(),
                    });
                },
                &["Port objects to Another Kit", "opens it first"],
            ),
            case(
                "cache_import",
                &["dialog:CacheImportDialog"],
                &["import/cache_window.rs"],
                loose_kit,
                |h| {
                    let target = CacheImportTarget {
                        kit: active_id(h),
                        label: "Smoke Kit".to_owned(),
                        game: GameId::from_id(fixture::GAME).unwrap(),
                        tags_root: loose_root(h),
                    };
                    h.app.dialogs.open(CacheImportDialog {
                        kit: active_id(h),
                        prefix: "objects\\weapons".to_owned(),
                        selected: 2,
                        targets: vec![target],
                        target_index: 0,
                        outside_tree: Default::default(),
                        outside_picked: Default::default(),
                        single: None,
                        destination: None,
                        replace: ReplaceChoice::Always,
                        conflicts: Default::default(),
                        conflict_picked: Default::default(),
                        conflicts_stale: false,
                        conflicts_failed: false,
                        folder_mode: false,
                        scanning: false,
                        running: false,
                        cancel: Default::default(),
                        progress: None,
                        report: None,
                        error: None,
                    });
                },
                &["Import Cache Folder"],
            ),
            case(
                "overwrite_confirm",
                &["dialog:OverwriteConfirm"],
                &["mods/overwrite_confirm.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(OverwriteConfirm {
                        kit: active_id(h),
                        key: ce_key(),
                        dont_ask: false,
                    });
                },
                &["Overwrite game files?"],
            ),
            case(
                "clear_stash_confirm",
                &["dialog:ClearStashConfirm"],
                &["mods/clear_stash_confirm.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ClearStashConfirm {
                        kit: active_id(h),
                        stashed: vec![CE_TAG.to_owned()],
                        unsaved: 1,
                    });
                },
                &["Clear unsaved modifications?"],
            ),
            case(
                "open_project_confirm",
                &["dialog:OpenProjectConfirm"],
                &["mods/open_project_confirm.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(crate::app::mods::OpenProjectConfirm {
                        kit: active_id(h),
                        project: "/no/such/smoke.baboon".to_owned(),
                        lacking: vec![(CE_TAG.to_owned(), false), (CE_TAG.to_owned(), true)],
                    });
                },
                &["Keep this workspace's stashed modifications?"],
            ),
            case(
                "container_dump_confirm",
                &["dialog:ContainerDumpConfirm"],
                &["export/container_dump_confirm.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ContainerDumpConfirm {
                        kit: active_id(h),
                        output: PathBuf::from("/no/such/smoke-out"),
                        total: 2,
                        scope: ContainerDumpScope::AllShipped,
                    });
                },
                &["Extract every shipped tag?"],
            ),
            case(
                "container_duplicate_confirm",
                &["dialog:ContainerDuplicateConfirm"],
                &["tag_ops/container_duplicate_confirm.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ContainerDuplicateConfirm {
                        kit: active_id(h),
                        key: ce_key(),
                        destination_leaf: "rifle_copy".to_owned(),
                    });
                },
                &["Duplicate in Campaign Evolved container?"],
            ),
            case(
                "container_folder",
                &["dialog:ContainerFolderDialog"],
                &["tag_ops/container_folder_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ContainerFolderDialog {
                        kit: active_id(h),
                        parent_rel: Some("objects".to_owned()),
                        renaming: None,
                        name_input: "smoke".to_owned(),
                        focus_input: true,
                        error: None,
                    });
                },
                &["New Folder"],
            ),
            case(
                "loose_folder_rename",
                &["dialog:LooseFolderRenameState"],
                &["tag_ops/loose_folder_rename_window.rs"],
                loose_kit,
                |h| {
                    h.app.dialogs.open(LooseFolderRenameState {
                        scripts: None,
                        kit: active_id(h),
                        rel_path: PathBuf::from("objects/weapons/rifle"),
                        parent_display: "objects\\weapons".to_owned(),
                        old_name: "rifle".to_owned(),
                        name_input: "smoke_rifle".to_owned(),
                        focus_input: true,
                        error: None,
                        tag_count: 2,
                        outside_referrers: None,
                    });
                },
                &["Original", "will now have new paths"],
            ),
            case(
                "exported_mod",
                &["dialog:ExportedMod"],
                &["mods/exported_mod_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ExportedMod {
                        stem: "Smoke_P".to_owned(),
                        directory: PathBuf::from("/no/such/Paks/~mods"),
                        count: 2,
                        skipped: 0,
                    });
                },
                &["Mod exported"],
            ),
            case(
                "mod_export",
                &["dialog:ModExportDialog"],
                &["mods/mod_export_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ModExportDialog {
                        kit: active_id(h),
                        review_only: false,
                        snapshot: CampaignProjectSnapshot {
                            game: "haloce_evolved".to_owned(),
                            source_path: PathBuf::new(),
                            selected_identity: None,
                            tabs: Vec::new(),
                            overlays: HashMap::new(),
                            history: Default::default(),
                            folders: Default::default(),
                        },
                        rows: vec![ModExportRow {
                            identity: CE_TAG.to_owned(),
                            display_path: CE_TAG.to_owned(),
                            group_tag: u32::from_be_bytes(*b"weap"),
                            kind: ModExportChange::Modified,
                            include: true,
                            bytes: 1024,
                            reason: None,
                            overridden_by: None,
                        }],
                        name: "Smoke".to_owned(),
                        folder: PathBuf::from("/no/such/Paks/~mods"),
                        overwrite_acknowledged: false,
                        expanded: HashSet::new(),
                        diffs: HashMap::new(),
                        diffing: Default::default(),
                        controls_height: 0.0,
                        existing_cache: None,
                        export_error: None,
                    });
                },
                &["Export Mod", "Smoke_P.utoc"],
            ),
            case(
                "keyword_manager",
                &["dialog:KeywordManager"],
                &["browser/keyword_manager.rs"],
                memory_kit,
                |h| h.app.dialogs.open(KeywordManager::new()),
                &["Manage Keywords", "Add New Keyword"],
            ),
            case(
                "keyword_change_confirm",
                &["dialog:KeywordChangeConfirm"],
                &["browser/keyword_manager.rs"],
                memory_kit,
                |h| {
                    h.app.dialogs.open(crate::app::browser::keyword_manager::KeywordChangeConfirm {
                        old: "wip".to_owned(),
                        old_name: "WIP".to_owned(),
                        into: None,
                        here: 1,
                        everywhere: 3,
                    })
                },
                &["Delete Keyword?", "All your editing kits", "3 tags and folders", "This can't be undone."],
            ),
            case(
                "layout_diff",
                &[],
                &["editor/layout_diff.rs"],
                // A Reach `sound_mix` in a Halo 3 kit: its layout isn't the
                // one the Halo 3 definitions give the group, so its header
                // carries the notice the window opens from.
                |h| {
                    let tag = fixture::new_tag_for("haloreach_mcc", "sound_mix");
                    pane_kit(h, fixture::GAME, "sound\\smoke.sound_mix", &tag);
                    fixture::open_document(&mut h.app, "sound\\smoke.sound_mix", tag);
                },
                |h| {
                    // The steps run before anything is drawn; the badge is
                    // found where the header paints it.
                    idle(h);
                    click_layout_badge(h);
                },
                &["Layout differences: smoke.sound_mix"],
            ),
            case(
                "tsv_paste",
                &["dialog:TsvPasteState"],
                &["editor/tsv_paste_window.rs"],
                |h| {
                    scenario_kit(h);
                    open_scenario(h);
                },
                |h| {
                    h.app.dialogs.open(TsvPasteState {
                        kit: active_id(h),
                        tag_key: fixture::entry_key(SCENARIO),
                        block_path: "skies".to_owned(),
                        block_label: "skies".to_owned(),
                        element_count: 2,
                        text: String::new(),
                        status: None,
                        opened_at: None,
                    });
                },
                &["Update Entries from TSV → skies"],
            ),
            case(
                "block_table",
                &["dialog:BlockTableState"],
                &["editor/block_table_window.rs"],
                |h| {
                    scenario_kit(h);
                    open_scenario(h);
                },
                |h| {
                    let kit = &h.app.model.kits[h.app.model.active];
                    let key = fixture::entry_key(SCENARIO);
                    let table = crate::app::editor::block_table_for(
                        kit.id,
                        &key,
                        &kit.parsed_tags[&key],
                        kit.source.as_ref(),
                        &kit.names,
                        crate::app::editor::BlockTableRequest {
                            path: "skies".to_owned(),
                            label: "skies".to_owned(),
                            view_scope: "smoke".to_owned(),
                            selected: 0,
                        },
                    )
                    .expect("the scenario's skies block");
                    h.app.dialogs.open(table);
                },
                &["Block Entry Table - skies"],
            ),
            case(
                "operation_notice",
                &["dialog:OperationNotice"],
                &["shell/operation_notice.rs"],
                welcome,
                |h| {
                    h.app.dialogs.open(OperationNotice {
                        title: "Smoke notice".to_owned(),
                        message: "The smoke operation finished.".to_owned(),
                        failure_note: None,
                    });
                },
                &["Smoke notice", "The smoke operation finished."],
            ),
            case(
                "extract_target",
                &["dialog:ExtractTargetPrompt"],
                &["export/extract_target_window.rs"],
                memory_kit,
                |h| {
                    h.app.dialogs.open(ExtractTargetPrompt {
                        kit: h.app.model.kits[0].id,
                        key: biped_key(),
                        display_path: "objects\\smoke.render_model".to_owned(),
                        kind: ExtractKind::Geometry,
                        source: blam_tags::game::Game::Halo3,
                        target: blam_tags::game::Game::Halo3,
                    });
                },
                &["Extract Geometry"],
            ),
            case(
                "string_extract",
                &["dialog:StringTransferWindow"],
                &["export/string_transfer_ui.rs"],
                string_kit,
                |h| h.app.open_string_transfer(&fixture::entry_key(STRING_TAG), false, &h.ctx),
                &["Extract Strings Settings", "Method:", "Destination:"],
            ),
            case(
                "string_import",
                &["dialog:StringTransferWindow"],
                &["export/string_transfer_ui.rs"],
                string_kit,
                |h| h.app.open_string_transfer(&fixture::entry_key(STRING_TAG), true, &h.ctx),
                &["Import Strings Settings", "Method:", "Destination:"],
            ),
            case(
                "string_move_language_warning",
                &["dialog:LanguageWarning"],
                &["editor/string_row_clipboard_app.rs"],
                string_kit,
                open_string_language_warning,
                &["Move String Rows Between Languages", "These source languages cannot be retained in the destination:", "Move Rows"],
            ),
            case(
                "chimp_discard",
                &["dialog:ChimpDiscardPrompt"],
                &["chimp/save.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ChimpDiscardPrompt {
                        kit: active_id(h),
                        packages: vec!["/Game/Smoke/SM_Smoke".to_owned()],
                        pending_action: None,
                        error: None,
                    });
                },
                &["Discard Chimp changes?"],
            ),
            case(
                "chimp_save",
                &["dialog:ChimpSaveDialog"],
                &["chimp/save.rs"],
                container_kit,
                |h| {
                    let kit = h.app.model.active;
                    h.app.open_chimp_save_dialog_for_test(kit);
                },
                &["Save Chimp changes"],
            ),
            case(
                "chimp_mesh_texture_prompt",
                &["dialog:ChimpMeshTexturePrompt"],
                &["chimp/prompts_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ChimpMeshTexturePrompt::for_test(
                        active_id(h),
                        "/Game/Smoke/SM_Smoke",
                    ));
                },
                &["Export textures with this mesh?"],
            ),
            case(
                "chimp_texture_export_prompt",
                &["dialog:ChimpTextureExportPrompt"],
                &["chimp/prompts_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ChimpTextureExportPrompt::for_test(
                        active_id(h),
                        "/Game/Smoke/T_Smoke",
                    ));
                },
                &["Extract texture"],
            ),
            case(
                "chimp_level_export_prompt",
                &["dialog:ChimpLevelExportPrompt"],
                &["chimp/prompts_window.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(ChimpLevelExportPrompt::for_test(
                        active_id(h),
                        "/Game/Smoke/L_Smoke",
                    ));
                },
                &["Export level"],
            ),
            case(
                "poke_scanning",
                &["dialog:PokeDialog"],
                &["runtime_poke.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(PokeDialog {
                        kit: active_id(h),
                        key: ce_key(),
                        state: PokeDialogState::Scanning,
                        dont_ask: false,
                        preflight: 0,
                    });
                },
                &["Poke Current Tag"],
            ),
            case(
                "poke_error",
                &["dialog:PokeDialog"],
                &["runtime_poke.rs"],
                container_kit,
                |h| {
                    h.app.dialogs.open(PokeDialog {
                        kit: active_id(h),
                        key: ce_key(),
                        state: PokeDialogState::Error("The smoke process is not running".to_owned()),
                        dont_ask: false,
                        preflight: 0,
                    });
                },
                &["Poke Current Tag", "The smoke process is not running"],
            ),
        ];
        cases.sort_by_key(|case| case.name);
        cases
    }

    /// `Baboon` fields shaped like window state (an `Option`, a flag, or a
    /// `…Dialog`/`…Prompt`/`…State` type) that are not a window of their own,
    /// and why. A field of that shape named neither here nor by a case fails
    /// [`every_window_has_a_smoke_case`].
    const NOT_WINDOWS: &[(&str, &str)] = &[
        ("window_state", "native window geometry tracker"),
        ("native_clock", "the clock of the latest input"),
        ("import.pending_copy", "an Import Tags waiting for a kit to load"),
        ("import.undo", "the last import's undo, offered in Import Tags' summary and the Edit menu"),
        ("import.undoing", "Undo Import running on a worker"),
        ("import.undoing_kit", "the kit a running Undo Import reports to, not a window"),
        ("import.undo_lost", "a flag beside Undo Import, not a window"),
        ("import.undo_held", "the last import's undo, set aside while a port runs"),
        ("shell.available_update", "data shown in Settings and the status bar"),
        ("shell.last_update_check", "data shown in Settings"),
        ("shell.first_run_pending", "a flag: setup is not finished, so automatic prefs writes leave it unfinished"),
        ("shell.prefs_writes_blocked", "a flag: the prefs file could not be read, so automatic writes leave it alone"),
        ("export.container_dump_job", "a running job; its progress is in the status bar"),
        ("chimp.chimp_level_job", "a running job; its progress is in the status bar"),
        ("mods.last_mod_export_name", "remembered text"),
        ("chimp.chimp_writes", "running saves"),
        (
            "shell.artwork",
            "texture cache of game and editing-kit artwork",
        ),
        ("poke.last_poke", "undo record"),
        ("poke.poke_direct_running", "running flag"),
        ("poke.poke_undo_running", "running flag"),
        ("kit_tools.editing_kit_path_attention", "highlights a row of the Settings window"),
        ("editor.deferred_file_action", "a queued action"),
        ("shell.restored_active_kit", "session restore bookkeeping"),
        ("browser.reveal_target", "a one-shot browser request"),
        ("search.field_value_searching", "running flag of the field value search"),
        (
            "documents.allow_app_close_once",
            "lets the confirmed second app-close request through",
        ),
        ("documents.window_focused", "focus tracker for the disk check"),
        ("kit_tools.kit_tool_drag", "drag-and-drop tracker"),
        ("ce_usmap", "parsed mappings cache"),
        ("export.pending_sound_extract", "a queued request"),
        ("export.pending_string_tool_reload", "background tool completion bookkeeping; reloads clean documents and has no window"),
        ("editor.pending_ce_sound_ref", "a queued request"),
        ("references.pending_open", "a queued request"),
        ("kit_tools.pending_tool_import", "a queued request"),
        ("shell.blender_icon", "texture"),
        ("editor.block_clipboard", "clipboard contents"),
        ("references.pending_ref_jump", "a queued navigation"),
        ("search.pending_find_jump", "a queued navigation"),
        ("references.field_nav", "navigation highlight"),
    ];

    // ---------------------------------------------------------------------------
    // Runner
    // ---------------------------------------------------------------------------

    /// Run `steps` on a fresh app, then [`FRAMES`] frames; what the last painted.
    fn painted_after(steps: &[Step]) -> (Vec<String>, String) {
        let mut h = Harness::new();
        for step in steps {
            step(&mut h);
        }
        for _ in 0..FRAMES {
            h.frame(Vec::new());
        }
        // The harness's TempDirs removes the bases' folders as it goes.
        (h.painted, h.app.model.status)
    }

    fn missing(painted: &[String], expect: &[&'static str]) -> Vec<&'static str> {
        expect
            .iter()
            .copied()
            .filter(|needle| !painted.iter().any(|text| text.contains(needle)))
            .collect()
    }

    /// The Content Explorer's lists fill its window, which can be resized:
    /// they must not ask for more than the window has, or a resizable window
    /// grows to fit them a little more every frame.
    #[test]
    fn the_content_explorer_keeps_its_height_with_long_lists() {
        let mut h = Harness::new();
        memory_kit(&mut h);
        let entries = h.app.model.kits[h.app.model.active]
            .source
            .as_ref()
            .unwrap()
            .entries
            .clone();
        h.app.dialogs.open(ContentExplorer {
            kit: active_id(&h),
            focus: entries[0].clone(),
            parents: entries[1..200].to_vec(),
            children: entries[200..240].to_vec(),
            filter: String::new(),
            index_unavailable: false,
            back: Vec::new(),
            forward: Vec::new(),
            revision: 0,
            missing_children: Vec::new(),
        });
        let height = |h: &Harness| {
            h.ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("content_explorer")))
                .expect("the explorer is open")
                .height()
        };
        for _ in 0..FRAMES {
            h.frame(Vec::new());
        }
        let settled = height(&h);
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        assert_eq!(height(&h), settled, "the window kept growing");
        assert!(h.painted.iter().any(|text| text == "Referenced By (199)"));
        assert!(h.painted.iter().any(|text| text == "References (40)"));
    }

    fn run_case(case: &Case) -> Result<(), String> {
        let (painted, status) = painted_after(&[case.base, case.open]);
        if std::env::var_os("BABOON_SMOKE_DUMP").is_some() {
            eprintln!("[smoke] {}: status `{status}`; painted {painted:?}", case.name);
        }
        let absent = missing(&painted, case.expect);
        if !absent.is_empty() {
            let mut shown = painted;
            shown.truncate(80);
            return Err(format!(
                "not painted: {absent:?}; status `{status}`; painted: {shown:?}"
            ));
        }
        let (control, _) = painted_after(&[case.base]);
        if missing(&control, case.expect).is_empty() {
            return Err(format!(
                "the base alone already paints every expectation {:?}, so they cannot show \
             the window drew",
                case.expect
            ));
        }
        Ok(())
    }

    fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "panicked".to_owned())
    }

    /// Run every `SHARDS`th case from `shard`, each on a fresh app, and report
    /// every failure at once.
    fn run_shard(shard: usize) {
        let only: Vec<String> = std::env::var("BABOON_SMOKE_ONLY")
            .map(|value| value.split(',').map(str::trim).map(str::to_owned).collect())
            .unwrap_or_default();
        let mut failures = Vec::new();
        let mut ran = 0;
        for (index, case) in cases().iter().enumerate() {
            if index % SHARDS != shard
                || (!only.is_empty() && !only.iter().any(|part| case.name.contains(part.as_str())))
            {
                continue;
            }
            ran += 1;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_case(case)))
                .unwrap_or_else(|panic| Err(format!("panicked: {}", panic_message(&*panic))));
            if let Err(problem) = result {
                failures.push(format!("{}: {problem}", case.name));
            }
        }
        assert!(ran > 0 || !only.is_empty(), "shard {shard} has no cases");
        assert!(
            failures.is_empty(),
            "{} of {ran} case(s) failed:\n{}",
            failures.len(),
            failures.join("\n\n")
        );
    }

    /// The cases are split across this many tests, which the harness runs in
    /// parallel: run one after another they take most of a minute.
    const SHARDS: usize = 8;

    macro_rules! smoke_shards {
        ($($name:ident = $shard:literal),* $(,)?) => {
            $(
                #[test]
                fn $name() {
                    run_shard($shard);
                }
            )*
            #[test]
            fn every_case_is_in_a_shard() {
                assert_eq!([$($shard),*], std::array::from_fn::<usize, SHARDS, _>(|i| i));
            }
        };
    }

    smoke_shards!(
        windows_draw_shard_0 = 0,
        windows_draw_shard_1 = 1,
        windows_draw_shard_2 = 2,
        windows_draw_shard_3 = 3,
        windows_draw_shard_4 = 4,
        windows_draw_shard_5 = 5,
        windows_draw_shard_6 = 6,
        windows_draw_shard_7 = 7,
    );

    // ---------------------------------------------------------------------------
    // Registry: a window without a case is noticed
    // ---------------------------------------------------------------------------

    /// The `Baboon` struct's fields and their types, read from `src/app/mod.rs`.
    /// A field holding one feature's state (a `…Feature` struct) stands for that
    /// struct's fields, named `field.inner`: they are where its windows live. Each
    /// dialog the host can hold (an `impl Dialog`) is listed too, as
    /// `dialog:Type`.
    fn baboon_fields() -> Vec<(String, String)> {
        let source = include_root_str!("src/app/mod.rs");
        let sources = crate::app::source_scan::app_product_sources();
        let mut out = Vec::new();
        for (name, ty) in struct_fields(source, "pub struct Baboon {") {
            if ty.ends_with("Feature") {
                let header = format!("struct {ty} {{");
                let text = sources
                    .iter()
                    .find(|(_, text)| text.contains(&header))
                    .map(|(_, text)| text.as_str())
                    .unwrap_or_else(|| panic!("`{ty}` is defined under src/app"));
                out.extend(
                    struct_fields(text, &header)
                        .into_iter()
                        .map(|(inner, inner_ty)| (format!("{name}.{inner}"), inner_ty)),
                );
            } else {
                out.push((name, ty));
            }
        }
        // The dialog host's windows are not fields: each `impl Dialog` is one,
        // named `dialog:Type`.
        for (_, text) in &sources {
            for rest in text.split("impl Dialog for ").skip(1) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                out.push((format!("dialog:{name}"), "Dialog".to_owned()));
            }
        }
        out
    }

    /// The fields of the struct whose declaration starts with `header`.
    fn struct_fields(source: &str, header: &str) -> Vec<(String, String)> {
        let body = source
            .split_once(header)
            .unwrap_or_else(|| panic!("no `{header}`"))
            .1;
        let body = &body[..body.find("\n}\n").expect("the struct ends")];
        body.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with('#'))
            // A line this cannot read fails the check rather than being
            // skipped: a skipped field is a window the registry never sees.
            .map(|line| {
                struct_field(line)
                    .unwrap_or_else(|| panic!("cannot read the field line `{line}` in `{header}`"))
            })
            .collect()
    }

    /// One struct field line's name and type, with any `pub` or `pub(…)` taken
    /// off. `None` for a line that is not a whole field on one line.
    fn struct_field(line: &str) -> Option<(String, String)> {
        let line = match line.strip_prefix("pub(") {
            Some(rest) => rest.split_once(") ")?.1,
            None => line.strip_prefix("pub ").unwrap_or(line),
        };
        let (name, ty) = line.split_once(':')?;
        let name = name.trim();
        let ty = ty.trim().trim_end_matches(',').trim();
        let named = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        (named && !ty.is_empty()).then(|| (name.to_owned(), ty.to_owned()))
    }

    /// Whether a field has the shape of window state: optional, a flag, or a
    /// type named like a dialog's.
    fn looks_like_a_window(ty: &str) -> bool {
        let leaf = ty.rsplit("::").next().unwrap_or(ty);
        ty.contains("Option<")
            || ty == "bool"
            || ["Dialog", "Prompt", "State", "Confirm", "Popup"]
                .iter()
                .any(|suffix| leaf.ends_with(suffix))
    }

    /// Whether `code` calls `egui::Window::new`, however it is imported, and not
    /// merely a constructor whose name ends in `Window`, like `HelpWindow::new`.
    fn opens_a_window(code: &str) -> bool {
        code.match_indices("Window::new(").any(|(at, _)| {
            !code[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    }

    /// Files under `src/app/` (relative, `/`-separated) whose product code
    /// calls `egui::Window::new`.
    fn window_sources() -> Vec<String> {
        crate::app::source_scan::app_product_sources()
            .into_iter()
            .filter(|(_, text)| opens_a_window(text))
            .map(|(file, _)| file)
            .collect()
    }

    /// Everything the registry is missing or names wrongly, given the struct's
    /// fields and the files that open windows.
    fn registry_problems(
        cases: &[Case],
        fields: &[(String, String)],
        sources: &[String],
    ) -> Vec<String> {
        let named_fields: HashSet<&str> = cases.iter().flat_map(|c| c.fields.iter().copied()).collect();
        let named_sources: HashSet<&str> =
            cases.iter().flat_map(|c| c.sources.iter().copied()).collect();
        let excused: HashSet<&str> = NOT_WINDOWS.iter().map(|(name, _)| *name).collect();
        let mut problems = Vec::new();
        for (name, ty) in fields {
            if looks_like_a_window(ty)
                && !named_fields.contains(name.as_str())
                && !excused.contains(name.as_str())
            {
                problems.push(format!(
                    "`Baboon::{name}: {ty}` has no smoke case: add a row to `cases()` that opens \
                 it, or list it in NOT_WINDOWS with the reason"
                ));
            }
        }
        let field_names: HashSet<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        for name in named_fields.iter().chain(excused.iter()) {
            if !field_names.contains(name) {
                problems.push(format!("`{name}` is named by the registry but is not a Baboon field"));
            }
        }
        for source in sources {
            if !named_sources.contains(source.as_str()) {
                problems.push(format!(
                    "src/app/{source} opens an egui::Window that no smoke case draws"
                ));
            }
        }
        for source in &named_sources {
            if !sources.iter().any(|s| s == source) {
                problems.push(format!("a case names src/app/{source}, which opens no window"));
            }
        }
        problems
    }

    #[test]
    fn every_window_has_a_smoke_case() {
        let fields = baboon_fields();
        assert!(
            fields.len() > 50
                && fields
                    .iter()
                    .any(|(name, _)| name == "dialog:DeleteConfirm"),
            "the field scan found {} fields; it no longer reads the struct",
            fields.len()
        );
        let sources = window_sources();
        assert!(
            sources.iter().any(|s| s == "tag_ops/rename_tag_window.rs")
                && sources.iter().any(|s| s == "shell/settings.rs"),
            "the source scan found {sources:?}; it no longer finds windows"
        );
        let problems = registry_problems(&cases(), &fields, &sources);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The registry check can fail: a new dialog field, and a new file with a
    /// window in it, are each reported when nothing names them.
    #[test]
    fn the_registry_check_notices_a_window_without_a_case() {
        let mut fields = baboon_fields();
        let mut sources = window_sources();
        assert!(registry_problems(&cases(), &fields, &sources).is_empty());
        fields.push(("smoke_dialog".to_owned(), "Option<SmokeDialog>".to_owned()));
        fields.push(("dialog:SmokeHosted".to_owned(), "Dialog".to_owned()));
        sources.push("shell/frame/dialogs/smoke.rs".to_owned());
        let problems = registry_problems(&cases(), &fields, &sources);
        assert!(problems.iter().any(|p| p.contains("Baboon::smoke_dialog")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("dialog:SmokeHosted")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("shell/frame/dialogs/smoke.rs")), "{problems:?}");
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    /// The registry's field reader takes every shape a window field can be
    /// written in, and refuses rather than skips a line it cannot read: a
    /// name with a digit, a plain `pub` field, a `pub(…)` one, and a type
    /// wrapped onto the next line.
    #[test]
    fn the_registry_reads_every_field_shape_and_refuses_the_rest() {
        let source = "struct Smoke {\n    /// A doc line.\n    h2_import: Option<H2Import>,\n    pub plain_dialog: PlainDialog,\n    pub(in crate::app) scoped: bool,\n    #[allow(dead_code)]\n    last: Option<X>\n}\n";
        assert_eq!(
            struct_fields(source, "struct Smoke {"),
            [
                ("h2_import".to_owned(), "Option<H2Import>".to_owned()),
                ("plain_dialog".to_owned(), "PlainDialog".to_owned()),
                ("scoped".to_owned(), "bool".to_owned()),
                ("last".to_owned(), "Option<X>".to_owned()),
            ]
        );
        assert_eq!(struct_field("wrapped:"), None);
        let wrapped = "struct Wrapped {\n    wrapped:\n        Option<X>,\n}\n";
        assert!(
            std::panic::catch_unwind(|| struct_fields(wrapped, "struct Wrapped {")).is_err(),
            "a field wrapped onto the next line was skipped"
        );
    }

    // Every way out of the app to a web page asks the platform to open it.
    // egui only reports the request; eframe opens it only with its `links`
    // feature, which egui 0.29's eframe turned on by itself and 0.36's does not.

    /// Click `text`'s `nth` painting and return every URL that asked to open.
    fn click(h: &mut Harness, text: &str, nth: usize) -> Vec<egui::OpenUrl> {
        h.click(text, nth)
            .into_iter()
            .filter_map(|command| match command {
                egui::OutputCommand::OpenUrl(open) => Some(open),
                _ => None,
            })
            .collect()
    }

    fn urls(opened: &[egui::OpenUrl]) -> Vec<&str> {
        opened.iter().map(|open| open.url.as_str()).collect()
    }

    fn idle(h: &mut Harness) {
        for _ in 0..4 {
            h.frame(Vec::new());
        }
    }

    /// A Model Preview pane, loaded, in a loose Halo 3 kit.
    fn model_preview_pane(h: &mut Harness) -> crate::app::loose_fixture::LooseKit {
        let kit = crate::app::loose_fixture::LooseKit::new("preview_pane", "halo3_mcc");
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "objects\\smoke.render_model");
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.views[id].caches.model_previews.insert(
            key.clone(),
            crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test(&key),
        );
        idle(h);
        kit
    }

    /// Press at `from`, slide by `by` over a few frames, release.
    fn drag(h: &mut Harness, from: egui::Pos2, by: egui::Vec2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![pointer_at(from)]);
        h.frame(vec![button(from, true)]);
        for step in 1..=4 {
            h.frame(vec![pointer_at(from + by * step as f32 / 4.0)]);
        }
        h.frame(vec![button(from + by, false)]);
        idle(h);
    }

    /// Frames until `done`, letting background work land, or panic naming
    /// `what` once [`WORKER_WAIT`] has passed.
    fn frames_until(h: &mut Harness, what: &str, done: impl Fn(&Harness) -> bool) {
        let deadline = std::time::Instant::now() + WORKER_WAIT;
        while !done(h) {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
            h.frame(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The Material Editor always shows a shader Simplified, with no tabs to
    /// change it, and leaves the shader pages' choice (Classic, here) alone.
    #[test]
    fn the_material_editor_is_always_simplified() {
        let mut h = Harness::new();
        h.app.model.prefs.shader_grid_classic = true;
        let kit = crate::app::loose_fixture::LooseKit::new("material_editor_simplified", "halo3_mcc");
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.write_mcc("shaders\\smoke", "shader", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let shader = kit.key("shaders\\smoke.shader");
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.views[id].caches.model_previews.insert(
            model.clone(),
            crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
                &model,
                &[(b"rmsh", "shaders\\smoke")],
            ),
        );
        idle(&mut h);
        h.toggle("Materials");
        idle(&mut h);
        h.click("None", 0);
        idle(&mut h);
        let smoke = h.painted_rects.iter().filter(|(text, _)| text.trim() == "smoke").map(|(_, rect)| *rect).next_back().unwrap();
        h.click_at(smoke.center());
        frames_until(&mut h, "the shader to open", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
        idle(&mut h);
        assert!(!h.painted_contains("Default Value"), "no Default column: {:?}", h.painted);
        assert!(!h.painted_contains("Override Value"), "no column header: {:?}", h.painted);
        assert!(!h.painted.iter().any(|text| text.trim() == "Classic"), "no view tabs: {:?}", h.painted);
        assert!(h.app.model.prefs.shader_grid_classic, "the shader pages keep Classic");
    }

    /// The Material Editor is the sidebar's Materials card, after
    /// Permutations and before Weapons, closed at first. Opened, it shows its
    /// dropdown alone, on "None", holding nothing; a material picked, it
    /// opens that shader as a document of its own, with no tab, held for the
    /// preview, and draws it; closed, it lets go of it.
    #[test]
    fn the_materials_card_holds_the_shader_it_shows_and_lets_it_go() {
        let mut h = Harness::new();
        let kit = crate::app::loose_fixture::LooseKit::new("material_editor_pane", "halo3_mcc");
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.write_mcc("shaders\\smoke", "shader", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let shader = kit.key("shaders\\smoke.shader");
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.views[id].caches.model_previews.insert(
            model.clone(),
            crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
                &model,
                &[(b"rmsh", "shaders\\smoke")],
            ),
        );
        idle(&mut h);
        let rect = |h: &Harness, needle: &str| {
            h.painted_rects.iter().find(|(text, _)| text.trim() == needle).map(|(_, rect)| *rect)
        };
        let card = rect(&h, "Materials").expect("the Materials card");
        let permutations = rect(&h, "Permutations").expect("Permutations");
        assert!(card.top() > permutations.top(), "after Permutations: {card:?} {permutations:?}");
        assert!(!h.painted_contains("Material Editor"), "no header button");
        assert!(h.app.views[id].caches.model_previews[&model].material_editor.is_none(), "closed at first");

        h.toggle("Materials");
        idle(&mut h);
        assert!(h.app.views[id].caches.model_previews[&model].material_editor.is_some(), "opened");
        assert!(h.painted.iter().any(|text| text.trim() == "None"), "on None: {:?}", h.painted);
        assert!(!h.app.model.kits[0].parsed_tags.contains_key(&shader), "None holds nothing");
        assert!(!h.painted_contains("Open"), "the dropdown alone: {:?}", h.painted);

        // Picked from the dropdown: "None" first, then the shader.
        h.click("None", 0);
        idle(&mut h);
        let rows: Vec<&str> = h.painted.iter().map(|text| text.trim()).filter(|text| *text == "None" || *text == "smoke").collect();
        assert!(rows.windows(2).any(|pair| pair == ["None", "smoke"]), "None before the materials: {rows:?}");
        let smoke = h.painted_rects.iter().filter(|(text, _)| text.trim() == "smoke").map(|(_, rect)| *rect).next_back().unwrap();
        h.click_at(smoke.center());
        frames_until(&mut h, "the shader to open", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
        idle(&mut h);
        let kit_state = &h.app.model.kits[0];
        assert!(!kit_state.open_tabs.contains(&shader), "no tab of its own");
        assert!(kit_state.held_documents[&shader].contains(&model), "held for the preview");

        // The pointer over the dropdown lights the material it shows; away
        // from it, nothing is lit.
        let hovered = |h: &Harness| {
            h.app.views[id].caches.model_previews[&model].material_editor.as_ref().and_then(|editor| editor.hovered.clone())
        };
        let dropdown = h.painted_rects.iter().find(|(text, _)| text.trim() == "smoke").map(|(_, rect)| rect.center()).unwrap();
        h.frame(vec![pointer_at(dropdown)]);
        idle(&mut h);
        assert_eq!(hovered(&h).map(|key| key.path), Some("shaders\\smoke".to_owned()), "lit while over the dropdown");
        h.frame(vec![pointer_at(egui::pos2(5.0, 5.0))]);
        idle(&mut h);
        assert_eq!(hovered(&h), None, "unlit away from it");

        // Closed from its header, its clean shader goes.
        h.toggle("Materials");
        idle(&mut h);
        assert!(!h.app.model.kits[0].parsed_tags.contains_key(&shader), "let go");
        assert!(h.app.model.kits[0].held_documents.is_empty());

        // Opened again, it shows the shader it showed, not None.
        h.toggle("Materials");
        frames_until(&mut h, "the shader to open again", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
        idle(&mut h);
        let selected = h.app.views[id].caches.model_previews[&model].material_editor.as_ref().and_then(|editor| editor.selected.clone());
        assert_eq!(selected.map(|key| key.path), Some("shaders\\smoke".to_owned()), "as it was closed on");
    }

    /// On a sidebar narrower than a shader's grid, the Materials card draws
    /// at the sidebar's width, its dropdown inside it, and never scrolls
    /// sideways.
    #[test]
    fn the_materials_card_fits_a_narrow_sidebar() {
        let mut h = Harness::new();
        let kit = crate::app::loose_fixture::LooseKit::new("material_editor_narrow", "halo3_mcc");
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.model.prefs.model_setup_width = crate::app::model_preview::state::MIN_MODEL_SETUP_WIDTH;
        let mut state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
            &model,
            &[(b"rmsh", "shaders\\smoke")],
        );
        state.material_editor = Some(Default::default());
        h.app.views[id].caches.model_previews.insert(model, state);
        idle(&mut h);
        let header = h.painted_rects.iter().find(|(text, _)| text.trim() == "Materials").map(|(_, rect)| *rect).unwrap();
        let count = h
            .painted_rects
            .iter()
            .find(|(text, rect)| text.trim() == "(1)" && rect.top() > header.bottom())
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("the dropdown's count: {:?}", h.painted));
        // The sidebar's right edge: Permutations' own dropdown count is
        // inside it, as far right as a row reaches.
        let sidebar_right = h.screen.x - crate::app::model_preview::SETUP_PANEL_PADDING;
        assert!(count.right() < sidebar_right, "inside the sidebar: {count:?} {sidebar_right}");
    }

    /// Press the Materials card's action `which`: 0 Save, 1 Reset, 2 Save
    /// All, 3 Reset All.
    fn press_material_action(h: &mut Harness, which: usize) {
        let rects: [egui::Rect; 4] = h
            .ctx
            .data(|data| data.get_temp(crate::app::editor::material_actions_id()))
            .expect("the card's actions drawn");
        h.click_at(rects[which].center());
        idle(h);
    }

    /// A Materials card on the shaders `shaders`, its editor open on the
    /// first, over a loose Halo 3 kit whose `objects\smoke` render model
    /// names `shaders\smoke` in slot 0, with `shaders\smoke` and
    /// `shaders\other` beside it; opened from its `opened` tag (the render
    /// model itself, or a `.model` naming it).
    fn switch_card(h: &mut Harness, name: &str, opened: &str, shaders: &[(&[u8; 4], &str)]) -> (crate::app::loose_fixture::LooseKit, String) {
        let rmsh = u32::from_be_bytes(*b"rmsh");
        let kit = crate::app::loose_fixture::LooseKit::new(name, "halo3_mcc");
        kit.write_mcc("shaders\\smoke", "shader", |_| {});
        kit.write_mcc("shaders\\other", "shader", |_| {});
        kit.write_mcc("shaders\\held", "shader", |_| {});
        kit.write_mcc("objects\\smoke", "model", |_| {});
        kit.write_mcc("objects\\smoke", "render_model", |tag| {
            let mut root = tag.root_mut();
            let mut materials = root.field_mut("materials").unwrap();
            let mut block = materials.as_block_mut().unwrap();
            block.add_element();
            block.element_mut(0).unwrap().field_mut("render method").unwrap()
                .set(blam_tags::TagFieldData::TagReference(blam_tags::TagReferenceData {
                    group_tag_and_name: Some((rmsh, "shaders\\smoke".to_owned())),
                }))
                .unwrap();
        });
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, opened);
        let id = h.app.model.kits[h.app.model.active].id;
        let mut state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(&model, shaders);
        if let Some(Ok(data)) = state.data.as_mut() {
            data.render_model_path = "objects\\smoke".to_owned();
        }
        state.open_material_editor_for_test();
        h.app.model.prefs.model_setup_width = 760.0;
        h.screen = egui::vec2(SCREEN.x, 2400.0);
        h.app.views[id].caches.model_previews.insert(model.clone(), state);
        (kit, model)
    }

    /// Type `input` into the Materials card's shader reference, showing
    /// `current`, and commit it.
    fn type_shader_reference(h: &mut Harness, current: &str, input: &str) {
        let field = h.painted_rects.iter().find(|(text, _)| text.trim() == current).map(|(_, rect)| *rect).unwrap();
        h.click_at(field.center());
        press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
        h.frame(vec![egui::Event::Text(input.to_owned())]);
        press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
        idle(h);
    }

    /// The Materials card's shader reference is the render model's own
    /// field, with no label or type caption and its own Open, under the
    /// dropdown, its buttons in line with the dropdown row's; no header line
    /// of group, version and endian shows over the shader. Switching it
    /// rewrites the render model's slot, unsaved, as switching it in the
    /// render model's tab would, and the preview loads again, to show the
    /// slot's new material.
    #[test]
    fn switching_the_cards_shader_rewrites_the_render_models_slot() {
        let rmsh = u32::from_be_bytes(*b"rmsh");
        let mut h = Harness::new();
        h.app.model.prefs.expert_mode = true;
        let (kit, model) = switch_card(&mut h, "material_editor_switch", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke"), (b"rmsh", "shaders\\held")]);
        let id = h.app.model.kits[0].id;
        let shader = kit.key("shaders\\smoke.shader");
        frames_until(&mut h, "the shader and its reference", |h| {
            h.app.model.kits[0].parsed_tags.contains_key(&shader) && h.painted_contains("shaders\\smoke.shader")
        });
        idle(&mut h);
        assert!(!h.painted_contains("Open in Tab"), "the field's own Open");
        let headers = h.painted_rects.iter().filter(|(text, _)| text.trim() == "Header group:").count();
        assert_eq!(headers, 1, "only the tab's: {:?}", h.painted);
        let field = h.painted_rects.iter().find(|(text, _)| text.trim() == "shaders\\smoke.shader").map(|(_, rect)| *rect).unwrap();
        let caption = h.painted_rects.iter().any(|(text, rect)| text.trim() == "tag reference" && (rect.center().y - field.center().y).abs() < 8.0);
        assert!(!caption, "no type caption on the row");
        // The dropdown row's four buttons line up with the reference row's.
        let actions: [egui::Rect; 4] = h.ctx.data(|data| data.get_temp(crate::app::editor::material_actions_id())).unwrap();
        let reference_right: f32 = h
            .ctx
            .data(|data| data.get_temp(crate::app::editor::material_actions_id().with("reference_row_right")))
            .unwrap();
        assert!((actions[3].right() - reference_right).abs() < 0.5, "aligned: {:?} {reference_right}", actions[3]);

        let before = h.app.views[id].caches.model_previews[&model].data.as_ref().unwrap().as_ref().unwrap().geometry_id;
        type_shader_reference(&mut h, "shaders\\smoke.shader", "shaders\\other.shader");
        let document = &h.app.model.kits[0].parsed_tags[&model];
        assert!(document.dirty.is_set(), "the render model has unsaved edits");
        let switched = document
            .tag
            .root()
            .field("materials")
            .and_then(|field| field.as_block())
            .and_then(|block| block.element(0))
            .and_then(|element| element.read_tag_ref_with_group("render method"));
        assert_eq!(switched, Some((rmsh, "shaders\\other".to_owned())));
        // Loaded again: this test's model has no geometry, so the load that
        // replaced the page drawn says so.
        let state = &h.app.views[id].caches.model_previews[&model];
        let geometry = state.data.as_ref().and_then(|data| data.as_ref().ok()).map(|data| data.geometry_id);
        assert!(geometry != Some(before), "the preview loaded again");
        let follow = state.material_editor.as_ref().and_then(|editor| editor.follow_slot);
        assert_eq!(follow, Some((0, before)), "shows slot 0's material once loaded");
    }

    /// Opened from its `.model`, the render model the switch rewrites is held
    /// for the preview with no tab, as the shaders are: its edit loads the
    /// preview again, and it stays held while it has unsaved edits.
    #[test]
    fn switching_a_models_shader_holds_its_render_model_without_a_tab() {
        let mut h = Harness::new();
        let (kit, model) = switch_card(&mut h, "material_editor_switch_hlmt", "objects\\smoke.model", &[(b"rmsh", "shaders\\smoke")]);
        let id = h.app.model.kits[0].id;
        let render_model = kit.key("objects\\smoke.render_model");
        frames_until(&mut h, "the render model's slot", |h| h.painted_contains("shaders\\smoke.shader"));
        idle(&mut h);
        let kit_state = &h.app.model.kits[0];
        assert!(kit_state.held_documents[&render_model].contains(&model), "held for the preview");
        assert!(!kit_state.open_tabs.contains(&render_model), "no tab of its own");

        let before = h.app.views[id].caches.model_previews[&model].data.as_ref().unwrap().as_ref().unwrap().geometry_id;
        type_shader_reference(&mut h, "shaders\\smoke.shader", "shaders\\other.shader");
        assert!(h.app.model.kits[0].parsed_tags[&render_model].dirty.is_set(), "the render model has unsaved edits");
        assert!(!h.app.model.kits[0].parsed_tags[&model].dirty.is_set(), "the model itself is untouched");
        let state = &h.app.views[id].caches.model_previews[&model];
        let geometry = state.data.as_ref().and_then(|data| data.as_ref().ok()).map(|data| data.geometry_id);
        assert!(geometry != Some(before), "the preview loaded again");

        // Closed with the switch unsaved, the render model stays held. (The
        // test's model has no geometry, so its reload shows no sidebar.)
        if let Some(state) = h.app.views[id].caches.model_previews.get_mut(&model) {
            state.material_editor = None;
        }
        idle(&mut h);
        assert!(h.app.model.kits[0].held_documents.get(&render_model).is_some_and(|holders| holders.contains(&model)), "kept: it has unsaved edits");
    }

    /// A shader no slot of the render model names (a held object's) shows
    /// its path, with an Open, not a field to switch.
    #[test]
    fn a_shader_the_render_model_doesnt_name_isnt_offered_to_switch() {
        let mut h = Harness::new();
        let (kit, _model) = switch_card(&mut h, "material_editor_unswitchable", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\held")]);
        let shader = kit.key("shaders\\held.shader");
        frames_until(&mut h, "the shader", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
        idle(&mut h);
        assert!(h.painted_contains("shaders\\held"), "its path: {:?}", h.painted);
        assert!(!h.painted_contains("shaders\\held.shader"), "not a field: {:?}", h.painted);
        assert!(h.painted.iter().any(|text| text.trim() == "Open"), "still opens in a tab");
    }

    /// The preview's snapshot: a camera right of the View menu, then its
    /// scale menu. Pressed, it asks for the frame on screen at the scale's
    /// size; once drawn, the image goes to the clipboard and the status bar
    /// says so.
    #[test]
    fn the_camera_copies_the_frame_on_screen_at_its_scale() {
        use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotPhase, TEST_CLIPBOARD};
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        idle(&mut h);
        let rect = |h: &Harness, needle: &str| {
            h.painted_rects.iter().find(|(text, _)| text.trim() == needle).map(|(_, rect)| *rect)
        };
        let view = rect(&h, "View").expect("the View menu");
        let scale = rect(&h, "1×").expect("the camera, with its scale");
        let chevron = h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("its chevron");
        assert!(scale.left() > view.right() + 16.0, "the camera right of View: {view:?} {scale:?}");
        assert!(chevron.left() >= scale.right() && chevron.left() - scale.right() < 16.0, "one button: the chevron joined on its right");
        let id = h.app.model.kits[0].id;
        let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
        fn preview<'a>(h: &'a Harness, id: crate::app::kits::KitId, key: &str) -> &'a crate::app::model_preview::state::ModelPreviewState {
            &h.app.views[id].caches.model_previews[key]
        }
        let points = preview(&h, id, &key).snapshot_source.as_ref().expect("the frame on screen kept").points;

        // The camera half: the icon and its scale.
        h.click_at(scale.center());
        let SnapshotPhase::Drawing(request) = &preview(&h, id, &key).snapshot else {
            panic!("asked for a snapshot")
        };
        let ppp = h.ctx.pixels_per_point();
        assert_eq!(request.size, [points.x, points.y].map(|edge| (edge * ppp).round() as i32), "the viewport's size at 1×");
        // The paint draws it (no GL here): as it leaves its result.
        request.set_result(Ok(SnapshotImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 0, 0] }));
        frames_until(&mut h, "the copy", |h| matches!(preview(h, id, &key).snapshot, SnapshotPhase::Idle));
        idle(&mut h);
        let copied = TEST_CLIPBOARD.lock().unwrap().take().expect("written to the clipboard");
        assert_eq!((copied.width, copied.height), (2, 1));
        assert!(h.painted_contains("Copied the preview to the clipboard (2 × 1)"), "{:?}", h.painted);

        // Past a gigabyte of image, the first press asks; the second copies.
        h.app.model.prefs.model_preview_snapshot_scale = 25.0;
        idle(&mut h);
        let scale = rect(&h, "25×").expect("the camera at 25×");
        h.click_at(scale.center());
        idle(&mut h);
        assert!(matches!(preview(&h, id, &key).snapshot, SnapshotPhase::Confirming(_)), "asks first");
        assert!(h.painted.iter().any(|text| text.contains("press the camera again")), "{:?}", h.painted);
        h.click_at(scale.center());
        let SnapshotPhase::Drawing(request) = &preview(&h, id, &key).snapshot else {
            panic!("the second press copies")
        };
        assert_eq!(request.size, [points.x, points.y].map(|edge| (edge * ppp * 25.0).round() as i32));
    }

    /// The scale menu: a typed scale past the slider's reach is taken and
    /// kept in the preferences, the size it gives shown; 0, a negative and
    /// text are refused, the scale kept as it was.
    #[test]
    fn the_snapshot_scale_menu_takes_any_scale_above_zero() {
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        idle(&mut h);
        let id = h.app.model.kits[0].id;
        let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
        let points = h.app.views[id].caches.model_previews[&key].snapshot_source.as_ref().unwrap().points;
        let ppp = h.ctx.pixels_per_point();
        let open_menu = |h: &mut Harness| {
            let chevron = h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("the chevron");
            h.click_at(chevron.center());
            idle(h);
        };
        open_menu(&mut h);
        assert!(h.painted_contains("Snapshot scale"), "{:?}", h.painted);
        let id_preview = h.app.views[id].caches.model_previews[&key].snapshot.busy();
        assert!(!id_preview, "the chevron opens the menu; it copies nothing");
        let size = |scale: f32| [points.x, points.y].map(|edge| (edge * ppp * scale).round() as i32);
        let shows = |h: &Harness, [width, height]: [i32; 2]| {
            [width, height].iter().all(|edge| h.painted.iter().any(|text| text.trim() == edge.to_string()))
        };
        assert!(shows(&h, size(1.0)), "the size at 1×: {:?}", h.painted);
        let typed = |h: &mut Harness, text: &str| {
            let label = h.painted_rects.iter().find(|(painted, _)| painted.trim() == "Scale").map(|(_, rect)| *rect).unwrap();
            h.click_at(egui::pos2(label.right() + 40.0, label.center().y));
            press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
            h.frame(vec![egui::Event::Text(text.to_owned())]);
            press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
            idle(h);
        };
        typed(&mut h, "25");
        assert_eq!(h.app.model.prefs.model_preview_snapshot_scale, 25.0, "past the slider, kept");
        if !h.painted_contains("Snapshot scale") {
            open_menu(&mut h);
        }
        assert!(shows(&h, size(25.0)), "the size at 25×: {:?}", h.painted);
        // The size boxes: a width typed sets the scale, the height following
        // at the viewport's ratio; a height typed, the width.
        let in_box = |h: &mut Harness, nth: usize, text: &str| {
            if !h.painted_contains("Snapshot scale") {
                open_menu(h);
            }
            let size = h.painted_rects.iter().find(|(painted, _)| painted.trim() == "Size").map(|(_, rect)| *rect).unwrap();
            let times = h.painted_rects.iter().find(|(painted, rect)| painted.trim() == "×" && (rect.center().y - size.center().y).abs() < 6.0).map(|(_, rect)| *rect).unwrap();
            let x = if nth == 0 { (size.right() + times.left()) / 2.0 } else { times.right() + 30.0 };
            h.click_at(egui::pos2(x, size.center().y));
            press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
            h.frame(vec![egui::Event::Text(text.to_owned())]);
            press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
            idle(h);
        };
        let viewport = [points.x * ppp, points.y * ppp];
        in_box(&mut h, 0, "2000");
        let scale = h.app.model.prefs.model_preview_snapshot_scale;
        assert!((scale - 2000.0 / viewport[0]).abs() < 1e-4, "the width sets the scale: {scale}");
        assert!(h.painted.iter().any(|text| text.trim() == ((viewport[1] * scale).round() as i32).to_string()), "the height follows: {:?}", h.painted);
        in_box(&mut h, 1, "500");
        let scale = h.app.model.prefs.model_preview_snapshot_scale;
        assert!((scale - 500.0 / viewport[1]).abs() < 1e-4, "the height sets the scale: {scale}");
        assert!(h.painted.iter().any(|text| text.trim() == ((viewport[0] * scale).round() as i32).to_string()), "the width follows: {:?}", h.painted);
        in_box(&mut h, 0, "12.5");
        assert!(
            (h.app.model.prefs.model_preview_snapshot_scale - scale).abs() < 1e-6,
            "a fraction of a pixel refused: {} was {scale}",
            h.app.model.prefs.model_preview_snapshot_scale
        );
        h.app.model.prefs.model_preview_snapshot_scale = 25.0;
        idle(&mut h);
        for refused in ["0", "-2", "abc"] {
            if !h.painted_contains("Snapshot scale") {
                open_menu(&mut h);
            }
            typed(&mut h, refused);
            assert_eq!(h.app.model.prefs.model_preview_snapshot_scale, 25.0, "{refused:?} refused");
        }
    }

    /// The shading last picked from the Shading menu is kept, and a preview
    /// opens on it; a preview made later of another model opens on Game
    /// Shaders too, without the menu. Only a pick is kept: a preview drawing
    /// Solid because its game draws no textures doesn't change it.
    #[test]
    fn the_preview_opens_on_the_shading_last_picked() {
        use crate::app::model_preview::ModelShading;
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        idle(&mut h);
        assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::Textured, "Textured to begin with");
        // The menu's button pads its label.
        let menu = h.painted_rects.iter().find(|(text, _)| text.trim() == "Textured").map(|(_, rect)| *rect).expect("the Shading menu");
        h.click_at(menu.center());
        idle(&mut h);
        h.click("Game Shaders", 0);
        idle(&mut h);
        assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::GameShaders, "the pick kept");

        // A preview made afresh (as for another tag) opens on it.
        let id = h.app.model.kits[0].id;
        let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
        h.app.views[id].caches.model_previews.insert(
            key.clone(),
            crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test(&key),
        );
        idle(&mut h);
        assert_eq!(h.app.views[id].caches.model_previews[&key].shading(), ModelShading::GameShaders, "opens on it");

        // A game's own fallback isn't a pick.
        if let Some(state) = h.app.views[id].caches.model_previews.get_mut(&key) {
            state.set_shading(ModelShading::Solid);
        }
        idle(&mut h);
        assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::GameShaders, "kept as picked");
    }

    /// Override a Simplified grid row at its default, as a user does: type
    /// `input` into its value box (showing `shown`) and commit. Simplified
    /// has no Override Default; an edit to an at-default row creates its value.
    fn type_into_row(h: &mut Harness, label: &str, shown: &str, input: &str) {
        h.click_at(rightmost_on_row(h, label, shown));
        press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
        h.frame(vec![egui::Event::Text(input.to_owned())]);
        press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
        idle(h);
    }

    /// The centre of the rightmost `text` painted on `label`'s row.
    fn rightmost_on_row(h: &Harness, label: &str, text: &str) -> egui::Pos2 {
        let row = h
            .painted_rects
            .iter()
            .find(|(painted, _)| painted.trim() == label)
            .map(|(_, rect)| rect.center().y)
            .unwrap_or_else(|| panic!("no {label:?} in {:?}", h.painted));
        // A text cut short to fit ends in an ellipsis: matched by what it
        // shows of `text`.
        let shows = |painted: &str| {
            let painted = painted.trim();
            painted == text || painted.strip_suffix('…').is_some_and(|start| !start.is_empty() && text.starts_with(start))
        };
        h.painted_rects
            .iter()
            .filter(|(painted, rect)| shows(painted) && (rect.center().y - row).abs() < 6.0)
            .map(|(_, rect)| rect.center())
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap_or_else(|| panic!("no {text:?} on {label:?}'s row in {:?}", h.painted))
    }

    /// An edit made in the Material Editor's window lands in the shader's
    /// document, as one made in its tab would: a Halo 4 material's default,
    /// overridden from the window, is a parameter of the material, unsaved.
    #[test]
    fn an_edit_in_the_material_editor_lands_in_the_shaders_document() {
        let kit_tags = std::path::PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
        let material = "objects\\multi\\darth_shader.material";
        let shader = "shaders\\material_shaders\\materials\\srf_lambert.material_shader";
        if !kit_tags.join(material.replace('\\', "/")).exists() {
            eprintln!("skipping: set BLAM_TEST_H4EK");
            return;
        }
        let mut h = Harness::new();
        let kit = crate::app::loose_fixture::LooseKit::new("material_editor_edit", "halo4_mcc");
        for tag in [material, shader] {
            let to = kit.path(tag);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(kit_tags.join(tag.replace('\\', "/")), to).unwrap();
        }
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let material_key = kit.key(material);
        let id = h.app.model.kits[h.app.model.active].id;
        let mut state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
            &model,
            &[(b"mat ", "objects\\multi\\darth_shader")],
        );
        state.open_material_editor_for_test();
        // Room for the shader's grid at its own width, as the editor wants,
        // and for the whole card without scrolling the sidebar.
        h.app.model.prefs.model_setup_width = 760.0;
        h.screen = egui::vec2(SCREEN.x, 2400.0);
        h.app.views[id].caches.model_previews.insert(model.clone(), state);
        frames_until(&mut h, "the material's grid", |h| h.painted_contains("Diffuse Intensity"));
        // The card's room follows what it drew.
        idle(&mut h);
        // The card is as tall as the shader's fields, scrolling with the
        // sidebar rather than in a box of its own: it ends just under its
        // last row, however much room the sidebar has.
        let top = h.painted_rects.iter().find(|(text, _)| text.trim() == "darth_shader").map(|(_, rect)| rect.top()).unwrap();
        let room = h.app.views[id].caches.model_previews[&model].material_content_height.expect("measured");
        let sidebar = h.painted_rects.iter().find(|(text, _)| text.trim() == "Materials").map(|(_, rect)| rect.left()).unwrap() - 40.0;
        let last = h
            .painted_rects
            .iter()
            .filter(|(text, rect)| !text.trim().is_empty() && rect.top() > top && rect.bottom() <= top + room + 1.0 && rect.left() > sidebar)
            .map(|(_, rect)| rect.bottom())
            .fold(top, f32::max);
        assert!(top + room - last < 60.0, "ends under its last row: room {room}, last row {}", last - top);

        type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
        let document = &h.app.model.kits[0].parsed_tags[&material_key];
        assert!(document.dirty.is_set(), "the material has unsaved edits");
        let names: Vec<String> = document
            .tag
            .root()
            .field("material parameters")
            .and_then(|field| field.as_block())
            .map(|block| block.iter().map(|element| element.read_string_id("parameter name").unwrap_or_default()).collect())
            .unwrap_or_default();
        assert!(names.contains(&"diffuse_intensity".to_owned()), "{names:?}");
        assert!(!h.app.model.kits[0].open_tabs.contains(&material_key), "still no tab");
    }

    /// A Halo 4 material's preview, with its Material Editor open on it and
    /// its material drawn as a load resolved it, in a loose kit holding the
    /// kit's `darth_shader.material`; `None` without the kit.
    fn material_editor_on_darth(h: &mut Harness, name: &str) -> Option<(crate::app::loose_fixture::LooseKit, String, String)> {
        let kit_tags = std::path::PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
        let material = "objects\\multi\\darth_shader.material";
        let shader = "shaders\\material_shaders\\materials\\srf_lambert.material_shader";
        if !kit_tags.join(material.replace('\\', "/")).exists() {
            eprintln!("skipping: set BLAM_TEST_H4EK");
            return None;
        }
        let kit = crate::app::loose_fixture::LooseKit::new(name, "halo4_mcc");
        for tag in [material, shader] {
            let to = kit.path(tag);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(kit_tags.join(tag.replace('\\', "/")), to).unwrap();
        }
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let material_key = kit.key(material);
        let id = h.app.model.kits[h.app.model.active].id;
        let mut state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
            &model,
            &[(b"mat ", "objects\\multi\\darth_shader")],
        );
        state.open_material_editor_for_test();
        // Room for the shader's grid at its own width, as the editor wants,
        // and for the whole card without scrolling the sidebar.
        h.app.model.prefs.model_setup_width = 760.0;
        h.screen = egui::vec2(SCREEN.x, 2400.0);
        if let Some(Ok(data)) = state.data.as_mut() {
            data.set_textures(vec![Default::default()], false);
        }
        h.app.views[id].caches.model_previews.insert(model.clone(), state);
        frames_until(h, "the material's grid", |h| h.painted_contains("Color Tint"));
        // The card's room follows what it drew.
        idle(h);
        Some((kit, model, material_key))
    }

    /// Where the Color Tint row's override swatch is: left of its override
    /// cell's label, the row's second "color:", where the grid is wide enough
    /// to label it; else right of its default cell, whose label is then the
    /// row's only one (the override draws as a preview, with none).
    fn color_tint_swatch(h: &Harness) -> egui::Pos2 {
        let row = h.painted_rects.iter().find(|(text, _)| text.trim() == "Color Tint").map(|(_, rect)| rect.center().y).unwrap();
        let mut cells: Vec<egui::Rect> = h
            .painted_rects
            .iter()
            .filter(|(text, rect)| text.trim().starts_with("color:") && (rect.center().y - row).abs() < 6.0)
            .map(|(_, rect)| *rect)
            .collect();
        cells.sort_by(|a, b| a.left().total_cmp(&b.left()));
        match cells[..] {
            // The swatch is left of its label: the override's in Classic,
            // and in Simplified (no Default column) the row's only one.
            [_, override_cell, ..] => egui::pos2(override_cell.left() - 14.0, row),
            [only] => egui::pos2(only.left() - 14.0, row),
            [] => panic!("no Color Tint cells in {:?}", h.painted),
        }
    }

    fn live<'a>(h: &'a Harness, model: &str) -> &'a crate::app::model_preview::material_editor::MaterialLive {
        let id = h.app.model.kits[0].id;
        &h.app.views[id].caches.model_previews[model].material_live
    }

    /// A colour picker opened in the Material Editor draws what it picks in
    /// the preview while it is dragged, writing nothing; Cancel draws the
    /// material as it was. One opened outside the editor draws nothing.
    #[test]
    fn a_picker_opened_in_the_material_editor_previews_live_and_writes_nothing() {
        let mut h = Harness::new();
        let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_picker") else { return };
        h.click_at(color_tint_swatch(&h));
        frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
        assert!(h.app.dialogs.get::<ColorPopupWindow>().unwrap().live.is_some(), "opened live");

        h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(1.0, 0.0, 0.0);
        frames_until(&mut h, "the draft to be drawn", |h| {
            live(h, &model).draft.is_some() && live(h, &model).drawn.get(&material).is_some_and(|drawn| drawn.draft > 0)
        });
        assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "nothing written while dragging");

        h.click("Cancel", 0);
        frames_until(&mut h, "the material drawn as it was", |h| {
            live(h, &model).draft.is_none() && live(h, &model).drawn.get(&material).is_some_and(|drawn| drawn.draft == 0)
        });
        assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "cancelled: still nothing written");

        // The other case: the same picker without the editor's target.
        let kit = h.app.model.kits[0].id;
        let mut popup = MaterialColorPopup::new("Color Tint", 1.0, 1.0, 1.0, 1.0)
            .with_write(material.clone(), "material parameters[0]/function parameters[0]/function/data");
        popup.pick_for_test(0.0, 1.0, 0.0);
        h.app.dialogs.open(ColorPopupWindow { popup: Some(popup), kit, opened_at: None, live: None });
        idle(&mut h);
        assert!(live(&h, &model).draft.is_none(), "a picker from elsewhere draws nothing here");
    }

    /// A live picker's draft goes when another picker takes its place
    /// before it could say so.
    #[test]
    fn a_live_pickers_draft_goes_when_another_picker_replaces_it() {
        let mut h = Harness::new();
        let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_replaced") else { return };
        h.click_at(color_tint_swatch(&h));
        frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
        h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(0.0, 0.0, 1.0);
        frames_until(&mut h, "the draft", |h| live(h, &model).draft.is_some());

        let kit = h.app.model.kits[0].id;
        let other = MaterialColorPopup::new("Other", 1.0, 1.0, 1.0, 1.0).with_write(material, "material parameters[0]/color");
        h.app.dialogs.open(ColorPopupWindow { popup: Some(other), kit, opened_at: None, live: None });
        frames_until(&mut h, "the draft to go", |h| live(h, &model).draft.is_none());
    }

    /// A live picker's draft goes when its document's blocks change shape
    /// while it is open: its path may name another element by then, and OK
    /// would refuse it.
    #[test]
    fn a_live_pickers_draft_goes_when_its_documents_layout_moves() {
        let mut h = Harness::new();
        let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_layout") else { return };
        h.click_at(color_tint_swatch(&h));
        frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
        h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(0.2, 0.4, 0.6);
        frames_until(&mut h, "the draft", |h| live(h, &model).draft.is_some());

        // A parameter added: the material's blocks change shape.
        let ops = crate::core::document::apply::DeferredOps {
            shader_param_ops: vec![crate::core::document::ops::ShaderParamOp {
                parameters_block_path: "material parameters".to_owned(),
                parameter_name: "added".to_owned(),
                initial_fields: Vec::new(),
                animated_parameters: Vec::new(),
            }],
            ..Default::default()
        };
        h.app.apply_doc_ops(0, &material, "Add", ops, crate::core::document::apply::UndoStep::Own);
        frames_until(&mut h, "the draft to go", |h| live(h, &model).draft.is_none());
    }

    /// Override Diffuse Intensity in the Material Editor's window, as a user
    /// would, and wait for it to land.
    fn override_diffuse_intensity(h: &mut Harness, material: &str) {
        type_into_row(h, "Diffuse Intensity", "1.0", "0.5");
        frames_until(h, "the edit", |h| h.app.model.kits[0].parsed_tags[material].dirty.is_set());
    }

    fn parameter_names(tag: &TagFile) -> Vec<String> {
        tag.root()
            .field("material parameters")
            .and_then(|field| field.as_block())
            .map(|block| block.iter().map(|element| element.read_string_id("parameter name").unwrap_or_default()).collect())
            .unwrap_or_default()
    }

    /// A modified material is marked in the card's dropdown, and its Save
    /// (the first icon right of the dropdown) writes its file; the preview,
    /// which already draws it, is not loaded again.
    #[test]
    fn the_cards_save_writes_the_material_without_a_load() {
        let mut h = Harness::new();
        let Some((kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_save") else { return };
        override_diffuse_intensity(&mut h, &material);
        idle(&mut h);
        assert!(h.painted.iter().any(|text| text.trim() == "● darth_shader"), "marked: {:?}", h.painted);
        assert!(!h.painted_contains("Modified ("), "no list at the foot");
        let id = h.app.model.kits[0].id;
        let geometry = |h: &Harness| match &h.app.views[id].caches.model_previews[&model].data {
            Some(Ok(data)) => data.geometry_id,
            _ => 0,
        };
        let before = geometry(&h);

        press_material_action(&mut h, 0);
        assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "saved");
        let on_disk = TagFile::read(kit.path("objects\\multi\\darth_shader.material")).unwrap();
        assert!(parameter_names(&on_disk).contains(&"diffuse_intensity".to_owned()));
        let state = &h.app.views[id].caches.model_previews[&model];
        assert!(!state.reads_changed && !state.needs_preview_load(&model), "no load for a save it already draws");
        assert_eq!(geometry(&h), before);
        assert!(h.painted.iter().any(|text| text.trim() == "darth_shader"), "no longer marked: {:?}", h.painted);
    }

    /// The card's Reset asks first, then discards: the material opens again
    /// from its file, its preview drawn so.
    #[test]
    fn the_cards_reset_asks_then_puts_the_material_back() {
        let mut h = Harness::new();
        let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_reset") else { return };
        override_diffuse_intensity(&mut h, &material);
        idle(&mut h);
        press_material_action(&mut h, 1);
        assert!(h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "one click discards nothing");
        assert!(h.painted_contains("Discard the unsaved changes to darth_shader"), "{:?}", h.painted);
        assert!(!h.painted_contains("its tab"), "it has no tab");

        h.click("Discard", 0);
        frames_until(&mut h, "the material opened again", |h| {
            h.app.model.kits[0].parsed_tags.get(&material).is_some_and(|document| !document.dirty.is_set())
        });
        let document = &h.app.model.kits[0].parsed_tags[&material];
        assert!(!parameter_names(&document.tag).contains(&"diffuse_intensity".to_owned()), "back to its file");
        let stamp = document.content_stamp();
        frames_until(&mut h, "the preview drawn from it", |h| {
            live(h, &model).drawn.get(&material).is_some_and(|drawn| drawn.stamp.is_none() || drawn.stamp == Some(stamp))
        });
    }

    /// Reset with the shader open in a tab too says that tab's edits go with
    /// it, and leaves the tab open on the file.
    #[test]
    fn reset_with_the_shader_in_a_tab_warns_and_reloads_the_tab() {
        let mut h = Harness::new();
        let Some((_kit, _model, material)) = material_editor_on_darth(&mut h, "material_editor_reset_tab") else { return };
        // The path row's Open: the one on the row of the shader's path.
        h.click_at(rightmost_on_row(&h, "objects\\multi\\darth_shader", "Open"));
        frames_until(&mut h, "the shader's tab", |h| h.app.model.kits[0].open_tabs.contains(&material));
        // An edit, then back to the model, whose preview the editor is over.
        let ops = crate::core::document::apply::DeferredOps {
            shader_param_ops: vec![crate::core::document::ops::ShaderParamOp {
                parameters_block_path: "material parameters".to_owned(),
                parameter_name: "diffuse_intensity".to_owned(),
                initial_fields: Vec::new(),
                animated_parameters: Vec::new(),
            }],
            ..Default::default()
        };
        h.app.apply_doc_ops(0, &material, "Add", ops, crate::core::document::apply::UndoStep::Own);
        let model = h.app.model.kits[0].open_tabs.iter().find(|key| key.ends_with("smoke.render_model")).unwrap().clone();
        h.app.kit_and_view(0).open_tag_pane(&model);
        h.app.kit_and_view(0).focus_pane(model);
        frames_until(&mut h, "the model's editor", |h| h.painted.iter().any(|text| text.trim() == "● darth_shader"));
        press_material_action(&mut h, 1);
        assert!(h.painted_contains("its tab"), "{:?}", h.painted);
        h.click("Discard", 0);
        frames_until(&mut h, "the tab's material read again", |h| {
            h.app.model.kits[0].parsed_tags.get(&material).is_some_and(|document| !document.dirty.is_set())
        });
        assert!(h.app.model.kits[0].open_tabs.contains(&material), "its tab stays");
    }

    /// A Halo 4 material's own tab edits it in the grid too: Override
    /// Default there adds the parameter.
    #[test]
    fn a_halo_4_materials_own_tab_overrides_a_default() {
        let kit_tags = std::path::PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
        let material = "objects\\multi\\darth_shader.material";
        let shader = "shaders\\material_shaders\\materials\\srf_lambert.material_shader";
        if !kit_tags.join(material.replace('\\', "/")).exists() {
            eprintln!("skipping: set BLAM_TEST_H4EK");
            return;
        }
        let mut h = Harness::new();
        let kit = crate::app::loose_fixture::LooseKit::new("material_tab_edit", "halo4_mcc");
        for tag in [material, shader] {
            let to = kit.path(tag);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(kit_tags.join(tag.replace('\\', "/")), to).unwrap();
        }
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, material);
        frames_until(&mut h, "the material's grid", |h| h.painted_contains("Diffuse Intensity"));
        // The card's room follows what it drew.
        idle(&mut h);
        type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
        frames_until(&mut h, "the edit", |h| h.app.model.kits[0].parsed_tags[&key].dirty.is_set());
        assert!(parameter_names(&h.app.model.kits[0].parsed_tags[&key].tag).contains(&"diffuse_intensity".to_owned()));
    }

    /// A material that can't be saved says why, in the window and on its
    /// Save, which writes nothing.
    #[test]
    fn an_unsaveable_material_says_why_and_its_save_writes_nothing() {
        let mut h = Harness::new();
        let Some((kit, _model, material)) = material_editor_on_darth(&mut h, "material_editor_unsaveable") else { return };
        // As a big-endian (Xbox 360) tag is: the MCC writer has no round trip.
        h.app.model.kits[0].parsed_tags.get_mut(&material).unwrap().tag.endian = blam_tags::Endian::Be;
        // Drawn so, with the note above its grid, before the click.
        idle(&mut h);
        override_diffuse_intensity(&mut h, &material);
        idle(&mut h);
        assert!(h.painted_contains("Cannot be saved: Only little-endian MCC tags can be saved"), "{:?}", h.painted);
        let file = kit.path("objects\\multi\\darth_shader.material");
        let before = std::fs::read(&file).unwrap();
        press_material_action(&mut h, 0);
        press_material_action(&mut h, 2);
        idle(&mut h);
        assert!(h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "still unsaved");
        assert_eq!(std::fs::read(&file).unwrap(), before, "nothing written");
    }

    /// OK on a live picker writes what it drew.
    #[test]
    fn ok_on_a_live_picker_writes_what_it_drew() {
        let mut h = Harness::new();
        let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_ok") else { return };
        h.click_at(color_tint_swatch(&h));
        frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
        frames_until(&mut h, "the picker's OK", |h| h.painted.iter().any(|text| text == "OK"));
        assert!(live(&h, &model).draft.is_none(), "an unchanged picker shows no draft");
        h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(1.0, 0.5, 0.0);
        frames_until(&mut h, "the draft", |h| live(h, &model).draft.is_some());
        let drafted = live(&h, &model).draft.as_ref().unwrap().ops.clone();
        let before = h.app.model.kits[0].parsed_tags[&material].tag.write_to_bytes().unwrap();
        frames_until(&mut h, "the picker's OK", |h| h.painted.iter().any(|text| text == "OK"));
        h.click("OK", 0);
        frames_until(&mut h, "the edit to land", |h| h.app.model.kits[0].parsed_tags[&material].dirty.is_set());
        // Each field the draft wrote holds, in the document as OK left it,
        // what it held in the copy the preview drew.
        let paths: Vec<String> = drafted.pending.iter().map(|edit| edit.path.clone()).collect();
        assert!(!paths.is_empty(), "the draft wrote something");
        let mut copy = crate::core::document::TagDocument::clean(TagFile::read_from_bytes(&before).unwrap());
        // The same game the pane applied with, so the copy the test builds and
        // the document it compares against cannot disagree about a group.
        crate::core::document::apply::apply_deferred_ops(
            &mut copy,
            drafted,
            "draft",
            h.app.model.kits[0]
                .source
                .as_ref()
                .and_then(|source| source.game),
        );
        let document = &h.app.model.kits[0].parsed_tags[&material].tag;
        for path in &paths {
            let value = |tag: &TagFile| format!("{:?}", tag.root().field_path(path).and_then(|field| field.value()));
            assert_eq!(value(document), value(&copy.tag), "{path}: OK wrote what the draft drew");
            assert_ne!(value(document), value(&TagFile::read_from_bytes(&before).unwrap()), "{path} changed");
        }
        frames_until(&mut h, "the draft to go", |h| live(h, &model).draft.is_none());
    }

    /// An edit in the Material Editor redraws the preview with that
    /// material resolved again from the edited document, without loading
    /// the model again.
    #[test]
    fn an_edit_in_the_material_editor_redraws_its_material_without_a_load() {
        let kit_tags = std::path::PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
        let material = "objects\\multi\\darth_shader.material";
        let shader = "shaders\\material_shaders\\materials\\srf_lambert.material_shader";
        if !kit_tags.join(material.replace('\\', "/")).exists() {
            eprintln!("skipping: set BLAM_TEST_H4EK");
            return;
        }
        let mut h = Harness::new();
        let kit = crate::app::loose_fixture::LooseKit::new("material_editor_live", "halo4_mcc");
        for tag in [material, shader] {
            let to = kit.path(tag);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(kit_tags.join(tag.replace('\\', "/")), to).unwrap();
        }
        kit.write_mcc("objects\\smoke", "render_model", |_| {});
        kit.install(&mut h.app);
        let model = kit.open(&mut h.app, "objects\\smoke.render_model");
        let material_key = kit.key(material);
        let id = h.app.model.kits[h.app.model.active].id;
        let mut state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(
            &model,
            &[(b"mat ", "objects\\multi\\darth_shader")],
        );
        state.open_material_editor_for_test();
        // Room for the shader's grid at its own width, as the editor wants,
        // and for the whole card without scrolling the sidebar.
        h.app.model.prefs.model_setup_width = 760.0;
        h.screen = egui::vec2(SCREEN.x, 2400.0);
        // Drawn with its material as a load resolved it.
        if let Some(Ok(data)) = state.data.as_mut() {
            data.set_textures(vec![Default::default()], false);
        }
        h.app.views[id].caches.model_previews.insert(model.clone(), state);
        frames_until(&mut h, "the material's grid", |h| h.painted_contains("Diffuse Intensity"));
        // The card's room follows what it drew.
        idle(&mut h);
        let loaded = |h: &Harness| {
            let state = &h.app.views[id].caches.model_previews[&model];
            let Some(Ok(data)) = state.data.as_ref() else { panic!("the preview is loaded") };
            (data.geometry_id, data.textures_id)
        };
        let (geometry, textures) = loaded(&h);

        type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
        let edited = h.app.model.kits[0].parsed_tags[&material_key].content_stamp();
        frames_until(&mut h, "the material to be resolved from the edit", |h| {
            h.app.views[id].caches.model_previews[&model].material_live.drawn.get(&material_key).is_some_and(|drawn| drawn.stamp == Some(edited))
        });
        let (geometry_after, textures_after) = loaded(&h);
        assert_eq!(geometry_after, geometry, "the model was not loaded again");
        assert_ne!(textures_after, textures, "its materials were replaced");
        let state = &h.app.views[id].caches.model_previews[&model];
        assert!(state.preview_load_id.is_none() && !state.needs_preview_load(&model));
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let resolved = &data.textures.as_ref().expect("textures")[0];
        assert!(resolved.error.is_none(), "the edited material resolved: {:?}", resolved.error);
    }

    /// Refresh Model sits in the viewport's header, left of the Shading
    /// menu, not in the sidebar, and pressing it loads the preview again.
    #[test]
    fn refresh_model_is_in_the_viewport_header_and_reloads() {
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        let rect_of = |h: &Harness, needle: &str| {
            h.painted_rects
                .iter()
                .filter(|(text, _)| text.trim() == needle)
                .map(|(_, rect)| *rect)
                .collect::<Vec<_>>()
        };
        let refresh = rect_of(&h, "Refresh Model");
        assert_eq!(refresh.len(), 1, "{:?}", h.painted);
        let refresh = refresh[0];
        // The Shading menu, labelled with its choice.
        let shading = rect_of(&h, "Textured")[0];
        let setup = rect_of(&h, "Permutations")[0];
        // The card's title, under the page's tab of the same name.
        let title = rect_of(&h, "Model Preview")
            .into_iter()
            .max_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap();
        assert!(refresh.right() < shading.left(), "refresh {refresh:?}, shading {shading:?}");
        assert!(refresh.right() < setup.left(), "not left of the sidebar: {refresh:?}");
        // The sidebar's panel starts level with the viewport's card, and
        // its first card inside it, past its border and padding.
        let inset = crate::app::model_preview::SETUP_PANEL_PADDING + 1.0;
        assert!(
            (setup.center().y - title.center().y - inset).abs() < 1.0,
            "first card {setup:?}, viewport title {title:?}"
        );
        // Its cards stop short of the sidebar's right edge by the same
        // border and padding as at the left; the scroll bar floats over that
        // padding. The rightmost control on the card's title row is its
        // Reset. The sidebar starts 36 points left of the card's title (8 of
        // padding, a 24-point toggle and a 4-point gap), and the panel's
        // border and padding before that.
        let sidebar_right = setup.left() - 36.0 - inset + h.app.model.prefs.model_setup_width;
        let reset = h.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter())
                .filter(|widget| {
                    widget.sense.senses_click()
                        && widget.rect.left() > setup.right()
                        && widget.rect.top() < setup.center().y
                        && widget.rect.bottom() > setup.center().y
                })
                .map(|widget| widget.rect)
                .max_by(|a, b| a.right().total_cmp(&b.right()))
                .expect("the card's Reset")
        });
        assert!(
            reset.right() <= sidebar_right - inset - 7.0,
            "Reset {reset:?} in the padding of a sidebar ending at {sidebar_right}"
        );
        assert!((refresh.center().y - title.center().y).abs() < 4.0, "not on the header row");
        let id = h.app.model.kits[h.app.model.active].id;
        // The geometry the page shows, once loaded: every load gets a new
        // id. A small model can load again within the click's frames, so
        // the check is that it's not the same load, not that it's loading.
        let loaded = |h: &Harness| {
            let previews = &h.app.views[id].caches.model_previews;
            let (key, state) = previews.iter().next().unwrap();
            let data = state.data.as_ref().and_then(|data| data.as_ref().ok());
            data.filter(|_| !state.needs_preview_load(key)).map(|data| data.geometry_id)
        };
        let before = loaded(&h);
        assert!(before.is_some());
        h.click("Refresh Model", 0);
        assert_ne!(loaded(&h), before, "Refresh Model left the same load in place");
    }

    /// Switching Game Shaders loads the model again, and only the viewport
    /// waits on it: the header keeps its buttons rather than the bare title,
    /// and the sidebar keeps its cards, every pass until the load lands.
    #[test]
    fn a_game_shaders_switch_keeps_the_page_while_the_model_reloads() {
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        fn state(h: &mut Harness) -> &mut crate::app::model_preview::state::ModelPreviewState {
            let id = h.app.model.kits[h.app.model.active].id;
            h.app.views[id]
                .caches
                .model_previews
                .values_mut()
                .next()
                .unwrap()
        }
        let painted = |h: &Harness, needle: &str| h.painted.iter().any(|text| text.trim() == needle);
        assert!(painted(&h, "Refresh Model") && painted(&h, "Permutations"));
        state(&mut h).game_shaders = true;
        // The pass that asks for the load, then passes with it out: its
        // answer is held off by taking it for a superseded one.
        for pass in 0..4 {
            h.frame(Vec::new());
            assert!(painted(&h, "Refresh Model"), "the header lost its buttons: {:?}", h.painted);
            assert!(painted(&h, "Permutations"), "the sidebar lost its cards: {:?}", h.painted);
            if pass == 0 {
                assert!(state(&mut h).reloading.is_some(), "the old model was not held aside");
                state(&mut h).preview_load_id = Some(u64::MAX);
            }
        }
        // Asked for again, it lands, and the old model goes.
        state(&mut h).preview_load_id = None;
        for _ in 0..400 {
            h.frame(Vec::new());
            let key = state(&mut h).loaded_key.clone().unwrap();
            if !state(&mut h).needs_preview_load(&key) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(state(&mut h).reloading.is_none(), "the old model was kept past its load");
    }

    /// A loaded model's viewport draws it: the page holds the model's data
    /// out of its state while it draws, and asked of the state then, the
    /// viewport took itself for reloading and showed loading rings forever.
    #[test]
    fn a_loaded_models_viewport_draws_instead_of_waiting() {
        let mut h = Harness::recording();
        let _kit = model_preview_pane(&mut h);
        h.frame(Vec::new());
        let shapes = &h.recording.as_ref().unwrap().shapes;
        assert!(
            shapes.iter().any(|clipped| matches!(clipped.shape, egui::Shape::Callback(_))),
            "the viewport painted no model"
        );
    }

    /// The sidebar's left edge drags its width, which is saved and kept
    /// within its clamp; a drag inside the sidebar leaves it.
    #[test]
    fn dragging_the_model_setup_edge_sets_and_saves_its_width() {
        use crate::app::model_preview::{DEFAULT_MODEL_SETUP_WIDTH, MIN_MODEL_SETUP_WIDTH};
        let mut h = Harness::new();
        let _kit = model_preview_pane(&mut h);
        let setup_title = |h: &Harness| {
            h.painted_rects
                .iter()
                .find(|(text, _)| text == "Permutations")
                .map(|(_, rect)| *rect)
                .expect("the sidebar's first card's title")
        };
        assert_eq!(h.app.model.prefs.model_setup_width, DEFAULT_MODEL_SETUP_WIDTH);
        // Inside the sidebar's header: nothing changes.
        let title = setup_title(&h);
        drag(&mut h, title.center(), egui::vec2(-100.0, 0.0));
        assert_eq!(h.app.model.prefs.model_setup_width, DEFAULT_MODEL_SETUP_WIDTH);
        // The gap left of the card (the title sits past 8 points of header
        // padding and a 24-point toggle with its 8-point gap; then the
        // 8-point gap): wider by what it moved.
        let edge = egui::pos2(title.left() - 44.0, title.center().y + 100.0);
        drag(&mut h, edge, egui::vec2(-100.0, 0.0));
        let widened = h.app.model.prefs.model_setup_width;
        assert!((widened - (DEFAULT_MODEL_SETUP_WIDTH + 100.0)).abs() < 1.0, "{widened}");
        assert!((setup_title(&h).left() - (title.left() - 100.0)).abs() < 1.0);
        // Far to the right: no narrower than its least.
        let edge = egui::pos2(setup_title(&h).left() - 44.0, edge.y);
        drag(&mut h, edge, egui::vec2(2_000.0, 0.0));
        assert_eq!(h.app.model.prefs.model_setup_width, MIN_MODEL_SETUP_WIDTH);
        // Far to the left: the viewport keeps its least width.
        let edge = egui::pos2(setup_title(&h).left() - 44.0, edge.y);
        drag(&mut h, edge, egui::vec2(-3_000.0, 0.0));
        let widest = h.app.model.prefs.model_setup_width;
        assert!(widest > DEFAULT_MODEL_SETUP_WIDTH + 400.0, "{widest}");
        assert!(widest < SCREEN.x - 320.0, "{widest}");
    }

    /// The Model Preview tab fills the pane: its Animation Player sits on
    /// screen and a wheel over the page header moves nothing. Where the pane
    /// is shorter than the panel's least height, the page does scroll.
    #[test]
    fn the_model_preview_tab_fills_the_pane_without_scrolling() {
        let header_after_wheel = |height: f32| {
            let mut h = Harness::new();
            h.screen = egui::vec2(SCREEN.x, height);
            let _kit = model_preview_pane(&mut h);
            let rect_of = |h: &Harness, text: &str| {
                h.painted_rects.iter().find(|(painted, _)| painted == text).map(|(_, rect)| *rect)
            };
            let player = rect_of(&h, "Animation Player");
            let screen = h.screen;
            // The page's own tab row: in the page, and over nothing that
            // scrolls on its own.
            let tabs = rect_of(&h, "Tag Fields").expect("the page's tabs");
            h.frame(vec![pointer_at(tabs.center())]);
            for _ in 0..20 {
                h.frame(vec![wheel(-200.0)]);
            }
            idle(&mut h);
            let after = rect_of(&h, "Tag Fields").map(|rect| rect.top());
            (player, screen, tabs.top(), after)
        };
        let (player, screen, before, after) = header_after_wheel(SCREEN.y);
        let player = player.unwrap_or_else(|| panic!("no Animation Player drawn"));
        assert!(player.bottom() <= screen.y, "player {player:?} on a {screen:?} screen");
        assert_eq!(after, Some(before), "the page scrolled");
        // A pane too short for the panel scrolls, so the wheel above did reach
        // the page.
        let (_, _, before, after) = header_after_wheel(420.0);
        assert!(after.is_none_or(|after| after < before), "a short pane did not scroll");
    }

    /// The tests below see the request; only eframe's `links` feature turns it
    /// into an open browser tab, and nothing fails without it but the user's click.
    #[test]
    fn eframe_is_built_with_its_links_feature() {
        let manifest = include_root_str!("Cargo.toml");
        let eframe = manifest
            .lines()
            .find(|line| line.starts_with("eframe = "))
            .expect("Cargo.toml names eframe");
        assert!(eframe.contains("\"links\""), "{eframe}");
    }

    /// The welcome screen's GitHub and Discord buttons.
    #[test]
    fn the_welcome_links_ask_to_open_their_pages() {
        let mut h = Harness::new();
        idle(&mut h);
        assert_eq!(urls(&click(&mut h, "Baboon GitHub", 0)), [BABOON_GITHUB_URL]);
        assert_eq!(
            urls(&click(&mut h, "Halo Mods Discord", 0)),
            ["https://discord.com/invite/4pKEpNW"]
        );
    }

    /// The Help window's source link and a tutorial's "Watch on YouTube".
    #[test]
    fn the_help_window_links_ask_to_open_their_pages() {
        let mut h = Harness::new();
        h.app
            .dialogs
            .open(HelpWindow::new(&h.app.help, HelpPanelTab::About));
        idle(&mut h);
        assert_eq!(urls(&click(&mut h, BABOON_GITHUB_URL, 0)), [BABOON_GITHUB_URL]);

        h.app.dialogs.get_mut::<HelpWindow>().unwrap().tab = HelpPanelTab::Tutorials;
        idle(&mut h);
        let opened = click(&mut h, "Watch on YouTube", 0);
        assert_eq!(opened.len(), 1, "{opened:?}");
        assert!(opened[0].url.starts_with("https://"), "{opened:?}");
        assert!(opened[0].new_tab);
    }

    /// An available update is linked from the status bar and the Help menu.
    #[test]
    fn the_update_links_ask_to_open_the_release() {
        let release = "https://github.com/Zoephie/Baboon/releases/tag/v9.9.9";
        let mut h = Harness::new();
        h.app.shell.available_update = Some(UpdateCheckResult {
            channel: UpdateChannel::Stable,
            latest_tag: "v9.9.9".to_owned(),
            release_url: release.to_owned(),
            commit: "0123456789abcdef".to_owned(),
        });
        idle(&mut h);
        assert_eq!(urls(&click(&mut h, "Update available: v9.9.9", 0)), [release]);

        assert!(click(&mut h, "Help", 0).is_empty(), "opening the menu opens nothing");
        assert_eq!(urls(&click(&mut h, "Update available: v9.9.9...", 0)), [release]);
    }

    // Menus close when an item closes them, or on a click outside — not on every
    // click inside, which is egui 0.36's default and would shut the View menu
    // each time one of its checkboxes was ticked.

    /// Whether the View menu is showing, told by one of its items.
    fn view_menu_open(h: &Harness) -> bool {
        h.painted.iter().any(|text| text == "Expert mode")
    }

    #[test]
    fn view_menu_toggles_keep_it_open_and_an_action_closes_it() {
        let mut h = Harness::new();
        let kit = h.app.model.active_kit_id();
        h.app.views[kit].terminal.work_dir = Some(std::env::temp_dir());
        idle(&mut h);
        assert!(!view_menu_open(&h));
        h.click("View", 0);
        idle(&mut h);
        assert!(view_menu_open(&h), "the View menu opened");

        let block_sizes = h.app.model.prefs.show_block_sizes;
        h.click("Show block sizes", 0);
        idle(&mut h);
        assert_eq!(h.app.model.prefs.show_block_sizes, !block_sizes, "the checkbox toggled");
        assert!(view_menu_open(&h), "a toggle leaves the menu open");

        let expert = h.app.model.prefs.expert_mode;
        h.click("Expert mode", 0);
        idle(&mut h);
        assert_eq!(h.app.model.prefs.expert_mode, !expert);
        assert!(view_menu_open(&h), "so does a second one");

        assert!(!h.painted.iter().any(|text| text == "Folders" || text == "Tag Groups"
            || text.starts_with("Sort by:") || text == "Scroll wheel cycles dropdowns"),
            "browser controls stay in the browser toolbar and wheel cycling lives in Settings");
        h.click("Terminal", 0);
        idle(&mut h);
        assert!(h.app.views[kit].terminal.open);
        assert!(!view_menu_open(&h), "an action closes it");
    }

    #[test]
    fn a_click_outside_a_menu_closes_it() {
        let mut h = Harness::new();
        idle(&mut h);
        h.click("View", 0);
        idle(&mut h);
        assert!(view_menu_open(&h));
        h.click("Recent", 0);
        idle(&mut h);
        assert!(!view_menu_open(&h));
    }

    /// Outside a menu `close_menu` does nothing, as egui 0.29's `Ui::close_menu`
    /// did. egui 0.36's `Ui::close`, which the menus' former `close_menu` calls
    /// would otherwise map to, collapses the header around it instead.
    #[test]
    fn close_menu_outside_a_menu_leaves_its_container_alone() {
        let openness_after = |close: fn(&Ui)| {
            let ctx = egui::Context::default();
            let mut openness = 0.0;
            for frame in 0..4 {
                let input = egui::RawInput {
                    time: Some(f64::from(frame)),
                    ..Default::default()
                };
                let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                    openness = egui::CollapsingHeader::new("Header")
                        .default_open(true)
                        .show(ui, |ui| {
                            if frame == 1 {
                                close(ui);
                            }
                        })
                        .openness;
                });
            }
            openness
        };
        assert_eq!(openness_after(close_menu), 1.0);
        assert_eq!(openness_after(|ui| ui.close()), 0.0, "egui's close collapses it");
    }

    // The Help menu opens Help on the tab it names. The menu sends a command and
    // the window draws from Help's own state, so this crosses the whole path: a
    // click, the queue, the frame applying it, and the next frame's window.

    #[test]
    fn a_help_menu_item_opens_help_on_its_tab() {
        let mut h = Harness::new();
        idle(&mut h);
        assert!(h.app.dialogs.get::<HelpWindow>().is_none());
        assert!(!h.painted.iter().any(|text| text == "Baboon Help"));

        h.click("Help", 0);
        idle(&mut h);
        h.click("Map Names...", 0);
        idle(&mut h);
        let help = h.app.dialogs.get::<HelpWindow>().expect("Help opened");
        assert!(help.tab == HelpPanelTab::MapNames);
        assert!(h.painted.iter().any(|text| text == "Baboon Help"), "the window draws");
    }

    // An open tag's pane hands its edits on every frame, an empty set included,
    // because applying none is what ends the undo step that typing coalesces
    // into. Were the empty frames skipped, every edit after the first would fold
    // into one step that undo could only take back whole.

    fn steps(h: &mut Harness, key: &str) -> usize {
        let kit = h.app.model.active;
        let doc = h.app.model.kits[kit].parsed_tags.get_mut(key).expect("the tag is open");
        let mut count = 0;
        while doc.journal.undo(&doc.tag).is_some() {
            count += 1;
        }
        count
    }

    #[test]
    fn a_drawn_frame_with_no_edits_ends_the_undo_step() {
        let mut h = Harness::new();
        let tag = fixture::synthetic_shader(1);
        let path = "shaders\\undo.shader";
        let mut entries = fixture::synthetic_entries(1, 1, 1);
        entries.push(fixture::document_entry(path, &tag));
        fixture::install_kit(&mut h.app, entries);
        let key = fixture::open_document(&mut h.app, path, tag);
        h.frame(Vec::new());

        // Two edits a frame apart, as typing makes them.
        let kit = h.app.model.active;
        let doc = h.app.model.kits[kit].parsed_tags.get_mut(&key).unwrap();
        doc.journal.begin_edit(&doc.tag, "first");
        h.frame(Vec::new());
        let doc = h.app.model.kits[kit].parsed_tags.get_mut(&key).unwrap();
        doc.journal.begin_edit(&doc.tag, "second");
        assert_eq!(steps(&mut h, &key), 2, "the frame between them ended the first");
    }

    /// The check can fail: with no frame drawn between them, the two edits are
    /// one step.
    #[test]
    fn edits_with_no_frame_between_them_are_one_step() {
        let mut h = Harness::new();
        let tag = fixture::synthetic_shader(1);
        let path = "shaders\\undo.shader";
        let mut entries = fixture::synthetic_entries(1, 1, 1);
        entries.push(fixture::document_entry(path, &tag));
        fixture::install_kit(&mut h.app, entries);
        let key = fixture::open_document(&mut h.app, path, tag);
        h.frame(Vec::new());

        let kit = h.app.model.active;
        let doc = h.app.model.kits[kit].parsed_tags.get_mut(&key).unwrap();
        doc.journal.begin_edit(&doc.tag, "first");
        doc.journal.begin_edit(&doc.tag, "second");
        assert_eq!(steps(&mut h, &key), 1);
    }

    // The New Tag window is for the workspace it was opened in, and Create goes
    // there. It used to draw from whichever workspace had focus, so moving to
    // another game while it was open said no tags folder was loaded and
    // pointed Choose... at the other game's folder.

    #[test]
    fn ctrl_n_opens_the_new_tag_window() {
        let mut h = Harness::new();
        press_key(&mut h, egui::Key::N, CTRL);
        h.idle(2);
        assert!(h.app.dialogs.get::<crate::app::tag_ops::NewTagDialog>().is_some());
        assert!(h.painted_contains("New Tag"), "{:?}", h.painted);
    }

    #[test]
    fn new_tag_places_group_beside_engine_and_actions_below_the_path() {
        let kit = LooseKit::new("new-tag-layout", "halo3_mcc");
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.app.open_new_tag_dialog();
        {
            let dialog = h.app.dialogs.get_mut::<crate::app::tag_ops::NewTagDialog>().unwrap();
            dialog.selected_group = dialog.groups.iter().position(|group| group.name == "scenery").unwrap();
            dialog.rel_path = "objects\\new_tag".to_owned();
        }
        h.idle(3);
        let rect = |label: &str| h.painted_rects.iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("missing {label}: {:?}", h.painted)).1;
        let engine = rect("Game Engine");
        let group = rect("Tag Group");
        assert!((engine.top() - group.top()).abs() < 1.0);
        assert!(group.left() > engine.right());
        let path = rect("Path & Name");
        assert!(path.top() > engine.bottom());
        let browse = rect("Browse");
        let extension = rect(".scenery");
        assert!(extension.left() > path.right());
        assert!(extension.right() < browse.left());
        assert!((extension.center().y - browse.center().y).abs() < 1.0);
        let create = rect("Create");
        let cancel = rect("Cancel");
        assert!(create.top() > browse.bottom());
        assert!((create.center().y - cancel.center().y).abs() < 1.0);
        assert!(cancel.left() > create.right());
    }

    #[test]
    fn hovering_new_tag_keeps_the_dialog_size_stable() {
        let kit = LooseKit::new("new-tag-stable-layout", "halo3_mcc");
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.app.open_new_tag_dialog();
        h.idle(3);
        let bounds = |h: &Harness| {
            let rect = |label: &str| h.painted_rects.iter().find(|(text, _)| text == label).unwrap().1;
            egui::Rect::from_min_max(rect("Game Engine").min, rect("Cancel").max)
        };
        let before = bounds(&h);
        for _ in 0..40 {
            h.frame(vec![egui::Event::PointerMoved(bounds(&h).center())]);
        }
        let after = bounds(&h);
        assert!((before.width() - after.width()).abs() < 1.0, "{before:?} -> {after:?}");
        assert!((before.height() - after.height()).abs() < 1.0, "{before:?} -> {after:?}");
    }

    #[test]
    fn new_tag_defaults_to_the_active_tag_or_folder_without_a_name() {
        use crate::app::tag_ops::NewTagDialog;
        let mut h = Harness::new();
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 1));
        fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
        h.app.open_new_tag_dialog();
        let dialog = h.app.dialogs.get::<NewTagDialog>().unwrap();
        assert_eq!(dialog.rel_path, "folder_00\\sub_00\\");
        assert!(!dialog.has_tag_name());
        assert!(dialog.output_path.is_none());

        h.app.handle_browser_action(BrowserAction::OpenFolderBrowser {
            rel_path: PathBuf::from("folder_01/sub_00"),
            label: "sub_00".to_owned(),
            open_in_new_tab: false,
        }, h.ctx.clone());
        h.app.open_new_tag_dialog();
        assert_eq!(h.app.dialogs.get::<NewTagDialog>().unwrap().rel_path, "folder_01\\sub_00\\");
        h.app.open_new_tag_dialog_in_folder(None);
        assert_eq!(h.app.dialogs.get::<NewTagDialog>().unwrap().rel_path, "");
    }

    #[test]
    fn folder_new_menu_opens_new_tag_and_creates_a_folder_in_the_viewed_directory() {
        use crate::app::tag_ops::NewTagDialog;
        let kit = LooseKit::new("folder-new-menu", "halo3_mcc");
        kit.write_mcc("objects\\existing", "scenery", |_| {});
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.app.handle_browser_action(BrowserAction::OpenFolderBrowser {
            rel_path: PathBuf::from("objects"), label: "objects".to_owned(), open_in_new_tab: false,
        }, h.ctx.clone());
        h.idle(3);
        let view_menu = h.painted.iter().find(|text| text.trim() == "View" && text.as_str() != "View").unwrap().clone();
        let view_index = h.painted.iter().filter(|text| **text == view_menu).count() - 1;
        h.click(&view_menu, view_index);
        h.idle(2);
        h.click("Groups", 0);
        h.idle(2);
        let kit_id = h.app.model.kits[h.app.model.active].id;
        let key = h.app.model.kits[h.app.model.active].current_pane.clone().unwrap();
        assert_eq!(h.app.views[kit_id].browser.folder_browsers[&key].mode, BrowserMode::Groups);
        h.click(&view_menu, view_index);
        h.idle(2);
        h.click("Tree", 0);
        h.idle(2);
        let open_new = |h: &mut Harness| {
            let label = h.painted.iter().find(|text| text.trim() == "New").unwrap().clone();
            h.click(&label, 0);
            h.idle(2);
        };
        open_new(&mut h);
        h.click("New Tag...", 0);
        h.idle(2);
        assert_eq!(h.app.dialogs.get::<NewTagDialog>().unwrap().rel_path, "objects\\");
        h.app.dialogs.close::<NewTagDialog>();
        h.idle(2);
        open_new(&mut h);
        h.click("New Folder...", 0);
        h.idle(2);
        let dialog = h.app.dialogs.get_mut::<ContainerFolderDialog>().unwrap();
        assert_eq!(dialog.parent_rel.as_deref(), Some("objects"));
        dialog.name_input = "New Child".to_owned();
        h.idle(2);
        h.click("Create Folder", 0);
        h.idle(3);
        assert!(kit.root.join("objects/New Child").is_dir());
        assert!(h.app.dialogs.get::<ContainerFolderDialog>().is_none());
        assert!(h.painted_contains("New Child"), "{:?}", h.painted);
        assert!(h.app.model.kits[h.app.model.active].pending_container_folders.is_empty());
        h.app.open_new_container_folder(Some("objects".to_owned()));
        h.app.dialogs.get_mut::<ContainerFolderDialog>().unwrap().name_input = "new child".to_owned();
        assert!(!h.app.apply_container_folder_dialog());
        assert!(h.app.dialogs.get::<ContainerFolderDialog>().unwrap().error.is_some());
        let alternate = kit.root.join("alternate");
        fs::create_dir(&alternate).unwrap();
        let dialog = h.app.dialogs.get_mut::<ContainerFolderDialog>().unwrap();
        assert!(dialog.select_parent_directory(&kit.root, &kit.base).is_err());
        dialog.select_parent_directory(&kit.root, &alternate).unwrap();
        assert_eq!(dialog.parent_rel.as_deref(), Some("alternate"));
        dialog.name_input = "Elsewhere".to_owned();
        assert!(h.app.apply_container_folder_dialog());
        assert!(alternate.join("Elsewhere").is_dir());
    }

    #[test]
    fn the_new_tag_window_reads_the_kit_it_was_opened_for() {
        let kit = LooseKit::new("new-tag-kit", "halo3_mcc");
        kit.write_mcc("objects\\weapons\\rifle\\assault_rifle", "biped", |_| {});
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.app.open_new_tag_dialog();
        h.app.add_kit();
        h.idle(3);
        assert!(h.painted_contains("New Tag"), "{:?}", h.painted);
        assert!(
            !h.painted_contains("Load a loose editing-kit tags folder"),
            "the window still sees its own kit's tags folder: {:?}",
            h.painted
        );
    }

    // Compare Tags is about one kit's tag. With that kit closed it used to fall
    // back to the focused kit and compare whatever that kit had under the key.

    #[test]
    fn closing_its_kit_closes_compare_tags() {
        let kit = LooseKit::new("compare-closed-kit", "halo3_mcc");
        kit.write_mcc("objects\\weapons\\rifle\\assault_rifle", "biped", |_| {});
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let compared = h.app.model.kits[0].id;
        h.app.dialogs.open(TagDiffState {
            kit: compared,
            a_key: kit.key("objects\\weapons\\rifle\\assault_rifle.biped"),
            source: TagCompareSource::OpenTag,
            b_kit: None,
            b_key: None,
            b_path: None,
            comparison_kit_root: None,
            git_history: Default::default(),
            error: None,
            view: Default::default(),
            results: None,
            git_pending: None,
        });
        h.idle(2);
        assert!(h.app.dialogs.get::<TagDiffState>().is_some(), "open while its kit is");
        h.app.add_kit();
        h.app.remove_kit(compared);
        h.idle(2);
        assert!(h.app.dialogs.get::<TagDiffState>().is_none());
    }

    #[test]
    fn closing_its_kit_closes_the_folder_dialog() {
        let kit = LooseKit::new("container-folder-closed-kit", "halo3_mcc");
        std::fs::create_dir_all(kit.path("objects")).unwrap();
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let owner = h.app.model.kits[0].id;
        h.app.dialogs.open(ContainerFolderDialog {
            kit: owner,
            parent_rel: Some("objects".to_owned()),
            renaming: None,
            name_input: "smoke".to_owned(),
            focus_input: true,
            error: None,
        });
        h.idle(2);
        assert!(h.app.dialogs.get::<ContainerFolderDialog>().is_some(), "open while its kit is");
        h.app.add_kit();
        h.app.remove_kit(owner);
        h.idle(2);
        assert!(h.app.dialogs.get::<ContainerFolderDialog>().is_none());
    }

    // Revealing a tag inside folders the loose browser has not loaded yet. Each
    // folder loads once the frame that drew it open is over, so a reveal can only
    // open the next folder down a frame later; it has to stay armed until it
    // reaches its tag rather than be spent on the first frame.

    #[test]
    fn a_reveal_through_unloaded_folders_reaches_its_tag() {
        let kit = LooseKit::new("lazy-reveal", "halo3_mcc");
        kit.write_mcc("objects\\weapons\\rifle\\assault_rifle", "biped", |_| {});
        let mut h = Harness::new();
        kit.install(&mut h.app);
        for _ in 0..2 {
            h.frame(Vec::new());
        }
        let tree = &h.app.model.kits[0].source.as_ref().unwrap().tree;
        assert!(
            tree.children.iter().all(|node| !node.entries_loaded),
            "no folder is loaded before the reveal"
        );

        let key = kit.key("objects\\weapons\\rifle\\assault_rifle.biped");
        h.app.reveal_in_browser(&key);
        // One unloaded folder a frame, three deep, plus the frames a background
        // index job may take to land and rebuild the tree under it: bounded, not
        // fixed, so a slow machine waits rather than fails.
        for _ in 0..60 {
            h.frame(Vec::new());
            if h.painted.iter().any(|text| text.contains("assault_rifle"))
                && h.app.browser.reveal_target.is_none()
            {
                break;
            }
        }
        assert!(
            h.painted.iter().any(|text| text.contains("assault_rifle")),
            "the revealed tag is drawn: {:?}",
            h.painted.iter().filter(|text| text.contains("rifle")).collect::<Vec<_>>()
        );
        assert!(h.app.browser.reveal_target.is_none(), "and the reveal is spent");
    }

    // Settings edits a draft of the preferences and sends it once drawn. A tick
    // has to reach the live preferences that way, and only the setting ticked
    // may change.

    #[test]
    fn a_settings_checkbox_changes_the_live_preference() {
        let mut h = Harness::new();
        h.app.open_settings(Some(SettingsTab::Interface));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let before = h.app.model.prefs.clone();
        h.click("Double-Click to Open", 0);
        for _ in 0..2 {
            h.frame(Vec::new());
        }
        let after = &h.app.model.prefs;
        assert_eq!(after.double_click_to_open_tags, !before.double_click_to_open_tags);
        let mut expected = before;
        expected.double_click_to_open_tags = after.double_click_to_open_tags;
        assert!(*after == expected, "nothing else changed");
    }

    /// A draft the commit refuses comes back as its dialog, with the reason.
    /// Settings drew from a copy of the entire preferences -- every shortcut layout, recent
    /// folder, favourite, swatch, editing-kit profile and JSON blob -- and compared all of it
    /// against the live struct to decide whether to send it back, on every frame the window was
    /// open. That same rebuild is throttled to once a second everywhere else; here it ran at
    /// frame rate (the audit's WP02c-01, and WP02a-21 for the wizard's identical draft).
    #[test]
    fn the_settings_window_copies_no_preferences_while_it_paints() {
        let mut h = Harness::new();
        h.app.open_settings(Some(SettingsTab::Interface));
        h.idle(3);
        assert!(
            h.painted_contains("Double-Click to Open"),
            "the Settings contents are not painted, so the counts below prove nothing: {:?}",
            h.painted
        );
        // Twelve frames is a fifth of a second of the harness's clock, so the throttled
        // persist -- the one other caller that copies the whole struct, and legitimately --
        // cannot be what moves this number.
        let clones = || crate::app::prefs::state::prefs_clones();
        let before = clones();
        h.idle(12);
        assert_eq!(
            clones(),
            before,
            "twelve idle frames of the Settings window copied the whole preferences {} times \
             to hold a draft of twenty-two fields",
            clones() - before
        );

        // The first-run wizard drafts the same way, on the same struct.
        h.app.dialogs.close::<SettingsWindow>();
        h.app.dialogs.open(FirstRunWizardState::new(None, &h.app.model.prefs));
        h.idle(3);
        assert!(
            h.painted.iter().any(|text| text.contains("Baboon")),
            "the wizard is not painted, so the count below proves nothing: {:?}",
            h.painted
        );
        let before = clones();
        h.idle(12);
        assert_eq!(
            clones(),
            before,
            "twelve idle frames of the first-run wizard copied the whole preferences {} times",
            clones() - before
        );
        h.app.dialogs.close::<FirstRunWizardState>();

        // A draft is still a draft: the tick lands, and lands alone.
        h.app.open_settings(Some(SettingsTab::Interface));
        h.idle(2);
        let before = h.app.model.prefs.clone();
        h.click("Double-Click to Open", 0);
        h.idle(2);
        let after = &h.app.model.prefs;
        assert_eq!(
            after.double_click_to_open_tags, !before.double_click_to_open_tags,
            "the tick did not reach the live preferences"
        );
        let mut expected = before;
        expected.double_click_to_open_tags = after.double_click_to_open_tags;
        assert!(*after == expected, "something else changed with it");
    }

    #[test]
    fn a_refused_editing_kit_draft_reopens_with_its_reason() {
        let mut app = Baboon::for_test();
        app.commands.send(SettingsCommand::CommitEditingKitDraft(
            CustomEditingKitDraft::new(),
        ));
        app.apply_commands(&egui::Context::default());
        let draft = app
            .dialogs
            .get::<CustomEditingKitDraft>()
            .expect("reopened");
        assert_eq!(draft.error.as_deref(), Some("Enter an editing kit name"));
    }

    // A kit's tag tabs: pressing in a pane focuses its tag, a middle-click closes
    // a tab, and the tab menu's closes reach the right tabs. Each goes through a
    // command sent while the tiles draw, so these drive whole frames.

    const PATHS: [&str; 3] = [
        "folder_00\\sub_00\\tag_000.biped",
        "folder_00\\sub_00\\tag_001.biped",
        "folder_00\\sub_00\\tag_002.biped",
    ];

    /// A kit with the three tags open in one tab group, `tag_002` showing.
    fn three_tabs() -> (Harness, Vec<String>) {
        let mut h = Harness::new();
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(1, 1, 3));
        let keys = PATHS
            .iter()
            .map(|path| fixture::open_document(&mut h.app, path, fixture::new_tag("biped")))
            .collect();
        idle(&mut h);
        (h, keys)
    }

    /// Read the navigation control from a full application draw.
    fn navigation_button_rect(h: &mut Harness) -> egui::Rect {
        h.time += 1.0 / 60.0;
        let _ = crate::app::run_ui_test(&h.ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(h.time),
            focused: true,
            ..Default::default()
        }, |ui| h.app.run_frame(ui));
        let kit = h.app.model.kits[0].id;
        h.ctx.read_response(egui::Id::unique(("navigation_pane_toggle", kit.0)))
            .expect("navigation toggle remains available").rect
    }

    // Panel IDs are scoped by the containing workspace in egui 0.37. Inspect
    // the panel beside the control rather than duplicating egui_tiles' scopes.
    fn navigation_panel_rect(h: &mut Harness) -> egui::Rect {
        let toggle = navigation_button_rect(h);
        h.ctx.data(|data| data.iter_temp_by_type::<egui::containers::panel::PanelState>()
            .map(|state| state.outer_rect)
            .find(|rect| rect.contains(toggle.left_center() - egui::vec2(5.0, 0.0))))
            .expect("expanded navigation panel has persisted its size")
    }

    #[test]
    fn navigation_toggle_restores_width_and_survives_closing_all_tags() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[0].id;
        let page = |h: &Harness| {
            let tree = &h.app.views[kit].tag_tree;
            tree.tiles
                .iter()
                .find_map(|(id, tile)| {
                    matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2])
                        .then(|| tree.tiles.rect(*id))
                        .flatten()
                })
                .unwrap()
        };
        let before = page(&h);
        let browser_rect = navigation_panel_rect(&mut h);
        let width = browser_rect.width();
        let toggle = navigation_button_rect(&mut h);
        assert!(
            (toggle.left() - browser_rect.right() - 4.0).abs() < 1.0,
            "the main view contributes 4px to the shared 8px gutter"
        );
        press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
        assert!(h.app.views[kit].navigation_hidden);
        h.idle(12);
        assert!(page(&h).width() > before.width() + 250.0);
        let toggle = navigation_button_rect(&mut h);
        assert!(
            (toggle.left() - browser_rect.left() - 8.0).abs() < 1.0,
            "collapsed navigation leaves an 8px left gutter"
        );
        press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
        assert!(!h.app.views[kit].navigation_hidden);
        h.idle(12);
        assert!((page(&h).width() - before.width()).abs() < 1.0);
        assert!((navigation_panel_rect(&mut h).width() - width).abs() < 1.0);

        h.app.views[kit].tag_tree =
            egui_tiles::Tree::new_horizontal(egui::Id::unique("navigation_split"), keys.clone());
        idle(&mut h);
        navigation_button_rect(&mut h); // The primary split keeps the toggle reachable.
        h.app.views[kit].navigation_hidden = true;
        h.app.reveal_in_browser(&keys[2]);
        assert!(
            !h.app.views[kit].navigation_hidden,
            "Reveal in Browser reopens navigation"
        );

        h.app.views[kit].navigation_hidden = true;
        h.app.close_all_tabs();
        assert!(
            !h.app.views[kit].navigation_hidden,
            "closing all tabs restores navigation"
        );
        idle(&mut h);
        assert!(
            h.ctx
                .read_response(egui::Id::unique(("navigation_pane_toggle", kit.0)))
                .is_none(),
            "the empty editor has no navigation toggle"
        );
        h.click("View", 0);
        h.click("Navigation Pane", 0);
        assert!(
            !h.app.views[kit].navigation_hidden,
            "the empty editor cannot hide navigation from View"
        );
    }

    #[test]
    fn navigation_slide_has_intermediate_layout_and_restores_editor_width() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[0].id;
        let page_width = |h: &Harness| {
            let tree = &h.app.views[kit].tag_tree;
            tree.tiles.iter().find_map(|(id, tile)|
                matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2])
                    .then(|| tree.tiles.rect(*id)).flatten()).unwrap().width()
        };
        let expanded = page_width(&h);
        h.app.views[kit].navigation_hidden = true;
        h.frame(Vec::new());
        h.frame(Vec::new());
        let during = page_width(&h);
        h.idle(12);
        let collapsed = page_width(&h);
        assert!(during > expanded + 1.0 && during < collapsed - 1.0,
            "editor width slides between endpoints: {expanded}, {during}, {collapsed}");
        h.app.views[kit].navigation_hidden = false;
        h.idle(12);
        assert!((page_width(&h) - expanded).abs() < 1.0, "slide restores the original panel width");
    }

    #[test]
    fn closing_the_last_tag_restores_navigation_but_other_tabs_keep_it_hidden() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[0].id;
        h.app.views[kit].navigation_hidden = true;
        for key in &keys[..2] {
            h.app.kit_and_view(0).close_tag_pane(key);
            assert!(h.app.views[kit].navigation_hidden);
        }
        h.app.kit_and_view(0).close_tag_pane(&keys[2]);
        assert!(!h.app.views[kit].navigation_hidden);
        idle(&mut h);
        assert!(h.ctx.read_response(egui::Id::unique(("navigation_pane_toggle", kit.0))).is_none());
    }

    #[test]
    fn navigation_view_menu_and_button_share_workspace_state() {
        let (mut h, _) = three_tabs();
        let kit = h.app.model.kits[0].id;
        h.click("View", 0);
        h.click("Navigation Pane", 0);
        assert!(h.app.views[kit].navigation_hidden);
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Escape, physical_key: None, pressed: true,
            repeat: false, modifiers: egui::Modifiers::NONE,
        }]);
        idle(&mut h);
        let toggle = navigation_button_rect(&mut h);
        press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
        assert!(!h.app.views[kit].navigation_hidden);
        h.app.views[kit].navigation_hidden = true;
        let other = h.app.add_kit();
        assert!(!h.app.views[other].navigation_hidden, "other workspaces keep their own state");
        assert!(h.app.views[kit].navigation_hidden);
    }

    /// Slide onto the first painting of `text` and press and release `button`
    /// on it, as [`Harness::click`] does with the primary button.
    fn press(h: &mut Harness, text: &str, button: egui::PointerButton) {
        let target = h
            .painted_rects
            .iter()
            .find(|(painted, _)| painted == text)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", h.painted));
        press_at(h, target, button);
    }

    /// Press a tag tab, distinguishing its title from matching browser entries
    /// using the native tab response bounds rather than browser indentation.
    fn press_tab(h: &mut Harness, text: &str, button: egui::PointerButton) {
        let kit = h.app.model.kits[h.app.model.active].id;
        let tree = &h.app.views[kit].tag_tree;
        let tabs: Vec<_> = tree.tiles.iter().filter_map(|(id, tile)| {
            matches!(tile, egui_tiles::Tile::Pane(_))
                .then(|| h.ctx.read_response(id.egui_id(tree.id())).map(|response| response.rect)).flatten()
        }).collect();
        let target = h.painted_rects.iter()
            .find(|(painted, rect)| painted == text && tabs.iter().any(|tab| tab.contains(rect.center())))
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("no tab {text:?} is painted: {:?}", h.painted));
        press_at(h, target, button);
    }

    fn press_at(h: &mut Harness, target: egui::Pos2, button: egui::PointerButton) {
        let from = target - egui::vec2(30.0, 30.0);
        for step in 1..=3 {
            h.frame(vec![egui::Event::PointerMoved(
                from + (target - from) * step as f32 / 3.0,
            )]);
        }
        for pressed in [true, false] {
            h.frame(vec![egui::Event::PointerButton {
                pos: target,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        idle(h);
    }

    /// The kit's open tabs, sorted: they are read off the tile tree, which does
    /// not keep them in any order.
    fn open_tabs(h: &Harness) -> Vec<String> {
        let mut tabs = h.app.model.kits[h.app.model.active].open_tabs.clone();
        tabs.sort();
        tabs
    }

    /// A press inside a pane makes its tag the one the file actions act on.
    #[test]
    fn a_press_in_a_pane_focuses_its_tag() {
        let (mut h, keys) = three_tabs();
        let active = h.app.model.active;
        h.app.model.kits[active].selected_key = Some(keys[0].clone());
        press(&mut h, "runtime object type", egui::PointerButton::Primary);
        assert_eq!(
            h.app.model.kits[active].selected_key.as_ref(),
            Some(&keys[2])
        );
    }

    /// Dirty indicators must not resize tabs or shift their neighbors.
    #[test]
    fn tab_geometry_stays_fixed_when_a_document_becomes_dirty_and_clean_again() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[h.app.model.active].id;
        let ids: Vec<_> = keys.iter().map(|key| h.app.views[kit].tag_tree.tiles.iter()
            .find_map(|(id, tile)| matches!(tile, egui_tiles::Tile::Pane(open) if open == key)
                .then(|| id.egui_id(crate::app::kits::tag_tree_id(kit)))).unwrap()).collect();
        let rects = |h: &Harness| ids.iter().map(|id| h.ctx.read_response(*id).expect("tab response").rect).collect::<Vec<_>>();
        let clean = rects(&h);
        for key in &keys {
            h.app.model.kits[h.app.model.active].parsed_tags.get_mut(key).unwrap().dirty.touch();
            idle(&mut h);
            assert_eq!(rects(&h), clean, "marking a tab dirty must not move its close button or neighboring tabs");
            h.app.model.kits[h.app.model.active].parsed_tags.get_mut(key).unwrap().dirty.clear();
            idle(&mut h);
            assert_eq!(rects(&h), clean, "clearing the dirty state must not resize tabs");
        }
    }

    #[test]
    fn split_page_gaps_and_browser_edges_remain_resizable() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[0].id;
        h.app.views[kit].tag_tree = egui_tiles::Tree::new_horizontal(
            crate::app::kits::tag_tree_id(kit), keys[..2].to_vec());
        idle(&mut h);
        let page = |h: &Harness, key: &str| {
            let tree = &h.app.views[kit].tag_tree;
            tree.tiles.iter().find_map(|(id, tile)|
                matches!(tile, egui_tiles::Tile::Pane(open) if open == key)
                    .then(|| tree.tiles.rect(*id)).flatten()).unwrap()
        };
        let left = page(&h, &keys[0]);
        let right = page(&h, &keys[1]);
        assert!((right.left() - left.right() - 5.0).abs() < 0.1);
        let drag = |h: &mut Harness, from: egui::Pos2, to: egui::Pos2| {
            for _ in 0..3 { h.frame(vec![egui::Event::PointerMoved(from)]); }
            h.frame(vec![egui::Event::PointerButton {
                pos: from, button: egui::PointerButton::Primary, pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            for step in 1..=3 {
                h.frame(vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / 3.0))]);
            }
            h.frame(vec![egui::Event::PointerButton {
                pos: to, button: egui::PointerButton::Primary, pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            idle(h);
        };
        let divider = egui::pos2((left.right() + right.left()) * 0.5, left.center().y);
        drag(&mut h, divider, divider + egui::vec2(40.0, 0.0));
        assert!(page(&h, &keys[0]).width() > left.width() + 25.0);

        // The browser sits left of the pages with a 5 point gap, its edge in
        // the middle; dragging that edge moves the pages over.
        let before = page(&h, &keys[0]);
        let edge = egui::pos2(before.left() - 2.5, before.center().y);
        drag(&mut h, edge, edge + egui::vec2(40.0, 0.0));
        let after = page(&h, &keys[0]);
        assert!(after.left() > before.left() + 25.0, "the browser edge resizes alongside its scroll area");
    }

    #[test]
    fn dirty_tag_tabs_are_amber_and_inactive_neighbors_have_dividers() {
        let (mut h, keys) = three_tabs();
        h.app.model.kits[0].parsed_tags.get_mut(&keys[0]).unwrap().dirty.touch();
        let mut output = None;
        for _ in 0..2 {
            output = Some(crate::app::run_ui_test(&h.ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                focused: true,
                ..Default::default()
            }, |ui| h.app.run_frame(ui)));
        }
        let kit = h.app.model.kits[0].id;
        let tree = &h.app.views[kit].tag_tree;
        let pane = tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[0]).then_some(*id)).unwrap();
        let tab = h.ctx.read_response(pane.egui_id(tree.id())).unwrap().rect;
        let amber = crate::app::browser::modified_text();
        let shapes = output.unwrap().shapes;
        assert!(shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Circle(circle) if circle.fill == amber && tab.contains(circle.center))), "dirty tabs have an amber dot");
        assert!(shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.fill == amber.gamma_multiply(0.12) && tab.contains_rect(rect.rect))), "dirty tabs have an amber fill");
        assert!(shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::LineSegment { points, stroke } if stroke.color == grid_line()
                && (points[0].x - (tab.right() - 0.5)).abs() < 0.1
                && points[0].x == points[1].x && points[0].y > tab.top() && points[1].y < tab.bottom())),
            "neighboring inactive tabs have a visible divider");
    }

    #[test]
    fn tag_content_keeps_the_shared_bottom_gutter() {
        let (mut h, keys) = three_tabs();
        let mut output = None;
        for _ in 0..2 {
            output = Some(crate::app::run_ui_test(&h.ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                focused: true,
                ..Default::default()
            }, |ui| h.app.run_frame(ui)));
        }
        let kit = h.app.model.kits[0].id;
        let tree = &h.app.views[kit].tag_tree;
        let page = tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2]).then(|| tree.tiles.rect(*id)).flatten()).unwrap();
        let clip = output.unwrap().shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text().starts_with("OBJECT") => Some(shape.clip_rect),
            _ => None,
        }).expect("the actual field group was painted");
        let gutter = f32::from(crate::app::ui_kit::style::pane_content_margin().bottom);
        assert!((page.bottom() - clip.bottom() - gutter).abs() < 1.0,
            "scrolling content keeps the {gutter}px bottom gutter: clip={clip:?}, page={page:?}");
    }

    fn home_group(h: &Harness) -> egui_tiles::TileId {
        let kit = h.app.model.kits[h.app.model.active].id;
        let pane = h.app.kit_tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)).unwrap();
        h.app.kit_tree.tiles.parent_of(pane).unwrap()
    }
    #[test]
    fn regression_home_only_appears_in_the_primary_split() {
        let (mut h, _) = three_tabs();
        let left = h.app.model.kits[0].id;
        let right = h.app.add_kit();
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(1, 1, 4));
        fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_003.biped", fixture::new_tag("biped"));
        h.app.kit_tree = egui_tiles::Tree::new_horizontal(egui::Id::unique("home_split_regression"), vec![left, right]);
        idle(&mut h);
        let pane_id = |h: &Harness, kit| h.app.kit_tree.tiles.iter().find_map(|(id, tile)| {
            matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)
        }).unwrap();
        let left_pane = pane_id(&h, left);
        let right_pane = pane_id(&h, right);
        let left_group = h.app.kit_tree.tiles.parent_of(left_pane).unwrap();
        let right_group = h.app.kit_tree.tiles.parent_of(right_pane).unwrap();
        let left_rect = h.app.kit_tree.tiles.rect(left_group).unwrap();
        let right_rect = h.app.kit_tree.tiles.rect(right_group).unwrap();
        assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(left_group)).is_some());
        assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(right_group)).is_none(),
            "only the top-left Editing Kit split has a Home tab");
        click_point(&mut h, left_rect.min + egui::vec2(16.0, 13.0));
        idle(&mut h);
        assert!(h.painted.iter().any(|text| text == "tag_003.biped"),
            "opening Home on the left must keep the right-hand tag page visible");
        let right_tab = h.ctx.read_response(right_pane.egui_id(h.app.kit_tree.id())).unwrap().rect;
        assert!(right_tab.left() >= right_rect.left(), "the other split's kit tabs must not move into the left tab bar");
        assert_eq!(h.app.kit_tree.tiles.rect(left_group), Some(left_rect));
        assert_eq!(h.app.kit_tree.tiles.rect(right_group), Some(right_rect));
    }

    #[test]
    fn home_tab_preserves_dirty_documents_and_split_layout_and_returns_to_the_kit() {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.kits[h.app.model.active].id;
        h.app.views[kit].tag_tree = egui_tiles::Tree::new_horizontal(crate::app::kits::tag_tree_id(kit), keys.clone());
        h.app.model.kits[0].parsed_tags.get_mut(&keys[0]).unwrap().dirty.touch();
        idle(&mut h);
        let layout = |h: &Harness| h.app.views[kit].tag_tree.tiles.iter().filter_map(|(id, tile)| {
            match tile { egui_tiles::Tile::Container(container) => Some((*id, container.children_vec())), _ => None }
        }).collect::<HashMap<_, _>>();
        let before = layout(&h);
        let root = h.app.views[kit].tag_tree.root();
        let home = h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).unwrap().rect.center();
        click_point(&mut h, home);
        idle(&mut h);
        assert!(h.app.shell.home_open);
        assert!(h.painted.iter().any(|text| text.contains("Open a tags folder")), "Home draws the welcome page");
        h.app.views[kit].terminal.open = true;
        idle(&mut h);
        assert!(h.painted.iter().any(|text| text == "Terminal"), "the terminal remains visible on Home");
        h.app.views[kit].terminal.open = false;
        idle(&mut h);
        assert_eq!(h.app.model.kits.len(), 1, "Home is not an extra empty editing kit");
        assert_eq!(open_tabs(&h), keys);
        assert!(h.app.model.kits[0].parsed_tags[&keys[0]].dirty.is_set());
        press_key(&mut h, egui::Key::W, egui::Modifiers::COMMAND);
        idle(&mut h);
        assert_eq!(open_tabs(&h), keys, "Ctrl+W on Home must not close the hidden tag");
        assert!(h.app.shell.home_open);
        let tab_id = h.app.kit_tree.tiles.iter().find_map(|(id, tile)| {
            matches!(tile, egui_tiles::Tile::Pane(id) if *id == kit).then_some(*id)
        }).unwrap().egui_id(h.app.kit_tree.id());
        let tab = h.ctx.read_response(tab_id).unwrap().rect.center();
        click_point(&mut h, tab);
        idle(&mut h);
        assert!(!h.app.shell.home_open);
        assert_eq!(h.app.views[kit].tag_tree.root(), root);
        assert_eq!(layout(&h), before);
        assert_eq!(open_tabs(&h), keys);
        assert!(h.app.model.kits[0].parsed_tags[&keys[0]].dirty.is_set());
    }

    #[test]
    fn add_workspace_tab_follows_the_last_kit_and_opens_the_load_menu() {
        let mut h = Harness::new();
        memory_kit(&mut h);
        h.app.add_kit();
        memory_kit(&mut h);
        h.app.focus_kit(0);
        idle(&mut h);
        let output = crate::app::run_ui_test(&h.ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            focused: true,
            ..Default::default()
        }, |ui| h.app.run_frame(ui));
        let group = home_group(&h);
        let add = h.ctx.read_response(egui::Id::unique("workspace_add_tab").with(group)).unwrap().rect;
        let tree = &h.app.kit_tree;
        let last = match tree.tiles.get(group).unwrap() {
            egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs)) => *tabs.children.last().unwrap(),
            _ => panic!("expected tabs"),
        };
        let tab = h.ctx.read_response(last.egui_id(tree.id())).unwrap().rect;
        assert!((add.left() - tab.right()).abs() < 1.0, "Add follows the last kit, rather than the window edge");
        assert!((add.width() - 32.0).abs() < 1.0);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::LineSegment { points, stroke } if stroke.color == grid_line()
                && (points[0].x - (add.left() - 0.5)).abs() < 0.1
                && points[0].x == points[1].x && points[0].y > add.top() && points[1].y < add.bottom())),
            "the last inactive kit is separated from Add");
        click_point(&mut h, add.center());
        idle(&mut h);
        for label in ["Load Folder...", "Load Tag...", "Load Monolithic blob_index.dat...", "Recent"] {
            assert!(h.painted.iter().any(|text| text == label), "missing menu entry {label}");
        }
        assert_eq!(h.app.model.active, 0, "opening the menu alone does not activate another kit");
    }

    #[test]
    fn loading_workspace_activates_its_kit_tab_instead_of_home() {
        for with_loaded_kit in [false, true] {
            let mut h = Harness::new();
            if with_loaded_kit { memory_kit(&mut h); }
            idle(&mut h);
            let group = home_group(&h);
            h.app.apply_app_action(AppAction::ShowHome { group }, &h.ctx.clone());
            assert!(!h.app.open_kit_for(std::path::Path::new("C:/test-loading-kit")));
            idle(&mut h);
            let output = crate::app::run_ui_test(&h.ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                focused: true,
                ..Default::default()
            }, |ui| h.app.run_frame(ui));
            let home = h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).unwrap().rect;
            let kit = h.app.model.active_kit_id();
            let tree = &h.app.kit_tree;
            let pane = tree.tiles.iter().find_map(|(id, tile)|
                matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)).unwrap();
            let tab = h.ctx.read_response(pane.egui_id(tree.id())).unwrap().rect;
            let outlined = |rect: egui::Rect| output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Path(path) if path.points.len() > 10
                    && path.points.iter().all(|point| rect.contains(*point))));
            assert!(!outlined(home), "Home must not look active while a kit is loading");
            assert!(tab.width() > 0.0 && outlined(tab), "the loading workspace tab must look active");
        }
    }

    #[test]
    fn the_empty_workspace_has_only_the_icon_home_tab() {
        let mut h = Harness::new();
        idle(&mut h);
        assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).is_some());
        assert!(!h.painted.iter().any(|text| text == "New workspace"));
        assert!(h.painted.iter().any(|text| text.contains("Open a tags folder")));
        assert_eq!(h.app.model.kits.len(), 1);
    }

    /// Clicking a tab also selects its tag for file actions such as Save As.
    #[test]
    fn clicking_a_tab_focuses_its_tag() {
        let (mut h, keys) = three_tabs();
        let active = h.app.model.active;
        h.app.model.kits[active].selected_key = Some(keys[2].clone());
        press_tab(&mut h, "tag_000.biped", egui::PointerButton::Primary);
        assert_eq!(
            h.app.model.kits[active].selected_key.as_ref(),
            Some(&keys[0])
        );
    }

    /// A middle-click on a tab closes it, and only it.
    #[test]
    fn a_middle_click_closes_a_tab() {
        let (mut h, keys) = three_tabs();
        assert_eq!(open_tabs(&h), keys);
        press_tab(&mut h, "tag_000.biped", egui::PointerButton::Middle);
        assert_eq!(open_tabs(&h), keys[1..]);
        assert_eq!(h.app.model.kits[h.app.model.active].selected_key, Some(keys[2].clone()));
    }

    #[test]
    fn closing_an_active_tab_from_the_tab_bar_selects_its_neighbour() {
        for closing in 0..3 {
            let (mut h, keys) = three_tabs();
            let label = format!("tag_{closing:03}.biped");
            let active = h.app.model.active;
            h.app.kit_and_view(active).open_tag_pane(&keys[closing]);
            idle(&mut h);
            press_tab(&mut h, &label, egui::PointerButton::Middle);
            let expected = if closing == 0 { 1 } else { closing - 1 };
            let kit = &h.app.model.kits[h.app.model.active];
            assert!(!kit.open_tabs.contains(&keys[closing]), "tab {closing} did not close: {:?}", kit.open_tabs);
            assert_eq!(kit.selected_key, Some(keys[expected].clone()), "after closing tab {closing}; remaining {:?}", kit.open_tabs);
            assert_eq!(kit.current_pane, Some(keys[expected].clone()));
        }
    }

    #[test]
    fn folder_browser_footer_and_tab_menu_follow_its_current_folder() {
        let mut h = Harness::new();
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 1));
        h.app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: PathBuf::new(),
                label: "Tags".into(),
                open_in_new_tab: true,
            },
            h.ctx.clone(),
        );
        idle(&mut h);
        let kit = h.app.model.active_kit_id();
        let key = h.app.model.kits[0].current_pane.clone().unwrap();
        let selected = crate::app::browser::folder_pane_key(Path::new("folder_00"));
        h.app.views[kit]
            .browser
            .folder_browsers
            .get_mut(&key)
            .unwrap()
            .selection
            .keys
            .insert(selected);
        idle(&mut h);
        let footers: Vec<_> = h
            .painted_rects
            .iter()
            .filter(|(text, _)| text == "2 items · 1 folder selected")
            .collect();
        assert_eq!(
            footers.len(),
            1,
            "the count appears only inside this browser"
        );
        assert!(
            footers[0].1.bottom() < h.screen.y - 20.0,
            "footer remains above global status"
        );
        let about_at = egui::pos2(footers[0].1.left() - 20.0, footers[0].1.center().y);
        press_at(&mut h, about_at, egui::PointerButton::Primary);
        idle(&mut h);
        let help = h
            .app
            .dialogs
            .get::<crate::app::help::HelpWindow>()
            .expect("footer About opens Help");
        assert_eq!(
            help.doc_section.as_deref(),
            Some(crate::app::help::FOLDER_BROWSER_HELP_SECTION)
        );
        h.app.dialogs.close::<crate::app::help::HelpWindow>();
        h.app.views[kit]
            .browser
            .folder_browsers
            .get_mut(&key)
            .unwrap()
            .filter = "folder_00".into();
        h.app.views[kit]
            .browser
            .folder_browsers
            .get_mut(&key)
            .unwrap()
            .search_scope
            .folders = true;
        // The search answers from a worker.
        for _ in 0..400 {
            idle(&mut h);
            if !h.app.views[kit].browser.folder_browsers[&key].filter_cache.is_searching() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        idle(&mut h);
        assert!(
            h.painted
                .iter()
                .any(|text| text.starts_with("2 results · ")),
            "a search counts its results: {:?}",
            h.painted
        );
        let pane = h.app.views[kit]
            .browser
            .folder_browsers
            .get_mut(&key)
            .unwrap();
        navigate_folder_browser(pane, PathBuf::from("folder_01/sub_00"), "sub_00".into());
        h.app.views[kit].navigation_hidden = true;
        idle(&mut h);
        press_tab(&mut h, "sub_00", egui::PointerButton::Secondary);
        for label in [
            "Reveal in Browser",
            crate::app::browser::actions::folder_opener_label(),
            "Close All",
            "Close All Other Tabs",
        ] {
            assert!(
                h.painted.iter().any(|text| text == label),
                "missing tab action {label}: {:?}",
                h.painted
            );
        }
        h.click("Reveal in Browser", 0);
        assert!(!h.app.views[kit].navigation_hidden);
        idle(&mut h);
        assert_eq!(h.app.views[kit].browser.mode, BrowserMode::Folders);
        assert!(h.painted.iter().any(|text| text == "folder_01"));
    }

    #[test]
    fn tab_menu_closes_only_the_clicked_split_in_its_workspace() {
        for action in ["Close Tab", "Close All", "Close All Other Tabs"] {
            let (mut h, keys) = three_tabs();
            let kit = h.app.model.active_kit_id();
            let mut tiles = egui_tiles::Tiles::default();
            let panes: Vec<_> = keys
                .iter()
                .map(|key| tiles.insert_pane(key.clone()))
                .collect();
            let left = tiles.insert_tab_tile(panes[..2].to_vec());
            let right = tiles.insert_tab_tile(vec![panes[2]]);
            let root = tiles.insert_horizontal_tile(vec![left, right]);
            h.app.views[kit].tag_tree =
                egui_tiles::Tree::new(egui::Id::unique(("group-close", action)), root, tiles);
            let other = h.app.add_kit();
            h.app.kit_and_view(1).open_tag_pane(&keys[0]);
            h.app.focus_kit(0);
            h.app.kit_and_view(0).focus_pane(keys[0].clone());
            idle(&mut h);
            press_tab(&mut h, "tag_000.biped", egui::PointerButton::Secondary);
            for label in ["Close Tab", "Close All", "Close All Other Tabs"] {
                assert!(h.painted.iter().any(|text| text == label));
            }
            h.click(action, 0);
            idle(&mut h);
            let open = &h.app.model.kits[0].open_tabs;
            assert!(open.contains(&keys[2]), "{action} closed the other split");
            assert_eq!(open.contains(&keys[0]), action == "Close All Other Tabs");
            assert_eq!(open.contains(&keys[1]), action == "Close Tab");
            assert_eq!(h.app.model.kits[1].id, other);
            assert!(
                h.app.model.kits[1].open_tabs.contains(&keys[0]),
                "{action} touched another workspace"
            );
        }
    }

    /// The tab menu's "Close all but this" keeps the tab it was opened on.
    #[test]
    fn close_all_but_this_keeps_that_tab() {
        let (mut h, keys) = three_tabs();
        press_tab(&mut h, "tag_001.biped", egui::PointerButton::Secondary);
        h.click("Close All Other Tabs", 0);
        idle(&mut h);
        assert_eq!(open_tabs(&h), [keys[1].clone()]);
    }

    /// Closing the current tab moves the browser to the tab shown in its
    /// place, opening the folder that holds it, as an editor's explorer
    /// follows the active file.
    #[test]
    fn closing_the_current_tab_reveals_the_next_one_in_the_browser() {
        let mut h = Harness::new();
        h.app.model.prefs.reveal_active_tab_in_browser = true;
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 1));
        let first = fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
        idle(&mut h);
        fixture::open_document(&mut h.app, "folder_01\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
        idle(&mut h);
        // The tree's `sub_00` rows, not the breadcrumb's, which sits in the
        // tag pane to the right of the tree.
        let tree_subfolders = |h: &Harness| {
            let tree_left = h
                .painted_rects
                .iter()
                .filter(|(text, _)| text == "folder_00")
                .map(|(_, rect)| rect.left())
                .fold(f32::INFINITY, f32::min);
            h.painted_rects
                .iter()
                .filter(|(text, rect)| text == "sub_00" && rect.left() < tree_left + 100.0)
                .count()
        };
        assert_eq!(tree_subfolders(&h), 2, "each folder opened as its tab became current");
        h.click("folder_00", 0);
        idle(&mut h);
        assert_eq!(tree_subfolders(&h), 1, "folder_00 collapsed by hand");
        press_key(&mut h, egui::Key::W, CTRL);
        idle(&mut h);
        let active = h.app.model.active;
        assert_eq!(h.app.model.kits[active].selected_key, Some(first));
        assert_eq!(tree_subfolders(&h), 2, "the browser did not open folder_00 to the tab now in front");
    }

    #[test]
    fn switching_and_closing_tabs_preserve_browser_place_unless_explicitly_revealed() {
        let mut h = Harness::new();
        fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 2));
        assert!(!h.app.model.prefs.reveal_active_tab_in_browser);
        let first = fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
        let second = fixture::open_document(&mut h.app, "folder_01\\sub_00\\tag_001.biped", fixture::new_tag("biped"));
        idle(&mut h);
        let count = |h: &Harness| h.painted_rects.iter().filter(|(text, rect)| text == "sub_00" && rect.left() < 300.0).count();
        assert_eq!(count(&h), 0, "opening tabs must not expand their browser folders");
        h.app.reveal_in_browser(&second);
        idle(&mut h);
        assert_eq!(count(&h), 1);
        press_tab(&mut h, "tag_000.biped", egui::PointerButton::Primary);
        assert_eq!(count(&h), 1, "switching to the first tag must not expand its folder");
        press_key(&mut h, egui::Key::W, CTRL);
        idle(&mut h);
        assert_eq!(count(&h), 1, "closing the tab must preserve browser expansion");
        assert!(h.app.browser.reveal_target.is_none());
        h.app.reveal_in_browser(&first);
        idle(&mut h);
        assert_eq!(count(&h), 2, "explicit reveal still opens the requested folder");
    }

    /// Click the warning badge a tag on another layout carries on its header
    /// icon: its "!" is the only one painted, and the header holds no notice
    /// text, which would push the keyword bar along.
    fn click_layout_badge(h: &mut Harness) {
        let marks = h.painted.iter().filter(|text| *text == "!").count();
        assert_eq!(marks, 1, "the layout badge isn't painted once: {:?}", h.painted);
        assert!(!h.painted.iter().any(|text| text.contains(" layout: ")), "{:?}", h.painted);
        h.click("!", 0);
        idle(h);
    }

    /// A tag saved with an older layout carries a badge on its header icon,
    /// and the badge opens a window listing what changed. The shipped Reach
    /// `sound_mix` predates its "default transmission settings".
    #[test]
    fn an_older_layout_is_noted_in_the_header_and_explained_on_click() {
        let path = crate::core::test_kits::hrek_tags().join("sound/sound_mix.sound_mix");
        if !path.is_file() {
            eprintln!("skipping: {} not present", path.display());
            return;
        }
        let mut h = Harness::new();
        let display = "sound\\sound_mix.sound_mix";
        let entry = TagEntry {
            key: fixture::entry_key(display),
            display_path: display.to_owned(),
            group_tag: u32::from_be_bytes(*b"snmx"),
            group_name: Some("sound_mix".to_owned()),
            location: TagEntryLocation::LooseFile(display.into()),
        };
        fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
        fixture::open_document(&mut h.app, display, blam_tags::TagFile::read(&path).unwrap());
        idle(&mut h);
        assert!(!h.painted.iter().any(|text| text.contains("default transmission settings")));
        click_layout_badge(&mut h);
        assert!(
            h.painted.iter().any(|text| text.contains("+ default transmission settings")),
            "the window doesn't list the added struct: {:?}",
            h.painted
        );
        // Drawn as the editor draws it, at its defaults: the struct's own
        // fields, sliders among them.
        assert!(
            h.painted.iter().any(|text| text == "cutoff frequency"),
            "the added struct isn't drawn as the editor draws it: {:?}",
            h.painted
        );
    }

    /// The badge moves nothing in the header: the keyword bar sits where it
    /// does for the same tag on the current layout.
    #[test]
    fn the_layout_badge_leaves_the_header_where_it_was() {
        let path = crate::core::test_kits::hrek_tags().join("sound/sound_mix.sound_mix");
        if !path.is_file() {
            eprintln!("skipping: {} not present", path.display());
            return;
        }
        let keywords_at = |tag: blam_tags::TagFile| {
            let mut h = Harness::new();
            let display = "sound\\sound_mix.sound_mix";
            let entry = TagEntry {
                key: fixture::entry_key(display),
                display_path: display.to_owned(),
                group_tag: u32::from_be_bytes(*b"snmx"),
                group_name: Some("sound_mix".to_owned()),
                location: TagEntryLocation::LooseFile(display.into()),
            };
            fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
            fixture::open_document(&mut h.app, display, tag);
            idle(&mut h);
            let badged = h.painted.iter().any(|text| text == "!");
            let at = h
                .painted_rects
                .iter()
                .find(|(text, _)| text == "Keywords:")
                .map(|(_, rect)| rect.min)
                .expect("the keyword bar is painted");
            (badged, at)
        };
        let (current_badged, current) = keywords_at(fixture::new_tag_for("haloreach_mcc", "sound_mix"));
        let (shipped_badged, shipped) = keywords_at(blam_tags::TagFile::read(&path).unwrap());
        assert!(!current_badged && shipped_badged, "only the shipped tag carries the badge");
        assert_eq!(current, shipped, "the badge moved the keyword bar");
    }

    /// A field only the tag has is drawn in the window with the tag's own
    /// value. Reach's object struct dropped "hud text message index", which
    /// shipped crates still carry.
    #[test]
    fn a_field_the_definitions_dropped_is_drawn_with_the_tags_value() {
        let display = "objects\\cex\\cex_ff_halo\\crates\\cov_man_cannon\\ff_man_cannon_forge_heavy.crate";
        let path = crate::core::test_kits::hrek_tags().join(tag_path::to_relative(display));
        if !path.is_file() {
            eprintln!("skipping: {} not present", path.display());
            return;
        }
        let tag = blam_tags::TagFile::read(&path).unwrap();
        let value = tag
            .root()
            .field_path("object/hud text message index")
            .and_then(|field| field.value())
            .map(|value| format!("{value:?}"))
            .expect("the crate carries its hud text message index");
        let mut h = Harness::new();
        let entry = TagEntry {
            key: fixture::entry_key(display),
            display_path: display.to_owned(),
            group_tag: u32::from_be_bytes(*b"bloc"),
            group_name: Some("crate".to_owned()),
            location: TagEntryLocation::LooseFile(display.into()),
        };
        fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
        fixture::open_document(&mut h.app, display, tag);
        idle(&mut h);
        // The tag's own editor may draw the field too; the window adds one.
        let labels = |h: &Harness| h.painted.iter().filter(|text| *text == "hud text message index").count();
        let before = labels(&h);
        click_layout_badge(&mut h);
        assert!(
            h.painted.iter().any(|text| text.starts_with("− hud text message index")),
            "{:?}",
            h.painted
        );
        assert_eq!(
            labels(&h),
            before + 1,
            "the dropped field ({value}) isn't drawn as the editor draws it: {:?}",
            h.painted
        );
    }

    /// Two panes showing the same tag keep their own keyword drafts. The draft
    /// used to be one field on the app, shared by every pane in every kit.
    /// Typed into the first pane's box as a user would, the text shows there
    /// and only there.
    #[test]
    fn each_pane_keeps_its_own_keyword_draft() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut app = Baboon::for_test();
        let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<(String, egui::Rect)> {
            let mut panes = Vec::new();
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput { events, ..Default::default() },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        for pane in ["pane a", "pane b"] {
                            ui.push_id(pane, |ui| {
                                let egui = ui.ctx().clone();
                                let top = ui.cursor().top();
                                let pane_id = ui.scope_id();
                                draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane_id);
                                panes.push((pane.to_owned(), top..=ui.cursor().top()));
                            });
                        }
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == "rocket" => {
                        let rect = text.visual_bounding_rect();
                        panes
                            .iter()
                            .find(|(_, span)| span.contains(&rect.center().y))
                            .map(|(pane, _)| (pane.clone(), rect))
                    }
                    _ => None,
                })
                .collect()
        };

        frame(&mut app, Vec::new());
        // Tab reaches the first pane's field, the first thing that takes the keyboard.
        frame(&mut app, vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(&mut app, vec![egui::Event::Text("rocket".to_owned())]);
        let painted = frame(&mut app, Vec::new());
        let panes: Vec<&str> = painted.iter().map(|(pane, _)| pane.as_str()).collect();
        assert_eq!(panes, ["pane a"], "the typed draft shows in the pane it was typed into only");
    }

    /// A pane narrower than its header's breakpoint draws the keyword bar in
    /// another spot. The draft and the keyboard stay with it: ids taken from
    /// the bar's own scope changed with the spot, so the box came up empty.
    #[test]
    fn the_keyword_draft_survives_the_bar_moving_to_its_other_spot() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut app = Baboon::for_test();
        let pane = egui::Id::unique("keyword bar pane");
        let frame = |app: &mut Baboon, inline: bool, events: Vec<egui::Event>| -> Vec<String> {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput { events, ..Default::default() },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let egui = ui.ctx().clone();
                        if inline {
                            ui.horizontal(|ui| {
                                ui.label("title");
                                draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                            });
                        } else {
                            draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                        }
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect()
        };

        frame(&mut app, true, Vec::new());
        frame(&mut app, true, vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(&mut app, true, vec![egui::Event::Text("rocket".to_owned())]);
        assert!(frame(&mut app, true, Vec::new()).iter().any(|text| text == "rocket"));
        let focused = ctx.memory(|memory| memory.focused());
        assert!(focused.is_some(), "the field has the keyboard before the move");

        let painted = frame(&mut app, false, Vec::new());
        assert!(painted.iter().any(|text| text == "rocket"), "the draft after the move: {painted:?}");
        assert_eq!(ctx.memory(|memory| memory.focused()), focused, "the field kept the keyboard");
    }

    /// Tab into an empty keyword field lists every keyword, but the next Tab
    /// still leaves the field: nothing is typed, so there is nothing to fill in.
    #[test]
    fn tab_leaves_an_empty_keyword_field_even_while_it_lists_keywords() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut app = Baboon::for_test();
        app.model.kits[0].keywords.add("file:a", "brute");
        let pane = egui::Id::unique("keyword bar tab pane");
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<String> {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput { events, ..Default::default() },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let egui = ui.ctx().clone();
                        draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect()
        };

        frame(&mut app, Vec::new());
        frame(&mut app, vec![tab.clone()]);
        let field = ctx.memory(|memory| memory.focused());
        assert!(field.is_some(), "the first Tab reaches the field");
        let painted = frame(&mut app, Vec::new());
        assert!(painted.iter().any(|text| text == "brute"), "the list is up, so the check below means something: {painted:?}");
        frame(&mut app, vec![tab]);
        frame(&mut app, Vec::new());
        assert_ne!(ctx.memory(|memory| memory.focused()), field, "the second Tab was swallowed");
    }

    /// Typing in the keyword field lists the keywords already in use that
    /// match, so a tag gets "brute" rather than a new spelling; Down and
    /// Enter add the highlighted one rather than what was typed.
    #[test]
    fn the_keyword_field_suggests_keywords_already_in_use() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut app = Baboon::for_test();
        for (key, keyword) in [
            ("file:a", "brute"),
            ("file:b", "brute"),
            ("file:c", "brutes"),
            ("file:d", "wip"),
        ] {
            app.model.kits[0].keywords.add(key, keyword);
        }
        let key = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<String> {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let egui = ui.ctx().clone();
                        draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", egui::Id::unique("keyword pane"));
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect()
        };

        let painted = frame(&mut app, Vec::new());
        assert!(!painted.iter().any(|text| text == "brutes"), "listed before typing: {painted:?}");
        // Tab gives the field the keyboard, then "bru" is typed.
        frame(&mut app, vec![key(egui::Key::Tab)]);
        frame(&mut app, vec![egui::Event::Text("bru".to_owned())]);
        let painted = frame(&mut app, Vec::new());
        for listed in ["brute", "2", "brutes"] {
            assert!(painted.iter().any(|text| text == listed), "{listed}: {painted:?}");
        }
        assert!(!painted.iter().any(|text| text == "wip"), "{painted:?}");

        frame(&mut app, vec![key(egui::Key::ArrowDown)]);
        frame(&mut app, vec![key(egui::Key::Enter)]);
        app.apply_commands(&ctx);
        assert_eq!(app.model.kits[0].keywords.keywords("file:crate.model"), ["brute"]);
    }

    /// The highlighted suggestion is a keyword, not a row: after arrowing to
    /// one and typing on, Enter adds what was typed rather than whichever
    /// keyword the new list happens to put in the old row.
    #[test]
    fn typing_after_a_highlight_does_not_move_it_onto_another_keyword() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut app = Baboon::for_test();
        app.model.kits[0].keywords.add("file:a", "apple");
        app.model.kits[0].keywords.add("file:b", "banana");
        let pane = egui::Id::unique("keyword highlight pane");
        let key = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |app: &mut Baboon, events: Vec<egui::Event>| {
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let egui = ui.ctx().clone();
                        draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                    });
                },
            );
        };

        frame(&mut app, Vec::new());
        frame(&mut app, vec![key(egui::Key::Tab)]);
        // "a" lists apple (starts with it) above banana (contains it).
        frame(&mut app, vec![egui::Event::Text("a".to_owned())]);
        frame(&mut app, Vec::new());
        frame(&mut app, vec![key(egui::Key::ArrowDown)]);
        // "an" lists only banana, in the row apple was highlighted in.
        frame(&mut app, vec![egui::Event::Text("n".to_owned())]);
        frame(&mut app, Vec::new());
        frame(&mut app, vec![key(egui::Key::Enter)]);
        app.apply_commands(&ctx);
        assert_eq!(app.model.kits[0].keywords.keywords("file:crate.model"), ["an"]);
    }

    /// Keyword pills that do not fit in a narrow search box still filter, so a
    /// chip counts them; they used to vanish without a trace.
    #[test]
    fn pills_that_do_not_fit_the_search_box_are_counted() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut value = String::new();
        let mut pills: Vec<String> =
            ["alpha", "bravo", "charlie", "delta", "echo"].map(str::to_owned).to_vec();
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(236.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.set_width(220.0);
                    browser_search_field_with_keywords(
                        ui, "pill overflow", &mut value, &mut pills, "Search", None, false,
                    );
                });
            },
        );
        let painted: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        let drawn = pills.iter().filter(|pill| painted.contains(pill)).count();
        assert!(drawn < pills.len(), "every pill fit, so the check below means nothing: {painted:?}");
        let chip = format!("+{}", pills.len() - drawn);
        assert!(painted.contains(&chip), "no {chip} chip for the hidden pills: {painted:?}");
    }

    /// An open tag that nobody touches does not keep the window drawing. The
    /// pane and the tile tree send a command every frame; applying one that
    /// changed nothing used to ask for the next frame, which sent them again,
    /// keeping a core busy for as long as any tag was open.
    #[test]
    fn an_open_tag_left_alone_lets_the_window_sleep() {
        let kit = LooseKit::new("idle-repaint", "haloce_mcc");
        kit.write_classic_ce("weapons\\rifle", "weapon");
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, "weapons\\rifle.weapon");
        assert!(
            app.views[app.model.kits[0].id].tag_tree.tiles.iter().any(
                |(_, tile)| matches!(tile, egui_tiles::Tile::Pane(pane) if *pane == key)
            ),
            "the tag is laid out as a pane, so its frames send the commands"
        );

        let idle = repaint_delay_after(&mut app, Baboon::run_frame, |_| {});
        assert!(
            idle > Duration::from_millis(100),
            "an idle open tag repaints every {idle:?}"
        );

        // The same measurement sees a frame that did change something.
        let changed = repaint_delay_after(&mut app, Baboon::run_frame, |app| {
            app.commands.send(crate::app::context::Command::Status("Changed".to_owned()));
        });
        assert_eq!(changed, Duration::ZERO, "a change applied after drawing is drawn");
    }

    #[test]
    fn ce_collision_material_type_dropdown_stays_open() {
        let kit = LooseKit::new("ce-collision-material-menu", "haloce_mcc");
        let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
        let source = kit.source();
        let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
        crate::core::document::apply::apply_block_ops(&mut tag, vec![BlockOp {
            path: "materials".to_owned(), kind: BlockOpKind::Add,
        }], &mut Default::default());
        assert_eq!(tag.root().field("materials").unwrap().as_block().unwrap().len(), 1);
        tag.write(&path).unwrap();
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
        settle(&mut h, 8);
        for _ in 0..15 {
            if h.painted.iter().any(|text| text == "material type") { break; }
            h.frame(vec![pointer_at(PANE_POINT), wheel(-200.0)]);
            settle(&mut h, 3);
        }
        settle(&mut h, 40); // Let wheel inertia finish before targeting a field.
        assert!(h.painted.iter().any(|text| text == "material type"), "material field not visible: {:?}", h.painted);
        let option = h.painted_rects.iter().rfind(|(text, _)| text.contains("dirt"))
            .expect("default material type is displayed").1.center();
        assert!(option.y > 200.0 && option.y < SCREEN.y - 50.0, "the material dropdown is in view: {option:?}");
        click_point(&mut h, option);
        for _ in 0..12 { h.frame(Vec::new()); }
        assert!(h.painted.iter().any(|text| text == "Search…"),
            "the material dropdown must remain open after its search gains focus: {:?}", h.painted);
        assert!(!h.app.model.kits[h.app.model.active].parsed_tags[&key].dirty.is_set(),
            "opening the dropdown does not modify the tag");
        h.frame(vec![egui::Event::Text("metal".to_owned())]);
        settle(&mut h, 4);
        assert!(h.painted.iter().any(|text| text == "metal (thin)"), "search filters the material options");
        click(&mut h, "metal (thin)", 0);
        settle(&mut h, 4);
        let tag = &h.app.model.kits[h.app.model.active].parsed_tags[&key].tag;
        assert_eq!(
            tag.root().descend("materials[0]").unwrap().read_enum_option("material type").as_deref(),
            Some("metal (thin)")
        );
    }

    #[test]
    fn block_entry_dropdown_focuses_search_in_full_editor() {
        let kit = LooseKit::new("block-search-focus", "haloce_mcc");
        let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
        let source = kit.source();
        let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
        for name in ["Alpha", "Bravo"] {
            crate::core::document::apply::add_block_element(&mut tag, "materials").unwrap();
            let index = if name == "Alpha" { 0 } else { 1 };
            crate::core::document::apply::apply_field_edit(&mut tag,
                &format!("materials[{index}]/name"), name).unwrap();
        }
        tag.write(&path).unwrap();
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
        settle(&mut h, 12);
        let jump = h.ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique((
            "block_index_jump_test", key.as_str(), "indirect damage material",
        )))).unwrap();
        click_point(&mut h, jump.center());
        settle(&mut h, 30);
        let selector = h.painted_rects.iter().find(|(text, _)| text.contains("0.") && text.contains("Alpha"))
            .expect("the materials selector is visible").1.center();
        click_point(&mut h, selector);
        settle(&mut h, 8);
        assert!(h.painted.iter().any(|text| text == "Search Entries"));
        h.frame(vec![egui::Event::Text("Bravo".to_owned())]);
        settle(&mut h, 3);
        assert!(h.painted.iter().any(|text| text == "Bravo"),
            "the popup filters immediately: {:?}", h.painted);
    }

    #[test]
    fn block_index_jump_scrolls_to_already_selected_and_other_entries() {
        for index in [0, 1] {
            let kit = LooseKit::new("block-index-jump", "haloce_mcc");
            let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
            let source = kit.source();
            let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
            for _ in 0..2 {
                crate::core::document::apply::add_block_element(&mut tag, "materials").unwrap();
            }
            for (path, value) in [
                ("materials[0]/name", "Alpha"), ("materials[1]/name", "Bravo"),
                ("indirect damage material", if index == 0 { "0" } else { "1" }),
            ] {
                crate::core::document::apply::apply_field_edit(&mut tag, path, value).unwrap();
            }
            tag.write(&path).unwrap();
            let mut h = Harness::new();
            kit.install(&mut h.app);
            let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
            settle(&mut h, 12);
            let jump = h.ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique((
                "block_index_jump_test", key.as_str(), "indirect damage material",
            )))).expect("the index reference's Jump To button is visible");
            click_point(&mut h, jump.center());
            settle(&mut h, 30);
            let expected = if index == 0 { "Alpha" } else { "Bravo" };
            assert!(h.painted_rects.iter().any(|(text, rect)| text == expected
                && rect.top() > 150.0 && rect.bottom() < SCREEN.y - 40.0),
                "Jump To must show material {index} without opening its dropdown: {:?}", h.painted);
        }
    }

    /// A block index's dropdown opens on a click, lists the target block's
    /// elements, and picking one writes its index into the tag: a field of
    /// the tag itself (a Halo CE collision model's `indirect damage
    /// material`), and one inside a block element behind a `filt` field (a
    /// Halo 3 scenario's effect scenery `type`).
    #[test]
    fn a_block_index_dropdown_picks_another_element() {
        for nested in [false, true] {
            block_index_pick(nested);
        }
    }

    /// [`a_block_index_dropdown_picks_another_element`]'s case.
    fn block_index_pick(nested: bool) {
        let (game, rel, group, field) = if nested {
            ("halo3_mcc", "levels/docks", "scenario", "effect scenery[0]/type")
        } else {
            ("haloce_mcc", "objects/collision", "model_collision_geometry", "indirect damage material")
        };
        let kit = LooseKit::new("block-index-pick", game);
        let (block, names) = if nested {
            ("effect scenery palette", "effect scenery palette[{}]/name")
        } else {
            ("materials", "materials[{}]/name")
        };
        let edit = |tag: &mut blam_tags::TagFile| {
            for _ in 0..2 {
                crate::core::document::apply::add_block_element(tag, block).unwrap();
            }
            if nested {
                crate::core::document::apply::add_block_element(tag, "effect scenery").unwrap();
            }
            // Halo 3's palette names a tag.
            let named = |name: &str| if nested { format!("objects\\{name}.effect_scenery") } else { name.to_owned() };
            for (path, value) in [
                (names.replace("{}", "0"), named("Alpha")),
                (names.replace("{}", "1"), named("Bravo")),
                (field.to_owned(), "1".to_owned()),
            ] {
                crate::core::document::apply::apply_field_edit(tag, &path, &value)
                    .unwrap_or_else(|error| panic!("{path}: {error}"));
            }
        };
        if nested {
            kit.write_mcc(rel, group, edit);
        } else {
            let path = kit.write_classic_ce(rel, group);
            let source = kit.source();
            let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
            edit(&mut tag);
            tag.write(&path).unwrap();
        }
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, &format!("{rel}.{group}"));
        settle(&mut h, 12);
        let value = |h: &Harness| {
            let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
            doc.tag.root().field_path(field).and_then(|field| field.value()).map(|value| format!("{value:?}"))
        };
        let before = value(&h);
        // The field's row: its label, and the dropdown showing Bravo beside it.
        let label = field.rsplit('/').next().unwrap();
        let mut button = None;
        for _ in 0..200 {
            let row = h.painted_rects.iter().find(|(text, rect)| text == label && rect.top() > 200.0 && rect.bottom() < SCREEN.y - 80.0);
            button = row.and_then(|(_, row)| {
                h.painted_rects
                    .iter()
                    .find(|(text, rect)| text.contains("Bravo") && (rect.center().y - row.center().y).abs() < 6.0)
                    .map(|(_, rect)| *rect)
            });
            if button.is_some() {
                break;
            }
            h.frame(vec![pointer_at(PANE_POINT), wheel(-200.0)]);
            settle(&mut h, 2);
        }
        button.unwrap_or_else(|| panic!("nested {nested}: the dropdown shows Bravo: {:?}", h.painted));
        // Where it comes to rest once the scroll has eased out.
        settle(&mut h, 60);
        let row = h.painted_rects.iter().find(|(text, _)| text == label).map(|(_, rect)| *rect).unwrap();
        let button = h
            .painted_rects
            .iter()
            .find(|(text, rect)| text.contains("Bravo") && (rect.center().y - row.center().y).abs() < 6.0)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("nested {nested}: the dropdown shows Bravo at rest: {:?}", h.painted));
        assert_eq!(before.as_deref(), Some("ShortBlockIndex(1)"));
        click_point(&mut h, button.center());
        // Held open as the pointer moves down over it.
        for step in 1..=6 {
            h.frame(vec![pointer_at(button.center() + egui::vec2(0.0, 6.0 * step as f32))]);
        }
        let search = h
            .painted_rects
            .iter()
            .find(|(text, _)| text == "Search Entries")
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("nested {nested}: the dropdown opened: {:?}", h.painted));
        let row = h
            .painted_rects
            .iter()
            .filter(|(text, rect)| text.contains("Alpha") && rect.top() > search.bottom())
            .map(|(_, rect)| *rect)
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap_or_else(|| panic!("nested {nested}: the dropdown lists Alpha: {:?}", h.painted));
        click_point(&mut h, row.center());
        settle(&mut h, 4);
        assert_eq!(value(&h).as_deref(), Some("ShortBlockIndex(0)"), "nested {nested}: picking Alpha writes its index");
    }

    /// Rows out of view are not built, and what shows is what drawing every
    /// row shows, scrolled anywhere. Painted text alone can't tell: egui
    /// skips painting text out of view by itself, so rows built are counted.
    #[test]
    fn rows_out_of_view_are_skipped_and_nothing_in_view_changes() {
        use crate::app::editor::{FIELD_ROWS_BUILT, ROW_CULLING_OFF};
        let kit = LooseKit::new("row-culling", "haloce_mcc");
        kit.write_classic_ce("weapons\\b", "weapon");
        let run = |culling: bool| {
            ROW_CULLING_OFF.with(|off| off.set(!culling));
            let mut h = Harness::new();
            kit.install(&mut h.app);
            kit.open(&mut h.app, "weapons\\b.weapon");
            settle(&mut h, 8);
            let mut views = Vec::new();
            let mut built = Vec::new();
            for _ in 0..6 {
                FIELD_ROWS_BUILT.with(|rows| rows.set(0));
                h.frame(vec![pointer_at(PANE_POINT), wheel(-600.0)]);
                settle(&mut h, 2);
                FIELD_ROWS_BUILT.with(|rows| rows.set(0));
                h.frame(Vec::new());
                built.push(FIELD_ROWS_BUILT.with(std::cell::Cell::get));
                // What the field area shows: below the pane's tabs and header,
                // above its bottom edge. Rows scrolled above or below it are
                // laid out without culling but clipped, so not seen.
                let mut shown: Vec<String> = h
                    .painted_rects
                    .iter()
                    .filter(|(_, rect)| rect.top() > 200.0 && rect.bottom() < SCREEN.y * 0.8)
                    .map(|(text, rect)| format!("{text}@{:.0},{:.0}", rect.left(), rect.top()))
                    .collect();
                shown.sort();
                views.push(shown);
            }
            ROW_CULLING_OFF.with(|off| off.set(false));
            (views, built)
        };
        let (culled, culled_built) = run(true);
        let (all, all_built) = run(false);
        assert_eq!(culled, all, "the same rows show at every scroll position");
        for (culled, all) in culled_built.iter().zip(&all_built) {
            assert!(culled * 2 < *all, "built {culled} rows of {all}");
        }
    }

    /// A pasted reference is written `path.extension`, and in a Halo CE kit
    /// `.shader` is `shdr`: the paste must not take another game's `shader`.
    #[test]
    fn a_pasted_reference_takes_its_group_from_the_kits_game() {
        let kit = LooseKit::new("tsv-reference", "haloce_mcc");
        kit.write_classic_ce("weapons\\b", "weapon");
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "weapons\\b.weapon");
        settle(&mut h, 2);
        let active = h.app.model.active;
        let block = "item/object/attachments";
        crate::core::document::apply::add_block_element(
            &mut h.app.model.kits[active]
                .parsed_tags
                .get_mut(&key)
                .unwrap()
                .tag,
            block,
        )
        .unwrap();
        h.app.dialogs.open(TsvPasteState {
            kit: h.app.model.kits[active].id,
            tag_key: key.clone(),
            block_path: block.to_owned(),
            block_label: "attachments".to_owned(),
            element_count: 1,
            text: "type\neffects\\glow.shader\n".to_owned(),
            status: None,
            opened_at: None,
        });
        h.app.apply_tsv_paste();
        let doc = &h.app.model.kits[active].parsed_tags[&key];
        let value = doc
            .tag
            .root()
            .field_path(&format!("{block}[0]/type"))
            .and_then(|field| field.value());
        let Some(TagFieldData::TagReference(reference)) = value else {
            panic!("no reference at {block}[0]/type: {value:?}");
        };
        assert_eq!(
            reference.group_tag_and_name,
            Some((u32::from_be_bytes(*b"shdr"), r"effects\glow".to_owned()))
        );
    }

    /// A Halo CE kit with two weapons open, "b" the tab shown, settled.
    struct TypedEdit {
        h: Harness,
        kit: LooseKit,
        key: String,
    }

    /// Where a field row's text box sits: right of its label.
    fn field_box(h: &Harness, label: &str) -> egui::Pos2 {
        let rect = h
            .painted_rects
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("{label:?} is not painted"));
        egui::pos2(rect.left() + 310.0, rect.center().y)
    }

    fn painted_at(h: &Harness, label: &str) -> egui::Pos2 {
        h.painted_rects
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("{label:?} is not painted"))
    }

    /// Slide onto `target` over three frames, then press and release there.
    fn click_point(h: &mut Harness, target: egui::Pos2) {
        let from = target - egui::vec2(30.0, 30.0);
        for step in 1..=3 {
            h.frame(vec![egui::Event::PointerMoved(from + (target - from) * step as f32 / 3.0)]);
        }
        for pressed in [true, false] {
            h.frame(vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }

    fn press_key(h: &mut Harness, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            h.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    }

    fn settle(h: &mut Harness, frames: usize) {
        for _ in 0..frames {
            h.frame(Vec::new());
        }
    }

    const CTRL: egui::Modifiers = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };

    /// A Halo 3 string list opens on its Strings tab; typing `&a_b` and
    /// taking the completion writes the glyph into the tag through the pane,
    /// and one undo takes it back out.
    #[test]
    fn a_string_list_edit_reaches_the_tag_and_undoes() {
        use blam_tags::string_list::{StringEntry, StringListEdit, apply_string_list_edits, read_string_list};
        let kit = LooseKit::new("string_list_edit", "halo3_mcc");
        kit.write_mcc("ui\\strings", "multilingual_unicode_string_list", |tag| {
            let mut texts = vec![None; 12];
            texts[0] = Some("Press".to_owned());
            let entry = StringEntry { id: Some("press".to_owned()), texts };
            apply_string_list_edits(tag, None, &[StringListEdit::Insert { at: 0, entries: vec![entry] }]).unwrap();
        });
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "ui\\strings.multilingual_unicode_string_list");
        settle(&mut h, 8);
        let english = |h: &Harness| {
            let doc = h.app.model.kits[0].parsed_tags.get(&key).expect("open");
            read_string_list(&doc.tag).unwrap().entries[0].texts[0].clone()
        };
        let cell = h
            .painted_rects
            .iter()
            .find(|(text, _)| text == "Press")
            .map(|(_, rect)| rect.right_center() + egui::vec2(20.0, 0.0))
            .unwrap_or_else(|| panic!("the Strings tab shows the text: {:?}", h.painted));
        click_point(&mut h, cell);
        settle(&mut h, 1);
        press_key(&mut h, egui::Key::End, egui::Modifiers::NONE);
        h.frame(vec![egui::Event::Text(" &a_b".to_owned())]);
        settle(&mut h, 2);
        assert!(h.painted.iter().any(|text| text == "&a_button"), "the completion list: {:?}", h.painted);
        press_key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(english(&h).as_deref(), Some("Press"), "taking a name commits nothing");
        press_key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
        settle(&mut h, 2);
        assert_eq!(english(&h).as_deref(), Some("Press \u{E100}"));
        assert!(h.app.model.kits[0].parsed_tags.get(&key).unwrap().dirty.is_set());
        press_key(&mut h, egui::Key::Z, CTRL);
        settle(&mut h, 2);
        assert_eq!(english(&h).as_deref(), Some("Press"));
    }
    const RADIUS: &str = "item/object/bounding radius#2";

    impl TypedEdit {
        /// Type `5` into "bounding radius" and leave the box focused.
        fn new(name: &str) -> Self {
            let kit = LooseKit::new(name, "haloce_mcc");
            kit.write_classic_ce("weapons\\a", "weapon");
            kit.write_classic_ce("weapons\\b", "weapon");
            let mut h = Harness::new();
            kit.install(&mut h.app);
            kit.open(&mut h.app, "weapons\\a.weapon");
            let key = kit.open(&mut h.app, "weapons\\b.weapon");
            settle(&mut h, 8);
            let at = field_box(&h, "bounding radius");
            click_point(&mut h, at);
            settle(&mut h, 1);
            h.frame(vec![egui::Event::Text("5".to_owned())]);
            settle(&mut h, 1);
            let edit = Self { h, kit, key };
            assert_eq!(edit.radius(), Some(0.0), "typing alone commits nothing");
            edit
        }

        fn doc(&self) -> Option<&crate::core::document::TagDocument> {
            self.h.app.model.kits[0].parsed_tags.get(&self.key)
        }

        fn radius(&self) -> Option<f32> {
            real_of(&self.doc()?.tag, RADIUS)
        }

        fn dirty(&self) -> bool {
            self.doc().is_some_and(|doc| doc.dirty.is_set())
        }

        /// The radius the file on disk holds.
        fn saved_radius(&self) -> Option<f32> {
            let bytes = std::fs::read(self.kit.root.join("weapons/b.weapon")).unwrap();
            let tag = crate::core::source::read_tag_from_bytes(
                &bytes,
                GameId::from_id("haloce_mcc"),
                Some(&locate_definitions_root()),
                group_tag("haloce_mcc", "weapon"),
            )
            .unwrap();
            real_of(&tag, RADIUS)
        }
    }

    /// Ctrl+S while still typing saves what was typed. The shortcut used to
    /// give up the field's focus only after the panes had drawn, and the save
    /// ran before the next draw, so the file got the old value and the edit
    /// landed a frame later, leaving the tag modified.
    #[test]
    fn ctrl_s_while_typing_saves_the_typed_value() {
        let mut edit = TypedEdit::new("edit-ctrl-s");
        press_key(&mut edit.h, egui::Key::S, CTRL);
        settle(&mut edit.h, 4);
        assert_eq!(edit.saved_radius(), Some(5.0), "the file holds the typed value");
        assert!(!edit.dirty(), "and the tag is saved");
    }

    /// Ctrl+W while still typing asks to save the typed value rather than
    /// closing the tab and dropping it.
    #[test]
    fn ctrl_w_while_typing_asks_to_save_the_typed_value() {
        let mut edit = TypedEdit::new("edit-ctrl-w");
        press_key(&mut edit.h, egui::Key::W, CTRL);
        settle(&mut edit.h, 4);
        assert!(edit.h.app.dialogs.get::<SaveChangesPrompt>().is_some(), "the close asks first");
        assert_eq!(edit.radius(), Some(5.0));
        assert!(edit.dirty());
    }

    /// Collapsing the section of a field being typed into commits it. The
    /// box stops being drawn on that click, so it never saw itself lose focus,
    /// and kept the typed text to itself while the tag stayed unchanged.
    #[test]
    fn collapsing_the_section_of_a_typed_field_commits_it() {
        let mut edit = TypedEdit::new("edit-collapse");
        edit.h.toggle("OBJECT_BLOCK_STRUCT");
        settle(&mut edit.h, 3);
        assert!(!edit.h.painted.iter().any(|text| text == "bounding radius"), "the section is collapsed");
        assert_eq!(edit.radius(), Some(5.0));
        assert!(edit.dirty());
    }

    /// The same for switching the pane to its Model Preview sub-tab.
    #[test]
    fn switching_sub_tab_commits_a_typed_field() {
        let mut edit = TypedEdit::new("edit-sub-tab");
        let tab = painted_at(&edit.h, "Model Preview");
        click_point(&mut edit.h, tab);
        settle(&mut edit.h, 3);
        assert_eq!(edit.radius(), Some(5.0));
        assert!(edit.dirty());
    }

    /// Closing the window while it is minimized asks about a field still
    /// being typed in. eframe runs no UI pass for a minimized window, so the
    /// field never committed, the tags looked saved, and the app quit.
    #[test]
    fn closing_while_minimized_asks_about_a_typed_field() {
        let mut edit = TypedEdit::new("edit-minimized");
        let mut commands = Vec::new();
        for (frame, close) in [true, false, false].into_iter().enumerate() {
            let mut input = screen(Vec::new(), 500.0 + frame as f64 / 60.0);
            let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            viewport.minimized = Some(true);
            if close {
                viewport.events.push(egui::ViewportEvent::Close);
            }
            let app = &mut edit.h.app;
            let output = edit.h.ctx.run_logic(&input, |ctx| app.run_logic(ctx));
            if let Some(sent) = output.viewport_commands.get(&egui::ViewportId::ROOT) {
                commands.extend(sent.iter().cloned());
            }
        }
        assert!(!commands.contains(&egui::ViewportCommand::Close), "the app quit: {commands:?}");
        assert!(edit.h.app.dialogs.get::<SaveChangesPrompt>().is_some(), "it asks first");
        assert_eq!(edit.radius(), Some(5.0));
    }

    /// Escape in a field puts the tag's value back and commits nothing.
    #[test]
    fn escape_restores_the_original_value() {
        let mut edit = TypedEdit::new("edit-escape");
        press_key(&mut edit.h, egui::Key::Escape, egui::Modifiers::NONE);
        settle(&mut edit.h, 3);
        assert_eq!(edit.radius(), Some(0.0));
        assert!(!edit.dirty());
        let row = painted_at(&edit.h, "bounding radius");
        assert!(
            !edit.h.painted_rects.iter().any(|(text, rect)| text == "05" && (rect.center().y - row.y).abs() < 6.0),
            "the box shows the tag's value again"
        );
        // Enter still commits.
        let at = field_box(&edit.h, "bounding radius");
        click_point(&mut edit.h, at);
        edit.h.frame(vec![egui::Event::Text("7".to_owned())]);
        press_key(&mut edit.h, egui::Key::Enter, egui::Modifiers::NONE);
        settle(&mut edit.h, 3);
        assert_eq!(edit.radius(), Some(7.0), "the box held 0 again, so it reads 07");
    }

    /// An undo shows through a multi-part row after its edit committed. The
    /// row's boxes kept the typed text (`05`, shown back as `5`), so the undo
    /// was hidden and clicking in and out of the box applied it again.
    #[test]
    fn an_undo_shows_through_a_committed_component_row() {
        let mut edit = TypedEdit::new("edit-components");
        press_key(&mut edit.h, egui::Key::Escape, egui::Modifiers::NONE);
        settle(&mut edit.h, 2);
        // The first component's box, just right of where a one-box row's
        // box starts.
        let x_box = field_box(&edit.h, "bounding offset") + egui::vec2(10.0, 0.0);
        click_point(&mut edit.h, x_box);
        edit.h.frame(vec![egui::Event::Text("5".to_owned())]);
        press_key(&mut edit.h, egui::Key::Enter, egui::Modifiers::NONE);
        settle(&mut edit.h, 2);
        let offset = |edit: &TypedEdit| {
            edit.doc().and_then(|doc| doc.tag.root().field_path("item/object/bounding offset#2")?.value()).map(|value| format!("{value:?}"))
        };
        let edited = offset(&edit);
        assert!(edit.dirty(), "the component edit committed: {edited:?}");
        press_key(&mut edit.h, egui::Key::Z, CTRL);
        settle(&mut edit.h, 2);
        let undone = offset(&edit);
        assert_ne!(undone, edited, "the undo reverted it");
        // In and out of the box without typing re-applies nothing.
        click_point(&mut edit.h, x_box);
        click_point(&mut edit.h, egui::pos2(1400.0, 900.0));
        settle(&mut edit.h, 2);
        assert_eq!(offset(&edit), undone, "the undo stays undone");
    }

    impl Harness {
        /// Paint the last frame, the 3D viewport included, through egui's own
        /// GL painter into an offscreen framebuffer, and save it as a PNG.
        /// Needs [`Harness::recording`]. Nothing is shown, so this works with
        /// no screen: what a screenshot of the window would be, without one.
        #[cfg(any(target_os = "macos", windows))]
        pub(super) fn shoot(&self, path: &std::path::Path) {
            use eframe::glow::{self, HasContext as _};
            let recording = self.recording.as_ref().expect("a recording harness");
            let pixels_per_point = recording.pixels_per_point;
            let width = (self.screen.x * pixels_per_point).round() as u32;
            let height = (self.screen.y * pixels_per_point).round() as u32;
            let gl = std::sync::Arc::new(crate::app::model_preview::headless_gl());
            let mut painter =
                eframe::egui_glow::Painter::new(std::sync::Arc::clone(&gl), "", None, false)
                    .expect("egui's GL painter");
            for (id, delta) in &recording.textures {
                painter.set_texture(*id, delta);
            }
            let primitives = self.ctx.tessellate(recording.shapes.clone(), pixels_per_point);
            let mut pixels = vec![0_u8; width as usize * height as usize * 4];
            let (gl_width, gl_height) = (
                i32::try_from(width).expect("the shot's width fits GL"),
                i32::try_from(height).expect("the shot's height fits GL"),
            );
            // SAFETY: `headless_gl()` made its context current on this thread
            // and `painter` draws through that same context, so every call
            // below goes to a live context on the thread that owns it. The
            // objects made here are used only inside this block and deleted
            // before it ends; `pixels` holds exactly width × height RGBA bytes,
            // the size `read_pixels` writes.
            unsafe {
                let color = gl.create_renderbuffer().unwrap();
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, gl_width, gl_height);
                let depth = gl.create_renderbuffer().unwrap();
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
                gl.renderbuffer_storage(
                    glow::RENDERBUFFER,
                    glow::DEPTH24_STENCIL8,
                    gl_width,
                    gl_height,
                );
                let framebuffer = gl.create_framebuffer().unwrap();
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(color),
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(depth),
                );
                assert_eq!(
                    gl.check_framebuffer_status(glow::FRAMEBUFFER),
                    glow::FRAMEBUFFER_COMPLETE
                );
                gl.viewport(0, 0, gl_width, gl_height);
                let background = self.ctx.global_style().visuals.panel_fill;
                let [r, g, b, _] = egui::Rgba::from(background).to_array();
                gl.disable(glow::SCISSOR_TEST);
                gl.clear_color(r, g, b, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
                painter.paint_primitives([width, height], pixels_per_point, &primitives);
                // The viewport's own passes may leave another framebuffer
                // bound; read the one painted into.
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.read_pixels(
                    0,
                    0,
                    gl_width,
                    gl_height,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut pixels)),
                );
                // One shot after another on the same context would otherwise
                // leak a framebuffer and two renderbuffers each time.
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.delete_framebuffer(framebuffer);
                gl.delete_renderbuffer(color);
                gl.delete_renderbuffer(depth);
            }
            painter.destroy();
            let row = width as usize * 4;
            let upright: Vec<u8> = pixels
                .chunks_exact(row)
                .rev()
                .flatten()
                .copied()
                .enumerate()
                // Opaque: the window has no see-through parts.
                .map(|(index, byte)| if index % 4 == 3 { 255 } else { byte })
                .collect();
            let image = image::RgbaImage::from_raw(width, height, upright).unwrap();
            if let Some(folder) = path.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            image.save(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
    }

    /// Opens a kit's `subtree` as the active kit, from the kit at `root`.
    fn install_kit_subtree(
        h: &mut Harness,
        root: &std::path::Path,
        game: GameId,
        subtree: &str,
    ) -> Vec<TagEntry> {
        let names = TagNameIndex::load_game(&locate_definitions_root(), game).expect("group names");
        // The kit's own separators, as a folder load names its tags.
        let subtree = subtree.replace('/', std::path::MAIN_SEPARATOR_STR);
        let entries = crate::core::source::scan_folder_subtree_entries(
            root,
            std::path::Path::new(&subtree),
            &names,
        )
        .expect("scan the kit");
        h.app.install_loaded_source(LoadedSourceData {
            label: format!("{game:?}"),
            source: TagSource::LooseFolder {
                root: root.to_owned(),
                game: Some(game),
                definitions_root: locate_definitions_root(),
            },
            names,
            game: Some(game),
            entries: entries.clone().into(),
            tree: crate::core::source::build_folder_directory_tree(root).unwrap(),
            group_tree: crate::core::source::build_group_tree(&entries),
            all_entries: entries.clone(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: true,
            chosen_kit_layout: None,
        });
        entries
    }

    /// The entry of `entries` whose path ends `rel` (with its extension),
    /// either separator and any letter case on either side, as the shot
    /// variables are typed by hand.
    fn entry_ending_with<'a>(entries: &'a [TagEntry], rel: &str) -> &'a TagEntry {
        let wanted = rel.replace('/', "\\").to_ascii_lowercase();
        entries
            .iter()
            .find(|entry| entry.display_path.replace('/', "\\").to_ascii_lowercase().ends_with(&wanted))
            .unwrap_or_else(|| panic!("{rel} is not in the kit: {:?}", entries.first().map(|entry| &entry.display_path)))
    }

    /// Opens the tag of `entries` whose path ends `rel` (with its
    /// extension), and runs frames until its model preview has loaded and
    /// settled.
    fn open_model_page(h: &mut Harness, entries: &[TagEntry], rel: &str) -> String {
        let key = entry_ending_with(entries, rel).key.clone();
        h.app.select_entry(key.clone(), &h.ctx.clone());
        let started = Instant::now();
        loop {
            h.frame(Vec::new());
            // The page opens on its fields; the preview is its other tab.
            if h.painted.iter().any(|text| text == "Model Preview")
                && !h.painted.iter().any(|text| text.trim() == "Refresh Model")
            {
                h.click("Model Preview", 0);
            }
            let id = h.app.model.kits[h.app.model.active].id;
            let loaded = h.app.views[id]
                .caches
                .model_previews
                .get(&key)
                .is_some_and(|state| {
                    state.loaded_key.as_ref() == Some(&key) && !state.needs_preview_load(&key)
                });
            if loaded && h.painted.iter().any(|text| text.trim() == "Refresh Model") {
                break;
            }
            assert!(started.elapsed().as_secs() < 120, "{rel} never loaded: {:?}", h.painted);
            std::thread::sleep(Duration::from_millis(10));
        }
        // Textures and the layout settle over a few more.
        for _ in 0..60 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        key
    }

    /// Screenshots of the whole app with Reach's banshee imposter open, on
    /// its own and beside its model, as PNGs in `BABOON_APP_SHOTS`, with
    /// `BLAM_TEST_HREK` naming the kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_banshee_imposter() {
        let (Some(dir), Ok(root)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_HREK"),
        ) else {
            return;
        };
        // The kit's own separators, as a folder load would name its tags.
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let mut h = Harness::recording();
        h.frame(Vec::new());
        let entries = install_kit_subtree(
            &mut h,
            &root,
            GameId::HaloReach,
            "objects/vehicles/covenant/banshee",
        );
        let base = "objects/vehicles/covenant/banshee/banshee";
        open_model_page(&mut h, &entries, &format!("{base}.imposter_model"));
        h.shoot(&dir.join("app_banshee_imposter.png"));
        let key = open_model_page(&mut h, &entries, &format!("{base}.model"));
        h.shoot(&dir.join("app_banshee_model.png"));
        let id = h.app.model.kits[h.app.model.active].id;
        if let Some(state) = h.app.views[id].caches.model_previews.get_mut(&key) {
            state.show_imposter = true;
        }
        for _ in 0..10 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join("app_banshee_model_with_imposter.png"));
    }

    /// A shader page in its Simplified and Classic views, as
    /// `shader_simplified.png` and `shader_classic.png` in `BABOON_APP_SHOTS`.
    /// `BLAM_TEST_H2EK` names the kit's tags (any game's, with
    /// `BABOON_SHOT_GAME`), and `BABOON_SHOT_TAG` the shader.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_a_shader_page() {
        let (Some(dir), Ok(root), Ok(tag)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
            std::env::var("BABOON_SHOT_TAG"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let game = std::env::var("BABOON_SHOT_GAME")
            .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
        let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        let mut h = Harness::recording();
        h.app.model.prefs.follow_system_theme = false;
        h.app.model.prefs.dark_mode = std::env::var_os("BABOON_SHOT_DARK").is_some();
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, game, &subtree);
        let key = entry_ending_with(&entries, &tag).key.clone();
        h.app.select_entry(key, &h.ctx.clone());
        frames_until(&mut h, "the shader page", |h| h.painted.iter().any(|text| text == "Classic"));
        settle(&mut h, 30);
        // BABOON_SHOT_SCROLL scrolls the page down by that many points first.
        let scroll = std::env::var("BABOON_SHOT_SCROLL").ok().map(|points| points.parse::<f32>().unwrap());
        let scroll_down = |h: &mut Harness| {
            if let Some(points) = scroll {
                h.frame(vec![pointer_at(egui::pos2(1000.0, 700.0))]);
                h.frame(vec![egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -points),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }]);
                settle(h, 30);
            }
        };
        scroll_down(&mut h);
        h.shoot(&dir.join("shader_simplified.png"));
        h.click("Classic", 0);
        settle(&mut h, 30);
        h.shoot(&dir.join("shader_classic.png"));
    }

    /// The Help window on each of its tabs, as PNGs in `BABOON_APP_SHOTS`.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes pictures; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_help_window() {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for (tab, name) in [
            (HelpPanelTab::About, "about"),
            (HelpPanelTab::Doc, "doc"),
            (HelpPanelTab::Tutorials, "tutorials"),
            (HelpPanelTab::ScriptDoc, "script_doc"),
            (HelpPanelTab::TagCompat, "tag_compat"),
            (HelpPanelTab::MapNames, "map_names"),
        ] {
            let mut h = Harness::recording();
            h.frame(Vec::new());
            h.app.dialogs.open(HelpWindow::new(&h.app.help, tab));
            for _ in 0..6 {
                h.frame(Vec::new());
            }
            h.shoot(&dir.join(format!("help_{name}.png")));
        }
    }

    /// The Compare Tags window over a real weapon and an edited copy: changed
    /// values, an added entry, a removed one and a move. With
    /// `BABOON_APP_SHOTS` naming a folder for the pictures and
    /// `BLAM_TEST_H3EK` the kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes pictures; run with BABOON_APP_SHOTS and BLAM_TEST_H3EK"]
    fn app_shots_of_the_compare_view() {
        let (Some(dir), Ok(root)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H3EK"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        // The block list, each edit's status and the diff as text, for
        // working out why a shot looks wrong; quiet unless asked for.
        let verbose = std::env::var_os("BABOON_SHOT_VERBOSE").is_some();
        let mut h = Harness::recording();
        h.frame(Vec::new());
        let folder = "objects/weapons/rifle/assault_rifle";
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
        let mut path = root.clone();
        for part in folder.split('/') {
            path.push(part);
        }
        path.push("assault_rifle.weapon");
        let bytes = std::fs::read(&path).expect("read the weapon");
        let shipped = TagFile::read_from_bytes(&bytes).expect("parse the weapon");
        let mut edited = TagFile::read_from_bytes(&bytes).expect("parse the weapon");
        let mut dirty = Dirty::default();
        for (field, value) in [
            ("magazines[0]/rounds loaded maximum", "36"),
            ("magazines[0]/rounds total initial", "200"),
            ("magazines[0]/flags", "3"),
            ("barrels[0]/shots per fire", "2"),
            ("barrels[0]/error angle", "1.5"),
        ] {
            let applied = crate::core::document::apply::apply_pending_edits(
                &mut edited,
                vec![PendingFieldEdit {
                    path: field.to_owned(),
                    input: value.to_owned(),
                }],
                &mut dirty,
                Some(GameId::Halo3),
            );
            if verbose {
                eprintln!("{field}: {:?}", applied.status);
            }
        }
        fn blocks(st: blam_tags::TagStruct<'_>, path: &str, out: &mut Vec<(String, usize)>) {
            for field in st.fields_all() {
                let here = crate::core::document::value::append_field_path(path, field.name());
                if let Some(block) = field.as_block() {
                    out.push((here, block.len()));
                } else if let Some(inner) = field.as_struct() {
                    blocks(inner, &here, out);
                }
            }
        }
        let mut found = Vec::new();
        blocks(edited.root(), "", &mut found);
        if verbose {
            eprintln!("{found:?}");
        }
        let path_of = |name: &str| {
            found
                .iter()
                .find(|(path, len)| path.rsplit('/').next() == Some(name) && *len > 1)
                .map(|(path, _)| path.clone())
        };
        let mut ops = vec![BlockOp {
            path: "barrels".to_owned(),
            kind: BlockOpKind::Duplicate(0),
        }];
        if let Some(path) = path_of("attachments") {
            ops.push(BlockOp {
                path,
                kind: BlockOpKind::Delete(0),
            });
        }
        if let Some(path) = path_of("first person") {
            ops.push(BlockOp {
                path,
                kind: BlockOpKind::Reorder { order: vec![1, 0] },
            });
        }
        for op in ops {
            let status = crate::core::document::apply::apply_block_ops(&mut edited, vec![op], &mut dirty);
            if verbose {
                eprintln!("{status:?}");
            }
        }
        let results =
            crate::app::compare::tag_compare::comparison_results_with_missing(
                Some(&shipped),
                Some(&edited),
                &h.app.model.kits[h.app.model.active].names,
            );
        if verbose {
            eprintln!("{}", results.tree.copy_text("Before", "After"));
        }
        let kit = h.app.model.kits[h.app.model.active].id;
        let key = entries
            .iter()
            .find(|entry| entry.display_path.ends_with("assault_rifle.weapon"))
            .map(|entry| entry.key.clone())
            .unwrap_or_default();
        h.app.dialogs.open(TagDiffState {
            kit,
            a_key: key,
            source: TagCompareSource::File,
            b_kit: None,
            b_key: None,
            b_path: None,
            comparison_kit_root: None,
            git_history: Default::default(),
            error: None,
            view: Default::default(),
            results: Some(results.clone()),
            git_pending: None,
        });
        for _ in 0..6 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join("app_compare_collapsed.png"));
        if let Some(state) = h.app.dialogs.get_mut::<TagDiffState>() {
            state.view.expand_all(&results.tree.collapsible_entries());
        }
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join("app_compare_expanded.png"));
        crate::app::ui_kit::style::with_built_in(crate::app::ui_kit::themes::BuiltIn::Dark, || {
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.shoot(&dir.join("app_compare_expanded_dark.png"));
        });
        // Only the added barrel open: its own blocks, named after barrels.
        if let Some(state) = h.app.dialogs.get_mut::<TagDiffState>() {
            state.view.clear();
            use crate::app::compare::DiffNode;
            let barrel = results.tree.nodes.iter().find_map(|node| match node {
                DiffNode::Group(group) if group.label == "barrels" => group.children.iter().find_map(|child| match child {
                    DiffNode::Entry(entry) => Some(entry.id),
                    _ => None,
                }),
                _ => None,
            });
            if let Some(barrel) = barrel {
                state.view.toggle(barrel, false);
            }
        }
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        // Scrolled to the barrel, which opens below the window's edge.
        let over_list = egui::pos2(330.0, 600.0);
        h.frame(vec![egui::Event::PointerMoved(over_list)]);
        for _ in 0..12 {
            h.frame(vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -150.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            }]);
        }
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join("app_compare_nested_blocks.png"));
    }

    /// A real model's preview notes every tag file its jobs read, its
    /// shaders and bitmaps among them: what a save or the folder watch checks
    /// to reload it. Reads the kit only. With `BLAM_TEST_H3EK` naming the
    /// kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn model_preview_reads_note_a_real_models_shaders_and_bitmaps() {
        let Ok(root) = std::env::var("BLAM_TEST_H3EK") else {
            eprintln!("skipping: BLAM_TEST_H3EK is not set");
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let mut h = Harness::recording();
        h.frame(Vec::new());
        let folder = "objects/characters/ambient_life/butterfly_b";
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
        let key = open_model_page(&mut h, &entries, &format!("{folder}/butterfly_b.render_model"));
        let id = h.app.model.kits[h.app.model.active].id;
        let read = |h: &Harness, extension: &str| {
            h.app.views[id].caches.model_previews[&key].reads.contains_extension(extension)
        };
        let started = Instant::now();
        while !(read(&h, "shader") && read(&h, "bitmap")) {
            assert!(started.elapsed() < WORKER_WAIT, "the preview never read its shaders and bitmaps");
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(read(&h, "render_model"));
    }

    /// With View > Show Unsaved Edits on, a real preview draws its shader's
    /// unsaved edits: an edit made in memory loads the model again, reading
    /// the shader from the document; closing the shader without saving loads
    /// it from the file again. Nothing is written to the kit. With
    /// `BLAM_TEST_H3EK` naming the kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_real_preview_draws_and_drops_a_shaders_unsaved_edits() {
        use crate::core::source::reads::{ReadAs, file_key};
        let Ok(root) = std::env::var("BLAM_TEST_H3EK") else {
            eprintln!("skipping: BLAM_TEST_H3EK is not set");
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let mut h = Harness::recording();
        h.frame(Vec::new());
        h.app.model.prefs.model_preview_unsaved_edits = true;
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, "objects/characters/ambient_life");
        let key = open_model_page(&mut h, &entries, "butterfly_b/butterfly_b.render_model");
        let id = h.app.model.kits[h.app.model.active].id;
        let wait = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < WORKER_WAIT, "timed out waiting for {what}");
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut h, "the shader to be read", &|h| {
            h.app.views[id].caches.model_previews[&key].reads.contains_extension("shader")
        });
        let shader_file = h.app.views[id].caches.model_previews[&key]
            .reads
            .keys()
            .into_iter()
            .find(|file| file.ends_with(".shader"))
            .unwrap();
        let shader = entries
            .iter()
            .find(|entry| matches!(&entry.location, TagEntryLocation::LooseFile(path) if file_key(path) == shader_file))
            .expect("the shader is in the kit")
            .key
            .clone();
        let shader_path = std::path::PathBuf::from(&shader_file);
        let active = h.app.model.active;
        // Beside the preview, as when tuning a shader while watching it.
        h.app.kit_and_view(active).open_tag_pane_beside(&shader);
        h.app.load_tag_in(active, shader.clone(), &h.ctx.clone(), false);
        wait(&mut h, "the shader to open", &|h| h.app.model.kits[active].parsed_tags.contains_key(&shader));

        h.app.model.kits[active].parsed_tags.get_mut(&shader).unwrap().dirty.touch();
        let stamp = h.app.model.kits[active].parsed_tags[&shader].content_stamp();
        wait(&mut h, "the preview to draw the edits", &|h| {
            let state = &h.app.views[id].caches.model_previews[&key];
            state.reads.read_as(&shader_path) == Some(ReadAs::Edits(stamp)) && !state.needs_preview_load(&key)
        });

        // Closed without saving.
        h.app.kit_and_view(active).drop_document(&shader);
        wait(&mut h, "the preview to draw the file again", &|h| {
            let state = &h.app.views[id].caches.model_previews[&key];
            matches!(state.reads.read_as(&shader_path), Some(ReadAs::Disk(_))) && !state.needs_preview_load(&key)
        });
    }

    /// Refresh Bitmap reads the tag from disk again: a bitmap reimported
    /// outside Baboon shows its new image without closing the tab. It is
    /// greyed out while the tag has unsaved edits, which a reload would
    /// drop. With `BLAM_TEST_H2EK` naming the kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn refresh_bitmap_shows_the_bitmap_changed_on_disk() {
        let Ok(kit) = std::env::var("BLAM_TEST_H2EK") else {
            eprintln!("skipping: BLAM_TEST_H2EK is not set");
            return;
        };
        let kit = std::path::PathBuf::from(kit.replace('/', std::path::MAIN_SEPARATOR_STR));
        let root = std::env::temp_dir().join(format!(
            "baboon-refresh-bitmap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let folder = root.join("ui").join("refresh");
        std::fs::create_dir_all(&folder).unwrap();
        let tag = folder.join("picture.bitmap");
        let blip = kit.join("ui").join("hud").join("bitmaps").join("hud_sensor_blip.bitmap");
        let null = kit.join("ui").join("global_bitmaps").join("null.bitmap");
        std::fs::copy(&blip, &tag).unwrap();

        let mut h = Harness::recording();
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, "ui/refresh");
        let key = entries[0].key.clone();
        h.app.select_entry(key.clone(), &h.ctx.clone());
        let id = h.app.model.kits[h.app.model.active].id;
        let decoded = |h: &Harness| {
            h.app.views[id].caches.bitmap_previews.get(&key).and_then(|preview| {
                preview.decoded.as_ref().and_then(|data| data.as_ref().ok()).map(|data| {
                    (data.width, data.height, data.rgba.clone())
                })
            })
        };
        let settle = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = Instant::now();
            while !done(h) {
                h.frame(Vec::new());
                if h.painted.iter().any(|text| text == "Bitmap Preview")
                    && !h.painted.iter().any(|text| text.trim() == "Refresh Bitmap")
                {
                    h.click("Bitmap Preview", 0);
                }
                assert!(started.elapsed().as_secs() < 60, "{what}: {:?}", h.painted);
                std::thread::sleep(Duration::from_millis(10));
            }
            h.idle(5);
        };
        settle(&mut h, "the first decode", &|h| {
            decoded(h).is_some() && h.painted.iter().any(|text| text.trim() == "Refresh Bitmap")
        });
        let before = decoded(&h).unwrap();
        // BABOON_APP_SHOTS saves the header with Refresh Bitmap.
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            h.shoot(&std::path::PathBuf::from(dir).join("refresh_bitmap.png"));
        }

        // Reimported outside Baboon: the tab still shows the old image.
        std::fs::copy(&null, &tag).unwrap();
        h.idle(5);
        assert_eq!(decoded(&h).unwrap(), before, "nothing reads the disk on its own");

        h.click("Refresh Bitmap", 0);
        settle(&mut h, "the refreshed decode", &|h| {
            decoded(h).is_some_and(|now| now != before)
        });
        assert_eq!(h.app.model.status, "Bitmap refreshed from disk");

        // Unsaved edits grey it out rather than drop them.
        h.app.model.kits[h.app.model.active]
            .parsed_tags
            .get_mut(&key)
            .unwrap()
            .dirty
            .touch();
        h.idle(3);
        assert_eq!(
            h.app.views[id].caches.bitmap_previews[&key].refresh,
            Some(false),
            "greyed out with unsaved edits",
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Halo 2's brute biped, Game Shaders on and a clip playing, switched to
    /// its lowest level of detail: only the viewport changes. The sidebar's
    /// cards and the player stay as they were, frame by frame, while the
    /// model loads and while its materials, collision and physics, weapons
    /// and clip follow. With `BLAM_TEST_H2EK` naming the kit's tags.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_level_of_detail_switch_keeps_the_page_steady() {
        let Ok(root) = std::env::var("BLAM_TEST_H2EK") else {
            eprintln!("skipping: BLAM_TEST_H2EK is not set");
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let mut h = Harness::recording();
        // Tall enough for every card it watches, the Materials card's header
        // among them.
        h.screen = egui::vec2(SCREEN.x, SCREEN.y + 200.0);
        h.frame(Vec::new());
        let entries =
            install_kit_subtree(&mut h, &root, GameId::Halo2, "objects/characters/brute");
        let key = open_model_page(&mut h, &entries, "objects/characters/brute/brute.biped");
        let id = h.app.model.kits[h.app.model.active].id;
        let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
        state.set_shading(crate::app::model_preview::ModelShading::GameShaders);
        let started = Instant::now();
        let watch = [
            "Permutations", "Weapons", "Effects", "Object Functions", "Primary", "body",
            "Animation Player", "combat:rifle:idle", "physics",
        ];
        let shown = |h: &Harness| -> Vec<&str> {
            watch
                .iter()
                .copied()
                .filter(|label| h.painted.iter().any(|text| text.contains(label)))
                .collect()
        };
        // Settled: Game Shaders' cards drawn and the clip playing.
        let mut picked = false;
        loop {
            h.frame(Vec::new());
            let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
            if !picked
                && !state.needs_preview_load(&key)
                && let Some(Ok(data)) = &state.data
                && let Some(animations) = &data.animations
            {
                state.animation.selected =
                    animations.iter().position(|entry| entry.name.contains("rifle:idle"));
                picked = true;
            }
            let now = shown(&h);
            if now.contains(&"Object Functions") && now.contains(&"combat:rifle:idle") {
                break;
            }
            assert!(started.elapsed().as_secs() < 120, "never settled: {now:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        h.idle(30);
        let before = shown(&h);
        assert!(!before.contains(&"physics"), "the physics overlay is no region: {before:?}");
        h.app.views[id].caches.model_previews.get_mut(&key).unwrap().detail_level = Some(0);
        let started = Instant::now();
        let mut frame = 0;
        loop {
            h.frame(Vec::new());
            assert_eq!(shown(&h), before, "frame {frame} of the switch");
            let state = &h.app.views[id].caches.model_previews[&key];
            if !state.needs_preview_load(&key) && state.settling.is_none() {
                break;
            }
            assert!(started.elapsed().as_secs() < 120, "the switch never settled");
            frame += 1;
            std::thread::sleep(Duration::from_millis(5));
        }
        // The page drawn live again is the page it held.
        h.idle(30);
        assert_eq!(shown(&h), before, "after the switch");
        let state = &h.app.views[id].caches.model_previews[&key];
        assert_eq!(state.loaded_detail_level, Some(0));
        assert!(frame > 0, "the switch loaded nothing");
    }

    /// A screenshot of Halo 2's brute on its Model Preview tab in light
    /// mode, as `model_light.png` in `BABOON_APP_SHOTS`, with
    /// `BLAM_TEST_H2EK` naming the kit's tags. With `BABOON_SHOT_CLICK` as
    /// `x,y`, it then clicks there (the Other menu, say) and saves
    /// `model_light_clicked.png`.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_model_preview() {
        let (Some(dir), Ok(root)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let tag = std::env::var("BABOON_SHOT_TAG")
            .unwrap_or_else(|_| "objects/characters/brute/brute.model".to_owned());
        let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        // BABOON_SHOT_GAME names the kit's game ("halo3_mcc"; Halo 2 by
        // default), and BABOON_SHOT_DARK shoots the dark theme instead.
        let game = std::env::var("BABOON_SHOT_GAME")
            .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
        let dark = std::env::var_os("BABOON_SHOT_DARK").is_some();
        let theme = if dark { "dark" } else { "light" };
        let mut h = Harness::recording();
        h.app.model.prefs.follow_system_theme = false;
        h.app.model.prefs.dark_mode = dark;
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, game, &subtree);
        let key = open_model_page(&mut h, &entries, &tag);
        // BABOON_SHOT_SHADERS turns Game Shaders on, for the Effects and
        // Object Functions cards; BABOON_SHOT_WEAPON holds a weapon tag;
        // BABOON_SHOT_OVERLAYS shows collision and physics ("physics" for
        // physics alone); BABOON_SHOT_LOD picks a level of detail, lowest
        // first (Halo CE and Halo 2).
        let shaders = std::env::var_os("BABOON_SHOT_SHADERS").is_some();
        let weapon = std::env::var("BABOON_SHOT_WEAPON").ok();
        let overlays = std::env::var("BABOON_SHOT_OVERLAYS").ok();
        let physics_only = overlays.as_deref() == Some("physics");
        let overlays = overlays.is_some();
        let lod = std::env::var("BABOON_SHOT_LOD").ok().map(|level| level.parse::<usize>().unwrap());
        if shaders || weapon.is_some() || overlays || lod.is_some() {
            let id = h.app.model.kits[h.app.model.active].id;
            let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
            if shaders {
                state.set_shading(crate::app::model_preview::ModelShading::GameShaders);
            }
            if weapon.is_some() {
                state.weapon = weapon;
            }
            if overlays {
                state.show_collision = !physics_only;
                state.show_physics = true;
            }
            if lod.is_some() {
                state.detail_level = lod;
            }
            let started = Instant::now();
            loop {
                h.frame(Vec::new());
                let state = &h.app.views[id].caches.model_previews[&key];
                if !state.needs_preview_load(&key)
                    && state.data.as_ref().is_some_and(|data| data.is_ok())
                    && (!overlays || state.overlays_loaded)
                {
                    break;
                }
                assert!(started.elapsed().as_secs() < 120, "{tag} never reloaded");
                std::thread::sleep(Duration::from_millis(10));
            }
            for _ in 0..60 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // BABOON_SHOT_SCROLL ("x,y,points") turns the wheel over a point
        // first, as to scroll the setup cards.
        if let Ok(scroll) = std::env::var("BABOON_SHOT_SCROLL") {
            let parts: Vec<f32> = scroll.split(',').map(|part| part.trim().parse().unwrap()).collect();
            let at = egui::pos2(parts[0], parts[1]);
            h.frame(vec![pointer_at(at)]);
            h.frame(vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -parts[2]),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..30 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // BABOON_SHOT_POSE turns Pose mode on, for its strip of tools.
        if std::env::var_os("BABOON_SHOT_POSE").is_some() {
            let id = h.app.model.kits[h.app.model.active].id;
            let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
            state.pose.on = true;
            for _ in 0..30 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        h.shoot(&dir.join(format!("model_{theme}.png")));
        // BABOON_SHOT_CLIP names an animation to play, by part of its name,
        // for a shot of the Animation Player's scrubber.
        if let Ok(clip) = std::env::var("BABOON_SHOT_CLIP") {
            let id = h.app.model.kits[h.app.model.active].id;
            let started = Instant::now();
            let mut picked = false;
            while started.elapsed().as_secs() < 60 {
                h.frame(Vec::new());
                let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
                if !picked
                    && let Some(Ok(data)) = &state.data
                    && let Some(animations) = &data.animations
                {
                    state.animation.selected =
                        animations.iter().position(|entry| entry.name.contains(&clip));
                    assert!(state.animation.selected.is_some(), "no clip matches {clip}");
                    picked = true;
                }
                std::thread::sleep(Duration::from_millis(10));
                if picked && h.painted.iter().any(|text| text.contains(" / ") && !text.contains("0 / 0")) {
                    break;
                }
            }
            for _ in 0..40 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
            h.shoot(&dir.join(format!("model_{theme}_clip.png")));
        }
        let Ok(click) = std::env::var("BABOON_SHOT_CLICK") else {
            return;
        };
        let (x, y) = click.split_once(',').expect("x,y");
        let target = egui::pos2(x.trim().parse().unwrap(), y.trim().parse().unwrap());
        let button = |pressed| egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![pointer_at(target)]);
        h.frame(vec![button(true)]);
        h.frame(vec![button(false)]);
        for _ in 0..20 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        h.shoot(&dir.join(format!("model_{theme}_clicked.png")));
    }

    /// `BABOON_APP_SHOTS` shots of the sound player on `BABOON_SHOT_TAG`
    /// (under `BLAM_TEST_H2EK`'s tags, in `BABOON_SHOT_GAME`'s kit), light and
    /// dark, at the full width and about half of it, and its mini player after
    /// moving on to `BABOON_SHOT_OTHER`.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_sound_players() {
        let (Some(dir), Ok(root), Ok(tag), Ok(other)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
            std::env::var("BABOON_SHOT_TAG"),
            std::env::var("BABOON_SHOT_OTHER"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        let game = std::env::var("BABOON_SHOT_GAME")
            .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
        // The whole window, then about half its width for the player's
        // two-row header.
        for (dark, width) in [(false, SCREEN.x), (true, SCREEN.x), (false, 960.0), (true, 960.0)] {
            let mut h = Harness::recording();
            h.screen = egui::vec2(width, SCREEN.y);
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = dark;
            h.frame(Vec::new());
            let entries = install_kit_subtree(&mut h, &root, game, &subtree);
            let key_of = |path: &str| entry_ending_with(&entries, path).key.clone();
            let (key, other) = (key_of(&tag), key_of(&other));
            let settle = |h: &mut Harness| {
                for _ in 0..120 {
                    h.frame(Vec::new());
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            h.app.select_entry(key.clone(), &h.ctx.clone());
            settle(&mut h);
            let theme = if dark { "dark" } else { "light" };
            let theme = format!("{theme}_{width}");
            h.shoot(&dir.join(format!("player_{theme}.png")));
            // BABOON_SHOT_CLICK ("x,y") opens something there, as the Zoom
            // menu, for a shot of it.
            if let Ok(at) = std::env::var("BABOON_SHOT_CLICK")
                && width == SCREEN.x
            {
                let parts: Vec<f32> = at.split(',').map(|part| part.trim().parse().unwrap()).collect();
                let at = egui::pos2(parts[0], parts[1]);
                h.frame(vec![pointer_at(at)]);
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                h.frame(vec![button(true)]);
                h.frame(vec![button(false)]);
                settle(&mut h);
                h.shoot(&dir.join(format!("clicked_{theme}.png")));
                h.frame(vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            let kit = h.app.model.kits[h.app.model.active].id;
            h.app.audio.load_paused_for_shot(crate::app::audio::SoundOwner { kit, key }, 0.4);
            settle(&mut h);
            h.app.select_entry(other, &h.ctx.clone());
            settle(&mut h);
            h.shoot(&dir.join(format!("mini_{theme}.png")));
        }
    }

    /// A Git Review with a revision list, changed tags and a chosen tag, made
    /// up rather than read from Git, so a frame can show any loading state.
    fn staged_git_review(h: &mut Harness) {
        use crate::app::compare::{GitReviewCommit, GitReviewFile};
        loose_kit(h);
        h.app.kit_and_view(h.app.model.active).open_tag_pane(GIT_REVIEW_KEY);
        let id = h.app.model.kits[h.app.model.active].id;
        let state = &mut h.app.views[id].git_review;
        state.repo_root = Some(std::path::PathBuf::from(r"C:\kits\H3EK"));
        state.branch = "main".to_owned();
        state.commits = ["Tune the rifle's spread", "Add the smoke level"]
            .iter()
            .enumerate()
            .map(|(index, subject)| GitReviewCommit {
                hash: format!("{index}abcdef"),
                short_hash: format!("{index}abcdef"),
                author: "Baboon Test".to_owned(),
                date: "2026-11-21".to_owned(),
                subject: (*subject).to_owned(),
            })
            .collect();
        state.files = vec![
            GitReviewFile {
                status: "M".to_owned(),
                path: "tags/objects/weapons/rifle/rifle.biped".to_owned(),
                group_tag: u32::from_be_bytes(*b"bipd"),
                from: None,
            },
            GitReviewFile {
                status: "?".to_owned(),
                path: "tags/levels/smoke/smoke.scenario".to_owned(),
                group_tag: u32::from_be_bytes(*b"scnr"),
                from: None,
            },
        ];
        state.local_files = state.files.clone();
        state.selected_path = Some(state.files[0].path.clone());
        h.idle(4);
    }

    fn set_git_review_loading(h: &mut Harness, changes: bool, diff: bool) {
        let id = h.app.model.kits[h.app.model.active].id;
        let state = &mut h.app.views[id].git_review;
        state.loading = changes || diff;
        state.loading_panes = crate::app::compare::GitReviewPanes { changes, diff };
        h.idle(4);
    }

    /// Loading shows a spinner inside the pane being replaced instead of a
    /// line above the panes: nothing else on the page moves.
    #[test]
    fn git_review_loading_spins_in_its_pane_without_moving_the_page() {
        let mut h = Harness::new();
        staged_git_review(&mut h);
        // The scenario is a change only the review lists; the browser and
        // the differences title name the biped too.
        let changes_listed = |h: &Harness| h.painted.iter().any(|text| text.contains("smoke.scenario"));
        let commit = painted_at(&h, "Tune the rifle's spread");
        assert!(changes_listed(&h));

        // Choosing a revision: the changed tags give way to a spinner.
        set_git_review_loading(&mut h, true, false);
        assert!(!changes_listed(&h), "the stale changes are not shown");
        assert!(!h.painted_contains("Reading Git"), "no line above the panes");
        assert_eq!(painted_at(&h, "Tune the rifle's spread"), commit, "the revisions stay put");

        // Choosing a tag: only its differences wait.
        set_git_review_loading(&mut h, false, true);
        assert!(changes_listed(&h));
        assert!(!h.painted_contains("Choose a tag to inspect"));
        assert_eq!(painted_at(&h, "Tune the rifle's spread"), commit);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_git_review_loading() {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for dark in [false, true] {
            let mut h = Harness::recording();
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = dark;
            h.frame(Vec::new());
            staged_git_review(&mut h);
            let theme = if dark { "dark" } else { "light" };
            for (name, changes, diff) in [("idle", false, false), ("changes", true, false), ("diff", false, true)] {
                set_git_review_loading(&mut h, changes, diff);
                h.shoot(&dir.join(format!("git_review_loading_{name}_{theme}.png")));
            }
        }
    }

    /// Field Losses: clicking a tag lists the fields it loses, each with the
    /// converter's reason, and clicking it again hides them.
    #[test]
    fn a_field_losses_tag_opens_to_list_its_fields() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_conversion(&mut h);
        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap().copy.tab =
            crate::app::import::PortTab::FieldLosses;
        h.idle(5);
        assert!(!h.painted_contains("variants \u{203a} voice"), "closed to begin with");
        h.click("2 fields left behind", 0);
        h.idle(3);
        assert!(h.painted_contains("variants \u{203a} voice"), "{:?}", h.painted);
        assert!(h.painted_contains("No compatible target field for block"));
        assert!(h.painted_contains("Collapse All"));
        h.click("2 fields left behind", 0);
        h.idle(3);
        assert!(!h.painted_contains("variants \u{203a} voice"), "closed again");
    }

    /// Missing References with nothing the source has: there is nothing to
    /// choose, so it reads Fix Later and Port doesn't wait for it.
    #[test]
    fn missing_references_the_source_lacks_are_fixed_later_without_asking() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
        dialog.copy.conflicts_chosen = true;
        dialog.copy.tab = crate::app::import::copy_import::PortTab::MissingReferences;
        for row in &mut dialog.copy.review.as_mut().unwrap().chain {
            row.in_source = false;
        }
        h.idle(5);
        assert!(h.painted_contains("Fix Later"), "{:?}", h.painted);
        assert!(h.painted_contains("None of these are in the source"));
        assert!(!h.painted_contains("Action required on Missing References"));
        assert!(!h.painted_contains("Choose\u{2026}"));
    }

    /// Port Tags, light and dark: as a typical port shows it, with every
    /// hint, and asking about one conflict. `BABOON_APP_SHOTS` names the
    /// folder for the PNGs.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_port_tags() {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for dark in [false, true] {
            for shot in [
                "port_tags",
                "port_tags_missing",
                "port_tags_missing_menu",
                "port_tags_missing_alongside",
                "port_tags_decide",
                "port_tags_menu",
                "port_tags_conversion",
                "port_tags_cant_port",
                "port_tags_losses",
                "port_tags_losses_open",
                "port_tags_losses_many",
                "port_tags_lock",
                "port_tags_done",
                "port_tags_converting",
                "port_tags_unticked",
                "port_tags_major",
                "port_tags_close",
                "port_tags_routed",
            ] {
                let mut h = Harness::recording();
                h.app.model.prefs.follow_system_theme = false;
                h.app.model.prefs.dark_mode = dark;
                h.frame(Vec::new());
                loose_kit(&mut h);
                h.frame(Vec::new());
                if matches!(shot, "port_tags_converting" | "port_tags_conversion" | "port_tags_cant_port" | "port_tags_losses" | "port_tags_losses_open" | "port_tags_losses_many" | "port_tags_major" | "port_tags_close" | "port_tags_routed") {
                    seed_port_conversion(&mut h);
                } else {
                    seed_port_review(&mut h);
                }
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                // Another source game, keeping the staged conversion.
                let regame = |dialog: &mut crate::app::import::TagImportDialog, game: &str| {
                    dialog.source_game = game.to_owned();
                    let key = dialog.stage_key();
                    dialog.copy.staged.as_mut().unwrap().key = key;
                };
                if shot == "port_tags_major" {
                    regame(dialog, "halo2_mcc");
                }
                if shot == "port_tags_close" {
                    regame(dialog, "halo3odst_mcc");
                }
                if shot == "port_tags_routed" {
                    let staged = dialog.copy.staged.as_mut().unwrap();
                    for _ in 0..2 {
                        let via = vec!["halo2_mcc".to_owned()];
                        staged.routed.push(crate::app::import::Routed { output: None, via });
                    }
                }
                if shot == "port_tags_cant_port" {
                    dialog.copy.tab = crate::app::import::PortTab::CantPort;
                }
                if shot == "port_tags_losses" || shot == "port_tags_losses_open" || shot == "port_tags_losses_many" {
                    dialog.copy.tab = crate::app::import::PortTab::FieldLosses;
                }
                if shot == "port_tags_losses_many" {
                    dialog.copy.staged.as_mut().unwrap().losses = many_field_losses();
                }
                if shot == "port_tags_decide" {
                    dialog.copy.review.as_mut().unwrap().choices = vec![None, None];
                    dialog.copy.deciding = true;
                }
                if shot == "port_tags_converting" {
                    converting(dialog);
                }
                if shot == "port_tags_menu" || shot == "port_tags_decide" {
                    dialog.copy.tab = crate::app::import::PortTab::Conflicts;
                }
                if shot == "port_tags_unticked" {
                    // barrel.model unticked, as a check would then find it.
                    dialog.tick_port_tags(["barrel.model"], false);
                    let review = dialog.copy.review.as_mut().unwrap();
                    review.items.truncate(1);
                    review.choices.truncate(1);
                    review.unsaved.truncate(1);
                    dialog.copy.checked_for = Some(dialog.copy_key());
                }
                if shot == "port_tags_lock" {
                    dialog.copy.applying = true;
                    dialog.copy.cancel =
                        Some(std::sync::Arc::new(crate::app::tag_ops::folder_merge_review::MergeControl::default()));
                    h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                        label: crate::app::import::PORT_LOCK_TITLE.to_owned(),
                        phase: "Copying 58 of 145 tags".to_owned(),
                        progress: Some(0.2),
                    });
                } else if shot == "port_tags_done" {
                    dialog.copy.summary = Some(
                        "136 converted \u{b7} 12 references fixed \u{b7} 5 references still missing".to_owned(),
                    );
                    dialog.copy.can_undo = true;
                    dialog.copy.missing_after = 5;
                    dialog.copy.landed = vec![(std::path::PathBuf::from("a.biped"), 0)];
                }
                for _ in 0..30 {
                    h.frame(Vec::new());
                }
                if shot.starts_with("port_tags_missing") {
                    h.click("Missing References", 0);
                    for _ in 0..5 {
                        h.frame(Vec::new());
                    }
                }
                if shot == "port_tags_missing_menu" {
                    h.click("Choose\u{2026}", 0);
                    h.idle(5);
                }
                if shot == "port_tags_missing_alongside" {
                    let dialog =
                        h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.include_missing = true;
                    dialog.copy.include_place = crate::app::import::copy_import::IncludePlace::Alongside;
                    dialog.copy.missing_chosen = true;
                    // The seeded review, as a check would make it for a folder
                    // in `objects` ported into `objects\ported`: the tags the
                    // source has land under it, less the `objects` they share.
                    let review = dialog.copy.review.as_mut().unwrap();
                    for row in review.chain.iter().filter(|row| row.in_source) {
                        let rest = row.path.strip_prefix("objects\\").unwrap_or(&row.path);
                        review.included.push(crate::app::import::copy_import::IncludedTag {
                            from: row.path.clone(),
                            to: format!("objects\\ported\\{rest}"),
                        });
                    }
                    dialog.copy.checked_for = Some(dialog.copy_key());
                    h.idle(5);
                }
                if shot == "port_tags_losses_open" {
                    h.click("2 fields left behind", 0);
                    for _ in 0..5 {
                        h.frame(Vec::new());
                    }
                }
                if shot == "port_tags_losses_many" {
                    // Drawn taller, as someone reading a long list would.
                    let window = h
                        .ctx
                        .memory(|memory| memory.area_rect(egui::Id::unique("port_tags")))
                        .expect("Port Tags is showing");
                    drag(&mut h, egui::pos2(window.center().x, window.bottom() - 1.0), egui::vec2(0.0, 260.0));
                    h.idle(3);
                    // Open the biped and the weapon, so open and closed
                    // tags sit together.
                    h.click("4 fields left behind", 0);
                    h.idle(3);
                    h.click("6 fields left behind", 0);
                    h.idle(3);
                }
                if shot == "port_tags_menu" {
                    h.click("Choose\u{2026}", 0);
                    for _ in 0..5 {
                        h.frame(Vec::new());
                    }
                }
                let theme = if dark { "dark" } else { "light" };
                h.shoot(&dir.join(format!("{shot}_{theme}.png")));
            }
        }
    }

    /// Port waits until every tab with a dropdown has been answered.
    #[test]
    fn port_waits_for_a_choice_on_each_tab() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        h.idle(30);
        assert!(h.painted_contains("Action required on Conflicts and Missing References"));

        // Answering the Conflicts tab leaves the other one to answer. All
        // Tags opens first.
        assert!(h.painted_contains("2 of 2 ticked"));
        h.click("Conflicts", 0);
        h.idle(5);
        h.click("Choose\u{2026}", 0);
        h.idle(5);
        h.click("Skip All\nThe kit keeps its own; the ported tags point at them", 0);
        h.idle(5);
        assert!(h.painted_contains("Skip All"));
        assert!(h.painted_contains("Action required on Missing References"));

        h.click("Missing References", 0);
        h.idle(5);
        h.click("Choose\u{2026}", 0);
        h.idle(5);
        h.click("Fix Later\nPort without them, and fix their references afterwards", 0);
        h.idle(5);
        assert!(!h.painted_contains("Action required"), "Port still waits for a choice");
        let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
        assert!(dialog.copy.conflicts_chosen && dialog.copy.missing_chosen);
        assert!(!dialog.copy.include_missing);
    }

    /// A tick that adds a line to the summary takes the room from the box
    /// above it, so ticking on and off leaves the window as tall as it was:
    /// while it checks again too, and in a window as narrow as it goes.
    #[test]
    fn ticking_leaves_port_tags_as_tall_as_it_was() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        h.idle(30);
        let window = |h: &Harness| {
            h.ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("port_tags")))
                .expect("Port Tags is open")
        };
        let rounds = |h: &mut Harness, width: &str| {
            let before = window(h).height();
            for round in 0..4 {
                for ticked in [false, true] {
                    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.tick_port_tags(["barrel.model"], ticked);
                    // Checking again, as a tick does: the summary says so.
                    dialog.copy.checking = true;
                    h.idle(5);
                    assert!(h.painted_contains("Updating\u{2026}"));
                    let now = window(h).height();
                    assert!((now - before).abs() < 1.0, "{width}, round {round}, updating: {before} became {now}");
                    // As though its check came back unchanged.
                    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                    dialog.copy.checking = false;
                    dialog.copy.checked_for = Some(dialog.copy_key());
                    h.idle(5);
                    assert_eq!(
                        h.painted_contains("1 tag unticked, and left out"),
                        !ticked,
                        "the summary follows the tick"
                    );
                    let now = window(h).height();
                    assert!((now - before).abs() < 1.0, "{width}, round {round}: {before} became {now}");
                }
            }
        };
        rounds(&mut h, "wide");

        // As narrow as it goes, where the banner and footer wrap, and taller,
        // so the box has room to give rather than sitting at its least.
        let rect = window(&h);
        drag(&mut h, egui::pos2(rect.right() - 1.0, rect.center().y), egui::vec2(-2000.0, 0.0));
        let rect = window(&h);
        drag(&mut h, egui::pos2(rect.center().x, rect.bottom() - 1.0), egui::vec2(0.0, 200.0));
        h.idle(10);
        assert!(window(&h).width() < 500.0, "the window narrows");
        rounds(&mut h, "narrow");
    }

    /// Port Tags part way through converting another game's tags: 34 of 120
    /// done, with nothing to review yet.
    fn converting(dialog: &mut crate::app::import::TagImportDialog) {
        dialog.copy.staging = Some(dialog.stage_key());
        dialog.copy.staged = None;
        dialog.copy.review = None;
        dialog.progress = Some(crate::app::shell::FolderConversionProgress {
            phase: "Converting".to_owned(),
            current: String::new(),
            processed: 34,
            total: 120,
            converted: 34,
            failed: 0,
        });
    }

    /// While another game's tags convert, the review keeps its shape: its
    /// panel says what is happening and that the kit isn't touched yet, and
    /// its box stands empty where the lists will go.
    #[test]
    fn converting_keeps_the_reviews_shape_and_says_the_kit_is_untouched() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_conversion(&mut h);
        converting(h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap());
        h.idle(5);
        assert!(h.painted_contains("Porting Tags"));
        assert!(h.painted_contains(": 34 of 120"), "the progress");
        assert!(h.painted_contains("Nothing is written to your kit until you Port."));
        assert!(!h.painted_contains("Field Losses"), "no lists until they're known");
    }

    /// While a port runs, the app-wide lock stands in for Port Tags, with
    /// the port's progress and a Cancel that stops it.
    #[test]
    fn a_running_port_shows_the_lock_in_place_of_port_tags() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        h.idle(30);
        let control = std::sync::Arc::new(crate::app::tag_ops::folder_merge_review::MergeControl::default());
        let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
        dialog.copy.applying = true;
        dialog.copy.cancel = Some(control.clone());
        h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            label: crate::app::import::PORT_LOCK_TITLE.to_owned(),
            phase: "Copying 3 of 10 tags".to_owned(),
            progress: Some(0.15),
        });
        h.idle(5);
        assert!(h.painted_contains("Porting Tags"));
        assert!(h.painted_contains("Copying 3 of 10 tags"));
        assert!(h.painted_contains("Baboon is locked until the port finishes."));
        assert!(!h.painted_contains("Missing References"), "Port Tags is out of the way");
        h.click("Cancel", 0);
        h.idle(3);
        assert!(control.cancelled());
        assert!(h.painted_contains("Cancelling"));
    }

    /// Once the port has run, its result is a window of its own, with Undo
    /// Port, rather than the Port Tags window.
    #[test]
    fn a_finished_port_says_what_it_did_in_its_own_window() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        h.idle(30);
        let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
        dialog.copy.summary = Some("3 copied".to_owned());
        dialog.copy.can_undo = true;
        h.idle(5);
        assert!(h.painted_contains("Tags Ported"));
        assert!(h.painted_contains("3 copied"));
        assert!(h.painted_contains("Undo Port"));
        assert!(!h.painted_contains("Missing References"), "Port Tags is closed");
        h.click("Close", 0);
        h.idle(3);
        assert!(h.app.dialogs.get::<crate::app::import::TagImportDialog>().is_none());
    }

    /// Port Tags moves only by its header, and its contents fill it, so
    /// dragging a side edge keeps its height.
    #[test]
    fn port_tags_moves_by_its_header_and_keeps_its_height_when_widened() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed_port_review(&mut h);
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        let window = |h: &Harness| {
            h.ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("port_tags")))
                .expect("Port Tags is showing")
        };
        let start = window(&h);

        // A drag in the body, away from any control, leaves it where it is.
        let body = egui::pos2(start.center().x, start.top() + 300.0);
        drag(&mut h, body, egui::vec2(-60.0, 40.0));
        assert_eq!(window(&h).min, start.min, "a body drag moved the window");

        // A drag on its header moves it.
        let header = egui::pos2(start.left() + 60.0, start.top() + 14.0);
        drag(&mut h, header, egui::vec2(30.0, 20.0));
        let moved = window(&h);
        assert!(
            (moved.min - (start.min + egui::vec2(30.0, 20.0))).length() < 3.0,
            "the header drag moved it from {:?} to {:?}",
            start.min,
            moved.min
        );

        // Made taller from its bottom edge, the boxes take the room.
        let bottom = egui::pos2(moved.center().x, moved.bottom() - 1.0);
        drag(&mut h, bottom, egui::vec2(0.0, 150.0));
        let tall = window(&h);
        assert!(tall.height() > moved.height() + 100.0, "{moved:?} to {tall:?}");

        // Widening it from its right edge, more than once, keeps its height.
        for _ in 0..3 {
            let before = window(&h);
            let edge = egui::pos2(before.right() - 1.0, before.center().y);
            drag(&mut h, edge, egui::vec2(20.0, 0.0));
            let widened = window(&h);
            assert!(widened.width() > before.width() + 10.0, "{before:?} to {widened:?}");
            assert!(
                (widened.height() - tall.height()).abs() < 1.0,
                "widening changed the height from {} to {}",
                tall.height(),
                widened.height()
            );
        }
    }

    /// `BABOON_APP_SHOTS` shots of the changed-on-disk banner over
    /// `BABOON_SHOT_TAG` (under `BLAM_TEST_H2EK`'s tags), light and dark, at
    /// the full width and about half of it.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_disk_banner() {
        let (Some(dir), Ok(root), Ok(tag)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
            std::env::var("BABOON_SHOT_TAG"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        for (dark, width) in [(false, SCREEN.x), (true, SCREEN.x), (false, 960.0), (true, 960.0)] {
            let mut h = Harness::recording();
            h.screen = egui::vec2(width, SCREEN.y);
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = dark;
            h.frame(Vec::new());
            let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, &subtree);
            let entry = entry_ending_with(&entries, &tag).clone();
            let settle = |h: &mut Harness| {
                for _ in 0..90 {
                    h.frame(Vec::new());
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            h.app.select_entry(entry.key.clone(), &h.ctx.clone());
            settle(&mut h);
            let TagEntryLocation::LooseFile(path) = &entry.location else {
                panic!("a loose tag");
            };
            let now = DiskStamp::of_file(path).unwrap();
            h.app.model.kits[h.app.model.active]
                .disk
                .notices
                .insert(entry.key.clone(), crate::app::documents::DiskNotice::Changed(now));
            settle(&mut h);
            let theme = if dark { "dark" } else { "light" };
            h.shoot(&dir.join(format!("disk_banner_{theme}_{width}.png")));
            // Save over the changed file: the window that makes the user choose.
            h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
                kit: h.app.model.kits[h.app.model.active].id,
                key: entry.key.clone(),
                display_path: entry.display_path.clone(),
                group_tag: entry.group_tag,
            });
            settle(&mut h);
            h.shoot(&dir.join(format!("disk_save_window_{theme}_{width}.png")));
            h.app.dialogs.close::<crate::app::documents::DiskSaveConfirm>();
            // The same tag deleted with unsaved edits: the red banner and dot.
            let kit = &mut h.app.model.kits[h.app.model.active];
            kit.disk.notices.insert(entry.key.clone(), crate::app::documents::DiskNotice::Missing(entry.clone()));
            kit.parsed_tags.get_mut(&entry.key).expect("the tag is open").dirty.touch();
            settle(&mut h);
            h.shoot(&dir.join(format!("disk_missing_{theme}_{width}.png")));
        }
    }

    /// `BABOON_APP_SHOTS` shots of a folder's keywords: `BABOON_SHOT_FOLDER`
    /// (under `BLAM_TEST_H2EK`'s tags) open in a folder tab, its subfolders
    /// and tags carrying keywords, then the keyword field's suggestions with
    /// "bru" typed. Light and dark.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_folder_keywords() {
        let (Some(dir), Ok(root), Ok(folder)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
            std::env::var("BABOON_SHOT_FOLDER"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        let game = std::env::var("BABOON_SHOT_GAME")
            .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
        let settle = |h: &mut Harness| {
            for _ in 0..60 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for dark in [false, true] {
            let mut h = Harness::recording();
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = dark;
            h.frame(Vec::new());
            let entries = install_kit_subtree(&mut h, &root, game, &folder);
            let active = h.app.model.active;
            let tags_root = h.app.model.loaded_tags_root_for(active).unwrap();
            let relative = folder.replace('/', "\\");
            let folder_key = |sub: &str| {
                let path = if sub.is_empty() { relative.clone() } else { format!("{relative}\\{sub}") };
                crate::core::tag_key::folder_entry_key(&tags_root, &path)
            };
            let keywords = &mut h.app.model.kits[active].keywords;
            keywords.add(&folder_key(""), "covenant");
            keywords.add(&folder_key(""), "brute");
            keywords.add(&folder_key("bitmaps"), "textures");
            keywords.add(&folder_key("fx"), "effects");
            keywords.add(&folder_key("fx"), "brute");
            for (index, entry) in entries.iter().take(6).enumerate() {
                keywords.add(&entry.key, if index % 3 == 0 { "brutes" } else { "brute" });
                if index == 1 {
                    keywords.add(&entry.key, "brute ai");
                }
            }
            h.app.handle_browser_action(
                BrowserAction::OpenFolderBrowser {
                    rel_path: folder.clone().into(),
                    label: folder.rsplit('/').next().unwrap().into(),
                    open_in_new_tab: true,
                },
                h.ctx.clone(),
            );
            settle(&mut h);
            let theme = if dark { "dark" } else { "light" };
            h.shoot(&dir.join(format!("folder_keywords_{theme}.png")));
            // The pointer on a keyword shows its remove button, then on the
            // button its hover.
            let pill = h
                .painted_rects
                .iter()
                .find(|(text, _)| text == "covenant")
                .map(|(_, rect)| *rect)
                .expect("the covenant keyword");
            h.frame(vec![pointer_at(pill.center())]);
            settle(&mut h);
            h.shoot(&dir.join(format!("keyword_hover_{theme}.png")));
            h.frame(vec![pointer_at(egui::pos2(pill.right() + 8.0 + 10.0 - 2.0, pill.center().y))]);
            settle(&mut h);
            h.shoot(&dir.join(format!("keyword_remove_hover_{theme}.png")));
            h.click("add keyword", 0);
            h.frame(vec![egui::Event::Text("bru".to_owned())]);
            settle(&mut h);
            h.shoot(&dir.join(format!("keyword_suggestions_{theme}.png")));
        }
    }


    /// Typing in Find over a tag too large to search within a frame: the
    /// keystroke's frame doesn't wait for the search, the counter says
    /// Searching... meanwhile, and once the results are in, the first match
    /// is revealed, as it is at once in a small tag.
    #[test]
    fn find_searches_a_large_tag_over_frames_and_reveals_the_first_match() {
        let mut h = Harness::new();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        let key = fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        // Stopping at every chance: too large for a frame, on any machine.
        h.app.search.find.slice = Some(Duration::ZERO);
        h.app.open_find();
        settle(&mut h, 2);
        h.frame(vec![egui::Event::Text("0".to_owned())]);
        assert_eq!(h.app.search.find.query, "0");
        assert!(h.app.search.find.run.is_some(), "still searching after the keystroke's frame");
        h.frame(Vec::new());
        assert!(h.painted.iter().any(|text| text == "Searching\u{2026}"), "{:?}", h.painted);
        let mut frames = 0;
        while h.app.search.find.busy() {
            frames += 1;
            assert!(frames < 5_000, "the search moves forward");
            h.frame(Vec::new());
        }
        assert!(frames > 10, "searched over many frames ({frames})");
        let first = h.app.search.find.occurrences.first().expect("matches").clone();
        assert_eq!(h.app.search.find.active, Some(0));
        let nav = h.app.references.field_nav.as_ref().expect("the first match is revealed");
        assert_eq!((nav.tag_key.as_str(), nav.field_path.as_str()), (key.as_str(), first.field_path.as_str()));
        assert!(h.app.search.find.slow_search, "the next search waits for a pause in typing");
        // Typing more narrows those results, and going back recalls them:
        // neither walks the tag again.
        let zeros = h.app.search.find.occurrences.len();
        h.frame(vec![egui::Event::Text(".".to_owned())]);
        assert_eq!(h.app.search.find.query, "0.");
        assert!(h.app.search.find.run.is_none(), "narrowed at once");
        assert!(h.app.search.find.occurrences.iter().all(|hit| &hit.text[hit.range.clone()] == "0."));
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(h.app.search.find.query, "0");
        assert!(h.app.search.find.run.is_none(), "recalled at once");
        assert_eq!(h.app.search.find.occurrences.len(), zeros);
        // Anything else walks again, once typing pauses.
        h.app.search.find.match_case = true;
        h.frame(Vec::new());
        let now = h.ctx.input(|input| input.time);
        let run = h.app.search.find.run.as_ref().expect("the next search is waiting");
        assert!(run.start_at > now && run.slices == 0, "it waits for typing to pause");
    }

    /// While typing, Find keeps only the first matches, and the counter
    /// says there are more; stepping through them searches for the rest,
    /// keeping the step's match active.
    #[test]
    fn find_keeps_the_first_matches_while_typing_and_the_rest_on_enter() {
        let mut h = Harness::new();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        h.app.search.find.typing_limit = Some(3);
        h.app.open_find();
        settle(&mut h, 2);
        h.frame(vec![egui::Event::Text("0".to_owned())]);
        frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
        assert_eq!(h.app.search.find.occurrences.len(), 3);
        assert!(h.app.search.find.capped);
        h.frame(Vec::new());
        assert!(h.painted.iter().any(|text| text == "1/3+"), "{:?}", h.painted);
        let first = h.app.search.find.occurrences.clone();
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(h.app.search.find.full_results, "Enter asks for every match");
        h.frame(Vec::new());
        frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
        let find = &h.app.search.find;
        assert!(!find.capped && find.occurrences.len() > 3, "{} {}", find.capped, find.occurrences.len());
        assert_eq!(find.occurrences[..3], first[..]);
        assert_eq!(find.active, Some(1), "still on the match stepped to");
    }

    /// Stepping back from the first of the matches typing kept lands on the last
    /// of all the matches, once they are known -- not on the last one typing kept.
    #[test]
    fn stepping_back_from_the_first_capped_match_lands_on_the_last_of_all() {
        let mut h = Harness::new();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        h.app.search.find.typing_limit = Some(3);
        h.app.open_find();
        settle(&mut h, 2);
        h.frame(vec![egui::Event::Text("0".to_owned())]);
        frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
        assert!(h.app.search.find.capped && h.app.search.find.active == Some(0));

        let ctx = h.ctx.clone();
        h.app.step_find(&ctx, -1);
        h.frame(Vec::new());
        frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
        let find = &h.app.search.find;
        assert!(!find.capped && find.occurrences.len() > 3, "{} {}", find.capped, find.occurrences.len());
        assert_eq!(
            find.active,
            Some(find.occurrences.len() - 1),
            "Shift+Enter from the first match landed on match {:?} of {}",
            find.active.map(|at| at + 1),
            find.occurrences.len()
        );
    }

    /// The first matches typing kept are not every match, so they never become
    /// what Replace acts on: entering Replace drops a capped list and waits for
    /// Replace's own Find, which walks them all. Carrying it made Replace All
    /// rewrite the first 10,000 matches and silently skip the rest.
    #[test]
    fn replace_never_acts_on_the_matches_typing_capped() {
        let mut h = Harness::new();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        h.app.search.find.typing_limit = Some(3);
        h.app.open_find();
        settle(&mut h, 2);
        h.frame(vec![egui::Event::Text("0".to_owned())]);
        frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
        assert!(h.app.search.find.capped, "typing kept only the first matches");

        let ctx = h.ctx.clone();
        h.app.set_find_mode(true, &ctx);
        let find = &h.app.search.find;
        assert!(find.replace_run.is_none(), "Replace took the capped list as its matches");
        assert!(find.occurrences.is_empty(), "the capped list is still listed for Replace");

        // The Find button in Replace mode.
        h.app.apply_search_command(crate::app::search::SearchCommand::FindRunSelection, &ctx);
        frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
        let find = &h.app.search.find;
        assert!(!find.capped, "Replace's own Find is capped too");
        assert!(find.occurrences.len() > 3, "Replace's Find found {} match(es)", find.occurrences.len());
    }

    /// A typed search waiting for a pause in typing belongs to Current Tag and
    /// Open Tags; when Replace or All Tags takes over, it ends. Left waiting it
    /// kept Find on "Searching…" for good -- Enter did nothing and the step arrows
    /// stayed off -- until Find closed or went back to Current Tag.
    #[test]
    fn a_waiting_search_ends_when_replace_or_all_tags_takes_over() {
        let mut h = Harness::new();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        let ctx = h.ctx.clone();
        let waiting = |h: &mut Harness| {
            h.app.search.find.close();
            h.app.open_find();
            settle(h, 2);
            // As after a slow search: the next one waits for typing to pause.
            h.app.search.find.slow_search = true;
            h.frame(vec![egui::Event::Text("0".to_owned())]);
            let now = h.ctx.input(|input| input.time);
            let run = h.app.search.find.run.as_ref().expect("a search waiting for a pause");
            assert!(run.start_at > now, "the search did not wait, so nothing below is tested");
        };

        waiting(&mut h);
        h.app.set_find_mode(true, &ctx);
        settle(&mut h, 2);
        assert!(!h.app.search.find.busy(), "Replace left the waiting search running");

        h.app.set_find_mode(false, &ctx);
        waiting(&mut h);
        let stuck = h.app.search.find.run.as_ref().map(|run| run.key.clone());
        h.app.search.find.within = crate::app::search::FindWithin::AllTags;
        h.app.refresh_find(&ctx);
        // All Tags walks the open tags in slices through a run of its own
        // (which may itself wait for typing to pause); what must be gone is
        // the Current Tag run that was waiting.
        assert!(
            h.app.search.find.run.as_ref().map(|run| run.key.clone()) != stuck,
            "All Tags left the waiting search running"
        );
        assert!(!h.app.search.find.jump_on_results, "and its jump still pending");
    }

    /// While Find's box holds text, the tag pane's scroll bar marks where
    /// its matches are, the active one in its own colour; not while Find
    /// filters the fields, nor once it closes.
    #[test]
    fn find_marks_its_matches_along_the_tag_scroll_bar() {
        let mut h = Harness::recording();
        let tag = fixture::new_tag("scenario");
        pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
        fixture::open_document(&mut h.app, SCENARIO, tag);
        settle(&mut h, 3);
        let marks = |h: &Harness, color: egui::Color32| -> Vec<egui::Rect> {
            h.recording.as_ref().unwrap().shapes.iter().filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.fill == color && rect.rect.height() > 0.0 => Some(rect.rect),
                _ => None,
            }).collect()
        };
        assert!(marks(&h, search_match_bg()).is_empty(), "no marks before Find");
        h.app.open_find();
        settle(&mut h, 2);
        h.frame(vec![egui::Event::Text("name".to_owned())]);
        frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
        assert!(!h.app.search.find.occurrences.is_empty(), "matches to mark");
        settle(&mut h, 3);
        let found = marks(&h, search_match_bg());
        let bar = h.ctx.global_style().spacing.scroll.bar_width;
        assert!(!found.is_empty(), "marks drawn");
        for mark in &found {
            assert_eq!(mark.width(), bar, "marks span the bar");
            assert!(mark.height() >= 2.0, "marks are at least two points tall: {mark:?}");
        }
        let right = found[0].right();
        assert!(found.iter().all(|mark| mark.right() == right), "all on one bar");
        let active = marks(&h, search_active_match_bg());
        assert_eq!(active.len(), 1, "the active match: {active:?}");
        assert_eq!(active[0].right(), right);

        h.app.search.find.filter_results = true;
        settle(&mut h, 3);
        assert!(marks(&h, search_match_bg()).iter().all(|mark| mark.right() != right), "none while filtering");
        h.app.search.find.filter_results = false;
        settle(&mut h, 3);
        assert!(!marks(&h, search_match_bg()).is_empty());
        h.app.search.find.close();
        settle(&mut h, 3);
        assert!(marks(&h, search_match_bg()).iter().all(|mark| mark.right() != right), "none once Find closes");
    }

    /// How Find feels on a large scenario: frame times with Find closed,
    /// open and showing matches, and for each keystroke of a query, its own
    /// frame, the slowest frame until its results are in, and how long they
    /// took. `BLAM_TEST_H3EK` names an H3EK `tags` folder; the scenario is
    /// 100_citadel's (3.5 million fields).
    #[test]
    #[ignore = "a timing probe; run with BLAM_TEST_H3EK and --nocapture"]
    fn probe_find_on_a_large_scenario() {
        let Ok(root) = std::env::var("BLAM_TEST_H3EK") else { return; };
        let root = std::path::PathBuf::from(root);
        let mut h = Harness::new();
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, "levels/solo/100_citadel");
        let key = entries
            .iter()
            .find(|entry| entry.display_path.ends_with("100_citadel.scenario"))
            .expect("100_citadel.scenario")
            .key
            .clone();
        h.app.select_entry(key.clone(), &h.ctx.clone());
        frames_until(&mut h, "the scenario", |h| {
            h.app.model.kits[h.app.model.active].parsed_tags.contains_key(&key)
        });
        settle(&mut h, 30);
        let frames = |h: &mut Harness| -> Vec<Duration> {
            (0..5).map(|_| h.frame(Vec::new()).total()).collect()
        };
        eprintln!("Find closed: {:?}", frames(&mut h));
        h.app.open_find();
        settle(&mut h, 2);
        eprintln!("Find open, empty: {:?}", frames(&mut h));
        // One input, then frames until Find has settled on its results.
        let press = |h: &mut Harness, event: egui::Event| {
            let started = std::time::Instant::now();
            let own = h.frame(vec![event]).total();
            let mut slowest = Duration::ZERO;
            let deadline = started + Duration::from_secs(60);
            // At least one frame: a command takes effect in the next.
            loop {
                assert!(std::time::Instant::now() < deadline, "Find never settled");
                slowest = slowest.max(h.frame(Vec::new()).total());
                if !h.app.search.find.busy() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            eprintln!(
                "{:>8?}: own frame {own:>10.1?}, slowest after {slowest:>10.1?}, results in {:>10.1?}, {}{} matches",
                h.app.search.find.query,
                started.elapsed(),
                h.app.search.find.occurrences.len(),
                if h.app.search.find.capped { "+" } else { "" }
            );
        };
        for letter in ["m", "a", "r", "i", "n", "e"] {
            press(&mut h, egui::Event::Text(letter.to_owned()));
        }
        eprintln!("showing matches: {:?}", frames(&mut h));
        let backspace = || egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..6 {
            press(&mut h, backspace());
        }
        press(&mut h, egui::Event::Text("a".to_owned()));
        eprintln!("showing \"a\": {:?}", frames(&mut h));
        eprint!("Enter, every match: ");
        press(&mut h, egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        eprintln!("showing every \"a\": {:?}", frames(&mut h));
    }

    /// `BABOON_APP_SHOTS` shots of the theme with `BABOON_SHOT_TAG` open.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_themes() {
        let (Some(dir), Ok(root)) = (
            std::env::var_os("BABOON_APP_SHOTS"),
            std::env::var("BLAM_TEST_H2EK"),
        ) else {
            return;
        };
        let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dir = std::path::PathBuf::from(dir);
        // The H2 Rebalance brute by default; BABOON_SHOT_TAG names another
        // model in the kit, as objects/characters/elite/elite.model.
        let tag = std::env::var("BABOON_SHOT_TAG")
            .unwrap_or_else(|_| "objects/characters/brute/brute.model".to_owned());
        let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        // BABOON_SHOT_GAME names the kit's game ("halo3_mcc"; Halo 2 by default).
        let game = std::env::var("BABOON_SHOT_GAME")
            .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
        // The built-ins, then the example themes in docs/theme-examples.
        crate::app::ui_kit::themes::state::use_folder(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("docs")
                .join("theme-examples"),
        );
        for (theme, dark, name) in [
            ("baboon-light", false, "theme_light.png"),
            ("baboon-light-classic", false, "theme_classic_light.png"),
            ("baboon-dark", true, "theme_dark.png"),
            ("ember", true, "theme_ember.png"),
            ("harbor", false, "theme_harbor.png"),
            ("nightfall", true, "theme_nightfall.png"),
            ("assembly", true, "theme_assembly.png"),
        ] {
            let mut h = Harness::recording();
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = dark;
            if dark {
                h.app.model.prefs.dark_theme = theme.to_owned();
            } else {
                h.app.model.prefs.light_theme = theme.to_owned();
            }
            // The status bar's one coloured message, to judge it on the bar.
            h.app.shell.available_update = Some(UpdateCheckResult {
                channel: UpdateChannel::Stable,
                latest_tag: "v9.9.9".to_owned(),
                release_url: String::new(),
                commit: String::new(),
            });
            h.frame(Vec::new());
            let entries = install_kit_subtree(&mut h, &root, game, &subtree);
            let key = entry_ending_with(&entries, &tag).key.clone();
            h.app.select_entry(key, &h.ctx.clone());
            for _ in 0..120 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
            // BABOON_SHOT_SCROLL ("x,y,points") turns the wheel over a point,
            // to bring fields further down the page into view.
            if let Ok(scroll) = std::env::var("BABOON_SHOT_SCROLL") {
                let parts: Vec<f32> = scroll.split(',').map(|part| part.trim().parse().unwrap()).collect();
                let at = egui::pos2(parts[0], parts[1]);
                h.frame(vec![pointer_at(at)]);
                h.frame(vec![egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -parts[2]),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }]);
                for _ in 0..30 {
                    h.frame(Vec::new());
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            h.shoot(&dir.join(name));
        }
    }

    /// `BABOON_APP_SHOTS` shots of Settings' Interface tab in each theme,
    /// to compare its sliders.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_interface_settings() {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        use crate::app::ui_kit::themes::BuiltIn;
        for (built_in, name) in [
            (BuiltIn::Light, "settings_light.png"),
            (BuiltIn::ClassicLight, "settings_classic_light.png"),
            (BuiltIn::Dark, "settings_dark.png"),
        ] {
            let mut h = Harness::recording();
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = built_in.appearance().is_dark();
            if built_in.appearance().is_dark() {
                h.app.model.prefs.dark_theme = built_in.id().to_owned();
            } else {
                h.app.model.prefs.light_theme = built_in.id().to_owned();
            }
            h.app.open_settings(Some(SettingsTab::Interface));
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            h.shoot(&dir.join(name));
        }
    }

    /// `BABOON_APP_SHOTS` shots of the Theme Editor in a light and a dark
    /// built-in, with the accent edited live and the picker open on it.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
    fn app_shots_of_the_theme_editor() {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        use crate::app::shell::ThemeEditorWindow;
        use crate::app::ui_kit::themes::{BuiltIn, Token};
        for (built_in, name) in [
            (BuiltIn::Light, "theme_editor_light.png"),
            (BuiltIn::Dark, "theme_editor_dark.png"),
        ] {
            let mut h = Harness::recording();
            h.app.model.prefs.follow_system_theme = false;
            h.app.model.prefs.dark_mode = built_in.appearance().is_dark();
            for _ in 0..5 {
                h.frame(Vec::new());
            }
            let mut editor = ThemeEditorWindow::for_active_theme();
            // fixed: a sample edit for the shot
            editor.edit_for_shot(
                Token::Accent,
                egui::Color32::from_rgb(0xE8, 0x86, 0x2A),
                Token::Accent,
            );
            h.app.dialogs.open(editor);
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            h.shoot(&dir.join(name));
            // An open editor is kept when opened again, so close this one first.
            h.app.dialogs.close::<ThemeEditorWindow>();
            h.app.dialogs.open(ThemeEditorWindow::for_active_theme().with_gallery());
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            h.shoot(&dir.join(name.replace("editor", "gallery")));
            // Cancel puts the built-in back for the next shot.
            crate::app::ui_kit::themes::install(&built_in.colors());
        }
    }

    /// The eye in the Theme Editor's header shows the gallery beside the
    /// rows, widening the window by the gallery's width, and hides it again,
    /// giving the width back.
    #[test]
    fn the_theme_editor_shows_and_hides_its_gallery() {
        use crate::app::shell::ThemeEditorWindow;
        let mut h = Harness::new();
        h.app.dialogs.open(ThemeEditorWindow::for_active_theme());
        h.idle(5);
        let window = |h: &Harness| {
            h.ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("theme_editor")))
                .expect("the editor's window")
        };
        // The toggle sits beside Close, in the header's band.
        let toggle = |h: &mut Harness| {
            let rect = window(h);
            let margin = h.ctx.global_style().spacing.window_margin;
            let target = egui::pos2(
                rect.right() - f32::from(margin.right) - 34.0,
                rect.top() + f32::from(margin.top) + 10.0,
            );
            for step in 1..=3 {
                h.frame(vec![pointer_at(target - egui::vec2(9.0 - 3.0 * step as f32, 0.0))]);
            }
            for pressed in [true, false] {
                h.frame(vec![egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            h.idle(6);
        };
        let narrow = window(&h).width();
        assert!(!h.painted_contains("Collapsing header"), "the gallery starts hidden");

        toggle(&mut h);
        assert!(h.painted_contains("Collapsing header"), "the gallery is shown");
        assert!(h.painted_contains("inherited"), "beside the rows");
        let wide = window(&h).width();
        assert!(
            (wide - narrow - 440.0).abs() < 4.0,
            "the window widens by the gallery: {narrow} to {wide}"
        );

        toggle(&mut h);
        assert!(!h.painted_contains("Collapsing header"), "the gallery is hidden");
        let back = window(&h).width();
        assert!((back - narrow).abs() < 4.0, "the width is given back: {narrow} to {back}");
    }

    /// The Theme Editor's Theme menu chooses the theme to use and edit: with
    /// edits it asks first, and Keep Editing keeps them; without, it switches.
    #[test]
    fn the_theme_editor_switches_themes() {
        use crate::app::shell::ThemeEditorWindow;
        use crate::app::ui_kit::themes::{self, BuiltIn, Token};
        // What the editor shows is read, not the installed theme, which other
        // tests' frames install over meanwhile.
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("theme-examples");
        themes::state::use_folder(folder);
        let mut h = Harness::new();
        h.app.model.prefs.follow_system_theme = false;
        h.app.model.prefs.dark_mode = false;
        h.app.model.prefs.light_theme = BuiltIn::Light.id().to_owned();
        h.idle(5);
        let mut editor = ThemeEditorWindow::for_active_theme();
        // fixed: an edit to lose
        let edited = egui::Color32::from_rgb(0xE8, 0x86, 0x2A);
        editor.edit_for_shot(Token::Accent, edited, Token::Accent);
        h.app.dialogs.open(editor);
        h.idle(5);
        assert!(h.painted_contains("#E8862A"), "the accent row shows the edit");

        let pick = |h: &mut Harness, current: &str, theme: &str| {
            h.click(current, 0);
            h.idle(3);
            h.click(theme, 0);
            h.idle(5);
        };
        let prompt = "Switching to Ember drops your unsaved edits.";
        pick(&mut h, "Light", "Ember (Dark)");
        assert!(h.painted_contains(prompt), "edits are asked about first");
        assert!(!h.app.model.prefs.dark_mode, "nothing is chosen yet");
        h.click("Keep Editing", 0);
        h.idle(5);
        assert!(!h.painted_contains(prompt));
        assert!(h.painted_contains("#E8862A"), "the edit is kept");
        assert!(!h.app.model.prefs.dark_mode);

        pick(&mut h, "Light", "Ember (Dark)");
        h.click("Drop Edits and Switch", 0);
        h.idle(5);
        assert!(h.app.model.prefs.dark_mode);
        assert_eq!(h.app.model.prefs.dark_theme, "ember");
        assert!(h.painted_contains("Theme Editor - Ember"));
        assert!(!h.painted_contains("#E8862A"), "the edit is dropped");
        assert!(h.painted_contains("#B4561E"), "Ember's own accent is shown");

        // Unedited, a theme picked is switched to at once.
        pick(&mut h, "Ember (Dark)", "Harbor (Light)");
        assert!(!h.app.model.prefs.dark_mode);
        assert_eq!(h.app.model.prefs.light_theme, "harbor");
        assert!(h.painted_contains("Theme Editor - Harbor"));
    }

    /// The browser handed its tables the keyword catalog by copying the whole thing into a
    /// fresh `Arc` — every keyword's name and colour, plus the removed-key list — once per
    /// frame, for a list that changes when the user edits it (the audit's WP01b-03, the
    /// sharing half of it).
    #[test]
    fn a_frame_borrows_the_keyword_catalog_instead_of_copying_it() {
        let (_kit, mut h, kit, alpha, beta) = keyword_kit("catalog-sharing");
        add_keyword(&mut h, kit, &alpha, "Field Tested");
        add_keyword(&mut h, kit, &beta, "Shared Catalog");
        // A folder pane on the folder the two tags are in, in table view: that is the pane
        // which takes the catalog for its rows' pills (the sidebar's tree does not).
        let ctx = h.ctx.clone();
        h.app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: std::path::PathBuf::from("objects"),
                label: "objects".into(),
                open_in_new_tab: true,
            },
            ctx,
        );
        for pane in h.app.views[kit].browser.folder_browsers.values_mut() {
            pane.mode = BrowserMode::Flat;
        }
        // Let the first frames settle: an edit marks the catalog dirty, and the frame that
        // writes the sidecar may copy it on its way, which is the edit's cost, not the
        // frame's.
        h.idle(4);
        assert!(
            h.painted_contains("Field Tested"),
            "the folder pane is not drawing the keyword its row carries, so the count below \
             proves nothing: {:?}",
            h.painted
        );

        let before = crate::core::keyword_catalog::catalog_clones();
        h.idle(12);
        assert_eq!(
            crate::core::keyword_catalog::catalog_clones(),
            before,
            "twelve idle frames of the browser copied the whole keyword catalog {} times to \
             put it where a frame could read it",
            crate::core::keyword_catalog::catalog_clones() - before
        );

        // The counter counts the copy an edit legitimately makes, and only makes it once
        // per edit rather than once per call...
        let held = std::sync::Arc::clone(&h.app.model.keyword_catalog);
        let before_edit = crate::core::keyword_catalog::catalog_clones();
        h.app.model.keyword_catalog_mut().ensure("Field Tested");
        h.app.model.keyword_catalog_mut().ensure("Second Addition");
        assert_eq!(
            crate::core::keyword_catalog::catalog_clones(),
            before_edit + 1,
            "an edit did not copy the catalog once while a frame was holding it, which means \
             the sharing above is not what saved the frames"
        );
        // ...and not at all when nothing else holds it, which is what an edit in a quiet
        // app costs.
        drop(held);
        let after_drop = crate::core::keyword_catalog::catalog_clones();
        h.app.model.keyword_catalog_mut().ensure("Third Addition");
        assert_eq!(
            crate::core::keyword_catalog::catalog_clones(),
            after_drop,
            "an edit still copies the catalog when nothing else holds it"
        );
        // The shared catalog is the same list, not a snapshot that went stale: the row's
        // keyword is still there, in the order the user gave it.
        assert_eq!(
            h.app.model.keyword_catalog.display("field tested"),
            "Field Tested",
            "reads through the `Arc` see the edits"
        );
    }

    /// A tag in a scratch kit, with the keywords that tests below give it.
    fn keyword_kit(name: &str) -> (LooseKit, Harness, KitId, String, String) {
        let kit = LooseKit::new(name, "halo3_mcc");
        kit.write_mcc("objects\\alpha", "scenery", |_| {});
        kit.write_mcc("objects\\beta", "scenery", |_| {});
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let started = Instant::now();
        while h.app.model.kits[h.app.model.active]
            .source
            .as_ref()
            .is_none_or(|source| source.entries.len() < 2)
        {
            h.frame(Vec::new());
            assert!(started.elapsed().as_secs() < 20, "the scratch kit's tags");
            std::thread::sleep(Duration::from_millis(5));
        }
        let active = h.app.model.active;
        let kit_id = h.app.model.kits[active].id;
        let key = |name: &str| {
            h.app.model.kits[active]
                .source
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .find(|entry| entry.display_path.contains(name))
                .unwrap()
                .key
                .clone()
        };
        let (alpha, beta) = (key("alpha"), key("beta"));
        (kit, h, kit_id, alpha, beta)
    }

    fn add_keyword(h: &mut Harness, kit: KitId, key: &str, keyword: &str) {
        let ctx = h.ctx.clone();
        h.app.apply_browser_command(
            BrowserCommand::AddKeyword { kit, key: key.to_owned(), keyword: keyword.to_owned() },
            &ctx,
        );
    }

    /// Manage Keywords lists keywords as typed, in the user's order; Search
    /// opens the kit's root in a folder window holding the keyword's pill and
    /// finds only the tag carrying it; a merge and a delete ask first.
    /// A keyword-scoped search box decides what to suggest by walking the kit's keywords
    /// and the whole shared catalog -- per frame, per word boundary, for every box on
    /// screen, gated on nothing (the audit's WP02b-02). Unfocused the decision cannot be
    /// acted on at all, so the walk is gated on the keyboard; focused, what is left must
    /// not grow with how many keywords the user has.
    #[test]
    fn a_search_box_walks_keywords_only_while_it_can_suggest() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("suggest-per-frame");
        add_keyword(&mut h, kit, &alpha, "Field Tested");
        for name in 0..24 {
            h.app.model.keyword_catalog_mut().ensure(&format!("Unrelated {name}"));
        }
        let measure = |h: &mut Harness, frames: usize| -> usize {
            let before = crate::core::keyword_catalog::keyword_key_builds();
            h.idle(frames);
            crate::core::keyword_catalog::keyword_key_builds() - before
        };

        let browser = &mut h.app.views[kit].browser;
        browser.search_scope.keywords = true;
        browser.filter = "field".to_owned();
        h.idle(4);
        assert!(
            h.painted_contains("field"),
            "the search box is not painted holding the word, so the counts below prove \
             nothing: {:?}",
            h.painted
        );
        let unfocused = measure(&mut h, 10);
        assert_eq!(
            unfocused,
            0,
            "ten idle frames with the box unfocused built {unfocused} lowercase keywords \
             deciding whether to suggest a keyword that could not be picked"
        );

        // With the keyboard the box does the work, and the amount of it does not follow
        // the size of the catalog.
        // The box holds the word, so its hint is not painted: click the word itself.
        h.click("field", 0);
        h.idle(3);
        assert!(
            h.painted_contains("Field Tested"),
            "no suggestion is offered while the box is focused, so the count below measures \
             nothing: {:?}",
            h.painted
        );
        let with_25 = measure(&mut h, 10);
        assert!(
            with_25 > 0,
            "the focused box builds nothing either, which means the gate shut the feature"
        );
        for name in 24..224 {
            h.app.model
                .keyword_catalog_mut()
                .ensure(&format!("Also Unrelated {name}"));
        }
        h.idle(3);
        let with_225 = measure(&mut h, 10);
        assert_eq!(
            with_225, with_25,
            "the same ten frames with nine times the keywords built {with_225} keys against \
             {with_25}: the walk still scales with the catalog"
        );
    }

    #[test]
    fn manage_keywords_searches_merges_and_asks_before_deleting() {
        let (_kit, mut h, kit, alpha, beta) = keyword_kit("manage-keywords");
        add_keyword(&mut h, kit, &alpha, "Mk Ready");
        add_keyword(&mut h, kit, &beta, "Mk Draft");
        let ctx = h.ctx.clone();
        let command = |h: &mut Harness, command: BrowserCommand| {
            h.app.apply_browser_command(command, &ctx);
            h.idle(3);
        };
        command(&mut h, BrowserCommand::SetKeywordColour {
            keyword: "mk ready".into(),
            colour: Some(crate::core::keyword_catalog::KeywordColour::Green),
        });
        h.app.dialogs.open(KeywordManager::new());
        h.idle(3);
        assert!(h.painted_contains("Manage Keywords"), "{:?}", h.painted);
        assert!(h.painted_contains("Mk Ready") && h.painted_contains("Mk Draft"));
        assert!(h.painted_contains("Add New Keyword"));
        let catalog = &h.app.model.keyword_catalog;
        let ready = catalog.position("mk ready").unwrap();
        let draft = catalog.position("mk draft").unwrap();
        assert!(ready < draft);
        command(&mut h, BrowserCommand::MoveKeyword { from: draft, to: ready });
        let keywords = ["mk ready".to_owned(), "mk draft".to_owned()];
        assert_eq!(h.app.model.keyword_catalog.ordered(&keywords), ["mk draft", "mk ready"]);

        // Search: a root folder window whose box holds the pill.
        command(&mut h, BrowserCommand::SearchKeyword("mk ready".into()));
        let root = h.app.views[kit]
            .browser
            .folder_browsers
            .values()
            .find(|pane| pane.rel_path.as_os_str().is_empty())
            .expect("a root folder window");
        assert_eq!(root.keyword_terms, ["mk ready"]);
        assert!(root.filter.is_empty() && root.search_scope.keywords);
        let started = Instant::now();
        loop {
            h.frame(Vec::new());
            let pane = h.app.views[kit]
                .browser
                .folder_browsers
                .values()
                .find(|pane| pane.rel_path.as_os_str().is_empty())
                .unwrap();
            // Flat lists every match beneath the root.
            let found: Vec<String> = pane.selection.rows.iter().map(|row| row.0.clone()).collect();
            if !found.is_empty() {
                assert_eq!(found, std::slice::from_ref(&alpha));
                break;
            }
            assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
            std::thread::sleep(Duration::from_millis(10));
        }

        // Renaming onto another keyword merges them, after asking.
        command(&mut h, BrowserCommand::RenameKeyword { old: "mk draft".into(), new: "MK READY".into() });
        assert!(h.painted_contains("Merge Keywords?"), "{:?}", h.painted);
        assert_eq!(h.app.model.kits[h.app.model.active].keywords.keywords(&beta), ["mk draft"]);
        h.click("Merge", 0);
        h.idle(3);
        let store = &h.app.model.kits[h.app.model.active].keywords;
        assert_eq!(store.keywords(&beta), ["mk ready"]);
        assert!(h.app.model.keyword_catalog.get("mk draft").is_none());
        assert_eq!(h.app.model.keyword_catalog.display("mk ready"), "Mk Ready");

        // A plain rename respells it, straight away.
        command(&mut h, BrowserCommand::RenameKeyword { old: "mk ready".into(), new: "Mk Done".into() });
        assert_eq!(h.app.model.kits[h.app.model.active].keywords.keywords(&alpha), ["mk done"]);
        let root = h.app.views[kit]
            .browser
            .folder_browsers
            .values()
            .find(|pane| pane.rel_path.as_os_str().is_empty())
            .unwrap();
        assert_eq!(root.keyword_terms, ["mk done"], "the search pill follows the rename");
        assert_eq!(h.app.model.keyword_catalog.colour("mk done"), Some(crate::core::keyword_catalog::KeywordColour::Green));

        // Delete asks, and Cancel keeps it.
        command(&mut h, BrowserCommand::DeleteKeyword("mk done".into()));
        assert!(h.painted_contains("Delete Keyword?"), "{:?}", h.painted);
        assert!(h.painted_contains("Remove \u{201c}Mk Done\u{201d} from every tag and folder"), "{:?}", h.painted);
        assert!(h.painted_contains("This editing kit") && h.painted_contains("2 tags and folders"), "{:?}", h.painted);
        h.click("Cancel", 0);
        h.idle(3);
        assert_eq!(h.app.model.kits[h.app.model.active].keywords.count_of("mk done"), 2);
        command(&mut h, BrowserCommand::DeleteKeyword("mk done".into()));
        h.click("Delete Keyword", 0);
        h.idle(3);
        assert_eq!(h.app.model.kits[h.app.model.active].keywords.count_of("mk done"), 0);
        assert!(h.app.model.keyword_catalog.get("mk done").is_none());
    }

    /// With Keywords ticked, a word typed in the search box suggests the
    /// keywords it matches; Tab makes the pick a pill, and Backspace in the
    /// empty box takes it off again.
    #[test]
    fn typing_a_keyword_in_the_search_box_makes_a_pill() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-pills");
        add_keyword(&mut h, kit, &alpha, "Sp Ready");
        h.app.views[kit].browser.search_scope.keywords = true;
        h.idle(2);
        let hint = h.app.views[kit].browser.search_scope.hint();
        h.click(&hint, 0);
        h.frame(vec![egui::Event::Text("sp re".to_owned())]);
        h.idle(2);
        assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
        press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        h.idle(2);
        let browser = &h.app.views[kit].browser;
        assert_eq!(browser.keyword_terms, ["sp ready"]);
        assert_eq!(browser.filter, "");
        assert!(h.painted_contains("Sp Ready"), "the pill: {:?}", h.painted);
        press_key(&mut h, egui::Key::Backspace, egui::Modifiers::NONE);
        h.idle(2);
        assert!(h.app.views[kit].browser.keyword_terms.is_empty());
    }

    /// Tab makes a pill of a keyword typed out in full, exactly as it is
    /// stored. The pick used to be inferred from the word changing, and a word
    /// typed in full does not change, so Tab did nothing at all.
    #[test]
    fn tab_makes_a_pill_of_a_keyword_typed_in_full() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-exact");
        add_keyword(&mut h, kit, &alpha, "Sp Ready");
        h.app.views[kit].browser.search_scope.keywords = true;
        h.idle(2);
        let hint = h.app.views[kit].browser.search_scope.hint();
        h.click(&hint, 0);
        h.frame(vec![egui::Event::Text("sp ready".to_owned())]);
        h.idle(2);
        assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
        press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        h.idle(2);
        let browser = &h.app.views[kit].browser;
        assert_eq!(browser.keyword_terms, ["sp ready"]);
        assert_eq!(browser.filter, "");
    }

    /// A pill picked with Tab after some free text leaves the caret at the end
    /// of that text. It used to land at the keyword's length into the text, so
    /// the next key went into the middle of a word.
    #[test]
    fn a_pill_picked_after_free_text_leaves_the_caret_at_the_end() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-caret");
        add_keyword(&mut h, kit, &alpha, "Sp Ready");
        h.app.views[kit].browser.search_scope.keywords = true;
        h.idle(2);
        let hint = h.app.views[kit].browser.search_scope.hint();
        h.click(&hint, 0);
        h.frame(vec![egui::Event::Text("the quick brown sp re".to_owned())]);
        h.idle(2);
        assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
        press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        h.idle(2);
        assert_eq!(h.app.views[kit].browser.keyword_terms, ["sp ready"]);
        h.frame(vec![egui::Event::Text("x".to_owned())]);
        h.idle(2);
        assert_eq!(h.app.views[kit].browser.filter, "the quick brownx");
    }

    /// Once a Tab pick has made a pill, the next Tab leaves the search box.
    /// Last frame's suggestion list used to linger, holding Tab in the box.
    #[test]
    fn tab_leaves_the_search_box_after_a_pick() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-tab-out");
        add_keyword(&mut h, kit, &alpha, "Sp Ready");
        h.app.views[kit].browser.search_scope.keywords = true;
        h.idle(2);
        let hint = h.app.views[kit].browser.search_scope.hint();
        h.click(&hint, 0);
        h.frame(vec![egui::Event::Text("sp re".to_owned())]);
        h.idle(2);
        press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        h.idle(2);
        assert_eq!(h.app.views[kit].browser.keyword_terms, ["sp ready"]);
        let field = h.ctx.memory(|memory| memory.focused());
        assert!(field.is_some(), "the box keeps the keyboard after the pick");
        press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        h.idle(2);
        assert_ne!(h.ctx.memory(|memory| memory.focused()), field, "the second Tab was swallowed");
    }

    /// Enter on a highlighted suggestion, and a click on one, make it a pill too. Both
    /// land in a frame where the box has just given up the keyboard, so a gate on focus
    /// alone drops them; only Tab, which keeps the focus, survived one.
    #[test]
    fn enter_or_a_click_on_a_suggestion_in_the_search_box_makes_a_pill() {
        let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-pick");
        add_keyword(&mut h, kit, &alpha, "Sp Ready");
        h.app.views[kit].browser.search_scope.keywords = true;
        h.idle(2);
        let hint = h.app.views[kit].browser.search_scope.hint();
        let type_word = |h: &mut Harness| {
            h.click(&hint, 0);
            h.frame(vec![egui::Event::Text("sp re".to_owned())]);
            h.idle(2);
            assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
        };

        type_word(&mut h);
        press_key(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
        press_key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
        h.idle(2);
        let browser = &h.app.views[kit].browser;
        assert_eq!(browser.keyword_terms, ["sp ready"], "Enter on the highlighted suggestion");
        assert_eq!(browser.filter, "");

        h.app.views[kit].browser.keyword_terms.clear();
        h.idle(2);
        type_word(&mut h);
        h.click("Sp Ready", 0);
        h.idle(2);
        let browser = &h.app.views[kit].browser;
        assert_eq!(browser.keyword_terms, ["sp ready"], "a click on the suggestion");
        assert_eq!(browser.filter, "");
    }

    /// Clicking a group's arrow opens it, as a folder's does: the row's own
    /// click once covered the arrow and nothing opened the group.
    #[test]
    fn clicking_a_group_opens_it() {
        let kit = LooseKit::new("groups-open", "halo3_mcc");
        for rel in ["objects/a/one", "objects/b/two", "objects/c/three"] {
            kit.write_mcc(rel, "scenery", |_| {});
        }
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.idle(2);
        let id = h.app.model.kits[h.app.model.active].id;
        let chevron = |h: &mut Harness, label: &str| {
            let rect = h.painted_rects.iter().find(|(t, _)| t == label).map(|(_, r)| *r).expect("label");
            let target = egui::pos2(rect.left() - 12.0, rect.center().y);
            let press = |pressed| egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![pointer_at(target)], vec![press(true)], vec![press(false)]] {
                h.frame(events);
            }
            h.idle(30);
        };
        h.idle(20);
        chevron(&mut h, "objects");
        assert!(h.painted.iter().any(|text| text == "b"), "{:?}", h.painted);
        h.app.views[id].browser.mode = BrowserMode::Groups;
        for _ in 0..40 { h.frame(Vec::new()); std::thread::sleep(Duration::from_millis(5)); }
        chevron(&mut h, "scenery");
        assert!(h.painted_contains("two.scenery"), "{:?}", h.painted);
    }

    /// Search results start with their folders closed and counted; opening
    /// one follows a lone path down until it branches, and clearing the
    /// search leaves the browser's own folders as they were.
    #[test]
    fn search_results_open_folder_by_folder() {
        let kit = LooseKit::new("search-folders", "halo3_mcc");
        for rel in [
            "objects\\characters\\brute\\zz_one",
            "objects\\characters\\brute\\zz_two",
            "objects\\characters\\elite\\zz_three",
            "scenarios\\solo\\zz_four",
            "objects\\plain",
        ] {
            kit.write_mcc(rel, "scenery", |_| {});
        }
        let mut h = Harness::new();
        kit.install(&mut h.app);
        h.idle(2);
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.views[id].browser.filter = "zz".into();
        let started = Instant::now();
        h.frame(Vec::new());
        while h.app.views[id].browser.filter_cache.tree.children.is_empty()
            || h.app.views[id].browser.filter_cache.is_searching()
        {
            assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        h.idle(2);
        let shown = |h: &Harness, text: &str| h.painted.iter().any(|painted| painted == text);
        assert!(shown(&h, "objects") && shown(&h, "3") && shown(&h, "1"), "{:?}", h.painted);
        assert!(!shown(&h, "characters") && !shown(&h, "solo"), "{:?}", h.painted);

        // scenarios holds one folder, so it opens through to the tag.
        h.click("scenarios", 0);
        h.idle(3);
        assert!(shown(&h, "solo") && h.painted_contains("zz_four"), "{:?}", h.painted);
        // objects holds only characters, which holds two folders: stop there.
        h.click("objects", 0);
        h.idle(3);
        assert!(shown(&h, "brute") && shown(&h, "elite"), "{:?}", h.painted);
        assert!(!h.painted_contains("zz_one"), "{:?}", h.painted);

        // Refining keeps what was opened.
        h.app.views[id].browser.filter = "zz_".into();
        let started = Instant::now();
        while !shown(&h, "brute") || h.app.views[id].browser.filter_cache.waiting_for_results() {
            assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }

        // Collapse All closes everything; clearing shows the plain tree.
        h.app.views[id].browser.open_all = Some(false);
        h.idle(3);
        assert!(!shown(&h, "characters"), "{:?}", h.painted);
        h.app.views[id].browser.filter.clear();
        h.idle(3);
        assert!(shown(&h, "objects") && !shown(&h, "characters"), "{:?}", h.painted);
        assert!(!shown(&h, "3"), "no counts outside a search: {:?}", h.painted);
    }
}
