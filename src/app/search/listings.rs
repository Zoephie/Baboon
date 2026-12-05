//! Source listings: every map id, sounds by class, uncompressed sounds.

use super::*;

impl Baboon {


    /// List every scenario's map id (and name, where it has one).
    pub(in crate::app) fn show_map_ids(&mut self, ctx: &egui::Context) {
        self.show_source_listing(SourceListing::MapIds, ctx);
    }

    /// List every `snd!` tag annotated with its sound class + compression, with a
    /// per-class count summary (mirrors `count-class-sounds` /
    /// `count-all-class-sounds`).
    pub(in crate::app) fn show_sounds_by_class(&mut self, ctx: &egui::Context) {
        self.show_source_listing(SourceListing::SoundsByClass, ctx);
    }

    /// List `snd!` tags stored uncompressed (compression name contains "none"),
    /// mirroring `dump-uncompressed-sounds`.
    pub(in crate::app) fn show_uncompressed_sounds(&mut self, ctx: &egui::Context) {
        self.show_source_listing(SourceListing::UncompressedSounds, ctx);
    }

    /// Run a whole-source listing on a worker and show it when it lands.
    ///
    /// These read every scenario or sound tag in the source, which for sounds
    /// is thousands of full tag parses, and they used to do it on the UI
    /// thread. The results window says what it is reading meanwhile.
    pub(in crate::app) fn show_source_listing(&mut self, listing: SourceListing, ctx: &egui::Context) {
        let kit = self.model.active_kit_id();
        // Only the listing's own group goes to the worker: the rest of a
        // whole kit's entries were copied on the UI thread to be skipped.
        let wanted = listing.group();
        let entries: Vec<TagEntry> = match self.model.listing_entries() {
            Ok(entries) => entries
                .iter()
                .filter(|entry| entry.group_tag.to_be_bytes() == *wanted)
                .cloned()
                .collect(),
            Err(note) => {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                    kit,
                    title: listing.title().to_owned(),
                    entries: Vec::new(),
                    annotations: Vec::new(),
                    note: Some(note),
                    ref_target: None,
                }));
                return;
            }
        };
        let Some(source) = self.model.source().map(|source| source.source.clone()) else {
            return;
        };
        let count = entries.len();
        let waiting = QueryResultsWindow::new(TagQueryResults {
            kit,
            title: listing.title().to_owned(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: Some(format!("{LISTING_READING}{count} tag(s)…")),
            ref_target: None,
        });
        let request = waiting.request;
        self.dialogs.open(waiting);
        let stamp = self.model.kit_stamp();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::SourceListingReady {
                stamp,
                request,
                results: build_source_listing(listing, &source, &entries, stamp.kit),
            },
            move |error| WorkerMessage::SourceListingReady {
                stamp,
                request,
                results: TagQueryResults {
                    kit: stamp.kit,
                    title: listing.title().to_owned(),
                    entries: Vec::new(),
                    annotations: Vec::new(),
                    note: Some(error),
                    ref_target: None,
                },
            },
        );
    }

    /// Applies `WorkerMessage::SourceListingReady` if its kit still has the
    /// source it was read from and the results window has not moved on to a
    /// query started after it (`request` is the waiting window's).
    pub(in crate::app) fn handle_source_listing_ready(
        &mut self,
        stamp: KitStamp,
        request: u64,
        results: TagQueryResults,
    ) -> bool {
        // There is one results window. A listing that took longer than the
        // query run after it would otherwise replace the newer results.
        if self
            .dialogs
            .get::<QueryResultsWindow>()
            .is_some_and(|window| window.shows_newer_than(request))
        {
            return true;
        }
        if self.model.resolve_stamp(stamp).is_none() {
            // The window opened on "Reading N tag(s)…" would wait for this
            // answer forever; say why it is not coming.
            if let Some(window) = self.dialogs.get_mut::<QueryResultsWindow>()
                && window.results.kit == stamp.kit
                && window.results.entries.is_empty()
                && window.results.note.as_deref().is_some_and(|note| note.starts_with(LISTING_READING))
            {
                window.results.note =
                    Some("The tags changed while they were being read. Run the listing again.".to_owned());
            }
            return true;
        }
        self.dialogs.open(QueryResultsWindow::for_request(results, request));
        false
    }
}

/// How a listing's window starts its note while the worker reads.
const LISTING_READING: &str = "Reading ";

/// The whole-source listings in the Tools menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SourceListing {
    MapIds,
    SoundsByClass,
    UncompressedSounds,
}

impl SourceListing {
    fn title(self) -> &'static str {
        match self {
            Self::MapIds => "Scenario map IDs",
            Self::SoundsByClass => "Sounds by class",
            Self::UncompressedSounds => "Uncompressed sounds",
        }
    }

    fn group(self) -> &'static [u8; 4] {
        match self {
            Self::MapIds => b"scnr",
            Self::SoundsByClass | Self::UncompressedSounds => b"snd!",
        }
    }
}

/// Read every tag a listing is about and build its results. Runs on a worker.
pub(in crate::app) fn build_source_listing(
    listing: SourceListing,
    source: &TagSource,
    entries: &[TagEntry],
    kit: KitId,
) -> TagQueryResults {
    let mut unreadable = 0;
    let (entries, annotations, mut note) = match listing {
        SourceListing::MapIds => listing_map_ids(source, entries, &mut unreadable),
        SourceListing::SoundsByClass => {
            listing_sounds_by_class(scan_sound_tags(source, entries, &mut unreadable))
        }
        SourceListing::UncompressedSounds => {
            listing_uncompressed_sounds(scan_sound_tags(source, entries, &mut unreadable))
        }
    };
    // "None found" is only true of the tags that could be read.
    if unreadable > 0 {
        let unread = format!(
            "{unreadable} {} could not be read.",
            if unreadable == 1 { "tag" } else { "tags" }
        );
        note = Some(match note {
            Some(note) => format!("{note} {unread}"),
            None => unread,
        });
    }
    TagQueryResults {
        kit,
        title: format!("{} ({})", listing.title(), entries.len()),
        entries,
        annotations,
        note,
        ref_target: None,
    }
}

type ListingRows = (Vec<TagEntry>, Vec<String>, Option<String>);

pub(in crate::app) fn listing_map_ids(source: &TagSource, listed: &[TagEntry], unreadable: &mut usize) -> ListingRows {
    let mut entries = Vec::new();
    let mut annotations = Vec::new();
    for entry in listed {
        if &entry.group_tag.to_be_bytes() != b"scnr" {
            continue;
        }
        let Ok(tag) = crate::core::source::read_entry(source, entry) else {
            *unreadable += 1;
            continue;
        };
        let root = tag.root();
        if let Some(id) = root.read_int_any("map id") {
            // `map name` carries a `#tooltip` suffix in Reach/H4, so resolve
            // it via the cleaned-name lookup rather than an exact match.
            let name = find_full_field_name(&root, "map name")
                .and_then(|full| root.read_string_id(full))
                .unwrap_or_default();
            annotations.push(if name.is_empty() {
                format!("map id {id}")
            } else {
                format!("map id {id}  ({name})")
            });
            entries.push(entry.clone());
        }
    }
    let note = entries.is_empty().then(|| {
        "No scenario map IDs found (scnr tags only; classic Halo 2 stores them elsewhere)."
            .to_owned()
    });
    (entries, annotations, note)
}

/// Every `snd!` tag's `class` and `compression` enum names, as
/// `(class, compression, entry)`. Shared by both sound listings. Tags that
/// cannot be read are counted in `unreadable`.
fn scan_sound_tags(source: &TagSource, listed: &[TagEntry], unreadable: &mut usize) -> Vec<(String, String, TagEntry)> {
    let mut rows = Vec::new();
    for entry in listed {
        if &entry.group_tag.to_be_bytes() != b"snd!" {
            continue;
        }
        let Ok(tag) = crate::core::source::read_entry(source, entry) else {
            *unreadable += 1;
            continue;
        };
        let root = tag.root();
        // Options by the names the editor shows, without their markup.
        let class = find_full_field_name(&root, "class")
            .and_then(|full| root.read_enum_option(full))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "(none)".to_owned());
        let compression = find_full_field_name(&root, "compression")
            .and_then(|full| root.read_enum_option(full))
            .unwrap_or_default();
        rows.push((class, compression, entry.clone()));
    }
    rows
}

pub(in crate::app) fn listing_sounds_by_class(mut rows: Vec<(String, String, TagEntry)>) -> ListingRows {
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.2.display_path.cmp(&b.2.display_path))
    });
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (class, _, _) in &rows {
        *counts.entry(class.as_str()).or_default() += 1;
    }
    let entries: Vec<TagEntry> = rows.iter().map(|(_, _, e)| e.clone()).collect();
    let annotations: Vec<String> = rows
        .iter()
        .map(|(class, comp, _)| {
            if comp.is_empty() {
                format!("[{class}]")
            } else {
                format!("[{class}] {comp}")
            }
        })
        .collect();
    let note = if entries.is_empty() {
        Some("No sound tags found.".to_owned())
    } else {
        let summary = counts
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("{} class(es) \u{2014} {summary}", counts.len()))
    };
    (entries, annotations, note)
}

/// Whether a sound's `compression` option, by its shown name, stores the
/// samples uncompressed: `none`, or Halo 2 onwards' `none (big endian)` and
/// `none (little endian)`. A substring match would also take any option that
/// merely mentions the word.
fn is_uncompressed(compression: &str) -> bool {
    let compression = compression.trim();
    compression.eq_ignore_ascii_case("none")
        || compression.get(..6).is_some_and(|head| head.eq_ignore_ascii_case("none ("))
}

pub(in crate::app) fn listing_uncompressed_sounds(rows: Vec<(String, String, TagEntry)>) -> ListingRows {
    let mut hits: Vec<(String, String, TagEntry)> = rows
        .into_iter()
        .filter(|(_, comp, _)| is_uncompressed(comp))
        .collect();
    hits.sort_by(|a, b| a.2.display_path.cmp(&b.2.display_path));
    let entries: Vec<TagEntry> = hits.iter().map(|(_, _, e)| e.clone()).collect();
    let annotations: Vec<String> = hits
        .iter()
        .map(|(class, comp, _)| format!("{comp}  [{class}]"))
        .collect();
    let note = entries
        .is_empty()
        .then(|| "No uncompressed sound tags found.".to_owned());
    (entries, annotations, note)
}

impl Model {
    /// Scan every scenario (`scnr`) tag and list its map id (+ map name where
    /// present). Reads `map id` at the scenario root, which covers the modern
    /// engines (H2A/H3/ODST/Reach/H4); classic Halo 2 stores it elsewhere.
    /// Every tag a whole-source listing should walk, or why it cannot yet.
    ///
    /// A container mount enumerates every tag up front, into `entries`, and
    /// leaves `all_entries` empty; a loose folder only has them all once its
    /// background scan is done. The listings read `all_entries` directly, so
    /// on a container they walked nothing, and on a folder mid-scan they
    /// walked nothing too, and both said "none found".
    pub(in crate::app) fn listing_entries(&self) -> Result<&[TagEntry], String> {
        let source = self
            .source()
            .ok_or_else(|| "No source loaded.".to_owned())?;
        if loose_folder_unscanned(source) {
            return Err(
                "The tag index is still being built; try again once indexing finishes.".to_owned(),
            );
        }
        Ok(source.full_entry_set())
    }

    /// [`Self::listing_entries`], shared rather than borrowed, for a worker.
    pub(in crate::app) fn shared_listing_entries(&self) -> Result<Arc<Vec<TagEntry>>, String> {
        self.listing_entries()?;
        Ok(self.source().expect("listing_entries checked").shared_full_entry_set())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(source: TagSource, entries: Vec<TagEntry>) -> LoadedSourceData {
        LoadedSourceData {
            label: "test".to_owned(),
            source,
            names: TagNameIndex::default(),
            game: None,
            entries: entries.into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        }
    }

    fn sound() -> TagEntry {
        TagEntry {
            key: "file:/kit/tags/a.sound".to_owned(),
            display_path: "a.sound".to_owned(),
            group_tag: u32::from_be_bytes(*b"snd!"),
            group_name: Some("sound".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from("/kit/tags/a.sound")),
        }
    }

    /// A source that lists every tag up front keeps them in `entries`, with
    /// `all_entries` empty. The whole-source listings read `all_entries`, so
    /// on such a source they walked nothing and reported "none found".
    #[test]
    fn whole_source_listings_see_a_source_listed_up_front() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(source(
            TagSource::SingleFile {
                path: PathBuf::from("/kit/tags/a.sound"),
            },
            vec![sound()],
        ));
        assert_eq!(app.model.listing_entries().map(<[TagEntry]>::len), Ok(1));
    }

    /// A listing reads its tags on a worker: the window says it is reading,
    /// and the listing arrives with the worker's message.
    #[test]
    fn a_source_listing_is_read_off_the_ui_thread() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(source(
            TagSource::SingleFile {
                path: PathBuf::from("/kit/tags/a.sound"),
            },
            vec![sound()],
        ));
        let ctx = egui::Context::default();

        app.show_sounds_by_class(&ctx);
        let waiting = app
            .dialogs
            .get::<QueryResultsWindow>()
            .and_then(|window| window.results.note.clone());
        let message = app
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the listing worker answers");
        app.apply_worker_message(message, &ctx);
        app.process_worker_messages(&ctx);

        assert_eq!(waiting.as_deref(), Some("Reading 1 tag(s)…"));
        let results = app
            .dialogs
            .close::<QueryResultsWindow>()
            .expect("results")
            .results;
        assert_eq!(
            results.title, "Sounds by class (0)",
            "the one sound is unreadable"
        );
        assert_eq!(
            results.note.as_deref(),
            Some("No sound tags found. 1 tag could not be read."),
            "an unreadable sound is not a missing one"
        );
    }

    /// A listing answered for a source that has since changed is dropped,
    /// and its waiting window says so rather than reading forever.
    #[test]
    fn a_stale_listing_does_not_leave_its_window_reading() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
            kit,
            title: "Sounds by class".to_owned(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: Some("Reading 3 tag(s)…".to_owned()),
            ref_target: None,
        }));
        let request = app.dialogs.get::<QueryResultsWindow>().map_or(0, |window| window.request);
        let stamp = KitStamp { kit, generation: app.model.kits[0].generation.wrapping_sub(1) };
        let results = TagQueryResults {
            kit,
            title: "Sounds by class (0)".to_owned(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: None,
            ref_target: None,
        };
        app.handle_source_listing_ready(stamp, request, results);
        let note = app.dialogs.get::<QueryResultsWindow>().and_then(|window| window.results.note.clone());
        assert!(note.as_deref().is_some_and(|note| note.contains("Run the listing again")), "{note:?}");
    }

    /// A listing started twice shows the later run, and a listing that
    /// answers after a newer query opened in the one results window leaves
    /// that window alone.
    #[test]
    fn a_listing_overtaken_by_a_newer_query_does_not_replace_it() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let stamp = KitStamp { kit, generation: app.model.kits[0].generation };
        let listing = |title: &str| TagQueryResults {
            kit,
            title: title.to_owned(),
            entries: Vec::new(),
            annotations: Vec::new(),
            note: None,
            ref_target: None,
        };
        let first = QueryResultsWindow::new(listing("Sounds by class"));
        let first_request = first.request;
        app.dialogs.open(first);
        app.dialogs.open(QueryResultsWindow::new(listing("References to x")));

        app.handle_source_listing_ready(stamp, first_request, listing("Sounds by class (0)"));

        let title = app.dialogs.get::<QueryResultsWindow>().map(|window| window.results.title.clone());
        assert_eq!(title.as_deref(), Some("References to x"));
    }

    /// Uncompressed means a `none` option, not any option naming the word.
    #[test]
    fn only_none_compression_options_are_uncompressed() {
        assert!(is_uncompressed("none"));
        assert!(is_uncompressed("none (big endian)"));
        assert!(is_uncompressed("none (little endian)"));
        assert!(!is_uncompressed("xbox adpcm"));
        assert!(!is_uncompressed("nonelike codec"));
        assert!(!is_uncompressed(""));
    }

    /// A loose folder whose scan finished and found no tags is scanned: the
    /// listing runs (and finds nothing) rather than waiting for a scan that
    /// already happened.
    #[test]
    fn an_empty_scanned_loose_folder_is_listed() {
        let mut app = Baboon::for_test();
        let mut loaded = source(
            TagSource::LooseFolder {
                root: PathBuf::from("/kit/tags"),
                game: None,
                definitions_root: PathBuf::new(),
            },
            Vec::new(),
        );
        loaded.complete_scan = true;
        app.install_loaded_source(loaded);
        assert!(app.model.listing_entries().is_ok());
    }

    /// A loose folder mid-scan has only the folders browsed so far. Saying
    /// "none found" from that is wrong; saying the index is not ready is not.
    #[test]
    fn whole_source_listings_wait_for_a_loose_folder_scan() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(source(
            TagSource::LooseFolder {
                root: PathBuf::from("/kit/tags"),
                game: None,
                definitions_root: PathBuf::new(),
            },
            vec![sound()],
        ));
        let Err(error) = app.model.listing_entries() else {
            panic!("a loose folder mid-scan must not be listed");
        };
        assert!(error.contains("still being built"), "{error}");
    }
}
