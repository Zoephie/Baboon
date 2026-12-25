//! Search's result windows: query results and field-value search.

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
    /// In-flight walks whose referrer changed before they answered.
    pub(in crate::app) superseded_walks: HashSet<usize>,
    /// Rows whose tag could not be read, with why. Their occurrence list is
    /// empty, but "no direct field found" would claim the tag was read.
    pub(in crate::app) unreadable: HashMap<usize, String>,
    /// Which query this window shows, from [`next_query_request`]. There is
    /// one results window, so an answer from a worker started before this
    /// window opened belongs to an older query and must not replace it.
    pub(in crate::app) request: u64,
    /// The rows last laid out and what they were laid out from, so a list of
    /// thousands of tags is not rebuilt every frame. See [`Self::rows`].
    rows: Option<(RowLayoutKey, Vec<QueryResultRow>)>,
}

/// Everything the row list depends on: the entry count, whether rows expand,
/// and each expanded row with its walked occurrence count (absent while
/// loading) and whether its tag could not be read.
type RowLayoutKey = (usize, bool, Vec<(usize, Option<usize>, bool)>);

/// Numbers queries in the order they start, so a late worker answer can tell
/// whether the results window has since moved on to a newer query.
pub(in crate::app) fn next_query_request() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl QueryResultsWindow {
    pub(in crate::app) fn new(results: TagQueryResults) -> Self {
        Self::for_request(results, next_query_request())
    }

    /// A window showing the answer to `request`, which started earlier.
    pub(in crate::app) fn for_request(results: TagQueryResults, request: u64) -> Self {
        Self {
            request,
            results,
            expanded: HashSet::new(),
            occurrences: HashMap::new(),
            loading: HashSet::new(),
            superseded_walks: HashSet::new(),
            unreadable: HashMap::new(),
            rows: None,
        }
    }

    /// The results as lines, laid out again only when what they show changed.
    /// The key costs one entry per expanded row, not one per result.
    fn rows(&mut self) -> &[QueryResultRow] {
        let mut expanded: Vec<(usize, Option<usize>, bool)> = self
            .expanded
            .iter()
            .map(|&index| (index, self.occurrences.get(&index).map(Vec::len), self.unreadable.contains_key(&index)))
            .collect();
        expanded.sort_unstable();
        let key = (self.results.entries.len(), self.results.ref_target.is_some(), expanded);
        if self.rows.as_ref().is_none_or(|(built, _)| *built != key) {
            #[cfg(test)]
            tests::ROW_LISTS_BUILT.with(|built| built.set(built.get() + 1));
            let (expanded, occurrences, unreadable) = (&self.expanded, &self.occurrences, &self.unreadable);
            let rows = query_result_rows(key.0, key.1, |index| {
                expanded.contains(&index).then(|| occurrences.get(&index).map(Vec::len))
            })
            .into_iter()
            .map(|row| match row {
                QueryResultRow::NoOccurrences(index) if unreadable.contains_key(&index) => {
                    QueryResultRow::Unreadable(index)
                }
                row => row,
            })
            .collect();
            self.rows = Some((key, rows));
        }
        self.rows.as_ref().map_or(&[], |(_, rows)| rows.as_slice())
    }

    /// Whether this window shows a query started after `request`, whose
    /// answer is then out of date and must be dropped.
    pub(in crate::app) fn shows_newer_than(&self, request: u64) -> bool {
        self.request > request
    }
}

impl Dialog for QueryResultsWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        // One line per row, entries and their expanded fields alike, so only
        // the rows in view are drawn. A query over a whole source lists
        // thousands of tags.
        self.rows();
        let rows = self.rows.as_ref().map_or(&[][..], |(_, rows)| rows.as_slice());
        let results = &self.results;
        let ctx = cx.egui;
        let mut open = true;
        let mut to_open: Option<String> = None;
        let mut to_reveal: Option<String> = None;
        let mut to_toggle: Vec<usize> = Vec::new();
        let mut to_jump: Option<(String, String)> = None;
        let expanded = &self.expanded;
        let occurrences = &self.occurrences;
        let unreadable = &self.unreadable;
        WindowHeader::new(&results.title).icon(ButtonIcon::Search).close(&mut open).show(ctx, |window| window
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("tag_query_results"))
            .default_width(window_width(ctx, 440.0)),
            |ui| {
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
                    let row_height = ui.spacing().interact_size.y;
                    crate::app::ScrollArea::vertical().max_height(460.0).show_rows(
                        ui,
                        row_height,
                        rows.len(),
                        |ui, range| {
                            for row in &rows[range] {
                                #[cfg(test)]
                                tests::ROWS_BUILT.with(|built| built.set(built.get() + 1));
                                // Scoped by what the row shows, not by its slot in view: the k-th
                                // visible row otherwise kept one id whatever entry filled it, and a
                                // context menu left open while scrolling acted on another entry.
                                ui.push_id(*row, |ui| fixed_height_row(ui, row_height, |ui| match *row {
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
                                            .on_hover_text(if expandable {
                                                "Click to jump to the first reference · \
                                                 right-click for more"
                                            } else {
                                                "Click to open · right-click for more"
                                            });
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
                                    QueryResultRow::Unreadable(index) => {
                                        ui.add_space(22.0);
                                        let error = unreadable.get(&index).map_or("", String::as_str);
                                        ui.label(
                                            RichText::new("could not be read")
                                                .italics()
                                                .color(subtle_dark())
                                                .small(),
                                        )
                                        .on_hover_text(error);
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
                                }));
                            }
                        },
                    );
                }
            });
        for index in to_toggle {
            if self.expanded.remove(&index) {
                // Collapsed — drop the cache so a re-expand re-reads fresh.
                self.occurrences.remove(&index);
                self.unreadable.remove(&index);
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
            self.model.warning("That workspace has been closed");
            return;
        }
        match action {
            QueryResultAction::Jump { key, field_path } => {
                // A referrer walked on a worker was read but not opened, so
                // the jump waits for its load, as a Find result's does.
                self.activate_find_occurrence(
                    ctx,
                    FindOccurrence {
                        tag_key: key,
                        field_path,
                        kind: FindTargetKind::Value,
                        text: "".into(),
                        range: 0..0,
                    },
                );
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
    read: Option<ValuesRead>,
}

/// Whether all field values of a kit are known, as last looked up: that walks
/// the whole kit's list, which is too long for every frame.
#[derive(Clone, Copy)]
struct ValuesRead {
    kit: KitId,
    generation: u64,
    /// Whether a pass was reading them.
    reading: bool,
    /// The interface's time of the look-up. A file changed since makes its
    /// tag unknown again.
    at: f64,
    all: bool,
}

impl ValuesRead {
    /// Seconds until the kit is looked through again.
    const LASTS: f64 = 1.0;

    fn look_up(model: &Model, reading: bool, now: f64) -> Self {
        let kit = &model.kits[model.active];
        // A tag that did not read is looked for again by every search, and
        // keeps no other from being answered at once.
        let all = model
            .listing_entries()
            .is_ok_and(|entries| kit.values.unknown(entries).count() <= kit.values.unreadable());
        Self { kit: kit.id, generation: kit.generation, reading, at: now, all }
    }

    fn still_holds(&self, model: &Model, reading: bool, now: f64) -> bool {
        let kit = &model.kits[model.active];
        (self.kit, self.generation, self.reading) == (kit.id, kit.generation, reading)
            && now - self.at < Self::LASTS
    }
}

impl Dialog for FieldValueSearchWindow {
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let mut do_search = false;
        let mut do_build = false;
        WindowHeader::new("Search Field Values").icon(ButtonIcon::Search).close(&mut open).show(ctx, |window| window
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("field_value_search"))
            .default_width(window_width(ctx, 400.0)),
            |ui| {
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
                let kit = cx.model.active_kit_id();
                let reading = app.search.value_passes.iter().any(|pass| pass.fills_kit(kit));
                let now = ui.input(|input| input.time);
                let read = self
                    .read
                    .filter(|read| read.still_holds(cx.model, reading, now))
                    .unwrap_or_else(|| ValuesRead::look_up(cx.model, reading, now));
                self.read = Some(read);
                ui.horizontal(|ui| {
                    if read.all {
                        ui.label(
                            RichText::new("• indexed — searches are instant")
                                .color(accept_text())
                                .small(),
                        );
                    } else if reading {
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
            cx.send(SearchCommand::ReadFieldValues);
        }
        if !open {
            cx.send(SearchCommand::FieldValueSearchClose);
        }
        open
    }
}

/// One line of the query results window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum QueryResultRow {
    Entry(usize),
    /// An expanded entry's field, by position in its occurrence list.
    Occurrence(usize, usize),
    /// An expanded entry whose walk found no field.
    NoOccurrences(usize),
    /// An expanded entry whose walk has not finished.
    Loading(usize),
    /// An expanded entry whose tag could not be read.
    Unreadable(usize),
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

/// Results of a tag query (find-references / unreferenced), shown in a floating
/// results window. Each entry is clickable to open the tag.
pub(in crate::app) struct TagQueryResults {
    /// The kit the query ran against. Its rows name tags in that kit, so
    /// opening one has to go back to it rather than to whichever kit is
    /// active by the time the row is clicked.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) title: String,
    pub(in crate::app) entries: Vec<TagEntry>,
    /// Optional per-entry annotation (parallel to `entries`), e.g. the map id.
    /// Empty when there are no annotations.
    pub(in crate::app) annotations: Vec<String>,
    /// Optional explanatory note (e.g. when the reference index is unavailable).
    pub(in crate::app) note: Option<String>,
    /// For a "References to X" query: the referenced tag's `(group_tag, rel_path)`
    /// so a clicked row can jump to the exact referencing field. `None` for other
    /// query kinds (unreferenced, map-id, …), which only open the tag.
    pub(in crate::app) ref_target: Option<(u32, String)>,
}

impl TagQueryResults {
    /// A result window with no rows, only `note` (why there are none yet).
    pub(in crate::app) fn note_only(kit: KitId, title: impl Into<String>, note: String) -> Self {
        Self {
            kit,
            title: title.into(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: Some(note),
            ref_target: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Result rows laid out, to tell a virtualized list from one that
        /// lays out every row and lets egui cull the painting.
        pub(super) static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Times the row list was laid out from the results.
        pub(super) static ROW_LISTS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The row list is laid out once and again only when an expansion
    /// changes what it shows, not every frame.
    #[test]
    fn the_result_rows_are_laid_out_again_only_when_an_expansion_changes() {
        let entries: Vec<TagEntry> = (0..3)
            .map(|index| TagEntry {
                key: format!("file:sound/row_{index}.sound"),
                display_path: format!(r"sound\row_{index}.sound"),
                group_tag: u32::from_be_bytes(*b"snd!"),
                group_name: Some("sound".into()),
                location: TagEntryLocation::LooseFile(format!("sound/row_{index}.sound").into()),
            })
            .collect();
        let mut window = QueryResultsWindow::new(TagQueryResults {
            kit: KitId(0),
            title: "References".to_owned(),
            entries,
            annotations: Vec::new(),
            note: None,
            ref_target: Some((u32::from_be_bytes(*b"snd!"), "x".to_owned())),
        });
        ROW_LISTS_BUILT.with(|built| built.set(0));
        assert_eq!(window.rows().len(), 3);
        assert_eq!(window.rows().len(), 3);
        assert_eq!(ROW_LISTS_BUILT.with(std::cell::Cell::get), 1);

        window.expanded.insert(1);
        assert_eq!(window.rows()[2], QueryResultRow::Loading(1));
        window.occurrences.insert(1, Vec::new());
        window.unreadable.insert(1, "bad".to_owned());
        assert_eq!(window.rows()[2], QueryResultRow::Unreadable(1));
        assert_eq!(ROW_LISTS_BUILT.with(std::cell::Cell::get), 3);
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
                group_name: Some("sound".into()),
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
