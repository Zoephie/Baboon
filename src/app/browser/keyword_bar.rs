//! The keyword bar on a tag pane's header, and the keyword suggestions it and
//! the browser search box list as a word is typed.

use super::*;
use crate::app::editor::lost_focus_once;
use crate::app::shell::frame::pane_header::pane_header_input_stroke;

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
            KnownKeywords {
                keywords: &cx.model.kits[kit_index].keywords,
                catalog: &cx.model.keyword_catalog,
                existing,
            },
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
pub(in crate::app) fn keyword_list_holds_tab(ui: &Ui, draft_id: egui::Id, typed: &str) -> bool {
    !typed.trim().is_empty()
        && ui.data(|data| data.get_temp::<egui::Rect>(draft_id.with("suggestions")).is_some())
}

/// Drop a keyword field's suggestion list and its highlight.
pub(in crate::app) fn forget_keyword_suggestions(ui: &Ui, draft_id: egui::Id) {
    ui.data_mut(|data| {
        data.remove::<egui::Rect>(draft_id.with("suggestions"));
        data.remove::<String>(draft_id.with("suggestion_highlight"));
    });
}

/// Put a text field's caret after the last character of `text`, the field's
/// text as the caller has just rewritten it.
pub(in crate::app) fn place_caret_at_end(ctx: &egui::Context, field: egui::Id, text: &str) {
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
pub(in crate::app) struct KeywordSuggestionFrame {
    focused: bool,
    /// The pointer is pressing (or releasing) on last frame's list.
    pressing_list: bool,
    /// The field gave up the keyboard to Enter this frame.
    entered: bool,
}

impl KeywordSuggestionFrame {
    pub(in crate::app) fn read(ui: &Ui, draft_id: egui::Id, field: &egui::Response) -> Self {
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

    pub(in crate::app) fn live(&self) -> bool {
        self.focused || self.pressing_list || self.entered
    }
}

/// What the keyword suggestions gave this frame.
pub(in crate::app) enum KeywordPick {
    None,
    /// Picked with the pointer: added at once.
    Clicked(String),
    /// Highlighted with the arrow keys: Enter adds it instead of the draft.
    Highlighted(String),
    /// Filled in with Tab. The draft now holds it; the caller, which owns the
    /// field's text, places the caret.
    Completed(String),
}

/// Where [`draw_keyword_suggestions`] finds its keywords: the kit's store
/// (what is in use, and how often), the catalogue (how each is shown), and
/// those the item already has, which are not suggested again.
#[derive(Clone, Copy)]
pub(in crate::app) struct KnownKeywords<'a> {
    pub(in crate::app) keywords: &'a crate::core::keywords::KeywordStore,
    pub(in crate::app) catalog: &'a crate::core::keyword_catalog::KeywordCatalog,
    pub(in crate::app) existing: &'a [String],
}

/// Keywords already in use that match what is being typed, listed under the
/// keyword field while it has the keyboard, so a tag gets "brute" rather
/// than a new "brutes". Up and Down highlight one, Tab fills it in, and a
/// click adds it.
pub(in crate::app) fn draw_keyword_suggestions(
    ui: &mut Ui,
    draft_id: egui::Id,
    field: &egui::Response,
    field_rect: egui::Rect,
    known: KnownKeywords<'_>,
    draft: &mut String,
) -> KeywordPick {
    let KnownKeywords { keywords, catalog, existing } = known;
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
