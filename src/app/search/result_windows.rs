//! Search's result windows: query results and field-value search.
//! It owns immediate-mode presentation and request collection; tag mutation, persistence, and source I/O belong to their owning subsystems.

use super::*;

/// The window listing a tag query's results (find references, unreferenced
/// tags, listings). Clicking an entry opens it. For references, a row expands
/// to the fields in it that refer to the target, walked on demand.
pub(in crate::app) struct QueryResultsWindow {
    pub(in crate::app) results: TagQueryResults,
    /// Rows expanded to their occurrences.
    pub(in crate::app) expanded: HashSet<usize>,
    /// Each expanded row's occurrences once walked. Present but empty means
    /// walked and none found; absent means not walked yet.
    pub(in crate::app) occurrences: HashMap<usize, Vec<RefOccurrence>>,
    /// Rows whose occurrences a worker is walking. The tag is read off the UI
    /// thread and never kept as a document: it is not open, so there is no tab
    /// to keep it for.
    pub(in crate::app) loading: HashSet<usize>,
}

impl QueryResultsWindow {
    pub(in crate::app) fn new(results: TagQueryResults) -> Self {
        Self {
            results,
            expanded: HashSet::new(),
            occurrences: HashMap::new(),
            loading: HashSet::new(),
        }
    }
}

impl Dialog for QueryResultsWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let results = &self.results;
        let ctx = cx.egui;
        let mut open = true;
        let mut to_open: Option<String> = None;
        let mut to_reveal: Option<String> = None;
        let mut to_toggle: Vec<usize> = Vec::new();
        let mut to_jump: Option<(String, String)> = None;
        let expanded = &self.expanded;
        let occurrences = &self.occurrences;
        egui::Window::new(&results.title)
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("tag_query_results"))
            .default_width(window_width(ctx, 440.0))
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, &results.title, ButtonIcon::Search, &mut open);
                ui.add_space(8.0);
                if let Some(note) = &results.note {
                    ui.label(RichText::new(note).color(subtle_dark()));
                }
                if !results.entries.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} tag(s)", results.entries.len()))
                                .color(subtle_dark())
                                .small(),
                        );
                        if ui
                            .small_button("Copy paths")
                            .on_hover_text("Copy all result tag paths (one per line)")
                            .clicked()
                        {
                            let text = results
                                .entries
                                .iter()
                                .map(|entry| entry.display_path.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            ui.copy_text(text);
                        }
                    });
                    ui.separator();
                    // A references popup lets each row expand to its per-occurrence
                    // list; other query kinds render a plain clickable row.
                    let expandable = results.ref_target.is_some();
                    // One line per row, entries and their expanded fields
                    // alike, so only the rows in view are drawn. A query over
                    // a whole source lists thousands of tags.
                    let rows = query_result_rows(results.entries.len(), expandable, |index| {
                        expanded
                            .contains(&index)
                            .then(|| occurrences.get(&index).map(Vec::len))
                    });
                    let row_height = ui.spacing().interact_size.y;
                    crate::app::ScrollArea::vertical().max_height(460.0).show_rows(
                        ui,
                        row_height,
                        rows.len(),
                        |ui, range| {
                            for row in &rows[range] {
                                #[cfg(test)]
                                tests::ROWS_BUILT.with(|built| built.set(built.get() + 1));
                                fixed_height_row(ui, row_height, |ui| match *row {
                                    QueryResultRow::Entry(index) => {
                                        let entry = &results.entries[index];
                                        let path = entry.display_path.clone();
                                        let label = match results.annotations.get(index) {
                                            Some(annotation) => format!("{annotation}  —  {path}"),
                                            None => path,
                                        };
                                        if expandable {
                                            let arrow = if expanded.contains(&index) {
                                                "▼"
                                            } else {
                                                "▶"
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(RichText::new(arrow).small())
                                                        .frame(false),
                                                )
                                                .on_hover_text(
                                                    "Show every field that references this tag",
                                                )
                                                .clicked()
                                            {
                                                to_toggle.push(index);
                                            }
                                        }
                                        let row = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&label).color(text_dark()),
                                                )
                                                .sense(Sense::click()),
                                            )
                                            .on_hover_text(
                                                "Click to jump to the first reference · \
                                                 right-click to reveal",
                                            );
                                        if row.clicked() {
                                            to_open = Some(entry.key.clone());
                                        }
                                        context_menu(&row, |ui| {
                                            if ui.button("Open").clicked() {
                                                to_open = Some(entry.key.clone());
                                                close_menu(ui);
                                            }
                                            if ui.button("Reveal in browser").clicked() {
                                                to_reveal = Some(entry.key.clone());
                                                close_menu(ui);
                                            }
                                        });
                                    }
                                    QueryResultRow::Occurrence(index, position) => {
                                        let entry = &results.entries[index];
                                        let occ = &occurrences[&index][position];
                                        ui.add_space(22.0);
                                        let jump = icon_button(
                                            ui,
                                            ButtonIcon::JumpTo,
                                            "Jump to this field",
                                            true,
                                            text_dark(),
                                        );
                                        let label = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(format!("↳ {}", occ.label))
                                                        .color(subtle_dark()),
                                                )
                                                .sense(Sense::click()),
                                            )
                                            .on_hover_text("Jump to this field");
                                        if jump.clicked() || label.clicked() {
                                            to_jump =
                                                Some((entry.key.clone(), occ.field_path.clone()));
                                        }
                                    }
                                    QueryResultRow::NoOccurrences(_) => {
                                        ui.add_space(22.0);
                                        ui.label(
                                            RichText::new("no direct field found")
                                                .italics()
                                                .color(subtle_dark())
                                                .small(),
                                        );
                                    }
                                    QueryResultRow::Loading(_) => {
                                        ui.add_space(22.0);
                                        ui.label(
                                            RichText::new("loading…")
                                                .italics()
                                                .color(subtle_dark())
                                                .small(),
                                        );
                                    }
                                });
                            }
                        },
                    );
                }
            });
        for index in to_toggle {
            if self.expanded.remove(&index) {
                // Collapsed — drop the cache so a re-expand re-reads fresh.
                self.occurrences.remove(&index);
            } else {
                self.expanded.insert(index);
            }
        }
        let action = match (to_jump, to_open, to_reveal) {
            (Some((key, field_path)), _, _) => Some(QueryResultAction::Jump { key, field_path }),
            (None, Some(key), _) => Some(QueryResultAction::Open {
                key,
                ref_target: results.ref_target.clone(),
            }),
            (None, None, Some(key)) => Some(QueryResultAction::Reveal(key)),
            (None, None, None) => None,
        };
        if let Some(action) = action {
            cx.send(SearchCommand::QueryResult {
                kit: results.kit,
                action,
            });
        }
        open
    }
}

impl Baboon {
    /// Carry out what a query results row asked for. Every row names a tag in
    /// the kit the query ran against, so go back to that kit first; if it has
    /// closed the row is inert rather than opening some unrelated tag that
    /// happens to share the key.
    pub(in crate::app) fn apply_query_result_action(&mut self, kit: KitId, action: QueryResultAction, ctx: &egui::Context) {
        if !self.focus_navigation_kit(kit) {
            self.model.status = "That workspace has been closed".to_owned();
            return;
        }
        match action {
            QueryResultAction::Jump { key, field_path } => {
                // The referrer is already loaded (it was walked for its
                // occurrences), so focus it and go straight to the field.
                self.select_entry(key.clone(), &ctx.clone());
                self.navigate_to_field(ctx, &key, &field_path);
            }
            QueryResultAction::Open { key, ref_target } => {
                // For a "References to X" result, queue a jump to the exact
                // field in the referrer that points at X, resolved once the
                // tag loads.
                if let Some((group_tag, rel_path)) = ref_target {
                    self.references.pending_ref_jump = Some(PendingRefJump {
                        kit: self.model.active_kit_id(),
                        tag_key: key.clone(),
                        group_tag,
                        rel_path,
                    });
                }
                self.select_entry(key, &ctx.clone());
            }
            QueryResultAction::Reveal(key) => self.reveal_in_browser(&key),
        }
    }
}

/// What a row of the query results window can ask for. One per frame: a
/// jump wins over an open, which wins over a reveal.
pub(in crate::app) enum QueryResultAction {
    /// Open the tag at `key` and go to the field at `field_path`.
    Jump { key: String, field_path: String },
    /// Open the tag at `key`; for a references query, `ref_target` is the tag
    /// referred to, whose referencing field is jumped to once it loads.
    Open {
        key: String,
        ref_target: Option<(u32, String)>,
    },
    Reveal(String),
}

/// The Search Field Values window: the text to find and the group to limit it
/// to. Search sends them; whether a search is running is the search's, read
/// through [`AppReads`].
#[derive(Default)]
pub(in crate::app) struct FieldValueSearchWindow {
    pub(in crate::app) query: String,
    pub(in crate::app) group: String,
}

impl Dialog for FieldValueSearchWindow {
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let mut do_search = false;
        let mut do_build = false;
        egui::Window::new("Search Field Values")
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("field_value_search"))
            .default_width(window_width(ctx, 400.0))
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Search Field Values", ButtonIcon::Search, &mut open);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Find tags whose field values contain text — strings, string IDs, tag \
                         references, and enum names.",
                    )
                    .color(subtle_dark()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let response = ui.add_enabled(
                        !app.search.field_value_searching,
                        crate::app::ui_kit::singleline_text_edit(&mut self.query)
                            .hint_text(placeholder_text("value to find"))
                            .desired_width(240.0),
                    );
                    let submitted =
                        lost_focus_once(&response) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if app.search.field_value_searching {
                        ui.spinner();
                        ui.label(RichText::new("searching…").color(subtle_dark()));
                    } else if icon_text_button(ui, ButtonIcon::Search, "Search", true).clicked()
                        || submitted
                    {
                        do_search = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("group").color(subtle_dark()).small());
                    ui.add(
                        crate::app::ui_kit::singleline_text_edit(&mut self.group)
                            .hint_text(placeholder_text("any (e.g. weap / weapon)"))
                            .desired_width(180.0),
                    )
                    .on_hover_text("Optional: limit the search to a tag group (four-CC or name).");
                });
                ui.add_space(4.0);
                let indexed = cx.model.kits[cx.model.active]
                    .field_index
                    .is_ready_for(cx.model.kits[cx.model.active].generation);
                ui.horizontal(|ui| {
                    if indexed {
                        ui.label(
                            RichText::new("• indexed — searches are instant")
                                .color(accept_text())
                                .small(),
                        );
                    } else if cx.model.kits[cx.model.active].field_index.is_building() {
                        ui.spinner();
                        ui.label(
                            RichText::new("building index…")
                                .color(subtle_dark())
                                .small(),
                        );
                    } else {
                        ui.label(
                            RichText::new("not indexed — first search scans live")
                                .color(subtle_dark())
                                .small(),
                        );
                        if ui.small_button("Build index").clicked() {
                            do_build = true;
                        }
                    }
                });
            });
        if do_search && !self.query.trim().is_empty() {
            cx.send(SearchCommand::RunFieldValueSearch {
                query: self.query.clone(),
                group: self.group.clone(),
            });
        }
        if do_build {
            cx.send(SearchCommand::BuildFieldIndex);
        }
        open
    }
}

/// One line of the query results window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueryResultRow {
    Entry(usize),
    /// An expanded entry's field, by position in its occurrence list.
    Occurrence(usize, usize),
    /// An expanded entry whose walk found no field.
    NoOccurrences(usize),
    /// An expanded entry whose walk has not finished.
    Loading(usize),
}

/// The results as lines. `expansion(index)` is `None` for a collapsed entry,
/// `Some(None)` for one still loading, and `Some(Some(count))` for one whose
/// fields are known.
fn query_result_rows(
    entries: usize,
    expandable: bool,
    expansion: impl Fn(usize) -> Option<Option<usize>>,
) -> Vec<QueryResultRow> {
    let mut rows = Vec::with_capacity(entries);
    for index in 0..entries {
        rows.push(QueryResultRow::Entry(index));
        if !expandable {
            continue;
        }
        match expansion(index) {
            None => {}
            Some(None) => rows.push(QueryResultRow::Loading(index)),
            Some(Some(0)) => rows.push(QueryResultRow::NoOccurrences(index)),
            Some(Some(count)) => {
                rows.extend((0..count).map(|position| QueryResultRow::Occurrence(index, position)))
            }
        }
    }
    rows
}

/// Lay a row out left to right at exactly `height`, so a `show_rows` list
/// stays where its row count says it is.
pub(in crate::app) fn fixed_height_row<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        add,
    )
    .inner
}

impl Model {
    /// The active kit's game, if its source says.
    pub(in crate::app) fn source_game(&self) -> Option<GameId> {
        self.source().and_then(|source| source.game)
    }

    pub(in crate::app) fn source_tags_root(&self) -> Option<&std::path::Path> {
        self.source().and_then(|source| match &source.source {
            TagSource::LooseFolder { root, .. } => Some(root.as_path()),
            _ => None,
        })
    }

    pub(in crate::app) fn source_definitions_root(&self) -> Option<&std::path::Path> {
        self.source().and_then(|source| match &source.source {
            TagSource::LooseFolder {
                definitions_root, ..
            } => Some(definitions_root.as_path()),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Result rows laid out, to tell a virtualized list from one that
        /// lays out every row and lets egui cull the painting.
        pub(super) static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn an_expanded_result_lists_its_fields_under_it() {
        use QueryResultRow::*;
        let expansion = |index: usize| match index {
            1 => Some(None),
            2 => Some(Some(0)),
            3 => Some(Some(2)),
            _ => None,
        };
        assert_eq!(
            query_result_rows(5, true, expansion),
            [
                Entry(0),
                Entry(1),
                Loading(1),
                Entry(2),
                NoOccurrences(2),
                Entry(3),
                Occurrence(3, 0),
                Occurrence(3, 1),
                Entry(4),
            ]
        );
        assert_eq!(
            query_result_rows(2, false, expansion),
            [Entry(0), Entry(1)],
            "only a references query expands"
        );
    }

    /// The window draws the rows in view, not all of them.
    #[test]
    fn the_query_results_window_draws_only_rows_in_view() {
        let mut app = Baboon::for_test();
        let entries: Vec<TagEntry> = (0..5_000)
            .map(|index| TagEntry {
                key: format!("file:sound/row_{index}.sound"),
                display_path: format!(r"sound\row_{index}.sound"),
                group_tag: u32::from_be_bytes(*b"snd!"),
                group_name: Some("sound".to_owned()),
                location: TagEntryLocation::LooseFile(format!("sound/row_{index}.sound").into()),
            })
            .collect();
        let ctx = egui::Context::default();
        let mut painted = Vec::new();
        for _ in 0..2 {
            ROWS_BUILT.with(|built| built.set(0));
            app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                kit: app.model.kits[0].id,
                title: "Sounds".to_owned(),
                entries: entries.clone(),
                annotations: Vec::new(),
                note: None,
                ref_target: None,
            }));
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 800.0),
                    )),
                    ..Default::default()
                },
                |_| app.dialogs.draw(&cx!(app, &ctx), &app_reads!(app)),
            );
            painted = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .filter(|text| text.starts_with(r"sound\row_"))
                .collect();
        }
        assert!(painted.contains(&r"sound\row_0.sound".to_owned()));
        assert!(!painted.contains(&r"sound\row_4999.sound".to_owned()));
        let built = ROWS_BUILT.with(std::cell::Cell::get);
        assert!(built < 100, "laid out {built} of 5,000 rows");
    }
}
