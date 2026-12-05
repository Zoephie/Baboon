//! Field-value indexing, searching, and TSV header mapping.

use super::*;

impl Baboon {
    /// Applies `WorkerMessage::FieldValueSearchFinished`, rejecting stale source generations.
    pub(in crate::app) fn handle_field_value_search_finished(
        &mut self,
        stamp: KitStamp,
        request: u64,
        query: &str,
        result: Result<FieldValueSearch, String>,
    ) -> bool {
        self.search.field_value_searching = false;
        // There is one results window: a query opened there after this search
        // started is newer, and these results must not replace it.
        if self
            .dialogs
            .get::<QueryResultsWindow>()
            .is_some_and(|window| window.shows_newer_than(request))
        {
            self.model.warning(format!("Field search for \"{query}\" finished after a newer query; its results were dropped."));
            return true;
        }
        // The results name tags in the kit the search ran in, which may not be
        // the one focused by the time they arrive.
        if self.model.resolve_stamp(stamp).is_none() {
            // The status still says the search is running; it is not, and
            // its results are gone.
            self.model.warning(format!(
                "Field search for \"{query}\" was dropped: the tags changed while it ran. Search again."
            ));
            return true;
        }
        match result {
            Ok(FieldValueSearch { matches, unreadable }) => {
                let (entries, annotations): (Vec<TagEntry>, Vec<String>) =
                    matches.into_iter().map(|m| (m.entry, m.label)).unzip();
                let note = with_unreadable_count(field_search_note(query, entries.len()), unreadable);
                self.model.info(format!("Field search for \"{query}\": {} match(es)", entries.len()));
                self.dialogs.open(QueryResultsWindow::for_request(
                    TagQueryResults {
                        kit: stamp.kit,
                        title: format!("Field value '{query}' ({})", entries.len()),
                        entries,
                        annotations,
                        note,
                        ref_target: None,
                    },
                    request,
                ));
            }
            Err(error) => self.model.error(format!("Field search failed: {error}")),
        }
        false
    }

    /// Applies `WorkerMessage::FieldIndexBuilt` when its source generation is current.
    pub(in crate::app) fn handle_field_index_built(
        &mut self,
        stamp: KitStamp,
        blobs: Result<Vec<(String, String)>, String>,
    ) -> bool {
        // A stale build ending clears its own building mark, so the index
        // can build again, and touches nothing else: a newer build may be
        // running or already installed.
        if self.model.resolve_stamp(stamp).is_none()
            && let Some(kit_index) = self.model.resolve_kit(stamp.kit)
        {
            self.model.kits[kit_index].field_index.build_ended(stamp.generation);
        }
        if let Some(kit_index) = self.model.resolve_stamp(stamp) {
            match blobs {
                Ok(blobs) => self.model.kits[kit_index]
                    .field_index
                    .install(stamp.generation, blobs),
                Err(error) => {
                    // Not building and not ready, so the next search tries
                    // again rather than waiting on a build that ended.
                    self.model.kits[kit_index].field_index.build_ended(stamp.generation);
                    self.model.kits[kit_index].field_index.invalidate();
                    self.model.error(error);
                }
            }
        }
        false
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

pub(in crate::app) fn run_field_value_search(
    source: &TagSource,
    entries: &[TagEntry],
    query_lower: &str,
) -> FieldValueSearch {
    let mut matches = Vec::new();
    let mut unreadable = 0;
    for entry in entries {
        if matches.len() >= FIELD_SEARCH_CAP {
            break;
        }
        let Ok(tag) = crate::core::source::read_entry(source, entry) else {
            unreadable += 1;
            continue;
        };
        if let Some((field_path, value)) = first_field_value_match(&tag.root(), query_lower, "") {
            matches.push(FieldValueMatch {
                entry: entry.clone(),
                label: format!("{field_path} = {}", truncate_field_value(&value)),
            });
        }
    }
    FieldValueSearch { matches, unreadable }
}

///
/// Each field takes one column. Two fields of one name export two identical
/// headers, so the nth such header maps to the nth such field; matching each
/// to the first wrote the second column over the first field and never wrote
/// the second.
pub(in crate::app) fn map_tsv_header_to_fields(
    header_line: &str,
    columns: &[(String, String)],
) -> Vec<Option<String>> {
    let mut taken = vec![false; columns.len()];
    header_line
        .split('\t')
        .map(|raw| {
            let clean = raw.trim();
            let index = columns
                .iter()
                .enumerate()
                .position(|(index, (col_clean, _))| !taken[index] && col_clean.eq_ignore_ascii_case(clean))?;
            taken[index] = true;
            Some(columns[index].1.clone())
        })
        .collect()
}

pub(in crate::app) fn build_field_value_index(
    source: &TagSource,
    entries: &[TagEntry],
) -> Vec<(String, String)> {
    let mut blobs = Vec::new();
    for entry in entries {
        let Ok(tag) = crate::core::source::read_entry(source, entry) else {
            continue;
        };
        let mut blob = String::new();
        collect_searchable_text(&tag.root(), &mut blob, 0);
        if !blob.is_empty() {
            blobs.push((entry.key.clone(), blob));
        }
    }
    blobs
}

/// Every searchable value under `element`, lowercased, joined into `blob`.
/// Nothing is cut short: the index answers every field search once it is
/// built, so a cap here made later searches miss whatever a large tag (a
/// scenario, a long string list) holds past it, while the live search before
/// the index existed found it. The depth guard only stops a malformed tag
/// from recursing without end; real tags nest far less.
pub(in crate::app) fn collect_searchable_text(element: &TagStruct, blob: &mut String, depth: usize) {
    const MAX_DEPTH: usize = 256;
    if depth > MAX_DEPTH {
        return;
    }
    for field in element.fields() {
        if let Some(elements) = container_elements(&field) {
            for (_, child) in elements {
                collect_searchable_text(&child, blob, depth + 1);
            }
            continue;
        }
        if let Some(nested) = crate::app::references::struct_or_resource(&field) {
            collect_searchable_text(&nested, blob, depth + 1);
            continue;
        }
        let Some(text) = field_searchable_text(field.value()) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        append_searchable_text(blob, &text);
    }
}

/// A block's or an array's elements with their indices; `None` for any other
/// field. Arrays hold fields like any block does, and the search skipped them.
fn container_elements<'a>(field: &TagField<'a>) -> Option<Vec<(usize, TagStruct<'a>)>> {
    if let Some(block) = field.as_block() {
        return Some((0..block.len()).filter_map(|i| Some((i, block.element(i)?))).collect());
    }
    let array = field.as_array()?;
    Some((0..array.len()).filter_map(|i| Some((i, array.element(i)?))).collect())
}

pub(in crate::app) fn append_searchable_text(blob: &mut String, text: &str) {
    if !blob.is_empty() {
        blob.push_str(" · ");
    }
    blob.push_str(&text.to_ascii_lowercase());
}

pub(in crate::app) fn first_field_value_match(
    element: &TagStruct,
    query_lower: &str,
    path: &str,
) -> Option<(String, String)> {
    for field in element.fields() {
        let clean = clean_field_name(field.name());
        let field_path = if path.is_empty() {
            clean
        } else {
            format!("{path}/{clean}")
        };
        if let Some(elements) = container_elements(&field) {
            for (index, child) in elements {
                if let Some(hit) =
                    first_field_value_match(&child, query_lower, &format!("{field_path}[{index}]"))
                {
                    return Some(hit);
                }
            }
            continue;
        }
        if let Some(nested) = crate::app::references::struct_or_resource(&field) {
            if let Some(hit) = first_field_value_match(&nested, query_lower, &field_path) {
                return Some(hit);
            }
            continue;
        }
        let Some(text) = field_searchable_text(field.value()) else {
            continue;
        };
        if text.is_empty() || !text.to_ascii_lowercase().contains(query_lower) {
            continue;
        }
        return Some((field_path, text));
    }
    None
}

pub(in crate::app) fn field_searchable_text(value: Option<TagFieldData>) -> Option<String> {
    match value? {
        TagFieldData::String(s) | TagFieldData::LongString(s) => Some(s),
        TagFieldData::StringId(d) | TagFieldData::OldStringId(d) => Some(d.string),
        TagFieldData::TagReference(r) => r.group_tag_and_name.map(|(_, path)| path),
        // An option is searched and shown by the name the editor shows, not
        // the stored one with its `#help`, `!` or `{alias}` markup.
        TagFieldData::CharEnum { name, .. }
        | TagFieldData::ShortEnum { name, .. }
        | TagFieldData::LongEnum { name, .. } => {
            name.map(|name| blam_tags::option_display_name(&name).into_owned())
        }
        _ => None,
    }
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

impl Baboon {
    /// Run a field-value search for the current query. If the in-memory index is
    /// ready it answers instantly from cache; otherwise it kicks off a live
    /// background scan (correct, slower) and builds the index for next time.
    /// Starts source-scoped indexing or search work without blocking the UI thread.
    /// Generation-tagged completion is ignored if the active source changes first.
    pub(in crate::app) fn begin_field_value_search(
        &mut self,
        query: &str,
        group: &str,
        ctx: &egui::Context,
    ) {
        let display = query.trim().to_owned();
        if display.is_empty() {
            return;
        }
        let query_lower = display.to_ascii_lowercase();
        let group_filter = group.trim().to_ascii_lowercase();
        let stamp = self.model.kit_stamp();

        // Fast path: answer from the cached index.
        if self.model.kits[self.model.active]
            .field_index
            .is_ready_for(stamp.generation)
        {
            // The group filter runs inside the query, before its cap, as the
            // live search filters before it reads: capping first could leave
            // the wanted group's tags behind thousands of others.
            let model = &self.model;
            let hits = model.kits[model.active].field_index.query_where(
                &query_lower,
                FIELD_SEARCH_CAP,
                |key| {
                    model.entry_for_key(key).is_some_and(|entry| {
                        group_filter.is_empty() || model.group_label_matches(entry.group_tag, &group_filter)
                    })
                },
            );
            let mut entries = Vec::new();
            let mut annotations = Vec::new();
            for (key, snippet) in hits {
                if let Some(entry) = model.entry_for_key(&key).cloned() {
                    entries.push(entry);
                    annotations.push(snippet);
                }
            }
            let note = field_search_note(&display, entries.len());
            self.model.info(format!(
                "Field search for \"{display}\": {} match(es) (indexed)",
                entries.len()
            ));
            self.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                kit: self.model.active_kit_id(),
                title: format!("Field value '{display}' ({})", entries.len()),
                entries,
                annotations,
                note,
                ref_target: None,
            }));
            return;
        }

        if self.model.source().is_none() {
            return;
        }
        // A loose folder mid-scan lists only the folders browsed so far:
        // searching those would report "none found" for the rest.
        let base_entries = match self.model.shared_listing_entries() {
            Ok(entries) => entries,
            Err(note) => {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                    kit: self.model.active_kit_id(),
                    title: format!("Field value '{display}'"),
                    entries: Vec::new(),
                    annotations: Vec::new(),
                    note: Some(note),
                    ref_target: None,
                }));
                return;
            }
        };
        let entries: Arc<Vec<TagEntry>> = if group_filter.is_empty() {
            base_entries
        } else {
            Arc::new(
                base_entries
                    .iter()
                    .filter(|entry| self.model.group_label_matches(entry.group_tag, &group_filter))
                    .cloned()
                    .collect(),
            )
        };
        let tag_source = self.model.source().expect("checked").source.clone();
        self.search.field_value_searching = true;
        self.model.info(format!("Searching field values for \"{display}\"…"));
        let panic_query = display.clone();
        let request = next_query_request();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::FieldValueSearchFinished {
                stamp,
                request,
                query: display,
                result: Ok(run_field_value_search(&tag_source, &entries, &query_lower)),
            },
            move |error| WorkerMessage::FieldValueSearchFinished {
                stamp,
                request,
                query: panic_query,
                result: Err(error),
            },
        );
        // Build the index in the background so the next search is instant.
        self.begin_build_field_index(ctx);
    }

    /// Build the in-memory searchable-text index in the background (idempotent —
    /// skips if already ready for this generation or already building).
    /// Starts source-scoped indexing or search work without blocking the UI thread.
    /// Generation-tagged completion is ignored if the active source changes first.
    pub(in crate::app) fn begin_build_field_index(&mut self, ctx: &egui::Context) {
        let stamp = self.model.kit_stamp();
        if self.model.kits[self.model.active]
            .field_index
            .is_ready_for(stamp.generation)
            || self.model.kits[self.model.active].field_index.is_building()
        {
            return;
        }
        let Some(source) = self.model.source() else {
            return;
        };
        let tag_source = source.source.clone();
        // An index of a part-scanned loose folder would be marked ready and
        // answer for the whole kit; wait for the full entry set.
        let Ok(entries) = self.model.shared_listing_entries() else {
            return;
        };
        self.model.kits[self.model.active].field_index.mark_building(stamp.generation);
        // A build that panicked used to leave the index building forever, and
        // a building index is never started again.
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::FieldIndexBuilt {
                stamp,
                blobs: Ok(build_field_value_index(&tag_source, &entries)),
            },
            move |error| WorkerMessage::FieldIndexBuilt {
                stamp,
                blobs: Err(format!("Building the field search index failed: {error}")),
            },
        );
    }
}

impl Model {
    /// Whether a group matches a (lowercased) group filter — by four-CC or by a
    /// substring of the group's name/extension (e.g. "weap" or "weapon").
    pub(in crate::app) fn group_label_matches(&self, group_tag: u32, filter_lower: &str) -> bool {
        if format_group_tag(group_tag).to_ascii_lowercase() == filter_lower {
            return true;
        }
        self.names()
            .name_for(group_tag)
            .or_else(|| group_tag_to_extension(group_tag))
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains(filter_lower)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::apply::apply_model_variant_ops;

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
        app.model.active = 1;

        app.handle_field_value_search_finished(stamp, next_query_request(), "grass", Ok(FieldValueSearch { matches: Vec::new(), unreadable: 0 }));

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
    /// found" is only true of the tags that were read.
    #[test]
    fn a_field_search_counts_the_tags_it_could_not_read() {
        use crate::core::source::{TagEntry, TagEntryLocation, TagSource};
        let path = std::path::PathBuf::from("/nowhere/tags/a.sound");
        let source = TagSource::SingleFile { path: path.clone() };
        let entry = TagEntry {
            key: "file:/nowhere/tags/a.sound".to_owned(),
            display_path: "a.sound".to_owned(),
            group_tag: u32::from_be_bytes(*b"snd!"),
            group_name: Some("sound".to_owned()),
            location: TagEntryLocation::LooseFile(path),
        };
        let search = run_field_value_search(&source, &[entry], "grass");
        assert!(search.matches.is_empty());
        assert_eq!(search.unreadable, 1);
        assert_eq!(
            with_unreadable_count(field_search_note("grass", 0), search.unreadable).as_deref(),
            Some("No tag field values contain \"grass\". 1 tag could not be read.")
        );
        assert_eq!(with_unreadable_count(None, 0), None);
    }

    #[test]
    fn searchable_text_separator_only_appears_between_values() {
        let mut blob = String::new();

        append_searchable_text(&mut blob, "First");
        assert_eq!(blob, "first");

        append_searchable_text(&mut blob, "Second");
        assert_eq!(blob, "first · second");

        append_searchable_text(&mut blob, "Third");
        assert_eq!(blob, "first · second · third");
        assert!(!blob.starts_with(" · "));
        assert!(!blob.contains(" ·  · "));
    }

    /// Text in an array's elements is found like text in a block's. Both
    /// the index blob and the first-match walk skipped arrays.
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

        let mut blob = String::new();
        collect_searchable_text(&tag.root(), &mut blob, 0);
        assert!(blob.contains("needle"), "{blob}");
        assert_eq!(
            first_field_value_match(&tag.root(), "needle", ""),
            Some(("complex array[2]/string in array".to_owned(), "needle".to_owned()))
        );
    }

    #[test]
    fn searchable_text_extracts_text_kinds_only() {
        assert_eq!(
            field_searchable_text(Some(TagFieldData::String("Hello".to_owned()))).as_deref(),
            Some("Hello")
        );
        assert_eq!(
            field_searchable_text(Some(TagFieldData::CharEnum {
                value: 1,
                name: Some("alert".to_owned()),
            }))
            .as_deref(),
            Some("alert")
        );
        assert_eq!(
            field_searchable_text(Some(TagFieldData::ShortEnum {
                value: 1,
                name: Some("alert#the help text".to_owned()),
            }))
            .as_deref(),
            Some("alert"),
            "an option's markup is not searchable text"
        );
        // Numbers / padding carry no searchable text.
        assert_eq!(
            field_searchable_text(Some(TagFieldData::LongInteger(42))),
            None
        );
        assert_eq!(field_searchable_text(None), None);
    }

    /// The index holds a large tag's text whole: a value far past the first
    /// few kilobytes is found by an indexed search as by a live one.
    #[test]
    fn the_index_keeps_text_past_the_first_kilobytes_of_a_tag() {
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

        let mut blob = String::new();
        collect_searchable_text(&tag.root(), &mut blob, 0);

        assert!(blob.len() > 4000, "the fixture is larger than the old cap");
        assert!(first_field_value_match(&tag.root(), "needle", "").is_some());
        assert!(blob.contains("needle"), "the indexed text matches the live search");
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
