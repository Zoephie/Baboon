//! Searching field values, and the pass over a kit's tags that reads them.

use super::*;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use blam_sim::tag_files::TagKit;

use crate::app::shell::{spawn_background, spawn_pass};
use crate::app::ui_kit::pace;
use crate::core::source::rows::{KitTagRow, RowParts, TagValues, scan_rows, searchable_value, text_is_searched};
#[cfg(test)]
use crate::core::source::rows::field_text;
use crate::core::source::values::{KitValues, KitValuesSnapshot};

impl Baboon {
    /// Applies `WorkerMessage::FieldValueSearchFinished`, the answer to the
    /// search that waits for it. One that was stopped, or whose place another
    /// search took, waits for none.
    pub(in crate::app) fn handle_field_value_search_finished(
        &mut self,
        stamp: KitStamp,
        request: u64,
        query: &str,
        result: Result<FieldValueSearch, String>,
    ) {
        self.drop_passes_of_closed_sources();
        let Some(pass) = self.search.value_passes.iter_mut().find(|pass| pass.waiting == Some(request)) else {
            return;
        };
        let changed = !pass.changed.is_empty();
        // The pass goes on to the tags nobody waited for.
        pass.waiting = None;
        self.search.field_value_searching = false;
        // There is one results window: a query opened there after this search
        // started is newer, and these results must not replace it.
        if self
            .dialogs
            .get::<QueryResultsWindow>()
            .is_some_and(|window| window.shows_newer_than(request))
        {
            self.model.warning(format!("Field search for \"{query}\" finished after a newer query; its results were dropped."));
            return;
        }
        // The results name tags in the kit the search ran in, which may not be
        // the one focused by the time they arrive.
        if changed || self.model.resolve_stamp(stamp).is_none() {
            // The status still says the search is running; it is not, and
            // its results are gone.
            self.model.warning(format!(
                "Field search for \"{query}\" was dropped: the tags changed while it ran. Search again."
            ));
            return;
        }
        match result {
            Ok(search) => self.show_field_values(stamp.kit, request, query, search),
            Err(error) => self.model.error(format!("Field search failed: {error}")),
        }
    }

    /// Lists what a search of field values found.
    fn show_field_values(&mut self, kit: KitId, request: u64, query: &str, search: FieldValueSearch) {
        let FieldValueSearch { matches, unreadable } = search;
        let (entries, annotations): (Vec<TagEntry>, Vec<String>) =
            matches.into_iter().map(|m| (m.entry, m.label)).unzip();
        let note = with_unreadable_count(field_search_note(query, entries.len()), unreadable);
        self.model.info(format!("Field search for \"{query}\": {} match(es)", entries.len()));
        self.dialogs.open(QueryResultsWindow::for_request(
            TagQueryResults {
                kit,
                title: format!("Field value '{query}' ({})", entries.len()),
                entries,
                annotations,
                note,
                ref_target: None,
            },
            request,
        ));
    }
}

/// The most matches a field-value search lists.
const FIELD_SEARCH_CAP: usize = 1000;

/// The results window's note: none found, or that the list stopped at the
/// cap. A capped list otherwise reads as exactly that many matches.
fn field_search_note(query: &str, found: usize) -> Option<String> {
    if found == 0 {
        Some(format!("No tag field values contain \"{query}\"."))
    } else if found >= FIELD_SEARCH_CAP {
        Some(format!(
            "Showing the first {FIELD_SEARCH_CAP} matches; there may be more. Narrow the search or add a group filter."
        ))
    } else {
        None
    }
}

/// `note` with how many tags could not be read added, when any could not:
/// "none found" is only true of the tags that were read.
fn with_unreadable_count(note: Option<String>, unreadable: usize) -> Option<String> {
    if unreadable == 0 {
        return note;
    }
    let unread = format!("{unreadable} {} could not be read.", if unreadable == 1 { "tag" } else { "tags" });
    Some(match note {
        Some(note) => format!("{note} {unread}"),
        None => unread,
    })
}

/// The first field under `element` whose searchable text holds
/// `query_lower`: its breadcrumb path below `path`, and the text.
pub(in crate::app) fn first_field_value_match(
    element: &TagStruct,
    query_lower: &str,
    path: &str,
) -> Option<(String, String)> {
    let mut walked = path.to_owned();
    let mut hit = None;
    let _ = crate::app::references::visit_fields(
        *element,
        Some((&mut walked, crate::app::references::FieldSegment::Clean)),
        &mut |field, field_path| {
            if let Some(text) = searchable_value(field)
                && !text.is_empty()
                && text.to_ascii_lowercase().contains(query_lower)
            {
                hit = Some((field_path.unwrap_or_default().to_owned(), text.into_owned()));
                return std::ops::ControlFlow::Break(());
            }
            std::ops::ControlFlow::Continue(())
        },
    );
    hit
}

fn truncate_field_value(value: &str) -> String {
    const MAX: usize = 80;
    if value.chars().count() > MAX {
        let head: String = value.chars().take(MAX).collect();
        format!("{head}…")
    } else {
        value.to_owned()
    }
}

/// How often a pass hands over what it has read.
const ROWS_EVERY: Duration = Duration::from_millis(250);
/// How many tags a pass takes from the list at a time.
const PASS_CHUNK: usize = 4096;
/// The half of a tag's row these passes make: its text and its facts.
pub(super) const VALUES_ONLY: RowParts = RowParts { references: false, values: true };

/// A pass over one kit's tags on a worker. It answers the search or the
/// listing that waits for it, and leaves what it read in [`Kit::values`], so
/// nobody reads those tags for it again. Dropped, it stops.
pub(in crate::app) struct ValuePass {
    pub(in crate::app) kit: KitId,
    rows_stamp: KitStamp,
    source_stamp: KitStamp,
    /// [`Kit::source_session`] when it started: what it reads of another
    /// source is of other tags.
    source_session: u64,
    /// The search it still has to answer.
    waiting: Option<u64>,
    listing: Option<u64>,
    /// It goes on to every tag whose values are unknown, not only to those
    /// somebody waits for.
    fills: bool,
    entries: Arc<Vec<TagEntry>>,
    /// Where in `entries` the tags are that it reads.
    reads: Arc<Vec<usize>>,
    /// Tags written, moved or deleted since it started: what it read of them
    /// may be from before.
    changed: HashSet<String>,
    _stop: StopOnDrop,
}

impl ValuePass {
    /// Whether the pass reads all values of `kit` that nobody has read yet.
    pub(super) fn fills_kit(&self, kit: KitId) -> bool {
        self.fills && self.kit == kit
    }
}

/// What a pass needs to hand its rows over, on its worker. Dropped, it says
/// that the pass has ended, whatever became of it: a search nobody answered
/// would keep the window searching for good.
pub(super) struct PassEnd {
    stamp: KitStamp,
    rows_stamp: KitStamp,
    tx: std::sync::mpsc::Sender<WorkerMessage>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    /// The search not answered yet, with its query.
    waiting: Option<(u64, String)>,
    rows: Vec<(String, KitTagRow)>,
    unreadable: usize,
    sent: Instant,
}

impl PassEnd {
    /// Hands over what was read of the tag at `key`, with others in one
    /// message.
    pub(super) fn take(&mut self, key: &str, read: anyhow::Result<TagValues>) {
        match read {
            Ok(values) => self.rows.push((key.to_owned(), KitTagRow { references: Vec::new(), values })),
            Err(_) => self.unreadable += 1,
        }
        if self.sent.elapsed() >= ROWS_EVERY {
            self.hand_over(false);
        }
    }

    fn hand_over(&mut self, done: bool) {
        let rows = std::mem::take(&mut self.rows);
        self.send(WorkerMessage::RowsRead { stamp: self.rows_stamp, rows, unreadable: self.unreadable, done });
        self.sent = Instant::now();
    }

    fn answer(&mut self, result: Result<FieldValueSearch, String>) {
        if let Some((request, query)) = self.waiting.take() {
            self.send(WorkerMessage::FieldValueSearchFinished { stamp: self.stamp, request, query, result });
        }
    }

    /// Raised once nobody waits for the pass any more.
    pub(super) fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub(super) fn send(&self, message: WorkerMessage) {
        // Without a receiver the app is gone.
        let _ = self.tx.send(message);
        pace::answer(&self.ctx);
    }
}

impl Drop for PassEnd {
    fn drop(&mut self) {
        if !self.stop.load(Ordering::Relaxed) {
            self.answer(Err("reading the tags did not finish".to_owned()));
        }
        if std::thread::panicking() {
            // The tags it did not come to are not unreadable.
            self.unreadable = 0;
        }
        self.hand_over(true);
    }
}

/// The search a pass answers, as its worker holds it.
struct ValueSearch {
    /// Lower case.
    text: String,
    /// Search only tags of these groups.
    groups: Option<Vec<u32>>,
}

impl ValueSearch {
    fn asks_for(&self, entry: &TagEntry) -> bool {
        self.groups.as_ref().is_none_or(|groups| groups.contains(&entry.group_tag))
    }
}

/// What a search found, by place in the list: in the tags read before all at
/// once, and in the others as they are read, which is in the list's order.
#[derive(Default)]
struct FieldAnswer {
    known: Vec<(usize, String)>,
    read: Vec<(usize, String)>,
    unreadable: usize,
}

impl FieldAnswer {
    /// Whether the tags up to `place` fill the results window: no tag after
    /// it adds to the answer.
    fn is_full_at(&self, place: usize) -> bool {
        self.known.partition_point(|(at, _)| *at <= place) + self.read.len() >= FIELD_SEARCH_CAP
    }

    fn into_search(self, entries: &[TagEntry]) -> FieldValueSearch {
        let mut found = self.known;
        found.extend(self.read);
        found.sort_by_key(|(place, _)| *place);
        found.truncate(FIELD_SEARCH_CAP);
        FieldValueSearch {
            matches: found
                .into_iter()
                .map(|(place, label)| FieldValueMatch { entry: entries[place].clone(), label })
                .collect(),
            unreadable: self.unreadable,
        }
    }
}

/// One pass on its worker: the tags of a kit, and which of them to read.
struct ValueJob {
    tags: TagKit,
    source: TagSource,
    game: Option<GameId>,
    entries: Arc<Vec<TagEntry>>,
    reads: Arc<Vec<usize>>,
    /// What was known of the other tags when the pass started.
    known: KitValuesSnapshot,
    search: Option<ValueSearch>,
}

impl ValueJob {
    /// Reads every tag asked for once, those the search waits for first, and
    /// answers the search as soon as no other tag can add to the answer.
    fn run(&self, mut end: PassEnd, stop: &AtomicBool) {
        if let Some(search) = &self.search {
            let asks_for = |entry: &TagEntry| search.asks_for(entry);
            let known = self.known.search(&self.entries, &search.text, FIELD_SEARCH_CAP, &asks_for, stop);
            let mut answer = Some(FieldAnswer { known, ..FieldAnswer::default() });
            let (first, later): (Vec<usize>, Vec<usize>) = self.reads.iter().copied().partition(|&place| {
                let entry = &self.entries[place];
                asks_for(entry) && text_is_searched(entry.group_tag, self.game)
            });
            self.read(&first, stop, &mut |place, values| {
                let entry = &self.entries[place];
                if let Some(answer) = &mut answer {
                    match &values {
                        Ok(values) => {
                            if let Some(label) = self.label_of_hit(entry, values, &search.text) {
                                answer.read.push((place, label));
                            }
                        }
                        Err(_) => answer.unreadable += 1,
                    }
                }
                end.take(&entry.key, values);
                if let Some(full) = answer.take_if(|answer| answer.is_full_at(place)) {
                    end.answer(Ok(full.into_search(&self.entries)));
                }
            });
            if let Some(answer) = answer
                && !stop.load(Ordering::Relaxed)
            {
                end.answer(Ok(answer.into_search(&self.entries)));
            }
            self.read(&later, stop, &mut |place, values| end.take(&self.entries[place].key, values));
        } else {
            self.read(&self.reads, stop, &mut |place, values| end.take(&self.entries[place].key, values));
        }
    }

    /// Reads the tags at `places` on several threads and hands each to `each`,
    /// in order, on this one.
    fn read(
        &self,
        places: &[usize],
        stop: &AtomicBool,
        each: &mut dyn FnMut(usize, anyhow::Result<TagValues>),
    ) {
        for places in places.chunks(PASS_CHUNK) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            scan_rows(
                &self.tags, &self.source, (places.len(), |at| &self.entries[places[at]]),
                VALUES_ONLY, stop, &|_, _| {}, &mut |at, row| {
                    each(places[at], row.map(|row| row.values));
                    ControlFlow::Continue(())
                },
            );
        }
    }

    /// The first field of the tag at `entry` that holds `text`, and what it
    /// holds. Only a tag whose values say that it is a hit is read for it.
    fn label_of_hit(&self, entry: &TagEntry, values: &TagValues, text: &str) -> Option<String> {
        if !values.text.unpack().contains(text) {
            return None;
        }
        let tag = crate::core::source::read_entry_scan(&self.source, entry).ok()?;
        let (path, value) = first_field_value_match(&tag.root(), text, "")?;
        Some(format!("{path} = {}", truncate_field_value(&value)))
    }
}

/// Where in `entries` the tags are whose values nobody has read.
fn unknown_places(values: &KitValues, entries: &[TagEntry]) -> Vec<usize> {
    let mut unknown = values.unknown(entries).peekable();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| unknown.next_if(|next| std::ptr::eq(*next, *entry)).is_some())
        .map(|(place, _)| place)
        .collect()
}

/// Whether the values of the tag at `entry` are known.
pub(super) fn values_known(values: &KitValues, entry: &TagEntry) -> bool {
    values.is_complete(std::slice::from_ref(entry))
}

impl Baboon {
    /// Search the field values of the active kit's saved tags for `query`, in
    /// tags of the groups `group` names if it names any. The tags whose
    /// values are known answer from them; the others are read, once, by the
    /// same pass that keeps their values for the next search.
    pub(in crate::app) fn begin_field_value_search(
        &mut self,
        query: &str,
        group: &str,
        ctx: &egui::Context,
    ) {
        let display = query.trim().to_owned();
        if display.is_empty() || self.model.source().is_none() {
            return;
        }
        // A loose folder mid-scan lists only the folders browsed so far:
        // searching those would report "none found" for the rest.
        let entries = match self.model.shared_listing_entries() {
            Ok(entries) => entries,
            Err(note) => {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults::note_only(
                    self.model.active_kit_id(),
                    format!("Field value '{display}'"),
                    note,
                )));
                return;
            }
        };
        let group = group.trim();
        let groups = (!group.is_empty()).then(|| self.model.groups_matching(&entries, &group.to_ascii_lowercase()));
        if let Some(groups) = &groups {
            let game = self.model.source_game();
            if groups.is_empty() {
                let none = FieldValueSearch { matches: Vec::new(), unreadable: 0 };
                self.show_field_values(self.model.active_kit_id(), next_query_request(), &display, none);
                return;
            }
            if !groups.iter().any(|&group| text_is_searched(group, game)) {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults::note_only(
                    self.model.active_kit_id(),
                    format!("Field value '{display}'"),
                    format!("The field values of \"{group}\" tags are not searched."),
                )));
                return;
            }
        }
        self.model.info(format!("Searching field values for \"{display}\"…"));
        let first = groups.as_ref().and_then(|groups| groups.first().copied());
        let waiting = FieldValueQuery { request: next_query_request(), query: display, group: first };
        self.begin_value_pass(self.model.active, Some(waiting), groups, ctx);
    }

    /// One pass that answers the waiting search as it goes and fills
    /// [`Kit::values`]. Without a search it reads what is unknown and nobody
    /// reads yet.
    pub(in crate::app) fn begin_read_values(
        &mut self,
        kit_index: usize,
        waiting: Option<FieldValueQuery>,
        ctx: &egui::Context,
    ) {
        let groups = waiting.as_ref().and_then(|query| query.group).map(|group| vec![group]);
        self.begin_value_pass(kit_index, waiting, groups, ctx);
    }

    /// [`Self::begin_read_values`], the search over tags of any of `groups`.
    fn begin_value_pass(
        &mut self,
        kit_index: usize,
        waiting: Option<FieldValueQuery>,
        groups: Option<Vec<u32>>,
        ctx: &egui::Context,
    ) {
        let Some(tags) = self.saved_tags(kit_index) else { return };
        let Some(kit) = self.model.kits.get(kit_index) else { return };
        // A part-scanned loose folder lists some of its tags: values read of
        // those would answer for the whole kit. Wait for the full list.
        let Some(source) = kit.source.as_ref().filter(|source| !loose_folder_unscanned(source)) else { return };
        let kit_id = kit.id;
        let filling = self.search.value_passes.iter().any(|pass| pass.fills_kit(kit_id));
        if waiting.is_none() && filling {
            return;
        }
        let entries = source.shared_full_entry_set();
        let reads = Arc::new(unknown_places(&kit.values, &entries));
        if waiting.is_none() && reads.is_empty() {
            return;
        }
        let search = waiting.as_ref().map(|waiting| ValueSearch {
            text: waiting.query.to_ascii_lowercase(),
            groups,
        });
        let job = ValueJob {
            tags,
            source: source.source.clone(),
            game: source.game,
            entries: entries.clone(),
            reads: reads.clone(),
            known: kit.values.snapshot(),
            search,
        };
        let waiting = waiting.map(|waiting| (waiting.request, waiting.query));
        // There is one search at a time, and one pass that reads a kit's
        // tags: this one takes the place of both.
        let tags = PassTags { index: kit_index, reads, entries, fills: true, listing: None };
        let end = self.register_value_pass(tags, waiting, ctx);
        let stop = end.stop_flag();
        spawn_pass("reading field values", stop, move |stop| job.run(end, stop));
    }

    /// Keeps the state of a pass that is about to start, and gives its worker
    /// what it answers with. A search takes the place of the one before it,
    /// and a pass that fills the kit's values that of the kit's other one.
    pub(super) fn register_value_pass(
        &mut self,
        tags: PassTags,
        waiting: Option<(u64, String)>,
        ctx: &egui::Context,
    ) -> PassEnd {
        let PassTags { index, reads, entries, fills, listing } = tags;
        let kit = &self.model.kits[index];
        let (id, source_session) = (kit.id, kit.source_session);
        let stamp = KitStamp { kit: id, generation: kit.generation };
        // RowsRead is progress for one pass, not for the catalog: two
        // overlapping passes can share a kit generation. Its stamp carries
        // a pass serial, while final query answers carry the catalog stamp.
        static NEXT_PASS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let rows_stamp = KitStamp { kit: id, generation: NEXT_PASS.fetch_add(1, Ordering::Relaxed) };
        self.search.value_passes.retain(|old| {
            !(waiting.is_some() && old.waiting.is_some() || fills && old.fills_kit(id))
        });
        let stop = Arc::new(AtomicBool::new(false));
        self.search.value_passes.push(ValuePass {
            kit: id,
            rows_stamp,
            source_stamp: stamp,
            source_session,
            waiting: waiting.as_ref().map(|(request, _)| *request),
            listing,
            fills,
            entries,
            reads,
            changed: HashSet::new(),
            _stop: StopOnDrop(stop.clone()),
        });
        self.search.field_value_searching = self.search.value_passes.iter().any(|pass| pass.waiting.is_some());
        PassEnd {
            stamp,
            rows_stamp,
            tx: self.tx.clone(),
            ctx: ctx.clone(),
            stop,
            waiting,
            rows: Vec::new(),
            unreadable: 0,
            sent: Instant::now(),
        }
    }

    /// Applies `WorkerMessage::RowsRead`: the values a pass has read since the
    /// last one. They are of saved tags, so a tag written, moved or deleted
    /// since the pass started is left unknown.
    pub(in crate::app) fn handle_rows_read(
        &mut self,
        stamp: KitStamp,
        rows: Vec<(String, KitTagRow)>,
        unreadable: usize,
        done: bool,
    ) {
        self.drop_passes_of_closed_sources();
        let Some(kit) = self.model.kits.iter_mut().find(|kit| kit.id == stamp.kit) else { return };
        let passes = &mut self.search.value_passes;
        let Some(at) = passes.iter().position(|pass| pass.rows_stamp == stamp) else {
            return;
        };
        let pass = &passes[at];
        if pass.source_stamp.generation != kit.generation {
            if done {
                passes.remove(at);
            }
            return;
        }
        let taken: Vec<(String, TagValues)> = rows
            .into_iter()
            .filter(|(key, _)| {
                !pass.changed.contains(key)
                    && kit.entry_for_key(key).is_some_and(|entry| !values_known(&kit.values, entry))
            })
            .map(|(key, row)| (key, row.values))
            .collect();
        for (key, values) in &taken {
            kit.values.set(key, values.clone());
        }
        // A folder that was not scanned yet has no index to keep them in.
        if !taken.is_empty()
            && let Some(source) = kit.source.as_ref()
            && let (Some(root), Some(game)) = (source.source.loose_root(), source.game)
            && !source.all_entries.is_empty()
        {
            let root = root.to_path_buf();
            spawn_background("keeping the field values of tags", move || {
                if let Err(error) = crate::core::source::save_tag_values(game.as_str(), &root, &taken) {
                    eprintln!("keeping the field values of {} tags failed: {error:#}", taken.len());
                }
            });
        }
        if !done {
            return;
        }
        let pass = passes.remove(at);
        if unreadable > 0 {
            for entry in pass.reads.iter().map(|&place| &pass.entries[place]) {
                if !pass.changed.contains(&entry.key) && !values_known(&kit.values, entry) {
                    kit.values.note_unreadable(&entry.key);
                }
            }
        }
    }

    /// The Search Field Values window closed: nothing is read for it any
    /// longer. What was read stays known.
    pub(super) fn stop_field_value_search(&mut self) {
        if self.search.field_value_searching {
            self.model.info("Field search stopped.");
        }
        self.search.value_passes.retain(|pass| !pass.fills);
        self.search.field_value_searching = false;
    }

    /// Stops the passes over kits that closed or have another source. Called
    /// every frame.
    pub(super) fn drop_passes_of_closed_sources(&mut self) {
        if self.search.value_passes.is_empty() {
            return;
        }
        let kits = &self.model.kits;
        self.search
            .value_passes
            .retain(|pass| kits.iter().any(|kit| kit.id == pass.kit && kit.source_session == pass.source_session));
        self.search.field_value_searching = self.search.value_passes.iter().any(|pass| pass.waiting.is_some());
    }

    /// Notes for the running passes over `kit` that the saved tag at `key` is
    /// not the one they may have read.
    pub(super) fn note_changed_under_passes(&mut self, kit: KitId, key: &str) {
        for pass in self.search.value_passes.iter_mut().filter(|pass| pass.kit == kit) {
            pass.changed.insert(key.to_owned());
        }
    }

    pub(super) fn listing_pass_is_current(&self, kit: KitId, request: u64) -> bool {
        self.search.value_passes.iter().any(|pass| {
            pass.kit == kit && pass.listing == Some(request) && pass.changed.is_empty()
        })
    }
}

/// What a pass is to read, as [`Baboon::register_value_pass`] takes it.
pub(super) struct PassTags {
    /// The kit's index in [`Model::kits`].
    pub(super) index: usize,
    pub(super) entries: Arc<Vec<TagEntry>>,
    /// Where in `entries` the tags are that it reads.
    pub(super) reads: Arc<Vec<usize>>,
    pub(super) fills: bool,
    pub(super) listing: Option<u64>,
}

impl Model {
    /// Whether a group matches a (lowercased) group filter — by four-CC or by a
    /// substring of the group's name/extension (e.g. "weap" or "weapon").
    pub(in crate::app) fn group_label_matches(&self, group_tag: u32, filter_lower: &str) -> bool {
        if format_group_tag(group_tag).to_ascii_lowercase() == filter_lower {
            return true;
        }
        crate::app::references::group_extension(self.names(), group_tag)
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains(filter_lower)
    }

    /// The groups among the tags in `entries` that a (lowercased) group filter
    /// matches.
    fn groups_matching(&self, entries: &[TagEntry], filter_lower: &str) -> Vec<u32> {
        let groups: std::collections::BTreeSet<u32> = entries.iter().map(|entry| entry.group_tag).collect();
        groups.into_iter().filter(|&group| self.group_label_matches(group, filter_lower)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, pump_until};
    use crate::core::document::apply::apply_model_variant_ops;
    use crate::core::source::rows::{DeflatedText, row_of};

    /// A pass over no tags whose search has not answered, and what its worker
    /// would hold.
    fn waiting_pass(app: &mut Baboon, index: usize, request: u64) -> PassEnd {
        let tags = PassTags { index, entries: Arc::default(), reads: Arc::default(), fills: true, listing: None };
        app.register_value_pass(tags, Some((request, "grass".to_owned())), &egui::Context::default())
    }

    /// A Halo 3 kit of two models, whose variants are named after `names`.
    fn kit_of_models(name: &str, names: [&str; 2]) -> LooseKit {
        let kit = LooseKit::new(name, "halo3_mcc");
        for (index, variant) in names.into_iter().enumerate() {
            kit.write_mcc(&format!("objects\\model_{index}"), "model", |tag| {
                let create = ModelVariantOp::Create { name: variant.to_owned(), regions: Vec::new() };
                apply_model_variant_ops(tag, vec![create], &mut Dirty::default());
            });
        }
        kit
    }

    /// A list stopped at the cap says so, rather than reading as exactly
    /// that many matches.
    #[test]
    fn a_capped_field_search_says_there_may_be_more() {
        assert!(field_search_note("x", 0).is_some_and(|note| note.contains("No tag field values")));
        assert_eq!(field_search_note("x", 5), None);
        assert!(field_search_note("x", FIELD_SEARCH_CAP).is_some_and(|note| note.contains("may be more")));
    }

    /// Results belong to the kit the search ran in. They were tagged with the
    /// kit focused when they arrived, so switching workspace mid-search gave
    /// rows whose keys resolve nowhere.
    #[test]
    fn field_search_results_belong_to_the_kit_that_ran_the_search() {
        let mut app = Baboon::for_test();
        let searched = app.model.kits[0].id;
        let stamp = KitStamp {
            kit: searched,
            generation: app.model.kits[0].generation,
        };
        let other = KitId(searched.0 + 1);
        app.push_kit(Kit::empty(other, TagNameIndex::default()));
        let request = next_query_request();
        let _end = waiting_pass(&mut app, 0, request);
        app.model.active = 1;

        app.handle_field_value_search_finished(stamp, request, "grass", Ok(FieldValueSearch { matches: Vec::new(), unreadable: 0 }));

        let results = app
            .dialogs
            .close::<QueryResultsWindow>()
            .expect("results")
            .results;
        assert_eq!(results.kit, searched);
    }

    /// There is one results window. A field search that answers after a
    /// newer query opened there must not replace that query's results.
    #[test]
    fn a_field_search_overtaken_by_a_newer_query_is_dropped() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let stamp = KitStamp { kit, generation: app.model.kits[0].generation };
        let request = next_query_request();
        let _end = waiting_pass(&mut app, 0, request);
        app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
            kit,
            title: "References to x".to_owned(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: None,
            ref_target: None,
        }));

        app.handle_field_value_search_finished(stamp, request, "grass", Ok(FieldValueSearch { matches: Vec::new(), unreadable: 0 }));

        let title = app.dialogs.get::<QueryResultsWindow>().map(|window| window.results.title.clone());
        assert_eq!(title.as_deref(), Some("References to x"));
    }

    /// A tag that cannot be read is counted, and the note says so: "none
    /// found" is only true of the tags that were read. The next search counts
    /// it once more, not twice.
    #[test]
    fn a_field_search_counts_the_tags_it_could_not_read() {
        let kit = kit_of_models("field-search-unreadable", ["myhero", "other"]);
        std::fs::write(kit.path("objects\\broken.model"), std::fs::read(kit.path("objects\\model_0.model")).unwrap()).unwrap();
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        std::fs::write(kit.path("objects\\broken.model"), b"no tag").unwrap();
        let ctx = egui::Context::default();
        for _ in 0..2 {
            app.begin_field_value_search("grass", "", &ctx);
            pump_until(&mut app, "the search and its pass", |app| app.search.value_passes.is_empty());
            let results = app.dialogs.close::<QueryResultsWindow>().expect("results").results;
            assert!(results.entries.is_empty());
            assert_eq!(
                results.note.as_deref(),
                Some("No tag field values contain \"grass\". 1 tag could not be read.")
            );
        }
        assert_eq!(with_unreadable_count(None, 0), None);
    }

    /// The first search reads each tag once: the same pass answers it and
    /// leaves every tag's values known, so the next search reads none.
    #[test]
    fn the_pass_that_answers_a_search_leaves_the_kits_values_known() {
        let kit = kit_of_models("field-search-one-pass", ["myhero", "other"]);
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let ctx = egui::Context::default();

        app.begin_field_value_search("HERO", "", &ctx);
        assert!(app.search.field_value_searching);
        pump_until(&mut app, "the search and its pass", |app| app.search.value_passes.is_empty());

        assert!(!app.search.field_value_searching);
        let results = app.dialogs.close::<QueryResultsWindow>().expect("results").results;
        assert_eq!(results.entries.len(), 1);
        assert_eq!(results.entries[0].display_path, "objects\\model_0.model");
        let cold_keys: Vec<_> = results.entries.into_iter().map(|entry| entry.key).collect();
        assert!(results.annotations[0].contains(" = myhero"), "the field and its text: {:?}", results.annotations);
        let entries = kit.entries();
        assert!(app.model.kits[0].values.is_complete(&entries));

        // Gone from the disk, the tags can only answer from what is known.
        for entry in &entries {
            let TagEntryLocation::LooseFile(path) = &entry.location else { panic!("a loose tag") };
            std::fs::remove_file(path).unwrap();
        }
        app.begin_field_value_search("hero", "hlmt", &ctx);
        pump_until(&mut app, "the second search", |app| app.search.value_passes.is_empty());
        let results = app.dialogs.close::<QueryResultsWindow>().expect("results").results;
        assert_eq!(results.entries.into_iter().map(|entry| entry.key).collect::<Vec<_>>(), cold_keys);
        app.begin_field_value_search("hero", "scenario", &ctx);
        let results = app.dialogs.close::<QueryResultsWindow>().expect("no tag of that group to search").results;
        assert!(results.entries.is_empty());
    }

    /// Hits come in the list's order whether a tag was known or read just
    /// now, and the answer waits for no tag past the one that fills it.
    #[test]
    fn known_and_read_hits_answer_in_the_lists_order() {
        let entries: Vec<TagEntry> = (0..FIELD_SEARCH_CAP + 10)
            .map(|index| crate::core::test_kits::loose_entry(&format!("k{index}"), &format!("{index}.model"), 0, None))
            .collect();
        let hit = |place: usize| (place, format!("at {place}"));
        let answer = FieldAnswer { known: vec![hit(0), hit(4), hit(9)], read: vec![hit(2), hit(5)], unreadable: 1 };
        assert!(!answer.is_full_at(entries.len()));
        let search = answer.into_search(&entries);
        let labels: Vec<&str> = search.matches.iter().map(|found| found.label.as_str()).collect();
        assert_eq!(labels, ["at 0", "at 2", "at 4", "at 5", "at 9"]);
        assert_eq!(search.matches[1].entry.key, "k2");
        assert_eq!(search.unreadable, 1);

        let known: Vec<(usize, String)> = (0..FIELD_SEARCH_CAP).map(|place| hit(place + 1)).collect();
        let mut answer = FieldAnswer { known, ..FieldAnswer::default() };
        assert!(!answer.is_full_at(FIELD_SEARCH_CAP - 1));
        assert!(answer.is_full_at(FIELD_SEARCH_CAP));
        answer.read.push(hit(0));
        assert!(answer.is_full_at(FIELD_SEARCH_CAP - 1), "a hit before the others moves the end up");
        let search = answer.into_search(&entries);
        assert_eq!(search.matches.len(), FIELD_SEARCH_CAP);
        assert_eq!(search.matches[0].entry.key, "k0");
    }

    /// What a pass read of a tag that changed under it is left out, and so is
    /// what comes in for a kit whose pass was stopped.
    #[test]
    fn values_read_before_a_tag_changed_stay_out() {
        let kit = kit_of_models("field-search-changed", ["myhero", "other"]);
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let entries = kit.entries();
        let row = |text: &str| KitTagRow {
            references: Vec::new(),
            values: TagValues { text: DeflatedText::of(text), ..TagValues::default() },
        };
        let rows = || entries.iter().map(|entry| (entry.key.clone(), row("text"))).collect::<Vec<_>>();
        let end = waiting_pass(&mut app, 0, next_query_request());
        let stamp = end.rows_stamp;
        app.note_changed_under_passes(stamp.kit, &entries[0].key);

        app.handle_rows_read(stamp, rows(), 0, false);
        assert!(!values_known(&app.model.kits[0].values, &entries[0]), "written since the pass started");
        assert!(values_known(&app.model.kits[0].values, &entries[1]));

        app.model.kits[0].values.forget(&entries[1].key);
        app.stop_field_value_search();
        assert!(end.stop.load(Ordering::Relaxed), "the worker is told");
        assert!(!app.search.field_value_searching);
        app.handle_rows_read(stamp, rows(), 0, false);
        assert!(!values_known(&app.model.kits[0].values, &entries[1]), "nobody reads for this kit");
    }

    #[test]
    fn a_replaced_pass_cannot_publish_rows_or_retire_its_successor() {
        let kit = kit_of_models("field-search-replaced", ["myhero", "other"]);
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let entries = kit.entries();
        let first = waiting_pass(&mut app, 0, next_query_request());
        let second_request = next_query_request();
        let second = waiting_pass(&mut app, 0, second_request);
        let rows = || vec![(entries[0].key.clone(), KitTagRow::default())];
        assert!(first.stop.load(Ordering::Relaxed));
        app.handle_rows_read(first.rows_stamp, rows(), 0, true);
        assert_eq!(app.search.value_passes.len(), 1);
        assert!(!values_known(&app.model.kits[0].values, &entries[0]));

        app.note_changed_under_passes(second.stamp.kit, &entries[0].key);
        app.handle_field_value_search_finished(
            second.stamp,
            second_request,
            "grass",
            Ok(FieldValueSearch { matches: Vec::new(), unreadable: 0 }),
        );
        assert!(app.dialogs.get::<QueryResultsWindow>().is_none());
        app.handle_rows_read(second.rows_stamp, rows(), 0, true);
        assert!(app.search.value_passes.is_empty());
        assert!(!values_known(&app.model.kits[0].values, &entries[0]));
    }

    /// Whatever becomes of its job, a pass ends, and the search that waited
    /// for it hears of it.
    #[test]
    fn a_pass_that_dies_ends_its_search() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let end = waiting_pass(&mut app, 0, next_query_request());
        drop(end);
        app.process_worker_messages(&ctx);
        assert!(!app.search.field_value_searching && app.search.value_passes.is_empty());
        assert_eq!(app.model.status, "Field search failed: reading the tags did not finish");
    }

    /// Text in an array's elements is found like text in a block's, by the
    /// search that reads a tag and by the one that asks what is kept of it.
    #[test]
    fn text_inside_an_array_is_searched() {
        let mut tag =
            TagFile::new(crate::core::test_kits::definitions().join("halo3_mcc/test_tag.json")).unwrap();
        crate::core::document::apply::apply_field_edit(
            &mut tag,
            "complex array[2]/string in array",
            "needle",
        )
        .unwrap();

        let text = row_of(&tag, tag.header.group_tag, Some(GameId::Halo3), VALUES_ONLY).values.text.unpack();
        assert!(text.contains("needle"), "{text}");
        assert_eq!(
            first_field_value_match(&tag.root(), "needle", ""),
            Some(("complex array[2]/string in array".to_owned(), "needle".to_owned()))
        );
    }

    #[test]
    fn search_skips_binary_fields_without_copying_their_contents() {
        let mut tag = TagFile::new(crate::core::test_kits::test_definition_path("halo3_mcc/bitmap.json")).unwrap();
        tag.root_mut().field_mut("processed pixel data").unwrap()
            .set(TagFieldData::Data(vec![42; 1 << 20])).unwrap();
        let field = tag.root().field("processed pixel data").unwrap();
        let count = || crate::app::tests::counting_alloc::ALLOCATIONS.with(std::cell::Cell::get);
        let before = count();
        assert_eq!(searchable_value(&field), None);
        assert_eq!(count(), before);
    }

    #[test]
    fn searchable_text_extracts_text_kinds_only() {
        assert_eq!(
            field_text(TagFieldData::String("Hello".to_owned())).as_deref(),
            Some("Hello")
        );
        assert_eq!(
            field_text(TagFieldData::CharEnum {
                value: 1,
                name: Some("alert".to_owned()),
            })
            .as_deref(),
            Some("alert")
        );
        assert_eq!(
            field_text(TagFieldData::ShortEnum {
                value: 1,
                name: Some("alert#the help text".to_owned()),
            })
            .as_deref(),
            Some("alert"),
            "an option's markup is not searchable text"
        );
        // Numbers / padding carry no searchable text.
        assert_eq!(field_text(TagFieldData::LongInteger(42)), None);
    }

    /// What is kept of a large tag is its whole text: a value far past the
    /// first few kilobytes is found by a search of it as by one that reads
    /// the tag.
    #[test]
    fn the_kept_text_goes_past_the_first_kilobytes_of_a_tag() {
        let mut tag = TagFile::new(crate::core::test_kits::test_definition_path("halo2_mcc/model.json")).unwrap();
        let mut dirty = Dirty::default();
        // Long names, as the block holds at most 64 variants.
        let mut ops: Vec<ModelVariantOp> = (0..40)
            .map(|index| ModelVariantOp::Create {
                name: format!("filler_variant_{index:04}_{}", "x".repeat(100)),
                regions: Vec::new(),
            })
            .collect();
        ops.push(ModelVariantOp::Create {
            name: "needle".to_owned(),
            regions: Vec::new(),
        });
        apply_model_variant_ops(&mut tag, ops, &mut dirty);

        let text = row_of(&tag, tag.header.group_tag, Some(GameId::Halo2), VALUES_ONLY).values.text.unpack();

        assert!(text.len() > 4000, "the fixture is larger than a few kilobytes");
        assert!(first_field_value_match(&tag.root(), "needle", "").is_some());
        assert!(text.contains("needle"), "the kept text matches the search that reads the tag");
    }

    #[test]
    fn first_match_finds_a_string_id_value_and_path() {
        let mut tag = TagFile::new(crate::core::test_kits::test_definition_path("halo2_mcc/model.json")).unwrap();
        let mut dirty = Dirty::default();
        apply_model_variant_ops(
            &mut tag,
            vec![ModelVariantOp::Create {
                name: "myhero".to_owned(),
                regions: Vec::new(),
            }],
            &mut dirty,
        );
        let hit = first_field_value_match(&tag.root(), "hero", "");
        let (path, value) = hit.expect("variant name should match 'hero'");
        assert!(value.to_ascii_lowercase().contains("hero"));
        assert!(path.to_ascii_lowercase().contains("variant"));
        assert!(
            first_field_value_match(&tag.root(), "zzz-not-present", "").is_none(),
            "absent text should not match"
        );
    }
}
