//! The Strings tab test harness: a [`Panel`] drawing the tab over frames, and its helpers.

use super::*;
use crate::core::bundled::locate_definitions_root;

/// A Halo 3 string list holding `texts` as English, ids `s0`, `s1`, …
pub(super) fn string_list_tag(texts: &[&str]) -> TagFile {
    let ids: Vec<String> = (0..texts.len()).map(|index| format!("s{index}")).collect();
    let pairs: Vec<(&str, &str)> = ids.iter().map(String::as_str).zip(texts.iter().copied()).collect();
    string_list_tag_with_ids(&pairs)
}

/// A Halo 3 string list holding each `(id, text)` with `text` as English;
/// each entry has as many languages as the list does. Written whole, as a
/// tag on disk is, so ids may repeat: an edit refuses a duplicate id, but a
/// shipped or hand-made tag can hold one.
pub(super) fn string_list_tag_with_ids(texts: &[(&str, &str)]) -> TagFile {
    let path = locate_definitions_root().join("halo3_mcc/multilingual_unicode_string_list.json");
    let mut tag = TagFile::new(path).unwrap();
    let mut list = strings::read_string_list(&tag).unwrap();
    list.entries = texts
        .iter()
        .map(|(id, text)| {
            let mut entry = list.new_entry();
            entry.texts[0] = Some((*text).to_owned());
            entry.id = Some((*id).to_owned());
            entry
        })
        .collect();
    strings::write_string_list(&mut tag, &list).unwrap();
    tag
}

/// Find's render snapshot for `query` in the test string list `tag_key`
/// (scope `test`, Halo 3, multilingual): `kind` is its one matching cell,
/// `active` the jump it shows, and `languages` the list's languages.
pub(super) fn find_snapshot(
    query: &str,
    tag_key: &str,
    kind: FindTargetKind,
    active: Option<FindOccurrence>,
    languages: &[&str],
) -> Arc<FindRenderSnapshot> {
    Arc::new(FindRenderSnapshot {
        query: query.to_owned(), match_case: false, whole_word: false, active,
        matching_cells: Arc::new([(tag_key.to_owned(), String::new(), kind)].into_iter().collect()),
        string_context: Some(std::sync::Arc::new(StringFindContext { selected: BTreeSet::new(), kit: KitId(1), tag_key: tag_key.to_owned(),
            scope: "test".to_owned(), game: Some(GameId::Halo3), definitions_root: None, language: 0,
            languages: languages.iter().map(|language| (*language).to_owned()).collect(), has_ids: true, editor_active: true })),
        filter_results: true,
    })
}

/// Draws the Strings tab over frames on one context, as a pane does.
pub(super) struct Panel {
    pub(super) ctx: egui::Context,
    pub(super) tag: TagFile,
    pub(super) sinks: EditSinks,
    pub(super) editable: bool,
    pub(super) hud_usage: super::super::hud_messages::HudMessageUsage,
    pub(super) expert: bool,
    pub(super) checkboxes: bool,
    pub(super) wrap_text: bool,
    pub(super) time: f64,
    /// A reload replaces the document but keeps the pane's scope.
    pub(super) document_revision: u64,
    pub(super) content_revision: u64,
    pub(super) kit_generation: u64,
    pub(super) render_method_epoch: u64,
    pub(super) scope: &'static str,
    /// The id of string 0's English text box.
    pub(super) text_id: Option<egui::Id>,
    /// Find's matches to mark on the scroll bar, and the active one.
    pub(super) find_marks: Option<(Vec<FindOccurrence>, Option<usize>)>,
}

pub(super) struct Frame {
    pub(super) copied: String,
    pub(super) cursor: egui::CursorIcon,
    pub(super) texts: Vec<String>,
    pub(super) text_rects: Vec<(String, egui::Rect)>,
    pub(super) grabber_dots: Vec<egui::Pos2>,
    pub(super) row_borders: Vec<Color32>,
    pub(super) row_fill_bounds: Vec<egui::Rect>,
    pub(super) row_border_clips: Vec<egui::Rect>,
    pub(super) lines: Vec<([egui::Pos2; 2], Stroke)>,
    pub(super) occluded_drop_lines: usize,
    pub(super) orders: Vec<Vec<usize>>,
    pub(super) selected: BTreeSet<usize>,
    pub(super) text_backgrounds: Vec<Color32>,
    pub(super) text_colours: Vec<(String, Vec<Color32>)>,
    pub(super) pink: bool,
    pub(super) edits: Vec<StringListEdit>,
    /// Rects painted, with their fills.
    pub(super) rects: Vec<(egui::Rect, Color32)>,
    pub(super) image_rects: Vec<egui::Rect>,
    /// The colour picker a click asked for.
    pub(super) colour_picker: Option<MaterialColorPopup>,
    pub(super) row_request: Option<RowRequest>,
}

impl Panel {
    pub(super) fn new(texts: &[&str]) -> Self {
        Self {
            ctx: egui::Context::default(),
            tag: string_list_tag(texts),
            sinks: EditSinks::default(),
            editable: true,
            hud_usage: Default::default(),
            expert: false,
            checkboxes: false,
            wrap_text: false,
            time: 0.0,
            document_revision: 1,
            content_revision: 1,
            kit_generation: 1,
            render_method_epoch: 1,
            scope: "test",
            text_id: None,
            find_marks: None,
        }
    }

    pub(super) fn frame(&mut self, mut events: Vec<egui::Event>) -> Frame {
        self.time += 0.1;
        let hud_usage = self.hud_usage;
        let expert = self.expert;
        let mut edits = Vec::new();
        let mut text_id = None;
        let mut colour_picker = None;
        let mut orders = Vec::new();
        let mut selected = BTreeSet::new();
        let mut row_request = None;
        let document_revision=self.document_revision;
        let revision=DrawRevision{document:document_revision,edit:self.content_revision,kit_generation:self.kit_generation,render_method_epoch:self.render_method_epoch};
        let scope=self.scope;
        let (tag, sinks, editable, checkboxes, wrap_text) = (&self.tag, &mut self.sinks, self.editable, &mut self.checkboxes, &mut self.wrap_text);
        let find_marks = &self.find_marks;
        let modifiers = events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton { modifiers, .. } | egui::Event::Key { modifiers, .. }
            | egui::Event::ModifiersChanged(modifiers) => Some(*modifiers),
            _ => None,
        }).unwrap_or_default();
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let input = crate::app::loose_fixture::screen(events, self.time);
        let output = crate::app::run_ui_test(&self.ctx, input, |ui| {
            let game = if tag.group().tag == strings::HUD_GROUP { GameId::HaloCe } else { GameId::Halo3 };
            let tag_key = if tag.group().tag == strings::HUD_GROUP { "strings.hud_message_text" } else { "strings.multilingual_unicode_string_list" };
            let mut edit = FieldEditContext::read_only(sinks, scope, tag_key);
            edit.root = Some(tag.root());
            edit.game = Some(game);
            edit.editable = editable;
            edit.string_list.has_focus = true;
            edit.hud_message_usage = hud_usage;
            edit.expert_mode = expert;
            edit.string_list.checkboxes = *checkboxes;
            edit.string_list.wrap_text = *wrap_text;
            edit.rows.find_marks = find_marks.as_ref().map(|(occurrences, active)| FindScrollMarks { occurrences, generation: 0, active: *active });
            edit.string_list.document = Some(row_clipboard::RowDocument { kit: KitId(1), key: edit.tag_key.to_owned(), id: document_revision });
            edit.buffers.begin_pass(crate::app::ui_kit::frame_pass(ui.ctx()));
            draw_string_list_tag(ui, tag, revision, Some(game), expert, &mut edit);
            *checkboxes = edit.string_list.checkboxes;
            *wrap_text = edit.string_list.wrap_text;
            selected = ui.data(|data| data.get_temp::<StringListView>(edit.widget_id("string list view"))).unwrap().selected;
            orders.extend(edit.ops.block_ops.drain(..).filter_map(|op| match op.kind {
                crate::core::document::ops::BlockOpKind::Reorder { order } => Some(order),
                _ => None,
            }));
            assert!(edit.ops.string_list_ops.iter().all(|op| op.game == Some(game)), "each op names its game");
            edits.extend(edit.ops.string_list_ops.drain(..).map(|op| op.edit));
            row_request = edit.out.string_row_request.take();
            let key = format!("{}|strings|0|0", edit.tag_key);
            text_id = Some(edit.widget_id(("string text", &key)));
            colour_picker = edit.out.color_request.take();
        });
        self.text_id = text_id;
        let mut texts = Vec::new();
        let mut text_rects = Vec::new();
        let mut grabber_dots = Vec::new();
        let mut row_borders = Vec::new();
        let mut row_border_clips = Vec::new();
        let mut lines = Vec::new();
        let mut text_backgrounds = Vec::new();
        let mut text_colours = Vec::new();
        let mut pink = false;
        let mut rects = Vec::new();
        let mut row_fill_bounds = Vec::new();
        let mut image_rects = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::LineSegment { points, stroke } = &clipped.shape { lines.push((*points, *stroke)); }
            match &clipped.shape {
                egui::Shape::Text(text) => {
                    texts.push(text.galley.text().to_owned());
                    text_colours.push((text.galley.text().to_owned(), text.galley.job.sections.iter().map(|section|section.format.color).collect()));
                    text_backgrounds.extend(text.galley.job.sections.iter().map(|section| section.format.background));
                    text_rects.push((text.galley.text().to_owned(), egui::Rect::from_min_size(text.pos, text.galley.size())));
                }
                egui::Shape::Mesh(mesh) => image_rects.push(mesh.calc_bounds()),
                egui::Shape::Rect(rect) => {
                    if rect.brush.is_some() { image_rects.push(rect.rect); }
                    pink |= rect.fill == invalid_value_fill();
                    rects.push((rect.rect, rect.fill));
                    if rect.rect.height() <= ROW_HEIGHT + 8.0 && rect.rect.width() > 20.0 && rect.fill != Color32::TRANSPARENT {
                        row_fill_bounds.push(rect.rect.intersect(clipped.clip_rect));
                    }
                }
                egui::Shape::Circle(circle) if (circle.radius - 1.2).abs() < 0.01 => grabber_dots.push(circle.center),
                egui::Shape::LineSegment { stroke, .. } if (stroke.width - 1.6).abs() < 0.01 => {
                    row_borders.push(stroke.color);
                    row_border_clips.push(clipped.clip_rect);
                }
                _ => {}
            }
        }
        let occluded_drop_lines = output.shapes.iter().enumerate().filter(|(index, clipped)| {
            let egui::Shape::LineSegment { points, stroke } = &clipped.shape else { return false; };
            if (stroke.width-2.0).abs()>0.01 || stroke.color!=self.ctx.global_style().visuals.selection.stroke.color
                || points[1].x-points[0].x<600.0 { return false; }
            let centre = (points[0]+points[1].to_vec2())*0.5;
            output.shapes[index+1..].iter().any(|later| {
                let egui::Shape::Rect(rect) = &later.shape else { return false; };
                rect.fill.a()>0 && [-0.75,0.75].iter().any(|dy| {
                    let sample = centre+Vec2::new(0.0,*dy);
                    rect.rect.contains(sample) && later.clip_rect.contains(sample)
                })
            })
        }).count();
        Frame {
            copied: crate::app::copied_text(&output.platform_output), cursor: output.platform_output.cursor_icon,
            texts, text_rects, grabber_dots, row_borders, row_fill_bounds, row_border_clips, lines, occluded_drop_lines,
            orders, selected, text_backgrounds, text_colours, pink, edits, rects, image_rects, colour_picker, row_request,
        }
    }

    /// Focus string 0's text, with the cursor at its end.
    pub(super) fn focus_first_text(&mut self, chars: usize) {
        let id = self.text_id.expect("drawn");
        self.ctx.memory_mut(|memory| memory.request_focus(id));
        let mut state = egui::TextEdit::load_state(&self.ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(chars))));
        egui::TextEdit::store_state(&self.ctx, id, state);
    }
}

pub(super) fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
}

pub(super) fn text(text: &str) -> egui::Event {
    egui::Event::Text(text.to_owned())
}

/// A pointer x inside the text column of the [`Panel`]'s table, clear of
/// its grip, index and id cells.
pub(super) const TEXT_X: f32 = 850.0;

/// The id the [`Panel`]'s string list (scope `test`) keeps its view under.
pub(super) fn panel_view_id() -> egui::Id {
    string_list_view_id("test", "strings.multilingual_unicode_string_list")
}

/// The id the [`Panel`]'s string list (scope `test`) keeps its decoded list
/// under, as `cached_list` stores it.
pub(super) fn panel_cache_id() -> egui::Id {
    crate::app::editor::field_widget_id("test", "strings.multilingual_unicode_string_list", "string list cache")
}

/// The centre of the row grabber (its six dots) nearest `y`.
pub(super) fn grabber_near(frame: &Frame, y: f32) -> egui::Pos2 {
    frame.grabber_dots.as_chunks::<6>().0.iter()
        .map(|dots| egui::pos2(dots.iter().map(|p| p.x).sum::<f32>() / 6.0, dots.iter().map(|p| p.y).sum::<f32>() / 6.0))
        .min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs()))
        .expect("a row grabber")
}

pub(super) fn set_display(panel: &Panel, grouped: bool, sort: StringSort, descending: bool, expanded: &[&str]) {
    let id = panel_view_id();
    let mut view = panel.ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap();
    view.grouped = Some(grouped); view.sort = sort; view.descending = descending;
    view.expanded = expanded.iter().map(|prefix| (*prefix).to_owned()).collect();
    panel.ctx.data_mut(|data| data.insert_temp(id, view));
}
pub(super) fn named_panel(ids: &[&str]) -> Panel {
    let texts: Vec<_> = ids.iter().map(|_| "Message text").collect();
    let mut panel = Panel::new(&texts);
    Baboon::configure_context(&panel.ctx);
    let edits: Vec<_> = ids.iter().enumerate().map(|(index,id)| StringListEdit::SetId { index, id: (*id).to_owned() }).collect();
    strings::apply_string_list_edits(&mut panel.tag, None, &edits).unwrap();
    panel.frame(vec![]);
    panel
}
pub(super) fn text_position(frame: &Frame, label: &str) -> egui::Pos2 {
    frame.text_rects.iter().find(|(text,_)|text==label).unwrap_or_else(||panic!("{label}: {:?}",frame.texts)).1.center()
}
pub(super) fn checkbox_position(frame: &Frame, label: &str) -> egui::Pos2 {
    let y = text_position(frame,label).y;
    frame.rects.iter().map(|(rect,_)|rect).find(|rect|
        (rect.center().y-y).abs()<2.0 && (12.0..=20.0).contains(&rect.width())
        && (rect.width()-rect.height()).abs()<1.0).expect("group checkbox").center()
}
