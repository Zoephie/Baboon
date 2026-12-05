use super::*;
use crate::core::bundled::locate_definitions_root;

#[test]
fn a_find_range_inside_a_character_selects_nothing_rather_than_panicking() {
    assert_eq!(match_char_range("héllo", &(0..3)), Some((0, 2)));
    assert_eq!(match_char_range("héllo", &(0..2)), None);
    assert_eq!(match_char_range("abc", &(1..9)), None);
}

/// With Wrap Text on, an edit lays out again only the strings whose text
/// changed, even when entries shift; a width change lays out all of them.
#[test]
fn a_wrapped_list_relays_only_the_strings_an_edit_changed() {
    let layout = |revision: u64, width: f32| WrapLayout {
        revision: RevisionKey::from((1, revision, 0, 0)),
        language: 0,
        widths: vec![40.0, width],
        font: egui::FontId::monospace(12.0),
        pixels_per_point: 1.0,
    };
    let keys = |texts: &[&str]| texts.iter().map(|text| wrap_key(text, None)).collect::<Vec<_>>();
    let mut measured = Vec::new();
    let first = wrapped_rows(None, layout(1, 300.0), keys(&["a", "bb", "ccc"]), |index| {
        measured.push(index);
        20.0 + index as f32
    });
    assert_eq!(measured, vec![0, 1, 2]);
    assert_eq!(first.heights, vec![20.0, 21.0, 22.0]);

    // "bb" edited and a new string inserted before "ccc".
    measured.clear();
    let edited = wrapped_rows(Some(&first), layout(2, 300.0), keys(&["a", "BB!", "new", "ccc"]), |index| {
        measured.push(index);
        50.0
    });
    assert_eq!(measured, vec![1, 2], "only the changed and the new strings are measured");
    assert_eq!(edited.heights, vec![20.0, 50.0, 50.0, 22.0]);

    measured.clear();
    let _ = wrapped_rows(Some(&edited), layout(2, 200.0), keys(&["a", "BB!", "new", "ccc"]), |index| {
        measured.push(index);
        30.0
    });
    assert_eq!(measured, vec![0, 1, 2, 3], "a new width measures everything");
}

/// A Halo 3 string list holding `texts` as English, ids `s0`, `s1`, …
fn string_list_tag(texts: &[&str]) -> TagFile {
    let path = locate_definitions_root().join("halo3_mcc/multilingual_unicode_string_list.json");
    let mut tag = TagFile::new(path).unwrap();
    let entries = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let mut texts = vec![None; 12];
            texts[0] = Some((*text).to_owned());
            StringEntry { id: Some(format!("s{index}")), texts }
        })
        .collect();
    strings::apply_string_list_edits(&mut tag, None, &[StringListEdit::Insert { at: 0, entries }]).unwrap();
    tag
}

/// Draws the Strings tab over frames on one context, as a pane does.
struct Panel {
    ctx: egui::Context,
    tag: TagFile,
    sinks: EditSinks,
    editable: bool,
    hud_usage: super::super::hud_messages::HudMessageUsage,
    expert: bool,
    checkboxes: bool,
    wrap_text: bool,
    time: f64,
    /// A reload replaces the document but keeps the pane's scope.
    document_revision: u64,
    content_revision: u64,
    kit_generation: u64,
    render_method_epoch: u64,
    scope: &'static str,
    /// The id of string 0's English text box.
    text_id: Option<egui::Id>,
    /// Find's matches to mark on the scroll bar, and the active one.
    find_marks: Option<(Vec<FindOccurrence>, Option<usize>)>,
}

struct Frame {
    copied: String,
    cursor: egui::CursorIcon,
    texts: Vec<String>,
    text_rects: Vec<(String, egui::Rect)>,
    grabber_dots: Vec<egui::Pos2>,
    row_borders: Vec<Color32>,
    row_fill_bounds: Vec<egui::Rect>,
    row_border_clips: Vec<egui::Rect>,
    lines: Vec<([egui::Pos2; 2], Stroke)>,
    occluded_drop_lines: usize,
    orders: Vec<Vec<usize>>,
    selected: BTreeSet<usize>,
    text_backgrounds: Vec<Color32>,
    text_colours: Vec<(String, Vec<Color32>)>,
    pink: bool,
    edits: Vec<StringListEdit>,
    /// Rects painted, with their fills.
    rects: Vec<(egui::Rect, Color32)>,
    image_rects: Vec<egui::Rect>,
    /// The colour picker a click asked for.
    colour_picker: Option<MaterialColorPopup>,
    row_request: Option<RowRequest>,
}

impl Panel {
    fn new(texts: &[&str]) -> Self {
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

    fn frame(&mut self, mut events: Vec<egui::Event>) -> Frame {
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
        let revision=(document_revision,self.content_revision,self.kit_generation,self.render_method_epoch);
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
            edit.string_list_has_focus = true;
            edit.hud_message_usage = hud_usage;
            edit.expert_mode = expert;
            edit.string_list_checkboxes = *checkboxes;
            edit.string_list_wrap_text = *wrap_text;
            edit.find_marks = find_marks.as_ref().map(|(occurrences, active)| FindScrollMarks { occurrences, generation: 0, active: *active });
            edit.string_row_document = Some(row_clipboard::RowDocument { kit: KitId(1), key: edit.tag_key.to_owned(), id: document_revision });
            edit.buffers.begin_pass(ui.ctx().cumulative_pass_nr());
            draw_string_list_tag(ui, tag, revision, Some(game), expert, &mut edit);
            *checkboxes = edit.string_list_checkboxes;
            *wrap_text = edit.string_list_wrap_text;
            selected = ui.data(|data| data.get_temp::<StringListView>(edit.widget_id("string list view"))).unwrap().selected;
            orders.extend(edit.block_ops.drain(..).filter_map(|op| match op.kind {
                crate::core::document::ops::BlockOpKind::Reorder { order } => Some(order),
                _ => None,
            }));
            assert!(edit.string_list_ops.iter().all(|op| op.game == Some(game)), "each op names its game");
            edits.extend(edit.string_list_ops.drain(..).map(|op| op.edit));
            row_request = edit.string_row_request.take();
            let key = format!("{}|strings|0|0", edit.tag_key);
            text_id = Some(edit.widget_id(("string text", &key)));
            colour_picker = edit.color_request.take();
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
        Frame { copied: crate::app::copied_text(&output.platform_output), cursor: output.platform_output.cursor_icon, texts, text_rects, grabber_dots, row_borders, row_fill_bounds, row_border_clips, lines, occluded_drop_lines, orders, selected, text_backgrounds, text_colours, pink, edits, rects, image_rects, colour_picker, row_request }
    }

    /// Focus string 0's text, with the cursor at its end.
    fn focus_first_text(&mut self, chars: usize) {
        let id = self.text_id.expect("drawn");
        self.ctx.memory_mut(|memory| memory.request_focus(id));
        let mut state = egui::TextEdit::load_state(&self.ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(chars))));
        egui::TextEdit::store_state(&self.ctx, id, state);
    }
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
}

fn text(text: &str) -> egui::Event {
    egui::Event::Text(text.to_owned())
}

#[test]
fn hud_table_uses_native_names_and_rejects_unknown_runtime_tokens() {
    let mut panel = Panel::new(&[]);
    panel.tag = TagFile::new_classic(locate_definitions_root().join("haloce_mcc/hud_message_text.json"), blam_tags::classic::ClassicEngine::HaloCe).unwrap();
    strings::apply_string_list_edits(&mut panel.tag, Some(GameId::HaloCe), &[StringListEdit::Insert { at: 0, entries: vec![StringEntry { id: Some("pickup".into()), texts: vec![Some("Hold %{18}|n%{32}".into())] }] }]).unwrap();
    let frame = panel.frame(Vec::new());
    for label in ["Index", "Name", "Text", "pickup", "Hold %action|n%custom-1"] {
        assert!(frame.texts.iter().any(|text| text == label), "{label} missing: {:?}", frame.texts);
    }
    assert!(!frame.pink);
    panel.focus_first_text("Hold %action|n%custom-1".len());
    let frame = panel.frame(vec![text(" %bogus")]);
    assert!(frame.pink, "invalid HUD tokens stay visibly editable");
    let frame = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(frame.edits.is_empty());
}

#[test]
fn hud_index_safety_banner_and_reorder_controls_follow_usage_and_expert_mode() {
    use super::super::hud_messages::HudMessageUsage;
    let mut panel = Panel::new(&[]);
    panel.tag = TagFile::new_classic(locate_definitions_root().join("haloce_mcc/hud_message_text.json"), blam_tags::classic::ClassicEngine::HaloCe).unwrap();
    strings::apply_string_list_edits(&mut panel.tag, Some(GameId::HaloCe), &[StringListEdit::Insert { at:0, entries:vec![StringEntry {id:Some("pickup".into()),texts:vec![Some("Hold %{18}".into())]}] }]).unwrap();
    panel.hud_usage = HudMessageUsage::Global;
    let frame = panel.frame(Vec::new());
    assert!(frame.texts.iter().any(|s| s.contains("Global HUD prompts use fixed indexes")));
    assert!(frame.grabber_dots.is_empty());
    assert!(!frame.texts.iter().any(|s| s == "Add String"));
    panel.focus_first_text("Hold %action".len());
    panel.frame(vec![text(" to pick up")]);
    let frame = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(frame.edits.iter().any(|op| matches!(op,StringListEdit::SetText {text,..} if text == "Hold %{18} to pick up")));
    panel.expert = true;
    let frame = panel.frame(Vec::new());
    assert!(!frame.grabber_dots.is_empty());
    assert!(frame.texts.iter().any(|s| s == "Add String"));
    assert!(frame.texts.iter().any(|s| s.contains("Global HUD prompts use fixed indexes")));
    panel.expert = false;
    panel.hud_usage = HudMessageUsage::Mission;
    let frame = panel.frame(Vec::new());
    assert!(!frame.grabber_dots.is_empty());
    assert!(frame.texts.iter().any(|s| s.contains("recompile the referencing scenario")));
    panel.hud_usage = HudMessageUsage::Unknown;
    let frame = panel.frame(Vec::new());
    assert!(frame.texts.iter().any(|s| s.contains("usage could not be determined")));
}

#[test]
fn hud_duplicate_names_fit_the_engine_field_and_remain_unique() {
    let name = "n".repeat(31);
    let mut taken = BTreeSet::from([name.clone()]);
    let first = unused_copy_id(&name, &mut taken, Storage::HudMessages);
    let second = unused_copy_id(&name, &mut taken, Storage::HudMessages);
    assert_ne!(first, second);
    strings::validate_hud_name(&first).unwrap(); strings::validate_hud_name(&second).unwrap();
}

#[test]
fn glyphs_show_by_name_and_line_breaks_escaped() {
    let mut panel = Panel::new(&["Press \u{E100}\r\nto go", "News & Updates", "\u{E45B}", "\u{E453}_forward"]);
    let frame = panel.frame(Vec::new());
    // Every glyph by its name; a name followed by text that would make a
    // longer one by code point.
    for shown in ["Press &a_button\\r\\nto go", "News && Updates", "&stick_move_forward", "&U+E453_forward", "English", "4 strings · 0 selected"] {
        assert!(frame.texts.iter().any(|text| text.trim() == shown), "{shown:?} not in {:?}", frame.texts);
    }
    assert!(!frame.pink, "every text reads back");
}

/// Find's matches are marked along the table's scroll bar where their
/// rows are, the active one in its own colour.
#[test]
fn find_marks_matching_strings_along_the_scroll_bar() {
    let texts: Vec<String> = (0..200).map(|index| format!("line {index}")).collect();
    let mut panel = Panel::new(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    let hit = |index| FindOccurrence {
        tag_key: "strings.multilingual_unicode_string_list".to_owned(),
        field_path: String::new(),
        kind: FindTargetKind::StringText { index, language: 0 },
        text: "line".into(),
        range: 0..4,
    };
    panel.frame(Vec::new());
    let unmarked = panel.frame(Vec::new());
    assert!(!unmarked.rects.iter().any(|(_, fill)| *fill == search_match_bg()));
    // A match in another language doesn't mark the language shown.
    let mut other = hit(100);
    other.kind = FindTargetKind::StringText { index: 100, language: 1 };
    panel.find_marks = Some((vec![hit(10), other, hit(150)], Some(2)));
    let frame = panel.frame(Vec::new());
    let marks: Vec<egui::Rect> = frame.rects.iter().filter(|(_, fill)| *fill == search_match_bg()).map(|(rect, _)| *rect).collect();
    let active: Vec<egui::Rect> = frame.rects.iter().filter(|(_, fill)| *fill == search_active_match_bg()).map(|(rect, _)| *rect).collect();
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert!(marks[0].top() < marks[1].top());
    assert_eq!(active, vec![marks[1]], "the active match over its own mark");
    let width = panel.ctx.global_style().spacing.scroll.bar_width;
    assert!(marks.iter().all(|mark| mark.width() == width && mark.height() >= 2.0));
    // String 150 of 200 sits about three quarters of the way down.
    let track = frame.rects.iter().map(|(rect, _)| *rect)
        .filter(|rect| rect.x_range() == marks[0].x_range() && rect.height() > 100.0)
        .max_by(|a, b| a.height().total_cmp(&b.height())).expect("the bar's track");
    let share = (marks[1].center().y - track.top()) / track.height();
    assert!((0.7..0.8).contains(&share), "{share}");
    panel.find_marks = None;
    assert!(!panel.frame(Vec::new()).rects.iter().any(|(_, fill)| *fill == search_match_bg()));
}

#[test]
fn string_find_reveals_language_highlights_and_filters_without_changing_checks() {
    let mut panel = Panel::new(&["One", "Two"]);
    strings::apply_string_list_edits(&mut panel.tag, Some(GameId::Halo3), &[StringListEdit::SetText {
        index: 1, language: 1, text: "Trouver".to_owned(),
    }]).unwrap();
    panel.frame(Vec::new());
    let key = "strings.multilingual_unicode_string_list";
    let view_id = egui::Id::unique(("field_edit", "test", key, "string list view"));
    let mut view = panel.ctx.data(|data| data.get_temp::<StringListView>(view_id)).unwrap();
    view.selected = BTreeSet::from([0, 1]);
    panel.ctx.data_mut(|data| data.insert_temp(view_id, view));
    let hit = FindOccurrence { tag_key: key.to_owned(), field_path: String::new(), text: "Trouver".into(), range: 0..7,
        kind: FindTargetKind::StringText { index: 1, language: 1 } };
    let snapshot = Arc::new(FindRenderSnapshot {
        query: "Trouver".to_owned(), match_case: false, whole_word: false, active: Some(hit.clone()),
        matching_cells: Arc::new([(key.to_owned(), String::new(), hit.kind)].into_iter().collect()),
        string_context: Some(StringFindContext { selected: BTreeSet::new(), kit: KitId(1), tag_key: key.to_owned(), scope: "test".to_owned(),
            game: Some(GameId::Halo3), definitions_root: None, language: 0,
            languages: vec!["English".to_owned(), "Japanese".to_owned()], has_ids: true, editor_active: true }),
        filter_results: true,
    });
    panel.ctx.data_mut(|data| {
        data.insert_temp(find_render_snapshot_id(), snapshot);
        data.insert_temp(string_find_jump_id("test", key), hit);
    });
    let found = panel.frame(Vec::new());
    assert_eq!(found.selected, BTreeSet::from([0, 1]));
    assert!(found.texts.iter().any(|text| text == "Trouver"));
    assert!(!found.texts.iter().any(|text| text == "s0"));
    assert!(found.texts.iter().any(|text| text == "1 of 2 strings · 2 selected (1 hidden)"), "{:?}", found.texts);
    assert!(found.text_backgrounds.contains(&Color32::from_rgb(255, 168, 38)));
    let view = panel.ctx.data(|data| data.get_temp::<StringListView>(view_id)).unwrap();
    assert_eq!(view.language, 1);
    panel.ctx.data_mut(|data| data.remove::<Arc<FindRenderSnapshot>>(find_render_snapshot_id()));
    let restored = panel.frame(Vec::new());
    assert!(restored.texts.iter().any(|text| text == "s0"));
    assert_eq!(restored.selected, BTreeSet::from([0, 1]));
}

#[test]
fn string_row_checkboxes_accumulate_selection_and_select_all() {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.checkboxes = true;
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let checkbox_at = |frame: &Frame, label: &str| {
        let y = frame.text_rects.iter().find(|(text, _)| text == label).unwrap().1.center().y;
        frame.rects.iter().map(|(rect, _)| rect).find(|rect| {
            (rect.center().y - y).abs() < 2.0 && (12.0..=20.0).contains(&rect.width()) && (rect.width() - rect.height()).abs() < 1.0
        }).expect("checkbox on the index row").center()
    };
    let first = checkbox_at(&frame, "0");
    let third = checkbox_at(&frame, "2");
    click_at(&mut panel, first);
    let selected = click_at(&mut panel, third);
    assert_eq!(selected.selected, BTreeSet::from([0, 2]));
    let all = checkbox_at(&selected, "Index");
    assert_eq!(click_at(&mut panel, all).selected, BTreeSet::from([0, 1, 2]));
    assert!(click_at(&mut panel, all).selected.is_empty());
}

#[test]
fn dragging_a_string_row_queues_a_reorder() {
    for unfinished in [false, true] {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.frame(Vec::new());
    if unfinished {
        panel.focus_first_text(3);
        panel.frame(Vec::new());
        panel.frame(vec![text("&not_a_glyph")]);
    }
    let frame = panel.frame(Vec::new());
    let handle = frame.grabber_dots[0] + Vec2::new(2.5, 6.0);
    let target = frame.text_rects.iter().find(|(text, _)| text == "Three").unwrap().1.center() + Vec2::new(0.0, 12.0);
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    panel.frame(vec![egui::Event::PointerMoved(handle), pointer(handle, true)]);
    panel.frame(vec![egui::Event::PointerMoved(handle + Vec2::new(0.0, 12.0))]);
    panel.frame(vec![egui::Event::PointerMoved(target)]);
    let dropped = panel.frame(vec![pointer(target, false)]);
    assert_eq!(dropped.orders, if unfinished { Vec::<Vec<usize>>::new() } else { vec![vec![1, 2, 0]] });
    }
}

fn set_display(panel: &Panel, grouped: bool, sort: StringSort, descending: bool, expanded: &[&str]) {
    let id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list view"));
    let mut view = panel.ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap();
    view.grouped = Some(grouped); view.sort = sort; view.descending = descending;
    view.expanded = expanded.iter().map(|prefix| (*prefix).to_owned()).collect();
    panel.ctx.data_mut(|data| data.insert_temp(id, view));
}
fn named_panel(ids: &[&str]) -> Panel {
    let texts: Vec<_> = ids.iter().map(|_| "Message text").collect();
    let mut panel = Panel::new(&texts);
    Baboon::configure_context(&panel.ctx);
    let edits: Vec<_> = ids.iter().enumerate().map(|(index,id)| StringListEdit::SetId { index, id: (*id).to_owned() }).collect();
    strings::apply_string_list_edits(&mut panel.tag, None, &edits).unwrap();
    panel.frame(vec![]);
    panel
}
fn text_position(frame: &Frame, label: &str) -> egui::Pos2 {
    frame.text_rects.iter().find(|(text,_)|text==label).unwrap_or_else(||panic!("{label}: {:?}",frame.texts)).1.center()
}
fn checkbox_position(frame: &Frame, label: &str) -> egui::Pos2 {
    let y = text_position(frame,label).y;
    frame.rects.iter().map(|(rect,_)|rect).find(|rect|
        (rect.center().y-y).abs()<2.0 && (12.0..=20.0).contains(&rect.width())
        && (rect.width()-rect.height()).abs()<1.0).expect("group checkbox").center()
}

#[test]
fn grouped_strings_start_collapsed_and_select_whole_groups_without_changing_indices() {
    let mut panel = named_panel(&["B_TWO","A_ONE","B_ONE","plain","A_TWO"]);
    panel.checkboxes = true;
    set_display(&panel,true,StringSort::Index,false,&[]);
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    assert!(text_position(&frame,"B").y < text_position(&frame,"A").y);
    assert!(!frame.texts.contains(&"B_TWO".to_owned()));
    let selected = click_at(&mut panel,checkbox_position(&frame,"B"));
    assert_eq!(selected.selected,BTreeSet::from([0,2]));
    assert!(selected.edits.is_empty() && selected.orders.is_empty());
    let label = selected.text_rects.iter().find(|(text,_)|text=="B").unwrap().1;
    click_at(&mut panel,egui::pos2(label.left()-16.0,label.center().y));
    let open = panel.frame(vec![]);
    assert!(open.texts.contains(&"B_TWO".to_owned()) && open.texts.contains(&"B_ONE".to_owned()));
    assert!(open.texts.contains(&"0".to_owned()) && open.texts.contains(&"2".to_owned()));
}

#[test]
fn group_header_click_selects_members_only_without_checkboxes_and_chevron_only_expands() {
    let mut panel = named_panel(&["A_one","B_one","A_two","B_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    let selected = click_at(&mut panel,text_position(&frame,"A"));
    assert_eq!(selected.selected,BTreeSet::from([0,2]));
    assert!(!selected.texts.contains(&"A_one".to_owned()),"header selection does not expand the group");
    let other = text_position(&selected,"B");
    let selected = click_at(&mut panel,egui::pos2(850.0,other.y));
    assert_eq!(selected.selected,BTreeSet::from([1,3]),"blank header band also selects its group");
    panel.checkboxes = true;
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    let unchanged = click_at(&mut panel,text_position(&frame,"A"));
    assert_eq!(unchanged.selected,BTreeSet::from([1,3]));
    assert!(!unchanged.texts.contains(&"A_one".to_owned()));
    let label = unchanged.text_rects.iter().find(|(text,_)|text=="A").unwrap().1;
    click_at(&mut panel,egui::pos2(label.left()-16.0,label.center().y));
    let expanded = panel.frame(vec![]);
    assert!(expanded.texts.contains(&"A_one".to_owned()));
    assert_eq!(expanded.selected,BTreeSet::from([1,3]));
}

fn begin_group_rename(panel: &mut Panel, prefix: &str) {
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let menu=right_click_at(panel,text_position(&frame,prefix));
    assert!(menu.texts.contains(&"Rename Group".to_owned()),"group menu: {:?}",menu.texts);
    click_at(panel,text_position(&menu,"Rename Group"));
    panel.frame(vec![]);
}

#[test]
fn group_context_menu_selects_members_and_hides_clipboard_actions() {
    for descending in [false,true] {
        let mut panel=named_panel(&["A_one","B_one","A_two","B_two","plain"]);
        panel.checkboxes=true;
        set_display(&panel,true,StringSort::Index,descending,&[]);
        set_selection(&panel,&[4]);
        let data=RowData {token:"group-cut".into(),classic:false,hud:false,languages:vec!["English".into()],language:0,
            rows:vec![row_clipboard::Row {id:Some("cut_id".into()),texts:vec![Some("Copied text".into())]}]};
        row_clipboard::write(&panel.ctx,&data,&TextSyntax::unknown()).unwrap();
        row_clipboard::set_active(&panel.ctx,row_clipboard::ActiveRows {cutting:true,
            source:row_clipboard::RowDocument {kit:KitId(1),key:"strings.multilingual_unicode_string_list".into(),id:1},
            revision:1,indices:BTreeSet::from([4]),token:data.token.clone(),data});
        panel.frame(vec![]);
        let frame=panel.frame(vec![]);
        let menu=right_click_at(&mut panel,text_position(&frame,"A"));
        assert_eq!(menu.selected,BTreeSet::from([0,2]));
        assert!(row_clipboard::cut(&panel.ctx).is_some(),"right-click must retain cut mode");
        for item in ["Rename Group","Duplicate Group","Delete Group"] {
            assert!(menu.texts.contains(&item.into()),"missing {item}: {:?}",menu.texts);
        }
        for label in ["Copy","Cut","Paste"] {
            assert!(!menu.texts.contains(&label.into()),"unavailable {label} must be hidden");
        }
        // Every insertion item's label starts with "Insert " (Row, N Rows, Copied Row).
        assert!(!menu.texts.iter().any(|text|text.starts_with("Insert ")),"insertion must be hidden: {:?}",menu.texts);
        assert_eq!(menu.texts.iter().filter(|text|text.as_str()=="Add String").count(),1,"only the inline Add String row should remain");
        assert!(row_clipboard::cut(&panel.ctx).is_some());
    }
}

#[test]
fn strings_editor_supports_unicode_and_ce_hud_formats() {
    assert!(supports_group(strings::MULTILINGUAL_GROUP));
    assert!(supports_group(strings::CLASSIC_GROUP));
    assert!(supports_group(strings::HUD_GROUP),"CE HUD editing and its safeguards are now integrated");
    assert!(!supports_group(0));
}

#[test]
fn group_headers_support_control_toggle_and_shift_ranges_without_selecting_standalone_rows() {
    for descending in [false,true] {
        for checkboxes in [false,true] {
            let mut panel=named_panel(&["A_one","B_one","A_two","B_two","plain","C_one","C_two","D_one","D_two"]);
            panel.checkboxes=checkboxes;
            set_display(&panel,true,StringSort::Index,descending,&[]);
            panel.frame(vec![]);
            let click=|panel:&mut Panel,name:&str,modifiers:egui::Modifiers| {
                let frame=panel.frame(vec![]);
                let pos=text_position(&frame,name);
                panel.frame(vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true,false] {panel.frame(vec![egui::Event::PointerButton {
                    pos,button:egui::PointerButton::Primary,pressed,modifiers,
                }]);}
                panel.frame(vec![])
            };
            assert_eq!(click(&mut panel,"A",egui::Modifiers::CTRL).selected,BTreeSet::from([0,2]));
            assert_eq!(click(&mut panel,"C",egui::Modifiers::CTRL).selected,BTreeSet::from([0,2,5,6]));
            assert_eq!(click(&mut panel,"A",egui::Modifiers::CTRL).selected,BTreeSet::from([5,6]));
            click(&mut panel,"A",egui::Modifiers::CTRL);
            let ranged=click(&mut panel,"C",egui::Modifiers::SHIFT);
            assert_eq!(ranged.selected,BTreeSet::from([0,1,2,3,5,6]));
            assert!(!ranged.texts.contains(&"A_one".into()),"selection must not expand collapsed groups");
            assert_eq!(click(&mut panel,"D",egui::Modifiers {ctrl:true,shift:true,..Default::default()}).selected,
                BTreeSet::from([0,1,2,3,5,6,7,8]));
        }
    }
}

#[test]
fn group_grabber_moves_or_copies_three_whole_groups_and_excludes_partial_rows() {
    for copy in [false,true] {
        for descending in [false,true] {
            let mut panel=named_panel(&["A_one","B_one","A_two","B_two","plain","C_one","C_two","D_one","D_two"]);
            set_display(&panel,true,StringSort::Index,descending,&["A","C"]);
            set_selection(&panel,&[0,1,2,3,4,5,6,7]);
            panel.frame(vec![]);
            let frame=panel.frame(vec![]);
            let source=text_position(&frame,"A");
            let handle=frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
                dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
                .min_by(|a,b|(a.y-source.y).abs().total_cmp(&(b.y-source.y).abs())).unwrap();
            let target=text_position(&frame,"D")+Vec2::new(0.0,12.0);
            let modifiers=if copy {egui::Modifiers::CTRL}else{egui::Modifiers::NONE};
            let pointer=|pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers};
            panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
            panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
            for _ in 0..2 {panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);}
            let hovered=panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);
            assert_eq!(hovered.selected,BTreeSet::from([0,1,2,3,5,6]),"only complete groups travel with a group grabber");
            assert!(hovered.texts.iter().any(|text|text==if copy {"Copy 3 groups"}else{"Move 3 groups"}));
            let dropped=panel.frame(vec![pointer(target,false)]);
            if copy {
                assert!(dropped.orders.is_empty());
                let [StringListEdit::Insert {at,entries}]=&dropped.edits[..] else {panic!("{:?}",dropped.edits)};
                assert_eq!(*at,if descending {7}else{9});
                assert_eq!(entries.iter().map(|entry|entry.id.as_deref().unwrap()).collect::<Vec<_>>(),
                    vec!["A(1)_one","A(1)_two","B(1)_one","B(1)_two","C(1)_one","C(1)_two"]);
            } else {
                assert!(dropped.edits.is_empty());
                assert_eq!(dropped.orders,vec![if descending {vec![4,0,2,1,3,5,6,7,8]}else{vec![4,7,8,0,2,1,3,5,6]}]);
            }
            let view=panel.ctx.data(|data|data.get_temp::<StringListView>(egui::Id::unique((
                "field_edit","test","strings.multilingual_unicode_string_list","string list view")))).unwrap();
            for prefix in if copy {["A(1)","C(1)"]}else{["A","C"]} {assert!(view.expanded.contains(prefix));}
            assert!(!view.expanded.contains(if copy {"B(1)"}else{"B"}));
            let original=panel.tag.write_to_bytes().unwrap();
            let mut doc=crate::core::document::TagDocument::clean(panel.tag);
            crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
                string_list_ops:dropped.edits.into_iter().map(|edit|StringListOp {game:Some(GameId::Halo3),edit}).collect(),
                index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
                block_ops:dropped.orders.into_iter().map(|order|crate::core::document::ops::BlockOp {
                    path:"string references".into(),kind:crate::core::document::ops::BlockOpKind::Reorder {order},
                }).collect(),..Default::default()
            },"Drag selected groups", None);
            let (snapshot,_)=doc.journal.undo(&doc.tag).unwrap();
            assert_eq!(snapshot.as_slice(),original.as_slice());
            assert!(!doc.journal.can_undo(),"moving or copying several groups is one undo step");
        }
    }
}

#[test]
fn undo_and_redo_of_group_moves_clear_selection_without_resetting_view_options() {
    let mut panel=named_panel(&["A_one","B_one","A_two","B_two","plain","C_one","C_two","D_one","D_two"]);
    set_display(&panel,true,StringSort::Index,false,&["A","C"]);
    let mut doc=crate::core::document::TagDocument::clean(TagFile::read_from_bytes(&panel.tag.write_to_bytes().unwrap()).unwrap());
    let order=vec![4,7,8,0,2,1,3,5,6];
    crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
        index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
        block_ops:vec![crate::core::document::ops::BlockOp {path:"string references".into(),
            kind:crate::core::document::ops::BlockOpKind::Reorder {order}}],..Default::default()
    },"Move three groups", None);
    panel.tag=TagFile::read_from_bytes(&doc.tag.write_to_bytes().unwrap()).unwrap();
    panel.content_revision+=1;
    set_selection(&panel,&[3,4,5,6,7,8]);
    panel.frame(vec![]);
    let original_doc=panel.document_revision;
    for redo in [false,true] {
        if redo {set_selection(&panel,&[0,1,2,3,5,6]);}
        let (snapshot,_)=if redo {doc.journal.redo(&doc.tag)}else{doc.journal.undo(&doc.tag)}.unwrap();
        doc.tag=TagFile::read_from_bytes(&snapshot).unwrap();
        panel.tag=TagFile::read_from_bytes(&snapshot).unwrap();
        panel.content_revision+=1;
        clear_selection_after_history(&panel.ctx,original_doc);
        let frame=panel.frame(vec![]);
        assert!(frame.selected.is_empty(),"history must not select unrelated rows at restored indices");
        let view=panel.ctx.data(|data|data.get_temp::<StringListView>(egui::Id::unique((
            "field_edit","test","strings.multilingual_unicode_string_list","string list view")))).unwrap();
        assert!(view.anchor.is_none() && view.scroll_to.is_none() && view.focus_new.is_none());
        assert_eq!(view.grouped,Some(true));
        assert_eq!(view.expanded,BTreeSet::from(["A".into(),"C".into()]));
        assert!(frame.edits.is_empty() && frame.orders.is_empty());
        // A different document's history cannot clear this pane's selection.
        set_selection(&panel,&[0]);
        clear_selection_after_history(&panel.ctx,original_doc+100);
        assert_eq!(panel.frame(vec![]).selected,BTreeSet::from([0]));
    }
}

#[test]
fn group_rename_survives_index_refresh_but_stops_when_document_contents_change() {
    for expanded in [false,true] {
        let mut panel=named_panel(&["A_one","A_two","B_one","B_two"]);
        set_display(&panel,true,StringSort::Index,false,if expanded {&["A"]}else{&[]});
        begin_group_rename(&mut panel,"A");
        panel.frame(vec![text("Draft")]);
        let focused=panel.ctx.memory(|memory|memory.focused()).unwrap();
        let view_id=egui::Id::unique(("field_edit","test","strings.multilingual_unicode_string_list","string list view"));
        // Periodic entry-index installation advances kit.generation without
        // replacing or editing this open document. Render metadata is also unrelated.
        for epoch in 2..=4 {
            panel.kit_generation=epoch;
            panel.render_method_epoch=epoch;
            let frame=panel.frame(vec![]);
            let view=panel.ctx.data(|data|data.get_temp::<StringListView>(view_id)).unwrap();
            assert_eq!(view.group_rename.as_ref().map(|rename|rename.text.as_str()),Some("Draft"));
            assert_eq!(panel.ctx.memory(|memory|memory.focused()),Some(focused));
            assert!(frame.edits.is_empty());
        }
        panel.frame(vec![text("Next")]);
        let committed=panel.frame(vec![key(egui::Key::Enter)]);
        assert!(matches!(&committed.edits[..],[StringListEdit::SetId {id:a,..},StringListEdit::SetId {id:b,..}]
            if a=="DraftNext_one" && b=="DraftNext_two"),"{:?}",committed.edits);
        begin_group_rename(&mut panel,"A");
        panel.frame(vec![text("Stale")]);
        strings::apply_string_list_edits(&mut panel.tag,None,&[StringListEdit::SetId {index:0,id:"B_changed".into()}]).unwrap();
        panel.content_revision+=1;
        let frame=panel.frame(vec![]);
        let view=panel.ctx.data(|data|data.get_temp::<StringListView>(view_id)).unwrap();
        assert!(view.group_rename.is_none(),"actual content changes must still invalidate a stale rename");
        assert!(frame.edits.is_empty());
    }
}

#[test]
fn expanded_group_rename_keeps_focus_while_idle() {
    let mut panel=named_panel(&["A_one","A_two","B_one","B_two"]);
    panel.checkboxes=true;
    set_display(&panel,true,StringSort::Index,false,&["A"]);
    begin_group_rename(&mut panel,"A");
    for _ in 0..30 {
        let idle=panel.frame(vec![]);
        assert!(idle.texts.iter().any(|t|t.contains("does not update references")),"{:?}",idle.texts);
        assert!(idle.edits.is_empty());
    }
    panel.frame(vec![text("New")]);
    let committed=panel.frame(vec![key(egui::Key::Enter)]);
    assert!(matches!(&committed.edits[..],[StringListEdit::SetId {id:a,..},StringListEdit::SetId {id:b,..}]
        if a=="New_one" && b=="New_two"),"{:?}",committed.edits);
}

#[test]
fn inline_group_rename_commits_all_members_as_one_undo_and_preserves_disclosure() {
    let mut panel=named_panel(&["A_one","plain","A_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    begin_group_rename(&mut panel,"A");
    let warning=panel.frame(vec![]);
    assert!(warning.texts.iter().any(|t|t.contains("does not update references")));
    let typed=panel.frame(vec![text("Renamed___")]);
    assert!(typed.edits.is_empty(),"typing must not rename yet");
    let committed=panel.frame(vec![key(egui::Key::Enter)]);
    assert!(matches!(&committed.edits[..],[StringListEdit::SetId {index:0,id:a},StringListEdit::SetId {index:2,id:b}]
        if a=="Renamed_one" && b=="Renamed_two"),"{:?}",committed.edits);
    let original=panel.tag.write_to_bytes().unwrap();
    let mut doc=crate::core::document::TagDocument::clean(panel.tag);
    crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
        string_list_ops:committed.edits.into_iter().map(|edit|StringListOp {game:Some(GameId::Halo3),edit}).collect(),
        ..Default::default()
    },"Rename String Group", None);
    let list=strings::read_string_list(&doc.tag).unwrap();
    assert_eq!(list.entries[1].id.as_deref(),Some("plain"));
    assert_eq!(list.entries[0].texts[0].as_deref(),Some("Message text"));
    let (snapshot,_)=doc.journal.undo(&doc.tag).unwrap();
    assert_eq!(snapshot.as_slice(),original.as_slice());
    assert!(!doc.journal.can_undo());
    panel.tag=doc.tag;
    let cache_id=egui::Id::unique(("field_edit","test","strings.multilingual_unicode_string_list","string list cache"));
    panel.ctx.data_mut(|data|data.remove::<Arc<ListCache>>(cache_id));
    panel.frame(vec![]);
    let renamed=panel.frame(vec![]);
    assert!(renamed.texts.contains(&"Renamed".into()));
    assert!(!renamed.texts.contains(&"Renamed_one".into()),"collapsed state must survive rename");
}

#[test]
fn group_merge_requires_confirmation_and_cancel_returns_to_the_inline_draft() {
    let mut panel=named_panel(&["A_one","A_two","B_one","B_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    begin_group_rename(&mut panel,"A");
    panel.frame(vec![text("B")]);
    assert!(panel.frame(vec![key(egui::Key::Enter)]).edits.is_empty());
    panel.frame(vec![]); // Modal performs a hidden first sizing pass.
    let modal=panel.frame(vec![]);
    assert!(modal.texts.contains(&"Merge String Groups?".into()),"{:?}",modal.texts);
    assert!(modal.texts.contains(&"The group 'B' already exists.".into()));
    let cancelled=click_at(&mut panel,text_position(&modal,"Cancel"));
    assert!(cancelled.edits.is_empty());
    panel.frame(vec![]);
    let draft=panel.frame(vec![]);
    assert!(!draft.texts.contains(&"Merge String Groups?".into()));
    assert!(panel.frame(vec![key(egui::Key::Enter)]).edits.is_empty());
    panel.frame(vec![]); // Modal performs a hidden first sizing pass.
    let modal=panel.frame(vec![]);
    let committed=click_at(&mut panel,text_position(&modal,"Merge"));
    assert!(matches!(&committed.edits[..],[StringListEdit::SetId {index:0,id:a},StringListEdit::SetId {index:1,id:b}]
        if a=="B_one(1)" && b=="B_two(1)"),"{:?}",committed.edits);
}

#[test]
fn invalid_group_prefix_and_escape_leave_the_tag_unchanged() {
    let mut panel=named_panel(&["A_one","A_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    begin_group_rename(&mut panel,"A");
    panel.frame(vec![text("bad_prefix")]);
    let invalid=panel.frame(vec![key(egui::Key::Enter)]);
    assert!(invalid.edits.is_empty());
    assert!(invalid.texts.iter().any(|t|t.contains("internal underscores")));
    let cancelled=panel.frame(vec![key(egui::Key::Escape)]);
    assert!(cancelled.edits.is_empty());
    let normal=panel.frame(vec![]);
    assert!(!normal.texts.iter().any(|t|t.contains("does not update references")));
}

#[test]
fn grouped_duplicate_is_available_while_blank_insertion_is_hidden() {
    for (sort,descending,expected) in [(StringSort::Index,false,1),(StringSort::Index,true,0),(StringSort::StringId,false,4)] {
        let mut panel=named_panel(&["A_one","B_one","A_two","plain"]);
        set_display(&panel,true,sort,descending,&[]);
        panel.frame(vec![]);
        let frame=panel.frame(vec![]);
        let menu=right_click_at(&mut panel,text_position(&frame,"A"));
        let result=click_at(&mut panel,text_position(&menu,"Duplicate Group"));
        assert!(matches!(&result.edits[..],[StringListEdit::Insert {at,entries}]
            if *at==expected && entries.len()==2 && entries[0].id.as_deref()==Some("A(1)_one")
            && entries[1].id.as_deref()==Some("A(1)_two")),"{:?}",result.edits);
    }
    let mut panel=named_panel(&["A_one","B_one","A_two","plain"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let menu=right_click_at(&mut panel,text_position(&frame,"A"));
    assert!(!menu.texts.iter().any(|text|text.starts_with("Insert ")),"{:?}",menu.texts);
}

#[test]
fn alphabetic_group_menu_omits_insertion_but_inline_group_add_remains_available() {
    let mut panel=named_panel(&["A_one","A_two"]);
    set_display(&panel,true,StringSort::StringId,false,&[]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let menu=right_click_at(&mut panel,text_position(&frame,"A"));
    assert!(!menu.texts.iter().any(|text|text.starts_with("Insert ")),"{:?}",menu.texts);
    assert_eq!(menu.texts.iter().filter(|text|text.as_str()=="Add String").count(),1,"menu should not duplicate inline Add String");
    panel.frame(vec![key(egui::Key::Escape)]);
    let frame=panel.frame(vec![]);
    let prefix=frame.text_rects.iter().find(|(text,_)|text=="A").unwrap().1;
    click_at(&mut panel,egui::pos2(prefix.left()-16.0,prefix.center().y));
    let expanded=panel.frame(vec![]);
    let result=click_at(&mut panel,text_position(&expanded,"Add String"));
    assert!(matches!(&result.edits[..],[StringListEdit::Insert {at:2,entries}]
        if entries[0].id.as_deref()==Some("A_new_string")));
}

#[test]
fn filtered_group_rename_updates_hidden_members_too() {
    let mut panel=named_panel(&["A_one","B_one","A_two","B_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    let tag_key="strings.multilingual_unicode_string_list";
    let kind=FindTargetKind::StringText {index:2,language:0};
    let snapshot=Arc::new(FindRenderSnapshot {query:"Message".into(),match_case:false,whole_word:false,active:None,
        matching_cells:Arc::new([(tag_key.to_owned(),String::new(),kind)].into_iter().collect()),
        string_context:Some(StringFindContext {selected:BTreeSet::new(),kit:KitId(1),tag_key:tag_key.into(),scope:"test".into(),
            game:Some(GameId::Halo3),definitions_root:None,language:0,languages:vec!["English".into()],has_ids:true,editor_active:true}),filter_results:true});
    panel.ctx.data_mut(|data|data.insert_temp(find_render_snapshot_id(),snapshot));
    begin_group_rename(&mut panel,"A");
    panel.frame(vec![text("New")]);
    let result=panel.frame(vec![key(egui::Key::Enter)]);
    assert!(matches!(&result.edits[..],[StringListEdit::SetId {index:0,..},StringListEdit::SetId {index:2,..}]));
}

#[test]
fn scrolling_an_inline_rename_out_of_view_commits_instead_of_leaving_an_invisible_draft() {
    let ids:Vec<_>=(0..35).flat_map(|i|[format!("g{i:02}_one"),format!("g{i:02}_two")]).collect();
    let mut panel=named_panel(&ids.iter().map(String::as_str).collect::<Vec<_>>());
    set_display(&panel,true,StringSort::Index,false,&[]);
    begin_group_rename(&mut panel,"g00");
    panel.frame(vec![text("Renamed")]);
    let mut edits=Vec::new();
    for _ in 0..3 {
        let frame=panel.frame(vec![egui::Event::PointerMoved(egui::pos2(850.0,400.0)),
            egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,unit:egui::MouseWheelUnit::Point,delta:Vec2::new(0.0,-800.0),
                phase:egui::TouchPhase::Move,modifiers:Default::default()}]);
        edits.extend(frame.edits);
    }
    assert!(matches!(&edits[..],[StringListEdit::SetId {index:0,..},StringListEdit::SetId {index:1,..}]));
}

#[test]
fn checkbox_art_aligns_between_column_header_groups_and_strings() {
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let mut panel = named_panel(&["A_one", "A_two"]);
        panel.ctx.set_pixels_per_point(scale);
        panel.checkboxes = true;
        set_display(&panel, true, StringSort::Index, false, &["A"]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let x = checkbox_position(&frame,"A").x;
        let centres: Vec<_> = ["Index", "A", "A_one", "A_two"].iter().map(|label| {
            let y = text_position(&frame,label).y;
            frame.image_rects.iter().find(|r| (r.width()-16.0).abs()<1.0
                && (r.height()-16.0).abs()<1.0 && (r.center().x-x).abs()<12.0
                && (r.center().y-y).abs()<16.0).unwrap_or_else(||panic!("checkbox for {label}, scale={scale}, column x={x}, y={y}, images={:?}",frame.image_rects)).center().x
        }).collect();
        assert!(centres.iter().all(|x| (x-centres[0]).abs()<0.01),
            "checkbox glyphs must share a column centre, scale={scale}: {centres:?}");
    }
}

#[test]
fn fully_selected_groups_highlight_with_or_without_selection_checkboxes() {
    for checkboxes in [false,true] {
        let mut panel = named_panel(&["A_one", "A_two", "B_one", "B_two"]);
        panel.checkboxes = checkboxes;
        set_display(&panel, true, StringSort::Index, false, &[]);
        panel.frame(vec![]);
        set_selection(&panel, &[0,1,2]);
        let frame = panel.frame(vec![]);
        let fill = |label| {
            let sample = egui::pos2(850.0,text_position(&frame,label).y);
            frame.rects.iter().rev().find(|(rect,fill)|rect.contains(sample)&&fill.a()>0).unwrap().1
        };
        assert_ne!(fill("A"),foundation_section_bar(),"fully selected group must highlight, checkboxes={checkboxes}");
        assert_eq!(fill("B"),foundation_section_bar(),"partial group retains its normal background");
    }
}

#[test]
fn selected_group_text_keeps_its_normal_colours() {
    let mut panel = named_panel(&["A_one", "A_two"]);
    set_display(&panel, true, StringSort::Index, false, &["A"]);
    panel.frame(vec![]);
    let normal = panel.frame(vec![]);
    set_selection(&panel, &[0, 1]);
    let selected = panel.frame(vec![]);
    for label in ["A", "2"] {
        let colours = |frame: &Frame| frame.text_colours.iter().find(|(text,_)|text==label).unwrap().1.clone();
        assert_eq!(colours(&normal), colours(&selected), "group {label} colour must not change on selection");
    }
}

#[test]
fn selecting_adjacent_string_rows_preserves_their_alternating_backgrounds() {
    let mut panel = named_panel(&["one", "two"]);
    panel.frame(vec![]);
    set_selection(&panel, &[0, 1]);
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    let mut backgrounds = Vec::new();
    let mut layers = Vec::new();
    for label in ["one", "two"] {
        let sample = egui::pos2(60.0, text_position(&frame,label).y);
        // egui's faint stripe can be additive (nonzero RGB with zero alpha).
        let fills: Vec<_> = frame.rects.iter().filter(|(rect,fill)|rect.contains(sample)&&*fill!=Color32::TRANSPARENT).map(|(_,fill)|*fill).collect();
        let overlay = fills.last().expect("selected row background");
        assert!(overlay.a()<255, "selection should be translucent so the stripe survives");
        layers.push(fills.clone());
        backgrounds.push(fills.into_iter().fold(Color32::TRANSPARENT, |base,fill|base.blend(fill)));
    }
    assert_ne!(backgrounds[0], backgrounds[1], "adjacent selected rows must retain visible banding: {layers:?}");
}

#[test]
fn grouped_headers_meet_the_first_row_and_fills_stop_at_the_bottom_outline() {
    for expanded in [false, true] {
        let mut panel = named_panel(&["A_one", "A_two", "plain"]);
        panel.editable = false;
        set_display(&panel, true, StringSort::Index, false, if expanded { &["A"] } else { &[] });
        set_selection(&panel, &[0]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let prefix = text_position(&frame,"A");
        let bounds = frame.rects.iter().filter(|(rect,fill)| *fill==Color32::TRANSPARENT
            && rect.width()>600.0 && rect.contains(prefix)).min_by(|(a,_),(b,_)|a.height().total_cmp(&b.height())).unwrap().0;
        let header = frame.rects.iter().find(|(rect,fill)| *fill==foundation_section_bar() && rect.contains(prefix)).unwrap().0;
        assert!(header.bottom() <= bounds.bottom()+0.1, "collapsed header fill must end at its outline");
        if expanded {
            let first = text_position(&frame,"A_one");
            let last = text_position(&frame,"A_two");
            let first_fill = frame.row_fill_bounds.iter().find(|rect|rect.contains(egui::pos2(850.0,first.y))).unwrap();
            assert!((first_fill.top()-header.bottom()).abs()<0.1, "header and first row must meet: {header:?}, {first_fill:?}");
            for fill in frame.row_fill_bounds.iter().filter(|rect|rect.contains(egui::pos2(850.0,last.y))) {
                assert!(fill.bottom() <= bounds.bottom()+0.1,"row fill must not protrude below the group: {fill:?}, {bounds:?}");
            }
        } else { assert!((header.bottom()-bounds.bottom()).abs()<0.1); }
    }
}

#[test]
fn grouped_row_backgrounds_stay_inside_the_group_outline() {
    let mut panel = named_panel(&["A_one", "A_two", "plain"]);
    set_display(&panel, true, StringSort::Index, false, &["A"]);
    set_selection(&panel, &[0]);
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    let first = text_position(&frame, "A_one");
    let last = text_position(&frame, "A_two");
    let next = text_position(&frame, "plain");
    let bounds = frame.rects.iter().find(|(rect, fill)| *fill == Color32::TRANSPARENT
        && rect.width() > 600.0 && rect.contains(first) && rect.contains(last) && rect.bottom() < next.y).unwrap().0;
    for at in [egui::pos2(bounds.left() + 1.0, first.y), egui::pos2(850.0, first.y), egui::pos2(850.0, last.y)] {
        let fills: Vec<_> = frame.row_fill_bounds.iter().filter(|rect| rect.contains(at)).collect();
        assert!(!fills.is_empty(), "row background must be checked");
        for rect in fills {
            assert!(rect.left() >= bounds.left() - 0.1 && rect.right() <= bounds.right() + 0.1,
                "row fill {rect:?} extends outside group {bounds:?}");
        }
    }
}

#[test]
fn group_count_uses_the_same_right_alignment_before_and_during_rename() {
    let mut panel=named_panel(&["A_one","A_two"]);
    set_display(&panel,true,StringSort::Index,false,&[]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let before=frame.text_rects.iter().find(|(text,_)|text=="2").unwrap().1;
    begin_group_rename(&mut panel,"A");
    let editing=panel.frame(vec![]);
    let during=editing.text_rects.iter().find(|(text,_)|text=="2").unwrap().1;
    assert!((before.right()-during.right()).abs()<0.5,"{before:?} vs {during:?}");
    assert!((before.center().y-during.center().y).abs()<0.5);
}

#[test]
fn deleting_a_group_preserves_the_next_groups_disclosure_state() {
    let mut panel=named_panel(&["A_one","A_two","B_one","B_two"]);
    set_display(&panel,true,StringSort::Index,false,&["A"]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let menu=right_click_at(&mut panel,text_position(&frame,"A"));
    let deleted=click_at(&mut panel,text_position(&menu,"Delete Group"));
    assert_eq!(deleted.edits,vec![StringListEdit::Remove {indices:vec![0,1]}]);
    strings::apply_string_list_edits(&mut panel.tag,None,&deleted.edits).unwrap();
    panel.ctx.data_mut(|data|data.remove::<Arc<ListCache>>(egui::Id::unique((
        "field_edit","test","strings.multilingual_unicode_string_list","string list cache"))));
    panel.frame(vec![]);
    let remaining=panel.frame(vec![]);
    assert!(remaining.texts.contains(&"B".to_owned()));
    assert!(!remaining.texts.contains(&"B_one".to_owned()),"deleting A must not expand B");
}

#[test]
fn table_header_painted_height_matches_shared_header_height() {
    for grouped in [false, true] {
        for checkboxes in [false, true] {
            let mut panel = named_panel(&["A_one", "A_two"]);
            panel.checkboxes = checkboxes;
            set_display(&panel, grouped, StringSort::Index, false, &["A"]);
            panel.frame(vec![]);
            let frame = panel.frame(vec![]);
            let heading = text_position(&frame, "String ID");
            let header = frame.rects.iter().find(|(rect, fill)|
                *fill == editor_bg() && rect.contains(heading) && rect.height() < 40.0)
                .expect("the painted column header").0;
            assert_eq!(header.height(), TABLE_HEADER_HEIGHT,
                "Strings header must match folder and shader header heights (grouped={grouped}, checkboxes={checkboxes})");
            let divider = frame.lines.iter().find(|(points, _)|
                points[0].x == points[1].x && points[0].x > heading.x
                    && points[0].y < heading.y && points[1].y > heading.y)
                .expect("the header resize divider").0;
            assert_eq!(divider[1].y - divider[0].y, TABLE_HEADER_HEIGHT);
        }
    }
}

#[test]
fn columns_resize_only_from_header_and_defer_full_wrap_reflow_until_release() {
    for grouped in [false, true] {
        let mut panel=named_panel(&["A_one","A_two"]);
        panel.wrap_text=true;
        set_display(&panel,grouped,StringSort::Index,false,&["A"]);
        panel.frame(vec![]);
        let frame=panel.frame(vec![]);
        let heading=text_position(&frame,"String ID");
        let divider=frame.lines.iter().find(|(points,_)|points[0].x==points[1].x
            && points[0].x>heading.x && points[0].y<heading.y && points[1].y>heading.y).unwrap().0;
        assert!(divider[1].y<text_position(&frame,"A_one").y,"divider must stop at the header");
        let view_id=egui::Id::unique(("field_edit","test","strings.multilingual_unicode_string_list","string list view"));
        let initial=panel.ctx.data(|data|data.get_temp::<StringListView>(view_id)).unwrap().wrapped_rows.unwrap().layout.widths.clone();
        let at=egui::pos2(divider[0].x,heading.y);
        let pointer=|pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
        panel.frame(vec![egui::Event::PointerMoved(at),pointer(at,true)]);
        let target=at+Vec2::new(80.0,0.0);
        panel.frame(vec![egui::Event::PointerMoved(target)]);
        panel.frame(vec![egui::Event::PointerMoved(target)]);
        let resizing=panel.ctx.data(|data|data.get_temp::<StringListView>(view_id)).unwrap();
        assert!(resizing.id_column_width>300.0,"header handle must resize the ID column");
        assert_eq!(resizing.wrapped_rows.unwrap().layout.widths,initial,"full-list wrap reflow must be deferred during resize");
        panel.frame(vec![pointer(target,false)]);
        panel.frame(vec![]);
        let finished=panel.ctx.data(|data|data.get_temp::<StringListView>(view_id)).unwrap();
        assert_ne!(finished.wrapped_rows.unwrap().layout.widths,initial,"full reflow must finish when resize ends");
        let width = finished.id_column_width;
        let frame = panel.frame(vec![]);
        let heading = text_position(&frame, "String ID");
        let x = frame.lines.iter().find(|(points, _)| points[0].x == points[1].x
            && points[0].x > heading.x && points[0].y < heading.y && points[1].y > heading.y).unwrap().0[0].x;
        let at = egui::pos2(x, text_position(&frame, "A_one").y);
        panel.frame(vec![egui::Event::PointerMoved(at), pointer(at, true)]);
        let target = at + Vec2::new(40.0, 0.0);
        panel.frame(vec![egui::Event::PointerMoved(target)]);
        panel.frame(vec![pointer(target, false)]);
        assert_eq!(panel.ctx.data(|data| data.get_temp::<StringListView>(view_id)).unwrap().id_column_width,
            width, "Dragging the body boundary must not resize columns (grouped={grouped})");
    }
}

#[test]
fn group_headers_use_standard_colour_align_counts_and_close_expanded_groups() {
    for editable in [false, true] {
        let mut panel = named_panel(&["A_one", "A_two", "plain"]);
        panel.editable = editable;
        set_display(&panel, true, StringSort::Index, false, &["A"]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let prefix = frame.text_rects.iter().find(|(text,_)|text == "A").unwrap().1;
        let count = frame.text_rects.iter().filter(|(text,_)|text == "2")
            .min_by(|(_,a),(_,b)|(a.center().y-prefix.center().y).abs().total_cmp(&(b.center().y-prefix.center().y).abs())).unwrap().1;
        assert!((prefix.center().y-count.center().y).abs()<0.5);
        assert!((prefix.height()-count.height()).abs()<0.5, "same font metrics align their baselines");
        assert!(count.left()-prefix.right()>=10.0);
        let sample = egui::pos2(850.0,prefix.center().y);
        assert_eq!(frame.rects.iter().rev().find(|(rect,fill)|rect.contains(sample)&&fill.a()>0).unwrap().1,
            foundation_section_bar());
        let last = text_position(&frame, if editable { "Add String" } else { "A_two" }).y;
        let next = text_position(&frame,"plain").y;
        assert!(frame.rects.iter().any(|(rect,fill)| rect.bottom()>last && rect.bottom()<next
            && rect.top()<prefix.center().y && rect.width()>600.0 && *fill==Color32::TRANSPARENT),
            "expanded group must have one enclosing outline, editable={editable}");
    }
}

#[test]
fn grouped_header_bands_keep_one_background_while_scrolling_virtual_rows() {
    let ids: Vec<_> = (0..40).flat_map(|group| [format!("group{group:02}_one"),format!("group{group:02}_two")]).collect();
    let refs: Vec<_> = ids.iter().map(String::as_str).collect();
    let mut panel = named_panel(&refs);
    set_display(&panel,true,StringSort::Index,false,&[]);
    panel.frame(vec![]);
    panel.frame(vec![]);
    let mut seen = BTreeSet::new();
    for step in 0..16 {
        let frame = panel.frame(vec![egui::Event::PointerMoved(egui::pos2(850.0,320.0)),
            egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit:egui::MouseWheelUnit::Point,delta:Vec2::new(0.0,if step<10 {-53.0}else{53.0}),
                phase:egui::TouchPhase::Move,modifiers:Default::default() }]);
        for (label,rect) in &frame.text_rects {
            if !label.starts_with("group") || label.contains('_') || rect.center().y < 150.0 || rect.center().y > 650.0 { continue; }
            seen.insert(label.clone());
            let sample = egui::pos2(850.0,rect.center().y);
            let expected = frame.rects.iter().find(|(bounds,fill)| bounds.contains(sample)
                && bounds.width()>600.0 && (bounds.height()-40.0).abs()<1.0 && fill.a()>0)
                .unwrap_or_else(||panic!("{label}, frame {step}, at {sample:?}, covering shapes: {:?}",frame.rects.iter()
                    .filter(|(bounds,fill)|bounds.contains(sample) && fill.a()>0).collect::<Vec<_>>())).1;
            let actual = frame.rects.iter().rev().find(|(bounds,fill)|bounds.contains(sample) && fill.a()>0).unwrap().1;
            assert_eq!(actual,expected,"{label}, scrolling frame {step}: a table stripe/hover must not cover the header band");
        }
    }
    assert!(seen.len()>15,"the test must scroll beyond one viewport of virtual headers");
}

#[test]
fn sorting_strings_only_changes_display_and_hides_grabbers_for_string_ids() {
    let mut panel = named_panel(&["z","a","m"]);
    let original = panel.tag.write_to_bytes().unwrap();
    for (sort,descending,expected) in [(StringSort::Index,true,["m","a","z"]),(StringSort::StringId,false,["a","m","z"])] {
        set_display(&panel,false,sort,descending,&[]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        assert!(text_position(&frame,expected[0]).y < text_position(&frame,expected[1]).y);
        assert!(text_position(&frame,expected[1]).y < text_position(&frame,expected[2]).y);
        assert_eq!(frame.grabber_dots.is_empty(),sort==StringSort::StringId);
        assert!(frame.edits.is_empty() && frame.orders.is_empty());
        assert_eq!(panel.tag.write_to_bytes().unwrap(),original);
    }
}

#[test]
fn grouped_find_reveals_hits_and_checkboxes_only_select_matching_members() {
    let mut panel = named_panel(&["A_one","B_one","A_two","B_two"]);
    panel.checkboxes = true;
    set_display(&panel,true,StringSort::Index,false,&[]);
    set_selection(&panel,&[1]);
    let key = "strings.multilingual_unicode_string_list";
    let hit = FindOccurrence { tag_key: key.to_owned(), field_path: String::new(), text: "Message text".into(),
        range: 0..7, kind: FindTargetKind::StringText { index: 2, language: 0 } };
    let snapshot = Arc::new(FindRenderSnapshot {
        query: "Message".to_owned(), match_case: false, whole_word: false, active: Some(hit.clone()),
        matching_cells: Arc::new([(key.to_owned(),String::new(),hit.kind)].into_iter().collect()),
        string_context: Some(StringFindContext { selected: BTreeSet::new(), kit: KitId(1), tag_key: key.to_owned(), scope: "test".to_owned(),
            game: Some(GameId::Halo3), definitions_root: None, language: 0,
            languages: vec!["English".to_owned()], has_ids: true, editor_active: true }), filter_results: true,
    });
    panel.ctx.data_mut(|data| { data.insert_temp(find_render_snapshot_id(),snapshot);
        data.insert_temp(string_find_jump_id("test",key),hit); });
    panel.frame(vec![]);
    let frame = panel.frame(vec![]);
    assert!(frame.texts.contains(&"A_two".to_owned()));
    assert!(!frame.texts.contains(&"A_one".to_owned()) && !frame.texts.contains(&"B".to_owned()));
    assert!(frame.texts.contains(&"1 / 2".to_owned()));
    let selected = click_at(&mut panel,checkbox_position(&frame,"A"));
    assert_eq!(selected.selected,BTreeSet::from([1,2]));
    panel.ctx.data_mut(|data|data.remove::<Arc<FindRenderSnapshot>>(find_render_snapshot_id()));
    panel.frame(vec![]);
    let restored = panel.frame(vec![]);
    assert!(restored.texts.contains(&"A_one".to_owned()) && restored.texts.contains(&"A_two".to_owned()),
        "Find navigation leaves the target group expanded after filtering clears");
    assert!(!restored.texts.contains(&"B_one".to_owned()),"other groups remain collapsed");
}

#[test]
fn group_add_string_uses_prefixed_default_names_and_sort_dependent_insertion() {
    for (sort,descending,at) in [(StringSort::Index,false,3),(StringSort::Index,true,0),(StringSort::StringId,false,4)] {
        let mut panel = named_panel(&["A_new_string","B_two","A_one","B_one"]);
        set_display(&panel,true,sort,descending,&["A"]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let added = click_at(&mut panel,text_position(&frame,"Add String"));
        let [StringListEdit::Insert { at: actual, entries }] = added.edits.as_slice() else { panic!("expected one group insertion: {:?}",added.edits); };
        assert_eq!(*actual,at);
        assert_eq!(entries[0].id.as_deref(),Some("A_new_string_1"));
        assert_eq!(entries[0].texts.len(),12);
        assert!(entries[0].texts.iter().all(Option::is_none));
    }
}

#[test]
fn alphabetical_group_additions_stay_at_the_bottom_until_renamed() {
    for descending in [false, true] {
        let mut panel = named_panel(&["A_aaa", "A_zzz", "plain"]);
        set_display(&panel, true, StringSort::StringId, descending, &["A"]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let added = click_at(&mut panel, text_position(&frame, "Add String"));
        assert!(matches!(&added.edits[..], [StringListEdit::Insert { at: 3, .. }]));
        strings::apply_string_list_edits(&mut panel.tag, None, &added.edits).unwrap();
        let cache_id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list cache"));
        panel.ctx.data_mut(|data| data.remove::<Arc<ListCache>>(cache_id));
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let bottom = text_position(&frame, "A_aaa").y.max(text_position(&frame, "A_zzz").y);
        assert!(text_position(&frame, "A_new_string").y > bottom, "new group member must appear last, descending={descending}");
        strings::apply_string_list_edits(&mut panel.tag, None,
            &[StringListEdit::SetId { index: 3, id: "A_aab".into() }]).unwrap();
        panel.ctx.data_mut(|data| data.remove::<Arc<ListCache>>(cache_id));
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let a = text_position(&frame, "A_aaa").y;
        let z = text_position(&frame, "A_zzz").y;
        let renamed = text_position(&frame, "A_aab").y;
        assert!(renamed>a.min(z) && renamed<a.max(z), "renamed entry resumes alphabetical order");
    }
}

#[test]
fn dragging_into_another_group_replaces_prefix_reveals_destination_and_is_one_undo() {
    for copy in [false,true] {
        for expanded in [false,true] {
            for descending in [false,true] {
                let mut panel=named_panel(&["A_pickup","B_hint","A_swap","B_other"]);
                strings::apply_string_list_edits(&mut panel.tag,None,&[StringListEdit::SetText {
                    index:0,language:1,text:"Another language".into()}]).unwrap();
                panel.ctx.data_mut(|data|data.remove::<Arc<ListCache>>(egui::Id::unique((
                    "field_edit","test","strings.multilingual_unicode_string_list","string list cache"))));
                let original=panel.tag.write_to_bytes().unwrap();
                set_display(&panel,true,StringSort::Index,descending,if expanded {&["A","B"]}else{&["A"]});
                panel.frame(vec![]);
                let frame=panel.frame(vec![]);
                let source=text_position(&frame,"A_pickup");
                let handle=frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
                    dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
                    .min_by(|a,b|(a.y-source.y).abs().total_cmp(&(b.y-source.y).abs())).unwrap();
                let target=if expanded {text_position(&frame,"B_other")+Vec2::new(0.0,if descending {-12.0}else{12.0})}
                    else {text_position(&frame,"B")+Vec2::new(0.0,12.0)};
                let modifiers=if copy {egui::Modifiers::CTRL}else{egui::Modifiers::NONE};
                let pointer=|pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers};
                panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
                panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
                for _ in 0..2 {panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);}
                let hovered=panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);
                assert!(hovered.texts.iter().any(|text|text.contains("Prefix will be changed to B_")),"{:?}",hovered.texts);
                assert_eq!(hovered.texts.iter().any(|text|text.contains("References in other tags are not updated")),!copy);
                let action=text_position(&hovered,if copy {"Copy 1 string"}else{"Move 1 string"});
                let prefix=text_position(&hovered,"Prefix will be changed to B_");
                assert!(action.y<prefix.y,"drag feedback must use separate lines");
                if !copy {
                    let warning=text_position(&hovered,"References in other tags are not updated.");
                    assert!(prefix.y<warning.y,"move warning must have its own line");
                }
                let dropped=panel.frame(vec![pointer(target,false)]);
                assert!(dropped.orders.is_empty());
                assert_eq!(dropped.edits.len(),if copy {1}else{2});
                let StringListEdit::Insert {at,entries}=dropped.edits.last().unwrap() else {panic!("{:?}",dropped.edits)};
                let before=if !expanded && descending {1}else{4};
                assert_eq!(*at,if copy {before}else{before-1});
                assert_eq!(entries[0].id.as_deref(),Some("B_pickup"),"a free destination ID must not get a copy suffix");
                assert_eq!(entries[0].texts[1].as_deref(),Some("Another language"));
                let mut doc=crate::core::document::TagDocument::clean(panel.tag);
                crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
                    string_list_ops:dropped.edits.into_iter().map(|edit|StringListOp {game:Some(GameId::Halo3),edit}).collect(),
                    ..Default::default()
                },"Transfer strings between prefix groups", None);
                let list=strings::read_string_list(&doc.tag).unwrap();
                assert_eq!(list.entries.len(),if copy {5}else{4});
                assert_eq!(list.entries.iter().any(|entry|entry.id.as_deref()==Some("A_pickup")),copy);
                let (snapshot,_)=doc.journal.undo(&doc.tag).unwrap();
                assert_eq!(snapshot.as_slice(),original.as_slice());
                assert!(!doc.journal.can_undo());
            }
        }
    }
}

#[test]
fn control_drag_copies_rows_or_groups_at_the_drop_boundary_with_all_languages() {
    for whole_group in [false,true] {
        for descending in [false,true] {
            for expanded in [false,true] {
                if !whole_group && !expanded { continue; }
                let mut panel=named_panel(&["A_zulu","B_two","A_alpha","B_one","plain"]);
                strings::apply_string_list_edits(&mut panel.tag,None,&(0..5).map(|index|
                    StringListEdit::SetText {index,language:1,text:format!("Japanese {index}")}).collect::<Vec<_>>()).unwrap();
                panel.ctx.data_mut(|data|data.remove::<Arc<ListCache>>(egui::Id::unique((
                    "field_edit","test","strings.multilingual_unicode_string_list","string list cache"))));
                let original=panel.tag.write_to_bytes().unwrap();
                set_display(&panel,true,StringSort::Index,descending,if expanded {&["A"]}else{&[]});
                panel.frame(vec![]);
                let frame=panel.frame(vec![]);
                let source=text_position(&frame,if whole_group {"A"}else{"A_zulu"});
                let handle=frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
                    dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
                    .min_by(|a,b|(a.y-source.y).abs().total_cmp(&(b.y-source.y).abs())).unwrap();
                let target=if whole_group {text_position(&frame,"B")-Vec2::new(0.0,12.0)}
                    else {text_position(&frame,"A_alpha")+Vec2::new(0.0,if descending {-12.0}else{12.0})};
                let pointer=|pos,pressed,modifiers|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers};
                panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true,Default::default())]);
                panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
                panel.frame(vec![egui::Event::PointerMoved(target)]);
                let copied=panel.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::CTRL),egui::Event::PointerMoved(target)]);
                assert_eq!(copied.cursor,egui::CursorIcon::Copy);
                assert!(copied.rects.iter().any(|(rect,fill)| *fill==Color32::WHITE
                    && rect.min==target+Vec2::new(14.0,16.0) && rect.size()==Vec2::splat(14.0)),
                    "copy feedback must include a painted plus badge, even if Windows falls back to the arrow");
                let moved=panel.frame(vec![egui::Event::ModifiersChanged(Default::default()),egui::Event::PointerMoved(target)]);
                assert_eq!(moved.cursor,egui::CursorIcon::Grabbing,"releasing Ctrl restores move feedback");
                panel.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::CTRL),egui::Event::PointerMoved(target)]);
                let dropped=panel.frame(vec![pointer(target,false,egui::Modifiers::CTRL)]);
                assert!(dropped.orders.is_empty(),"copying must not reorder originals");
                let [StringListEdit::Insert {at,entries}]=dropped.edits.as_slice() else {panic!("{:?}",dropped.edits)};
                assert_eq!(*at,if whole_group {if descending {4}else{1}}else{3});
                assert_eq!(entries[0].id.as_deref(),Some(if whole_group {"A(1)_zulu"}else{"A_zulu(1)"}));
                assert_eq!(entries[0].texts[1].as_deref(),Some("Japanese 0"));
                assert_eq!(entries.len(),if whole_group {2}else{1});
                if whole_group {
                    assert_eq!(entries[1].id.as_deref(),Some("A(1)_alpha"));
                    assert_eq!(entries[1].texts[1].as_deref(),Some("Japanese 2"));
                    let view=panel.ctx.data(|data|data.get_temp::<StringListView>(
                        egui::Id::unique(("field_edit","test","strings.multilingual_unicode_string_list","string list view")))).unwrap();
                    assert_eq!(view.expanded.contains("A(1)"),expanded);
                }
                let mut doc=crate::core::document::TagDocument::clean(panel.tag);
                crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
                    string_list_ops:dropped.edits.into_iter().map(|edit|StringListOp {game:Some(GameId::Halo3),edit}).collect(),
                    ..Default::default()
                },"Duplicate strings by dragging", None);
                assert_eq!(strings::read_string_list(&doc.tag).unwrap().entries.len(),if whole_group {7}else{6});
                let (snapshot,_)=doc.journal.undo(&doc.tag).unwrap();
                assert_eq!(snapshot.as_slice(),original.as_slice());
                assert!(!doc.journal.can_undo(),"a copied range must be one undo step");
            }
        }
    }
}

#[test]
fn dragging_back_to_the_same_slot_does_not_alphabetize_group_members() {
    for descending in [false,true] {
        for below in [false,true] {
            let mut panel = named_panel(&["A_zulu","B_two","A_alpha","B_one","A_middle"]);
            set_display(&panel,true,StringSort::Index,descending,&["A"]);
            panel.frame(vec![]);
            let frame = panel.frame(vec![]);
            let at = text_position(&frame,"A_zulu");
            let handle = frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
                dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
                .min_by(|a,b|(a.y-at.y).abs().total_cmp(&(b.y-at.y).abs())).unwrap();
            let pointer = |pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
            panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
            panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
            let target = at+Vec2::new(0.0,if below {12.0}else{-12.0});
            panel.frame(vec![egui::Event::PointerMoved(target)]);
            panel.frame(vec![egui::Event::PointerMoved(target)]);
            let dropped = panel.frame(vec![pointer(target,false)]);
            assert!(dropped.orders.is_empty(),"dropping back into the same slot must be a no-op: {:?}",dropped.orders);
        }
    }
}

#[test]
fn add_string_rows_require_an_explicit_button_click() {
    for grouped in [false,true] {
        let mut panel = named_panel(&["A_one","A_two"]);
        set_display(&panel,grouped,StringSort::Index,false,&["A"]);
        panel.frame(vec![]);
        let frame = panel.frame(vec![]);
        let button = text_position(&frame,"Add String");
        let outside = egui::pos2(850.0,button.y);
        panel.frame(vec![egui::Event::PointerMoved(outside)]);
        let hovered = panel.frame(vec![egui::Event::PointerMoved(outside)]);
        let fill_at = |frame: &Frame| frame.rects.iter().filter(|(rect,_)|rect.contains(outside))
            .fold(Color32::TRANSPARENT, |fill,(_,overlay)|fill.blend(*overlay));
        assert_eq!(fill_at(&frame),fill_at(&hovered),"empty Add String row must not highlight on hover");
        let clicked = click_at(&mut panel,outside);
        assert!(clicked.edits.is_empty(),"clicking the empty Add String row must not insert: {:?}",clicked.edits);
        assert!(click_at(&mut panel,button).edits.iter().any(|edit|matches!(edit,StringListEdit::Insert {..})));
    }
}

#[test]
fn mixed_group_row_drag_includes_collapsed_selection_and_preserves_destination_ids() {
    for copy in [false,true] {
        for descending in [false,true] {
          for into_source in [false,true] {
            let mut panel=named_panel(&["A_pickup","B_pickup","A_swap","B_other","C_extra","C_keep"]);
            set_display(&panel,true,StringSort::Index,descending,&["A","B"]);
            set_selection(&panel,&[0,1,2,4]);
            panel.frame(vec![]);
            let frame=panel.frame(vec![]);
            let source=text_position(&frame,"A_pickup");
            let handle=frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
                dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
                .min_by(|a,b|(a.y-source.y).abs().total_cmp(&(b.y-source.y).abs())).unwrap();
            let target=text_position(&frame,if into_source {"A_swap"}else{"B_other"})+Vec2::new(0.0,if descending {-12.0}else{12.0});
            let modifiers=if copy {egui::Modifiers::CTRL}else{egui::Modifiers::NONE};
            let pointer=|pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers};
            panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
            panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
            for _ in 0..2 {panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);}
            let hovered=panel.frame(vec![egui::Event::ModifiersChanged(modifiers),egui::Event::PointerMoved(target)]);
            assert_eq!(hovered.selected,BTreeSet::from([0,1,2,4]));
            assert!(hovered.texts.iter().any(|text|text==if copy {"Copy 4 strings"}else{"Move 4 strings"}));
            let dropped=panel.frame(vec![pointer(target,false)]);
            assert!(dropped.orders.is_empty());
            let StringListEdit::Insert {at,entries}=dropped.edits.last().unwrap() else {panic!("{:?}",dropped.edits)};
            assert_eq!(*at,if copy {if into_source {3}else{4}}else if into_source {0}else{1});
            assert_eq!(entries.iter().map(|entry|entry.id.as_deref().unwrap()).collect::<Vec<_>>(),
                if into_source {
                    if copy {vec!["A_pickup(1)","A_swap(1)","A_pickup(2)","A_extra"]}
                    else {vec!["A_pickup","A_swap","A_pickup(1)","A_extra"]}
                } else if copy {vec!["B_pickup(1)","B_swap","B_pickup(2)","B_extra"]}
                else {vec!["B_pickup(1)","B_swap","B_pickup","B_extra"]});
            let original=panel.tag.write_to_bytes().unwrap();
            let mut doc=crate::core::document::TagDocument::clean(panel.tag);
            crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
                string_list_ops:dropped.edits.into_iter().map(|edit|StringListOp {game:Some(GameId::Halo3),edit}).collect(),
                ..Default::default()
            },"Drag selected strings", None);
            let list=strings::read_string_list(&doc.tag).unwrap();
            if !copy {
                assert_eq!(list.entries.iter().map(|entry|entry.id.as_deref().unwrap()).collect::<Vec<_>>(),
                    if into_source {vec!["A_pickup","A_swap","A_pickup(1)","A_extra","B_other","C_keep"]}
                    else {vec!["B_other","B_pickup(1)","B_swap","B_pickup","B_extra","C_keep"]});
                assert!(display::prefix_for(&list,5).is_none(),"a lone remaining member becomes ungrouped");
            }
            let (snapshot,_)=doc.journal.undo(&doc.tag).unwrap();
            assert_eq!(snapshot.as_slice(),original.as_slice());
            assert!(!doc.journal.can_undo(),"a multi-group drag is one undo step");
          }
        }
    }
}

#[test]
fn row_drags_keep_slots_locally_and_change_prefix_between_groups() {
    for descending in [false, true] {
        for allowed in [false, true] {
            let mut panel = named_panel(&["A_one", "B_one", "A_two", "B_two", "plain"]);
            set_display(&panel, true, StringSort::Index, descending, &["A", "B"]);
            set_selection(&panel, &[0]);
            panel.frame(vec![]);
            let frame = panel.frame(vec![]);
            let source_y = text_position(&frame, "A_one").y;
            let handle = frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots| {
                egui::pos2(dots.iter().map(|p|p.x).sum::<f32>()/6.0, dots.iter().map(|p|p.y).sum::<f32>()/6.0)
            }).min_by(|a,b|(a.y-source_y).abs().total_cmp(&(b.y-source_y).abs())).unwrap();
            let target = text_position(&frame, if allowed { "A_two" } else { "B_one" })
                + Vec2::new(0.0, if descending { -12.0 } else { 12.0 });
            let pointer = |pos,pressed| egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
            panel.frame(vec![egui::Event::PointerMoved(handle), pointer(handle,true)]);
            panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
            panel.frame(vec![egui::Event::PointerMoved(target)]);
            let hovered = panel.frame(vec![egui::Event::PointerMoved(target)]);
            let indicators = hovered.lines.iter().filter(|(points,stroke)| (stroke.width-2.0).abs()<0.01
                && stroke.color == panel.ctx.global_style().visuals.selection.stroke.color
                && points[1].x-points[0].x > 600.0).count();
            assert_eq!(indicators,1);
            let dropped = panel.frame(vec![pointer(target,false)]);
            if allowed { assert_eq!(dropped.orders, vec![vec![2,1,0,3,4]]); }
            else {
                assert!(dropped.orders.is_empty());
                assert!(matches!(&dropped.edits[..],[StringListEdit::Remove {indices},StringListEdit::Insert {at:1,entries}]
                    if indices==&vec![0] && entries[0].id.as_deref()==Some("B_one(1)")),"{:?}",dropped.edits);
            }
            assert_eq!(hovered.selected, BTreeSet::from([0]), "a single-row selection stays selected");
        }
    }
}

#[test]
fn discarding_document_edits_keeps_view_options_until_the_pane_is_closed() {
    for grouped in [false,true] {
        let mut panel=named_panel(&["A_one","A_two","plain"]);
        let saved=panel.tag.write_to_bytes().unwrap();
        set_display(&panel,grouped,StringSort::StringId,true,&["A",""]);
        let id=egui::Id::unique(("field_edit","test","strings.multilingual_unicode_string_list","string list view"));
        let mut view=panel.ctx.data(|data|data.get_temp::<StringListView>(id)).unwrap();
        view.collect_ungrouped=true;
        let width=if grouped {210.0}else{view.id_column_width};
        view.id_column_width=width;
        // These refer to unsaved data and must not survive the reload.
        view.selected=BTreeSet::from([3]);
        view.anchor=Some(3);
        view.focus_new=Some(3);
        view.new_group_ids=vec!["A_unsaved".into()];
        view.group_rename=Some(GroupRename {prefix:"A".into(),text:"unsaved".into(),content_stamp:(1,1),
            focus:true,error:None,pending_merge:None});
        panel.ctx.data_mut(|data|data.insert_temp(id,view));
        panel.wrap_text=true;
        panel.checkboxes=true;
        strings::apply_string_list_edits(&mut panel.tag,None,&[StringListEdit::SetText {
            index:0,language:0,text:"Unsaved text".into(),
        }]).unwrap();
        // Discard reloads saved bytes into a fresh document in the same tile.
        panel.tag=TagFile::read_from_bytes(&saved).unwrap();
        panel.document_revision=2;
        let frame=panel.frame(vec![]);
        let view=panel.ctx.data(|data|data.get_temp::<StringListView>(id)).unwrap();
        assert_eq!(view.grouped,Some(grouped));
        assert!(view.collect_ungrouped);
        assert!(view.sort==StringSort::StringId && view.descending);
        assert_eq!(view.expanded,BTreeSet::from(["A".into(),String::new()]));
        assert!((view.id_column_width-width).abs()<1.0);
        assert!(panel.wrap_text && panel.checkboxes);
        assert_eq!(view.document,Some(2));
        assert!(view.selected.is_empty() && view.anchor.is_none() && view.focus_new.is_none());
        assert!(view.group_rename.is_none() && view.new_group_ids.is_empty());
        assert!(!frame.texts.contains(&"Unsaved text".into()));
        assert!(frame.edits.is_empty() && frame.orders.is_empty());
        // Reopening uses a new tile scope, so it gets normal defaults.
        panel.scope="reopened tile";
        panel.document_revision=3;
        panel.frame(vec![]);
        let reopened=panel.ctx.data(|data|data.get_temp::<StringListView>(egui::Id::unique((
            "field_edit","reopened tile","strings.multilingual_unicode_string_list","string list view")))).unwrap();
        assert_eq!(reopened.grouped,Some(false));
        assert!(!reopened.collect_ungrouped && !reopened.descending && reopened.expanded.is_empty());
        assert!(reopened.sort==StringSort::Index);
    }
}

#[test]
fn view_option_collects_ungrouped_rows_with_selection_but_no_group_actions() {
    let mut panel=named_panel(&["solo_pickup","A_hint","plain","A_other"]);
    set_display(&panel,true,StringSort::Index,false,&["A"]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    assert!(!frame.texts.contains(&"Ungrouped Strings".into()));
    let view_button=frame.text_rects.iter().find(|(text,_)|text.trim()=="View").unwrap().1.center();
    click_at(&mut panel,view_button);
    let menu=panel.frame(vec![]);
    click_at(&mut panel,text_position(&menu,"Group Ungrouped Strings"));
    panel.frame(vec![key(egui::Key::Escape)]);
    panel.frame(vec![]);
    let frame=panel.frame(vec![]);
    let header=text_position(&frame,"Ungrouped Strings");
    assert!(header.y>text_position(&frame,"A").y);
    assert!(!frame.texts.contains(&"solo_pickup".into()),"collection starts collapsed");
    assert!(!frame.grabber_dots.iter().any(|dot|(dot.y-header.y).abs()<10.0),"collection has no grabber");
    let selected=click_at(&mut panel,header);
    assert_eq!(selected.selected,BTreeSet::from([0,2]));
    let menu=right_click_at(&mut panel,text_position(&selected,"Ungrouped Strings"));
    assert!(!menu.texts.iter().any(|text|matches!(text.as_str(),"Rename Group"|"Duplicate Group"|"Delete Group")));
    let label=menu.text_rects.iter().find(|(text,_)|text=="Ungrouped Strings").unwrap().1;
    click_at(&mut panel,egui::pos2(label.left()-16.0,label.center().y));
    let frame=panel.frame(vec![]);
    assert!(frame.texts.contains(&"solo_pickup".into()));
    let source=text_position(&frame,"solo_pickup");
    let handle=frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots|egui::pos2(
        dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0))
        .min_by(|a,b|(a.y-source.y).abs().total_cmp(&(b.y-source.y).abs())).unwrap();
    let target=text_position(&frame,"A_other")+Vec2::new(0.0,12.0);
    let pointer=|pos,pressed|egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
    panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
    panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
    for _ in 0..2 {panel.frame(vec![egui::Event::PointerMoved(target)]);}
    let dropped=panel.frame(vec![pointer(target,false)]);
    let [StringListEdit::Remove {indices},StringListEdit::Insert {at:2,entries}]=&dropped.edits[..] else {panic!("{:?}",dropped.edits)};
    assert_eq!(indices,&vec![0,2]);
    assert_eq!(entries.iter().map(|entry|entry.id.as_deref()).collect::<Vec<_>>(),vec![Some("A_pickup"),Some("A_plain")]);
}

#[test]
fn ungrouped_runs_have_a_gutter_after_groups_but_no_internal_gaps() {
    for expanded in [false,true] {
        for pixels_per_point in [1.0,1.5,2.0] {
            let mut panel=named_panel(&["A_one","A_two","plain_one","other","B_one","B_two"]);
            panel.ctx.set_pixels_per_point(pixels_per_point);
            set_display(&panel,true,StringSort::Index,false,if expanded {&["A"]}else{&[]});
            panel.frame(vec![]);
            let frame=panel.frame(vec![]);
            let previous=text_position(&frame,if expanded {"Add String"}else{"A"}).y;
            let first=text_position(&frame,"plain_one").y;
            let second=text_position(&frame,"other").y;
            let next=text_position(&frame,"B").y;
            assert!((first-previous-if expanded {44.0}else{46.0}).abs()<1.1,
                "the ungrouped run must have an 8px top gutter: {}",first-previous);
            assert!((second-first-ROW_HEIGHT).abs()<1.1,"consecutive ungrouped strings stay together");
            assert!((next-second-46.0).abs()<1.1,"spacing on each side of the ungrouped run must match");
        }
    }
}

#[test]
fn whole_group_drop_indicator_has_one_position_per_gap() {
    for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
        for descending in [false, true] {
            for expanded in [false, true] {
                let mut panel = named_panel(&["A_one", "A_two", "B_one", "B_two", "plain", "C_one", "C_two"]);
                panel.ctx.set_pixels_per_point(pixels_per_point);
                set_display(&panel, true, StringSort::Index, descending, if expanded { &["A"] } else { &[] });
                panel.frame(vec![]);
                let frame = panel.frame(vec![]);
                let source_y = text_position(&frame, "C").y;
                let handle = frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots| {
                    egui::pos2(dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0)
                }).min_by(|a,b|(a.y-source_y).abs().total_cmp(&(b.y-source_y).abs())).unwrap();
                let mut sections: Vec<_> = ["A", "B", "plain", "C"].iter().map(|name| {
                    let top = text_position(&frame, name).y;
                    let bottom = if *name == "A" && expanded { text_position(&frame, "Add String").y } else { top };
                    (top, bottom)
                }).collect();
                sections.sort_by(|a,b|a.0.total_cmp(&b.0));
                let pointer = |pos,pressed| egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
                panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
                panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
                for pair in sections.windows(2) {
                    let mut positions = Vec::new();
                    for y in [pair[0].1 + 8.0, pair[1].0 - 8.0] {
                        let event = egui::Event::PointerMoved(egui::pos2(850.0,y));
                        panel.frame(vec![event.clone()]);
                        let hovered = panel.frame(vec![event]);
                        let lines: Vec<_> = hovered.lines.iter().filter(|(points,stroke)|
                            (stroke.width-2.0).abs()<0.01 && stroke.color == panel.ctx.global_style().visuals.selection.stroke.color
                            && points[1].x-points[0].x>600.0).collect();
                        assert_eq!(lines.len(),1,"one indicator must be visible at each valid gap");
                        assert_eq!(hovered.occluded_drop_lines,0,"later row backgrounds must not cover either half of the indicator");
                        positions.push(lines[0].0[0].y);
                    }
                    assert!((positions[0]-positions[1]).abs()<0.1,
                        "same gap must have one position: {positions:?}, descending={descending}, expanded={expanded}");
                }
            }
        }
    }
}

#[test]
fn dragging_an_interleaved_group_compacts_only_its_members_in_one_operation() {
    for expanded in [false, true] {
        for descending in [false,true] {
            let mut panel = named_panel(&["B_TWO","A_ONE","B_ONE","plain","A_TWO"]);
            let languages: Vec<_> = (0..5).map(|index| StringListEdit::SetText {
                index, language: 1, text: format!("Japanese {index}"),
            }).collect();
            strings::apply_string_list_edits(&mut panel.tag,None,&languages).unwrap();
            set_display(&panel,true,StringSort::Index,descending,if expanded { &["B"] } else { &[] });
            panel.frame(vec![]);
            let frame = panel.frame(vec![]);
            let header_y = text_position(&frame,"B").y;
            let handle = frame.grabber_dots.as_chunks::<6>().0.iter().map(|dots| {
                egui::pos2(dots.iter().map(|p|p.x).sum::<f32>()/6.0,dots.iter().map(|p|p.y).sum::<f32>()/6.0)
            }).min_by(|a,b|(a.y-header_y).abs().total_cmp(&(b.y-header_y).abs())).unwrap();
            let target = text_position(&frame,"plain") + Vec2::new(0.0,if descending {-12.0}else{12.0});
            let pointer = |pos,pressed| egui::Event::PointerButton {pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
            panel.frame(vec![egui::Event::PointerMoved(handle),pointer(handle,true)]);
            panel.frame(vec![egui::Event::PointerMoved(handle+Vec2::new(0.0,12.0))]);
            panel.frame(vec![egui::Event::PointerMoved(target)]);
            let dropped = panel.frame(vec![pointer(target,false)]);
            assert_eq!(dropped.orders,vec![vec![1,3,4,0,2]],"descending={descending}");
            assert_eq!(dropped.selected,BTreeSet::from([3,4]));
            let original = panel.tag.write_to_bytes().unwrap();
            let mut doc = crate::core::document::TagDocument::clean(panel.tag);
            crate::core::document::apply::apply_deferred_ops(&mut doc,crate::core::document::apply::DeferredOps {
                index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
                block_ops: vec![crate::core::document::ops::BlockOp { path: "string references".to_owned(),
                    kind: crate::core::document::ops::BlockOpKind::Reorder { order: dropped.orders[0].clone() } }],
                ..Default::default()
            },"Move string group", None);
            let reordered = strings::read_string_list(&doc.tag).unwrap();
            assert_eq!(reordered.entries.iter().map(|entry|entry.texts[1].clone().unwrap()).collect::<Vec<_>>(),
                vec!["Japanese 1","Japanese 3","Japanese 4","Japanese 0","Japanese 2"]);
            let (snapshot,_) = doc.journal.undo(&doc.tag).expect("one group move has an undo step");
            assert_eq!(snapshot.as_slice(),original.as_slice());
            assert!(!doc.journal.can_undo(),"the group move must be one atomic operation");
            panel.tag = doc.tag;
            let cache_id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list cache"));
            panel.ctx.data_mut(|data| data.remove::<Arc<ListCache>>(cache_id));
            panel.frame(vec![]);
            let moved = panel.frame(vec![]);
            assert_eq!(moved.texts.contains(&"B_TWO".to_owned()), expanded,
                "moving a group must preserve its disclosure state, expanded={expanded}, descending={descending}");
            assert!(!moved.texts.contains(&"A_ONE".to_owned()), "other groups must remain collapsed");
        }
    }
}

fn set_selection(panel: &Panel, selected: &[usize]) {
    let id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list view"));
    let mut view = panel.ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap();
    view.selected = selected.iter().copied().collect();
    view.anchor = selected.first().copied();
    panel.ctx.data_mut(|data| data.insert_temp(id, view));
}

fn right_click_at(panel: &mut Panel, at: egui::Pos2) -> Frame {
    let event = |pressed| egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default(),
    };
    panel.frame(vec![egui::Event::PointerMoved(at)]);
    panel.frame(vec![event(true)]);
    panel.frame(vec![event(false)]);
    panel.frame(Vec::new())
}

#[test]
fn grouped_drag_moves_selected_rows_and_keeps_the_group_selected() {
    let mut panel = Panel::new(&["One", "Two", "Three", "Four", "Five"]);
    panel.frame(Vec::new());
    set_selection(&panel, &[0, 2]);
    let frame = panel.frame(Vec::new());
    let handle = frame.grabber_dots[0] + Vec2::new(2.5, 6.0);
    let target = frame.text_rects.iter().find(|(text, _)| text == "Five").unwrap().1.center() + Vec2::new(0.0, 12.0);
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    panel.frame(vec![egui::Event::PointerMoved(handle), pointer(handle, true)]);
    panel.frame(vec![egui::Event::PointerMoved(handle + Vec2::new(0.0, 12.0))]);
    panel.frame(vec![egui::Event::PointerMoved(target)]);
    let dropped = panel.frame(vec![pointer(target, false)]);
    assert_eq!(dropped.orders, vec![vec![1, 3, 4, 0, 2]]);
    assert_eq!(dropped.selected, BTreeSet::from([3, 4]));
    for before in 1..=4 {
        assert_eq!(move_string_rows(5, &BTreeSet::from([1, 2, 3]), before), vec![0, 1, 2, 3, 4]);
    }
}

#[test]
fn row_space_and_text_clicks_select_the_clicked_row() {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let index = frame.text_rects.iter().find(|(text, _)| text == "1").unwrap().1;
    let at = egui::pos2(index.left() - 18.0, index.center().y);
    assert_eq!(click_at(&mut panel, at).selected, BTreeSet::from([1]));
    let text = frame.text_rects.iter().find(|(text, _)| text == "Three").unwrap().1.center();
    assert_eq!(click_at(&mut panel, text).selected, BTreeSet::from([2]));
}

fn click_field_with_modifiers(panel: &mut Panel, at: egui::Pos2, modifiers: egui::Modifiers) -> Frame {
    let pointer = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    panel.frame(vec![egui::Event::PointerMoved(at), pointer(true)]);
    panel.frame(vec![pointer(false)])
}

#[test]
fn field_clicks_edit_one_row_and_modified_clicks_select_without_editing() {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let at = |text: &str| frame.text_rects.iter().find(|(shown, _)| shown == text).unwrap().1.center();
    assert_eq!(click_at(&mut panel, at("One")).selected, BTreeSet::from([0]));
    assert_eq!(panel.ctx.memory(|memory| memory.focused()), panel.text_id);
    assert_eq!(click_field_with_modifiers(&mut panel, at("Three"), egui::Modifiers::SHIFT).selected, BTreeSet::from([0, 1, 2]));
    assert!(panel.ctx.memory(|memory| memory.focused()).is_none(), "Shift-click selects rows rather than entering a field");
    assert_eq!(click_field_with_modifiers(&mut panel, at("Two"), egui::Modifiers::CTRL).selected, BTreeSet::from([0, 2]));
    assert!(panel.ctx.memory(|memory| memory.focused()).is_none(), "Ctrl-click selects rows rather than entering a field");
    assert_eq!(click_at(&mut panel, at("Two")).selected, BTreeSet::from([1]));
    let second = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", ("string text", "strings.multilingual_unicode_string_list|strings|1|0")));
    assert_eq!(panel.ctx.memory(|memory| memory.focused()), Some(second));
    let edited = panel.frame(vec![text("!")]);
    assert!(edited.texts.iter().any(|text| text.contains('!')), "a normal field click still enters editing");
    let pressed = panel.frame(vec![egui::Event::PointerMoved(at("Three")), egui::Event::PointerButton {
        pos: at("Three"), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE,
    }]);
    assert_eq!(pressed.selected, BTreeSet::from([2]), "select as editing starts, including a text-selection drag");
}

#[test]
fn checkbox_selection_survives_field_row_and_context_clicks() {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.checkboxes = true;
    panel.frame(Vec::new());
    set_selection(&panel, &[0, 2]);
    let frame = panel.frame(Vec::new());
    let text = frame.text_rects.iter().find(|(text, _)| text == "Two").unwrap().1.center();
    let expected = BTreeSet::from([0, 2]);
    assert_eq!(click_at(&mut panel, text).selected, expected);
    assert_eq!(click_field_with_modifiers(&mut panel, text, egui::Modifiers::CTRL).selected, expected);
    let index = frame.text_rects.iter().find(|(text, _)| text == "1").unwrap().1.center();
    assert_eq!(click_at(&mut panel, index).selected, expected);
    assert_eq!(right_click_at(&mut panel, text).selected, expected);
}

#[test]
fn context_menu_preserves_a_group_and_includes_text_and_row_actions() {
    let mut panel = Panel::new(&["One", "Two", "\u{E100}"]);
    panel.frame(Vec::new());
    set_selection(&panel, &[0, 2]);
    let frame = panel.frame(Vec::new());
    let at = frame.text_rects.iter().find(|(text, _)| text == "&a_button").unwrap().1.center();
    let menu = right_click_at(&mut panel, at);
    assert_eq!(menu.selected, BTreeSet::from([0, 2]));
    assert!(!menu.texts.iter().any(|text| text.starts_with("Filter")), "completion must not appear behind a context menu");
    for label in ["Copy Text", "Paste Text", "Select All Text", "Insert 2 Rows Above", "Insert 2 Rows Below", "Copy Rows", "Paste Rows", "Cut Rows"] {
        assert!(menu.texts.iter().any(|text| text == label), "{label} missing from {:?}", menu.texts);
    }
    for key in [egui::Key::X, egui::Key::C, egui::Key::V, egui::Key::A] {
        let hint = shortcut_text(&panel.ctx, egui::Modifiers::COMMAND, key);
        assert_eq!(menu.texts.iter().filter(|text| **text == hint).count(), 1, "one text action owns {hint}");
    }
    // Escape closes the menu; right-clicking an unselected index targets it alone.
    panel.frame(vec![key(egui::Key::Escape)]);
    let frame = panel.frame(Vec::new());
    let at = frame.text_rects.iter().find(|(text, _)| text == "1").unwrap().1.center();
    let menu = right_click_at(&mut panel, at);
    assert_eq!(menu.selected, BTreeSet::from([1]));
    for (modifiers, key) in [(egui::Modifiers::COMMAND, egui::Key::C), (egui::Modifiers::NONE, egui::Key::Delete)] {
        assert!(menu.texts.contains(&shortcut_text(&panel.ctx, modifiers, key)));
    }
}

#[test]
fn inserting_around_separate_groups_preserves_languages_and_selects_unique_new_entries() {
    for below in [false, true] {
        let ctx = egui::Context::default();
        crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            let list = list_of(&[("a", "A"), ("b", "B"), ("c", "C"), ("d", "D"), ("e", "E")]);
            let mut view = StringListView { selected: BTreeSet::from([0, 1, 4]), ..Default::default() };
            let mut sinks = EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "strings");
            apply_actions(ui, &list, &TextSyntax::unknown(), true, &mut edit, &mut view,
                ToolbarActions { insert: !below, insert_below: below, ..Default::default() });
            let mut tag = string_list_tag(&["A", "B", "C", "D", "E"]);
            strings::apply_string_list_edits(&mut tag, Some(GameId::Halo3), &[
                StringListEdit::SetText { index: 1, language: 1, text: "Japanese B".to_owned() },
                StringListEdit::SetText { index: 4, language: 1, text: "Japanese E".to_owned() },
            ]).unwrap();
            let edits: Vec<_> = edit.string_list_ops.drain(..).map(|op| op.edit).collect();
            strings::apply_string_list_edits(&mut tag, Some(GameId::Halo3), &edits).unwrap();
            let bytes = tag.write_to_bytes().unwrap();
            let reopened = TagFile::read_from_bytes(&bytes).unwrap();
            let result = strings::read_string_list(&reopened).unwrap();
            assert_eq!(result.entries.len(), 8);
            assert_eq!(result.damaged_offsets, 0);
            assert_eq!(result.entries.iter().filter_map(|entry| entry.id.clone()).collect::<BTreeSet<_>>().len(), 8);
            assert_eq!(view.selected, if below { BTreeSet::from([2, 3, 7]) } else { BTreeSet::from([0, 1, 6]) });
            let originals: Vec<_> = result.entries.iter().filter(|entry| entry.texts[0].is_some()).collect();
            assert_eq!(originals.iter().map(|entry| entry.texts[0].as_deref().unwrap()).collect::<Vec<_>>(), vec!["A", "B", "C", "D", "E"]);
            assert_eq!(originals[1].texts[1].as_deref(), Some("Japanese B"));
            assert_eq!(originals[4].texts[1].as_deref(), Some("Japanese E"));
        });
    }
}

#[test]
fn copied_and_cut_rows_have_the_requested_dashed_borders_and_escape_restores_insert() {
    for (cutting, color) in [(false, Color32::from_rgb(71, 174, 235)), (true, Color32::from_rgb(255, 209, 56))] {
        let mut panel = Panel::new(&["One", "Two"]);
        let data = RowData { hud: false, token: "outline".to_owned(), classic: false, languages: vec!["English".to_owned()], language: 0,
            rows: vec![row_clipboard::Row { id: Some("new".to_owned()), texts: vec![Some("Copied".to_owned())] }] };
        row_clipboard::write(&panel.ctx, &data, &text_syntax(None, Some(GameId::Halo3))).unwrap();
        row_clipboard::set_active(&panel.ctx, row_clipboard::ActiveRows { cutting,
            source: row_clipboard::RowDocument { kit: KitId(1), key: "strings.multilingual_unicode_string_list".to_owned(), id: 1 },
            revision: 1, indices: BTreeSet::from([0]), token: data.token.clone(), data });
        panel.frame(Vec::new());
        let frame = panel.frame(Vec::new());
        assert!(frame.row_borders.contains(&color), "the copied/cut row must paint its dashed border");
        let footer_mode = if cutting { "Pending Cut" } else { "Copied" };
        assert!(frame.texts.iter().any(|text| text.ends_with(&format!(" · 1 {footer_mode}"))), "the footer shows the active clipboard row count");
        let header_bottom = frame.text_rects.iter().find(|(text, _)| text == "String ID").unwrap().1.bottom();
        assert!(frame.row_border_clips.iter().all(|clip| clip.top() >= header_bottom), "row outlines must be clipped below the table header");
        let at = frame.text_rects.iter().find(|(text, _)| text == "0").unwrap().1.center();
        let menu = right_click_at(&mut panel, at);
        let kind = if cutting { "Cut" } else { "Copied" };
        assert!(menu.texts.iter().any(|text| text == &format!("Insert {kind} Row Above")));
        panel.frame(vec![key(egui::Key::Escape)]);
        row_clipboard::dismiss(&panel.ctx);
        let menu = right_click_at(&mut panel, at);
        assert!(!menu.texts.iter().any(|text| text.contains("Pending Cut") || text.ends_with(" Copied")), "Escape removes the clipboard count");
        assert!(menu.texts.iter().any(|text| text == "Insert Row Above"));
        assert!(!menu.texts.iter().any(|text| text.starts_with("Insert Copied") || text.starts_with("Insert Cut")));
    }
}

#[test]
fn control_a_selects_rows_without_checkboxes_but_preserves_text_selection() {
    let mut panel = Panel::new(&["One", "Two", "Three"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let row = frame.text_rects.iter().find(|(text, _)| text == "0").unwrap().1.center();
    click_at(&mut panel, row);
    let select_all = || egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    assert_eq!(panel.frame(vec![select_all()]).selected, BTreeSet::from([0, 1, 2]));
    let frame = panel.frame(Vec::new());
    let text = frame.text_rects.iter().find(|(text, _)| text == "One").unwrap().1.center();
    click_at(&mut panel, text);
    assert_eq!(panel.frame(vec![select_all()]).selected, BTreeSet::from([0]));
    assert_eq!(panel.frame(vec![egui::Event::Copy]).copied, "One");
}

#[test]
fn grouped_mode_hides_clipboard_actions_but_keeps_duplicate_text_clipboard_and_delete() {
    let mut panel = named_panel(&["A_one", "A_two"]);
    set_display(&panel, true, StringSort::Index, false, &["A"]);
    set_selection(&panel, &[0]);
    panel.frame(vec![]);
    panel.frame(vec![]);
    panel.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("test string row clipboard"), "new\tPasted".to_owned()));
    let duplicate = egui::Event::Key {key:egui::Key::D,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::COMMAND};
    for event in [egui::Event::Copy,egui::Event::Cut,egui::Event::Paste("new\tPasted".into())] {
        let frame = panel.frame(vec![event]);
        assert!(frame.row_request.is_none() && frame.edits.is_empty());
    }
    let frame = panel.frame(vec![]);
    let menu = right_click_at(&mut panel,text_position(&frame,"0"));
    for label in ["Copy", "Cut", "Paste", "Insert Copied Row Above", "Insert Copied Row Below"] {
        assert!(!menu.texts.contains(&label.into()),"{label} must be hidden");
    }
    panel.frame(vec![key(egui::Key::Escape)]);
    let duplicated=panel.frame(vec![duplicate]);
    assert!(duplicated.edits.iter().any(|edit|matches!(edit,StringListEdit::Insert {..})),"Ctrl+D stays available");
    panel.frame(vec![]);
    panel.focus_first_text(12);
    panel.frame(vec![]);
    let select_all = egui::Event::Key {key:egui::Key::A,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::COMMAND};
    panel.frame(vec![select_all]);
    let copied = panel.frame(vec![egui::Event::Copy]);
    assert_eq!(copied.copied,"Message text");
    assert!(copied.row_request.is_none());
    let pasted = panel.frame(vec![egui::Event::Paste("Edited text".into())]);
    assert!(pasted.row_request.is_none());
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(committed.edits.iter().any(|edit|matches!(edit,StringListEdit::SetText {index:0,text,..} if text=="Edited text")));
    let frame = panel.frame(vec![]);
    click_at(&mut panel,text_position(&frame,"0"));
    let deleted = panel.frame(vec![key(egui::Key::Delete)]);
    assert!(deleted.edits.contains(&StringListEdit::Remove {indices:vec![0]}));
}

#[test]
fn row_shortcuts_follow_the_active_table_when_the_pointer_leaves_it() {
    let mut panel = Panel::new(&["One", "Two"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let row = frame.text_rects.iter().find(|(text, _)| text == "0").unwrap().1.center();
    click_at(&mut panel, row);
    for cut in [false, true] {
        let frame = panel.frame(vec![egui::Event::PointerMoved(egui::pos2(999.0, 799.0)), if cut { egui::Event::Cut } else { egui::Event::Copy }]);
        assert!(matches!(frame.row_request.as_ref().map(|request| &request.action), Some(RowAction::Copy { cut: actual }) if *actual == cut));
    }
    panel.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("test string row clipboard"), "new\tPasted".to_owned()));
    let pasted = panel.frame(vec![egui::Event::Paste("new\tPasted".to_owned())]);
    assert!(matches!(pasted.row_request.as_ref().map(|request| &request.action), Some(RowAction::Paste { .. })));
    let deleted = panel.frame(vec![key(egui::Key::Delete)]);
    assert!(deleted.edits.contains(&StringListEdit::Remove { indices: vec![0] }));
    // A focused text field owns Copy even with a row selected.
    let frame = panel.frame(Vec::new());
    let text = frame.text_rects.iter().find(|(text, _)| text == "One").unwrap().1.center();
    click_at(&mut panel, text);
    assert!(panel.frame(vec![egui::Event::Copy]).row_request.is_none());
}

#[test]
fn row_paste_menu_checks_the_clipboard_and_copy_shortcut_still_works() {
    for (clipboard, editable, should_paste) in [
        (None, true, false),
        (Some("ordinary text"), true, false),
        (Some("new\tValid\nbroken row"), true, false),
        (Some("new\tAdded"), true, true),
        (Some("new\tAdded"), false, false),
    ] {
        let mut panel = Panel::new(&["One"]);
        panel.editable = editable;
        if let Some(text) = clipboard {
            panel.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("test string row clipboard"), text.to_owned()));
        }
        panel.frame(Vec::new());
        let frame = panel.frame(Vec::new());
        assert!(!frame.texts.iter().any(|text| text == "Copy" || text.contains("Paste strings with")), "clipboard controls no longer occupy the header");
        let at = frame.text_rects.iter().find(|(text, _)| text == "0").unwrap().1.center();
        click_at(&mut panel, at);
        let copied = panel.frame(vec![egui::Event::PointerMoved(at), egui::Event::Copy]);
        assert!(matches!(copied.row_request.as_ref().map(|request| &request.action), Some(RowAction::Copy { cut: false })), "Ctrl+C still copies selected rows");
        let menu = right_click_at(&mut panel, at);
        // Header buttons share labels with the menu, and Delete also has
        // a shortcut hint. Compare the menu's last painted label positions.
        let action_y = |label: &str| menu.text_rects.iter().rfind(|(text, _)| text == label).unwrap().1.center().y;
        for pair in ["Paste", "Cut", "Copy", "Duplicate", "Delete"].windows(2) {
            assert!(action_y(pair[0]) < action_y(pair[1]), "{} must precede {}", pair[0], pair[1]);
        }
        let has_rows = clipboard == Some("new\tAdded");
        for position in ["Above", "Below"] {
            assert_eq!(menu.texts.iter().any(|text| text == &format!("Insert Copied Row {position}")), has_rows);
            assert_eq!(menu.texts.iter().any(|text| text == &format!("Insert Row {position}")), !has_rows);
        }
        let paste = menu.text_rects.iter().find(|(text, _)| text == "Paste").unwrap().1.center();
        let result = click_at(&mut panel, paste);
        assert_eq!(result.row_request.is_some(), should_paste, "clipboard={clipboard:?}, editable={editable}");
        if should_paste {
            assert!(matches!(result.row_request.unwrap().action, RowAction::Paste { mode: PasteMode::Overwrite, data } if data.rows.len() == 1 && data.rows[0].id.as_deref() == Some("new") && data.rows[0].texts[0].as_deref() == Some("Added")));
        }
    }
}

#[test]
fn duplicate_shortcut_acts_on_rows_but_not_a_focused_text_field() {
    let mut panel = Panel::new(&["One", "Two"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let row = frame.text_rects.iter().find(|(text, _)| text == "0").unwrap().1.center();
    click_at(&mut panel, row);
    let duplicate = || egui::Event::Key { key: egui::Key::D, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let frame = panel.frame(vec![duplicate()]);
    assert!(frame.edits.iter().any(|edit| matches!(edit, StringListEdit::Insert { entries, .. } if entries.len() == 1 && entries[0].texts[0].as_deref() == Some("One"))));
    let frame = panel.frame(Vec::new());
    let text = frame.text_rects.iter().find(|(text, _)| text == "One").unwrap().1.center();
    click_at(&mut panel, text);
    assert!(panel.frame(vec![duplicate()]).edits.is_empty());
}

#[test]
fn wrapping_fits_both_columns_grows_rows_and_preserves_the_strings() {
    let text = "A long string with spaces and 日本語 text. ".repeat(12);
    let id = "a_long_identifier_without_spaces_".repeat(9);
    let mut panel = Panel::new(&[&text, "Next row"]);
    strings::apply_string_list_edits(&mut panel.tag, Some(GameId::Halo3), &[
        StringListEdit::SetId { index: 0, id: id.clone() },
    ]).unwrap();
    panel.frame(Vec::new());
    let flat = panel.frame(Vec::new());
    let rect = |frame: &Frame, value: &str| frame.text_rects.iter().find(|(text, _)| text == value).unwrap().1;
    let next_y = rect(&flat, "Next row").top();
    panel.wrap_text = true;
    for _ in 0..3 { panel.frame(Vec::new()); }
    let wrapped = panel.frame(Vec::new());
    for value in [&text, &id] {
        assert!(rect(&wrapped, value).height() > rect(&flat, value).height() * 2.0, "{value} must wrap");
    }
    assert!(rect(&wrapped, "Next row").top() > next_y + ROW_HEIGHT);
    assert!(rect(&wrapped, "Next row").top() > rect(&wrapped, &text).bottom());
    assert!(wrapped.edits.is_empty(), "wrapping never inserts line breaks into the tag");
    panel.focus_first_text(text.chars().count());
    let added = " More words to expand the row.".repeat(20);
    panel.frame(vec![egui::Event::Text(added.clone())]);
    for _ in 0..2 { panel.frame(Vec::new()); }
    let growing = panel.frame(Vec::new());
    assert!(rect(&growing, &(text.clone() + &added)).height() > rect(&wrapped, &text).height());
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(committed.edits.iter().any(|edit| matches!(edit, StringListEdit::SetText { text: value, .. } if value == &(text.clone() + &added))), "Enter must still commit without adding a newline");
    panel.wrap_text = false;
    let flat_again = panel.frame(Vec::new());
    assert!((rect(&flat_again, "Next row").top() - next_y).abs() < 1.0);
}

#[test]
fn bottom_placeholder_adds_one_entry_to_an_empty_list() {
    let mut panel = Panel::new(&[]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let at = frame.text_rects.iter().find(|(text, _)| text == "Add String").unwrap().1.center();
    let added = click_at(&mut panel, at);
    assert!(matches!(added.edits.as_slice(), [StringListEdit::Insert { at: 0, entries }] if entries.len() == 1));
    strings::apply_string_list_edits(&mut panel.tag, Some(GameId::Halo3), &added.edits).unwrap();
    let cache_id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list cache"));
    panel.ctx.data_mut(|data| data.remove::<Arc<ListCache>>(cache_id));
    panel.frame(Vec::new());
    let key = "strings.multilingual_unicode_string_list|strings|0|id";
    let id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", ("string id", key)));
    assert_eq!(panel.ctx.memory(|memory| memory.focused()), Some(id));
}

#[test]
fn view_menu_enables_checkboxes_and_text_context_copy_uses_the_text_selection() {
    let mut panel = Panel::new(&["One", "Two"]);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    assert!(!panel.checkboxes);
    let at = frame.text_rects.iter().find(|(text, _)| text.trim() == "View").unwrap().1.center();
    click_at(&mut panel, at);
    let menu = panel.frame(Vec::new());
    let at = menu.text_rects.iter().find(|(text, _)| text == "Show Selection Checkboxes").unwrap().1.center();
    click_at(&mut panel, at);
    assert!(panel.checkboxes);
    panel.frame(vec![key(egui::Key::Escape)]);
    panel.frame(Vec::new());
    panel.focus_first_text(3);
    panel.frame(Vec::new());
    let frame = panel.frame(Vec::new());
    let at = frame.text_rects.iter().find(|(text, _)| text == "One").unwrap().1.center();
    let menu = right_click_at(&mut panel, at);
    let select_all = menu.text_rects.iter().find(|(text, _)| text == "Select All Text").unwrap().1.center();
    click_at(&mut panel, select_all);
    panel.frame(Vec::new());
    let range = egui::TextEdit::load_state(&panel.ctx, panel.text_id.unwrap()).unwrap().cursor.char_range().unwrap();
    assert_eq!(range.slice_str("One"), "One", "Select All Text restores field focus and selection after closing the menu");
    let menu = right_click_at(&mut panel, at);
    let table_id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list table"));
    let target = panel.ctx.data(|data| data.get_temp::<Option<StringTextMenu>>(table_id.with(("context text", 0usize)))).flatten().unwrap();
    assert_eq!(target.selection.unwrap().slice_str("One"), "One", "right-click preserves the selection for clipboard commands");
    let copy = menu.text_rects.iter().find(|(text, _)| text == "Copy Text").unwrap().1.center();
    assert_eq!(click_at(&mut panel, copy).copied, "One");
}

#[test]
fn table_keyboard_scroll_keys_match_edge_buttons_and_leave_text_navigation_alone() {
    let texts: Vec<String> = (0..200).map(|index| format!("String {index}")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut panel = Panel::new(&refs);
    panel.frame(Vec::new());
    panel.frame(Vec::new());
    let offset = |panel: &Panel| {
        let id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list view"));
        panel.ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap().scroll_offset
    };
    panel.frame(vec![key(egui::Key::End)]);
    for _ in 0..10 { panel.frame(Vec::new()); }
    assert!(panel.frame(Vec::new()).texts.iter().any(|text| text == "String 199"));
    panel.frame(vec![key(egui::Key::Home)]);
    for _ in 0..10 { panel.frame(Vec::new()); }
    assert!(panel.frame(Vec::new()).texts.iter().any(|text| text == "String 0"));
    assert!(offset(&panel) < 1.0);
    panel.frame(vec![key(egui::Key::PageDown)]);
    for _ in 0..10 { panel.frame(Vec::new()); }
    assert!(offset(&panel) > 100.0);
    assert!(!panel.frame(Vec::new()).texts.iter().any(|text| text == "String 199"));
    panel.frame(vec![key(egui::Key::PageUp)]);
    for _ in 0..10 { panel.frame(Vec::new()); }
    assert!(offset(&panel) < 1.0);
    panel.focus_first_text(3);
    panel.frame(Vec::new());
    panel.frame(vec![key(egui::Key::End)]);
    for _ in 0..10 { panel.frame(Vec::new()); }
    assert!(offset(&panel) < 1.0, "End in a text field must move its cursor, not the table");
    let cursor = egui::TextEdit::load_state(&panel.ctx, panel.text_id.unwrap()).unwrap().cursor.char_range().unwrap();
    assert_eq!(cursor.primary.index.0, "String 0".chars().count());
}

#[test]
fn header_and_footer_buttons_scroll_to_both_ends_of_a_long_list() {
    let edges = |panel: &Panel| {
        let id = egui::Id::unique(("field_edit", "test", "strings.multilingual_unicode_string_list", "string list view"));
        let view = panel.ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap();
        (view.can_scroll_up, view.can_scroll_down)
    };
    let texts: Vec<String> = (0..200).map(|index| format!("String {index}")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut panel = Panel::new(&refs);
    panel.frame(Vec::new());
    let first = panel.frame(Vec::new());
    assert!(first.texts.iter().any(|text| text == "String 0"));
    assert!(!first.texts.iter().any(|text| text == "String 199"));
    assert_eq!(edges(&panel), (false, true));
    let bottom = first.text_rects.iter().find(|(text, _)| text == "Scroll to Bottom").unwrap().1.center();
    let top_y = first.text_rects.iter().find(|(text, _)| text == "Scroll to Top").unwrap().1.center().y;
    let count_y = first.text_rects.iter().find(|(text, _)| text == "200 strings · 0 selected").unwrap().1.center().y;
    assert!(bottom.y > top_y + 100.0);
    assert!((bottom.y - count_y).abs() < 2.0, "footer count at {count_y}, button at {}", bottom.y);
    click_at(&mut panel, bottom);
    // Allow the scroll animation to reach its target.
    for _ in 0..10 { panel.frame(Vec::new()); }
    let last = panel.frame(Vec::new());
    assert!(last.texts.iter().any(|text| text == "String 199"), "{:?}", last.texts);
    assert_eq!(edges(&panel), (true, false));
    let top = last.text_rects.iter().find(|(text, _)| text == "Scroll to Top").unwrap().1.center();
    click_at(&mut panel, top);
    for _ in 0..10 { panel.frame(Vec::new()); }
    let first = panel.frame(Vec::new());
    assert!(first.texts.iter().any(|text| text == "String 0"), "{:?}", first.texts);
    assert!(!first.texts.iter().any(|text| text == "String 199"));
    assert_eq!(edges(&panel), (false, true));
    let mut short = Panel::new(&["One"]);
    short.frame(Vec::new());
    let short_frame = short.frame(Vec::new());
    let short_bottom = short_frame.text_rects.iter().find(|(text, _)| text == "Scroll to Bottom").unwrap().1.center();
    assert!(short_bottom.y < 300.0, "short-list footer follows the rows");
    assert_eq!(edges(&short), (false, false), "a list that fits needs neither scroll button");
}

#[test]
fn unicode_text_keeps_its_characters_and_completion_offsets() {
    let syntax = text_syntax(Some(&locate_definitions_root()), Some(GameId::Halo3));
    let text = "é日本語🙂 &a_b";
    assert_eq!(shown_input(text, &syntax), text);
    assert_eq!(shown_input("\u{E100} &a_button", &syntax), "&U+E100 &a_button");
    for cursor in text.char_indices().map(|(at, _)| at).chain([text.len()]) {
        let _ = open_completion(&syntax, text, cursor, &mut CompletionView::default(), "cell");
    }
    let found = open_completion(&syntax, text, text.len(), &mut CompletionView::default(), "cell").unwrap();
    assert_eq!(&text[found.replace], "&a_b");
}

#[test]
fn pasting_a_unicode_glyph_converts_it_without_crashing() {
    let mut panel = Panel::new(&["Press "]);
    panel.frame(Vec::new());
    panel.focus_first_text(6);
    panel.frame(Vec::new());
    panel.frame(vec![egui::Event::Paste("\u{E156}".to_owned())]);
    let after = panel.frame(Vec::new());
    assert!(after.texts.iter().any(|text| text == "Press &U+E156"), "{:?}", after.texts);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(committed.edits, vec![StringListEdit::SetText { index: 0, language: 0, text: "Press \u{E156}".to_owned() }]);
}

/// Halo CE has no `#` keywords, so a `#word` is plain text there, not
/// an error.
#[test]
fn a_hash_word_is_plain_text_in_a_game_without_keywords() {
    let syntax = text_syntax(Some(&locate_definitions_root()), Some(GameId::HaloCe));
    let shown = "#word";
    let analysis = strings::analyze(shown, &syntax);
    assert!(unsupported_keywords(shown, &analysis, &syntax).is_empty());
}

#[test]
fn unknown_keywords_are_red_while_supported_keywords_and_unicode_keep_their_meaning() {
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let shown = "#cause_player #not_a_supported_keyword &U+E156";
    let analysis = strings::analyze(shown, &syntax);
    let colors = TokenColors::new();
    let job = highlighted_job(shown, &analysis, &syntax, &egui::FontId::default(), &colors);
    let color_at = |at| job.sections.iter().find(|section| section.byte_range.contains(&egui::text::ByteIndex(at))).unwrap().format.color;
    assert_ne!(color_at(0), colors.error);
    assert_eq!(color_at(shown.find("#not").unwrap()), colors.error);
    assert_eq!(color_at(shown.find("&U+").unwrap()), colors.code_point);
    assert_eq!(strings::parse_shown("&U+E156", &syntax).unwrap(), "\u{E156}");
}

#[test]
fn numeric_unicode_references_are_green_without_name_suggestions() {
    let syntax = text_syntax(Some(&locate_definitions_root()), Some(GameId::Halo3));
    let shown = "&U+E999 &a_button";
    let analysis = strings::analyze(shown, &syntax);
    let colors = TokenColors::new();
    let job = highlighted_job(shown, &analysis, &syntax, &egui::FontId::default(), &colors);
    let color_at = |at| job.sections.iter().find(|section| section.byte_range.contains(&egui::text::ByteIndex(at))).unwrap().format.color;
    assert_eq!(color_at(0), good_news());
    assert_eq!(color_at(8), foundation_blue());
    assert_ne!(color_at(0), color_at(8));
    for cursor in 1..=7 {
        assert_eq!(open_completion(&syntax, shown, cursor, &mut CompletionView::default(), "cell"), None, "cursor {cursor}");
    }
    assert!(open_completion(&syntax, "&a_b", 4, &mut CompletionView::default(), "cell").is_some());
    assert_eq!(strings::parse_shown("&U+E999", &syntax).unwrap(), "\u{E999}");
}

#[test]
fn typing_an_ampersand_offers_glyph_names_and_enter_inserts_one() {
    let mut panel = Panel::new(&["Press "]);
    panel.frame(Vec::new());
    panel.focus_first_text(6);
    panel.frame(Vec::new());
    assert!(panel.frame(vec![text("&a_b")]).pink, "&a_b alone is not a glyph yet");
    // A new list is measured on its first frame and shown on the next.
    let typed = panel.frame(Vec::new());
    assert!(typed.texts.iter().any(|text| text == "&a_button"), "the list offers a_button: {:?}", typed.texts);
    // Enter takes the highlighted name instead of committing the box.
    let picked = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(picked.edits.is_empty(), "the pick did not commit: {:?}", picked.edits);
    assert!(picked.texts.iter().any(|text| text == "Press &a_button"), "{:?}", picked.texts);
    assert!(!picked.pink);
    // The next Enter commits the text the box now holds.
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(
        committed.edits,
        vec![StringListEdit::SetText { index: 0, language: 0, text: "Press \u{E100}".to_owned() }]
    );
}

/// Opens the list after `typed`, typed at the end of string 0.
fn open_list(panel: &mut Panel, start: usize, typed: &str) -> Frame {
    panel.frame(Vec::new());
    panel.focus_first_text(start);
    panel.frame(Vec::new());
    panel.frame(vec![text(typed)]);
    panel.frame(Vec::new())
}

#[test]
fn the_list_offers_every_name_with_the_best_match_highlighted() {
    let mut panel = Panel::new(&["Press "]);
    let shown = open_list(&mut panel, 6, "&a_");
    // Every glyph the game has, not only those matching what was typed.
    for name in ["&a_button", "&dpad_up", "&back_button"] {
        assert!(shown.texts.iter().any(|text| text == name), "{name} offered: {:?}", shown.texts);
    }
    assert!(shown.texts.iter().any(|text| text == "Filter…"), "a list that scrolls has a filter box");
    assert!(!shown.texts.iter().any(|text| text.contains("Esc close")), "no help line");
    let picked = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(picked.texts.iter().any(|text| text == "Press &a_button"), "{:?}", picked.texts);
}

#[test]
fn clicking_inside_an_existing_shortcut_matches_its_whole_name() {
    let syntax = text_syntax(Some(&locate_definitions_root()), Some(GameId::Halo2));
    let shown = "日本語 &button_verb1 to pick up";
    let start = shown.find('&').unwrap();
    let end = start + "&button_verb1".len();
    for cursor in start + 1..end {
        let open = open_completion(&syntax, shown, cursor, &mut CompletionView::default(), "cell").unwrap();
        let choices = filtered_choices(&syntax, open.kind, "");
        let best = strings::best_match(choices.iter().map(|choice| choice.name.as_str()), &open.typed).unwrap();
        assert_eq!(choices[best].name, "button_verb1", "caret byte {cursor} matched {:?}", open.typed);
        assert_eq!(open.replace, start..end);
    }
    // Completing a name by typing it still closes the suggestions.
    assert!(open_completion(&syntax, shown, end, &mut CompletionView::default(), "cell").is_none());
}

#[test]
fn the_filter_box_narrows_the_list_and_enter_there_inserts_into_the_cell() {
    let mut panel = Panel::new(&["Press "]);
    open_list(&mut panel, 6, "&");
    let cell = panel.text_id.unwrap();
    let filter = cell.with("completion filter");
    panel.ctx.memory_mut(|memory| memory.request_focus(filter));
    panel.frame(Vec::new());
    let narrowed = panel.frame(vec![text("dpad_d")]);
    assert!(narrowed.texts.iter().any(|text| text == "&dpad_down"), "{:?}", narrowed.texts);
    assert!(!narrowed.texts.iter().any(|text| text == "&a_button"), "filtered out");
    assert!(narrowed.edits.is_empty(), "moving into the filter box commits nothing");
    let picked = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(picked.texts.iter().any(|text| text == "Press &dpad_down"), "{:?}", picked.texts);
    panel.frame(Vec::new());
    assert_eq!(panel.ctx.memory(|memory| memory.focused()), Some(cell), "back in the cell");
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(
        committed.edits,
        vec![StringListEdit::SetText { index: 0, language: 0, text: "Press \u{E109}".to_owned() }]
    );
}

/// Unlike a half-typed glyph, a half-typed keyword is valid text, so
/// moving into the filter box must not commit it.
#[test]
fn moving_into_the_filter_box_commits_nothing() {
    let mut panel = Panel::new(&["Win by "]);
    open_list(&mut panel, 7, "#sc");
    let cell = panel.text_id.unwrap();
    panel.ctx.memory_mut(|memory| memory.request_focus(cell.with("completion filter")));
    let moved = panel.frame(Vec::new());
    assert!(moved.edits.is_empty(), "{:?}", moved.edits);
    let narrowed = panel.frame(vec![text("to_w")]);
    assert!(narrowed.edits.is_empty(), "{:?}", narrowed.edits);
    panel.frame(vec![key(egui::Key::Enter)]);
    panel.frame(Vec::new());
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(
        committed.edits,
        vec![StringListEdit::SetText { index: 0, language: 0, text: "Win by #score_to_win".to_owned() }]
    );
}

#[test]
fn an_angle_bracket_offers_the_games_tags() {
    let mut panel = Panel::new(&["Go "]);
    let shown = open_list(&mut panel, 3, "<col");
    assert!(shown.texts.iter().any(|text| text == "<color argb=#AARRGGBB>"), "{:?}", shown.texts);
    panel.frame(vec![key(egui::Key::Enter)]);
    panel.frame(vec![text("x")]);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(
        committed.edits,
        vec![StringListEdit::SetText { index: 0, language: 0, text: "Go <color argb=#FFFFFFFF>x".to_owned() }]
    );
}

#[test]
fn a_pipe_offers_the_games_escapes() {
    let mut panel = Panel::new(&["Line"]);
    let shown = open_list(&mut panel, 4, "|");
    for label in ["|n", "|kAARRGGBB", "|j"] {
        assert!(shown.texts.iter().any(|text| text == label), "{label}: {:?}", shown.texts);
    }
    assert!(shown.texts.iter().any(|text| text == "align right"), "|r is described as what it is");
    panel.frame(vec![key(egui::Key::Enter)]);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(committed.edits, vec![StringListEdit::SetText { index: 0, language: 0, text: "Line|n".to_owned() }]);
}

#[test]
fn markup_the_game_wont_read_is_warned_about_but_still_saves() {
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let shown = "<color>x</color> <build_number/> |kZZ";
    let analysis = strings::analyze(shown, &syntax);
    assert!(!analysis.has_errors(), "markup never stops the tool");
    let hover = markup_hover(shown, &analysis).unwrap();
    let lines: Vec<&str> = hover.lines().collect();
    assert!(lines[0].starts_with("⚠ <color>:") && lines[0].contains("as written"), "{hover}");
    assert!(lines[1].starts_with("⚠ |k:"), "{hover}");
    assert!(lines.iter().any(|line| line.starts_with("<build_number/>: filled in by the game")), "{hover}");
    // And it commits.
    let mut panel = Panel::new(&["x"]);
    panel.frame(Vec::new());
    panel.focus_first_text(1);
    panel.frame(Vec::new());
    panel.frame(vec![text(" <color>")]);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(!committed.pink);
    assert_eq!(committed.edits, vec![StringListEdit::SetText { index: 0, language: 0, text: "x <color>".to_owned() }]);
}

#[test]
fn a_halo4_edit_pairs_the_bindings_it_adds() {
    let path = locate_definitions_root().join("halo4_mcc/multilingual_unicode_string_list.json");
    let mut tag = TagFile::new(path).unwrap();
    let mut texts = vec![None; 17];
    texts[0] = Some("{cui:listing.prop_item_count+1}".to_owned());
    let entry = StringEntry { id: Some("a".to_owned()), texts };
    strings::apply_string_list_edits(&mut tag, Some(GameId::Halo4), &[StringListEdit::Insert { at: 0, entries: vec![entry] }]).unwrap();
    // The tool rebuilds Halo 4's pairs from the text, as it does Reach's,
    // so no binding the editor writes is left without its pair.
    let list = strings::read_string_list(&tag).unwrap();
    assert!(list.has_pair("listing", "prop_item_count"));
}

#[test]
fn hash_keywords_complete_like_glyphs() {
    let mut panel = Panel::new(&["Killed by "]);
    let shown = open_list(&mut panel, 10, "#cause_p");
    for name in ["#cause_player", "#winning_team", "#score_to_win"] {
        assert!(shown.texts.iter().any(|text| text == name), "{name} offered: {:?}", shown.texts);
    }
    assert!(shown.texts.iter().any(|text| text == "Filter…"), "Halo 3's 17 keywords don't all fit");
    assert!(!shown.pink, "an unknown #word is plain text");
    panel.frame(vec![key(egui::Key::Enter)]);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(
        committed.edits,
        vec![StringListEdit::SetText { index: 0, language: 0, text: "Killed by #cause_player".to_owned() }]
    );
}

#[test]
fn escape_closes_the_list_and_a_doubled_ampersand_never_opens_it() {
    let mut panel = Panel::new(&["a"]);
    panel.frame(Vec::new());
    panel.focus_first_text(1);
    panel.frame(Vec::new());
    panel.frame(vec![text(" &")]);
    assert!(panel.frame(Vec::new()).texts.iter().any(|text| text == "&a_button"));
    let closed = panel.frame(vec![key(egui::Key::Escape)]);
    assert!(!closed.texts.iter().any(|text| text == "&a_button"), "Escape closed it");
    panel.frame(vec![text("&")]);
    let doubled = panel.frame(Vec::new());
    assert!(!doubled.texts.iter().any(|text| text == "&a_button"), "&& is a literal &");
    assert!(!doubled.pink);
}

#[test]
fn text_the_tool_would_refuse_is_pink_and_never_commits() {
    let mut panel = Panel::new(&["Films"]);
    panel.frame(Vec::new());
    panel.focus_first_text(5);
    panel.frame(Vec::new());
    let typed = panel.frame(vec![text(" & Clips")]);
    assert!(typed.pink);
    let entered = panel.frame(vec![key(egui::Key::Enter)]);
    assert!(entered.edits.is_empty(), "{:?}", entered.edits);
    let fixed = panel.frame(vec![key(egui::Key::Backspace); 6].into_iter().chain([text("& Clips"), key(egui::Key::Enter)]).collect());
    assert_eq!(fixed.edits, vec![StringListEdit::SetText { index: 0, language: 0, text: "Films & Clips".to_owned() }]);
}

#[test]
fn tab_also_inserts_and_focus_stays_in_the_box() {
    let mut panel = Panel::new(&[""]);
    panel.frame(Vec::new());
    panel.focus_first_text(0);
    panel.frame(Vec::new());
    panel.frame(vec![text("&dpad_u")]);
    panel.frame(Vec::new());
    let picked = panel.frame(vec![key(egui::Key::Tab)]);
    assert!(picked.texts.iter().any(|text| text == "&dpad_up"), "{:?}", picked.texts);
    assert_eq!(panel.ctx.memory(|memory| memory.focused()), panel.text_id, "Tab did not move focus");
}

#[test]
fn escape_puts_back_text_the_tool_would_refuse() {
    let mut panel = Panel::new(&["Films"]);
    panel.frame(Vec::new());
    panel.focus_first_text(5);
    panel.frame(Vec::new());
    panel.frame(vec![text(" & Clips")]);
    let escaped = panel.frame(vec![key(egui::Key::Escape)]);
    let after = panel.frame(Vec::new());
    assert!(escaped.edits.is_empty() && after.edits.is_empty());
    assert!(after.texts.iter().any(|text| text == "Films"), "{:?}", after.texts);
    assert!(!after.pink);
}

/// Typing a space at the end of a text keeps it, even right after a tag:
/// drafts that compare trimmed took it for the value the tag held.
#[test]
fn a_trailing_space_typed_at_the_end_stays() {
    let text = "WEAPONS <color argb=#55ffffff>(1 of 7)</color>";
    let mut panel = Panel::new(&[text]);
    panel.frame(Vec::new());
    panel.focus_first_text(text.chars().count());
    panel.frame(Vec::new());
    panel.frame(vec![egui::Event::Text(" ".to_owned())]);
    let after = panel.frame(Vec::new());
    assert!(after.texts.iter().any(|shown| shown == &format!("{text} ")), "{:?}", after.texts);
    let committed = panel.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(committed.edits, vec![StringListEdit::SetText { index: 0, language: 0, text: format!("{text} ") }]);
}

fn click_at(panel: &mut Panel, at: egui::Pos2) -> Frame {
    let from = at - Vec2::new(20.0, 20.0);
    for step in 1..=3 {
        panel.frame(vec![egui::Event::PointerMoved(from + (at - from) * step as f32 / 3.0)]);
    }
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    panel.frame(vec![press(true)]);
    panel.frame(vec![press(false)])
}

#[test]
fn a_colour_tag_has_a_swatch_that_opens_the_colour_picker() {
    let text = "W <color argb=#80ff0000>(1 of 7)</color>";
    let mut panel = Panel::new(&[text]);
    let frame = panel.frame(Vec::new());
    let red = Color32::from_rgba_unmultiplied(0xFF, 0, 0, 0x80);
    let swatch = frame.rects.iter().find(|(_, fill)| *fill == red).map(|(rect, _)| *rect).expect("a swatch in the tag's colour");
    assert!((swatch.width() - SWATCH_SIZE).abs() < 0.01);
    assert!(frame.texts.iter().any(|shown| shown == text), "the text itself is unchanged: {:?}", frame.texts);
    let clicked = click_at(&mut panel, swatch.center());
    let picker = clicked.colour_picker.expect("the click opens the colour picker");
    assert_eq!(picker.color32(), red, "on the tag's colour");
    // OK writes the digits back, as eight upper-case hex digits.
    let Some(ColorPopupResult::StringListOp { op, .. }) = picker.string_list_colour_ok() else { panic!() };
    assert_eq!(op.edit, StringListEdit::SetText { index: 0, language: 0, text: text.replace("80ff0000", "80FF0000") });
}

#[test]
fn picking_a_colour_first_saves_what_was_typed() {
    let text = "<color argb=#FF00FF00>go";
    let mut panel = Panel::new(&[text]);
    panel.frame(Vec::new());
    panel.focus_first_text(text.chars().count());
    panel.frame(Vec::new());
    let typed = panel.frame(vec![egui::Event::Text("!".to_owned())]);
    let green = Color32::from_rgb(0, 0xFF, 0);
    let swatch = typed.rects.iter().find(|(_, fill)| *fill == green).map(|(rect, _)| *rect).unwrap();
    let mut edits = Vec::new();
    let from = swatch.center() - Vec2::new(20.0, 20.0);
    for step in 1..=3 {
        edits.extend(panel.frame(vec![egui::Event::PointerMoved(from + (swatch.center() - from) * step as f32 / 3.0)]).edits);
    }
    let press = |pressed| egui::Event::PointerButton { pos: swatch.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    edits.extend(panel.frame(vec![press(true)]).edits);
    let released = panel.frame(vec![press(false)]);
    edits.extend(released.edits);
    assert_eq!(edits, vec![StringListEdit::SetText { index: 0, language: 0, text: format!("{text}!") }]);
    let picker = released.colour_picker.expect("opens");
    let Some(ColorPopupResult::StringListOp { op, .. }) = picker.string_list_colour_ok() else { panic!() };
    assert_eq!(op.edit, StringListEdit::SetText { index: 0, language: 0, text: "<color argb=#FF00FF00>go!".to_owned() });
}

#[test]
fn a_read_only_list_takes_no_typing() {
    let mut panel = Panel::new(&["Fixed"]);
    panel.editable = false;
    panel.frame(Vec::new());
    panel.focus_first_text(5);
    panel.frame(Vec::new());
    let frame = panel.frame(vec![text(" &x"), key(egui::Key::Enter)]);
    assert!(frame.edits.is_empty());
    assert!(frame.texts.iter().any(|text| text == "Fixed"));
}

fn list_of(texts: &[(&str, &str)]) -> StringList {
    let mut tag = string_list_tag(&[]);
    let entries = texts
        .iter()
        .map(|(id, text)| {
            let mut texts = vec![None; 12];
            texts[0] = Some((*text).to_owned());
            StringEntry { id: Some((*id).to_owned()), texts }
        })
        .collect();
    strings::apply_string_list_edits(&mut tag, None, &[StringListEdit::Insert { at: 0, entries }]).unwrap();
    strings::read_string_list(&tag).unwrap()
}

#[test]
fn copying_requests_whole_rows_instead_of_language_only_tool_text() {
    let list = list_of(&[("a", "Say \"hi\" & \u{E100}"), ("b", "B")]);
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let ctx = egui::Context::default();
    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        crate::app::editor::fields::with_test_edit_context(|edit| {
            let mut view = StringListView { selected: BTreeSet::from([0, 1]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, false, edit, &mut view, ToolbarActions { copy: true, ..ToolbarActions::default() });
            let request = edit.string_row_request.take().unwrap();
            assert_eq!(request.selected, BTreeSet::from([0, 1]));
            assert!(matches!(request.action, RowAction::Copy { cut: false }));
        });
    });
}

#[test]
fn removing_is_immediate_in_every_mode() {
    let list = list_of(&[("a", "A"), ("b", "B")]);
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let ctx = egui::Context::default();
    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        crate::app::editor::fields::with_test_edit_context(|edit| {
            let remove = || ToolbarActions { remove: true, ..ToolbarActions::default() };
            let mut view = StringListView { selected: BTreeSet::from([1]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, false, edit, &mut view, remove());
            assert_eq!(edit.string_list_ops.iter().map(|op| op.edit.clone()).collect::<Vec<_>>(), vec![StringListEdit::Remove { indices: vec![1] }]);
            edit.string_list_ops.clear();
            let mut view = StringListView { selected: BTreeSet::from([0]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, true, edit, &mut view, remove());
            assert_eq!(edit.string_list_ops.iter().map(|op| op.edit.clone()).collect::<Vec<_>>(), vec![StringListEdit::Remove { indices: vec![0] }]);
        });
    });
}

/// A global HUD message list's slots are fixed outside expert mode:
/// removing is refused there, and goes through in expert mode. The case
/// above uses a list no lock applies to, so expert mode changes nothing.
#[test]
fn a_global_hud_lists_slots_change_only_in_expert_mode() {
    let mut list = list_of(&[("a", "A"), ("b", "B")]);
    list.storage = Storage::HudMessages;
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let ctx = egui::Context::default();
    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        crate::app::editor::fields::with_test_edit_context(|edit| {
            edit.hud_message_usage = super::super::hud_messages::HudMessageUsage::Global;
            let remove = || ToolbarActions { remove: true, ..ToolbarActions::default() };
            let mut view = StringListView { selected: BTreeSet::from([1]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, false, edit, &mut view, remove());
            assert!(edit.string_list_ops.is_empty(), "locked outside expert mode");
            let mut view = StringListView { selected: BTreeSet::from([1]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, true, edit, &mut view, remove());
            assert_eq!(edit.string_list_ops.iter().map(|op| op.edit.clone()).collect::<Vec<_>>(), vec![StringListEdit::Remove { indices: vec![1] }]);
        });
    });
}

#[test]
fn a_structural_action_waits_for_a_held_string_draft() {
    let list = list_of(&[("a", "A"), ("b", "B"), ("c", "C")]);
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let ctx = egui::Context::default();
    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        crate::app::editor::fields::with_test_edit_context(|edit| {
            // A refused draft on row 2, left behind when its cell lost focus.
            let key = format!("{}|strings|2|0", edit.tag_key);
            let draft = edit.buffers.draft_mut_exact(&key, "C");
            draft.text = "C with a refused edit".to_owned();
            draft.changed = true;
            for actions in [
                ToolbarActions { remove: true, ..ToolbarActions::default() },
                ToolbarActions { add: true, ..ToolbarActions::default() },
                ToolbarActions { duplicate: true, ..ToolbarActions::default() },
                ToolbarActions { insert: true, ..ToolbarActions::default() },
            ] {
                let mut view = StringListView { selected: BTreeSet::from([0]), ..StringListView::default() };
                apply_actions(ui, &list, &syntax, true, edit, &mut view, actions);
                assert!(edit.string_list_ops.is_empty(), "a structural edit moved the rows under the draft");
            }
        });
    });
}

#[test]
fn duplicates_get_ids_of_their_own() {
    let list = list_of(&[("a", "A"), ("a_copy", "A2")]);
    let syntax = text_syntax(None, Some(GameId::Halo3));
    let ctx = egui::Context::default();
    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        crate::app::editor::fields::with_test_edit_context(|edit| {
            let mut view = StringListView { selected: BTreeSet::from([0, 1]), ..StringListView::default() };
            apply_actions(ui, &list, &syntax, false, edit, &mut view, ToolbarActions { duplicate: true, ..ToolbarActions::default() });
            let StringListEdit::Insert { at, entries } = &edit.string_list_ops[0].edit else { panic!() };
            assert_eq!(*at, 2);
            let ids: Vec<_> = entries.iter().map(|entry| entry.id.clone().unwrap()).collect();
            assert_eq!(ids, ["a_copy_2", "a_copy_copy"]);
        });
    });
}

#[test]
fn shift_click_selects_a_run_of_what_is_shown() {
    let mut view = StringListView::default();
    let visible = [0, 2, 5, 7];
    select(&mut view, &visible, &visible, 2, egui::Modifiers::NONE);
    select(&mut view, &visible, &visible, 7, egui::Modifiers::SHIFT);
    assert_eq!(view.selected, BTreeSet::from([2, 5, 7]));
    select(&mut view, &visible, &visible, 0, egui::Modifiers::COMMAND);
    assert_eq!(view.selected, BTreeSet::from([0, 2, 5, 7]));
}

/// An anchor in a closed group (left there by a header click) still
/// anchors a Shift range, which runs over display order with the closed
/// group's members at its header, rather than dropping the selection.
#[test]
fn shift_click_from_an_anchor_in_a_closed_group_extends_the_selection() {
    let mut view = StringListView::default();
    let visible = [0, 1];
    let order = [0, 1, 2, 3];
    view.selected = BTreeSet::from([2, 3]);
    view.anchor = Some(2);
    select(&mut view, &visible, &order, 1, egui::Modifiers::SHIFT);
    assert_eq!(view.selected, BTreeSet::from([1, 2]));
}

#[test]
fn duplicate_and_empty_ids_are_problems() {
    let list = list_of(&[("a", "A"), ("b", "B")]);
    assert!(id_problem(&list, 1, "a").is_some());
    assert!(id_problem(&list, 0, "a").is_none());
    assert!(id_problem(&list, 0, "").is_some());
    assert!(id_problem(&list, 0, " a").is_some());
    // The colour's quick answer agrees with the message's.
    for (index, id) in [(1, "a"), (0, "a"), (0, ""), (0, " a")] {
        assert_eq!(id_has_problem(&list, index, id), id_problem(&list, index, id).is_some(), "{index} {id:?}");
    }
}
