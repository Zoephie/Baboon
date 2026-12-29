//! Jumping from a reference to the tag and field it names, and from a tag to
//! every place that references it.

use super::*;

use crate::app::ui_kit::{Pace, pace};

impl Baboon {
    /// Once-per-frame driver for reference-jumps. Expires a finished glow, and —
    /// when a pending jump's referrer tag has become the focused, parsed tab —
    /// walks it for the exact field referencing the target and navigates there.
    pub(in crate::app) fn apply_field_nav(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        if let Some(nav) = &self.references.field_nav {
            if now >= nav.glow_until {
                self.references.field_nav = None;
            } else {
                // Keep frames coming so the glow expires on time even when idle.
                pace(ctx, Pace::Moving);
            }
        }
        // A glow belongs to the kit whose tag it is; drop it once that kit is
        // gone rather than glowing a field in another game.
        if let Some(nav) = &self.references.field_nav
            && self.model.kit_index(nav.kit).is_none()
        {
            self.references.field_nav = None;
        }
        // The queued jumps are read in place while they wait, which is most
        // frames; only one that fires is copied out.
        if let Some((kit, hit)) = &self.search.pending_find_jump {
            // Fires in the kit it was found in, once that tag has loaded there.
            // Another kit with a tag under the same key is a different tag.
            // `Some(true)` fires, `Some(false)` drops, `None` waits.
            let step = match self.model.kit_index(*kit) {
                None => Some(false),
                Some(index)
                    if index == self.model.active
                        && self.model.kits[index].selected_key.as_deref() == Some(hit.tag_key.as_str())
                        && self.model.kits[index].parsed_tags.contains_key(&hit.tag_key) =>
                {
                    Some(true)
                }
                // The user picked another tag in that kit while this one was
                // loading: the jump is no longer wanted.
                Some(index)
                    if self.model.kits[index]
                        .selected_key
                        .as_deref()
                        .is_some_and(|selected| selected != hit.tag_key) =>
                {
                    Some(false)
                }
                Some(_) => None,
            };
            match step {
                Some(true) => {
                    if let Some((_, hit)) = self.search.pending_find_jump.clone() {
                        self.activate_find_occurrence(ctx, hit);
                    }
                }
                Some(false) => self.search.pending_find_jump = None,
                None => {}
            }
        }
        let Some(jump) = &self.references.pending_ref_jump else {
            return;
        };
        // The jump belongs to the kit it was queued from; if that kit closed
        // while the referrer was loading, drop it.
        let Some(kit) = self.model.kit_index(jump.kit) else {
            self.references.pending_ref_jump = None;
            return;
        };
        // Wait until the referrer is the focused tab and finished loading.
        // Another tag picked meanwhile means the jump is no longer wanted.
        match self.model.kits[kit].selected_key.as_deref() {
            Some(selected) if selected == jump.tag_key => {}
            Some(_) => {
                self.references.pending_ref_jump = None;
                return;
            }
            None => return,
        }
        let Some(doc) = self.model.kits[kit].parsed_tags.get(&jump.tag_key) else {
            return; // still loading — retry next frame
        };
        let mut refs = Vec::new();
        collect_tag_references(doc.tag().root(), "", &mut refs);
        let target = normalize_ref(&jump.rel_path);
        let hit = refs.into_iter().find(|reference| {
            reference.group_tag == jump.group_tag && normalize_ref(&reference.rel_path) == target
        });
        let Some(jump) = self.references.pending_ref_jump.take() else {
            return;
        };
        match hit {
            // The jump lands in the kit it was queued from, which need not be
            // the active one by the time the referrer has loaded.
            Some(reference) => self.navigate_to_field_in(ctx, jump.kit, &jump.tag_key, &reference.field_path),
            None => {
                self.model.error(format!(
                    "Could not locate the referencing field in {}",
                    key_label(&jump.tag_key)
                ));
            }
        }
    }

    /// Drive the editor to reveal `field_path` in the tag `tag_key`: select the
    /// element index at every ancestor block, scroll the exact leaf into view,
    /// and glow it briefly. Scroll targets are written once via egui temp-data;
    /// element selection, the glow and force-open persist via `self.field_nav`.
    pub(in crate::app) fn navigate_to_field(
        &mut self,
        ctx: &egui::Context,
        tag_key: &str,
        field_path: &str,
    ) {
        let kit = self.model.active_kit_id();
        self.navigate_to_field_in(ctx, kit, tag_key, field_path);
    }

    /// [`Self::navigate_to_field`] in `kit`'s copy of the tag, for a jump
    /// started from a pane of a workspace that need not be the active one.
    pub(in crate::app) fn navigate_to_field_in(
        &mut self,
        ctx: &egui::Context,
        kit: KitId,
        tag_key: &str,
        field_path: &str,
    ) {
        // Spelled as the editor draws it, or nothing it compares against
        // matches a field under an inherited wrapper.
        let field_path = &crate::app::references::index::editor_field_path(field_path);
        // Scroll the exact leaf field into view next frame, plus the enclosing
        // block header as a fallback for non-value leaves.
        ctx.data_mut(|data| data.insert_temp(field_jump_target_id(tag_key), field_path.to_owned()));
        if let Some(block) = parent_block_path(field_path) {
            ctx.data_mut(|data| data.insert_temp(jump_target_id(tag_key), block));
        }
        self.references.field_nav = Some(FieldNav {
            kit,
            tag_key: tag_key.to_owned(),
            field_path: field_path.to_owned(),
            block_indices: ancestor_block_indices(field_path),
            glow_until: ctx.input(|input| input.time) + 2.5,
        });
        ctx.request_repaint();
    }

    /// Walk the occurrences of any expanded, unwalked row of the open
    /// "References to X" results. Open referrers are walked in place; the rest
    /// are read and walked on a worker, and show as loading until it answers.
    pub(in crate::app) fn refresh_ref_jump_occurrences(&mut self, ctx: &egui::Context) {
        let Some(window) = self.dialogs.get::<QueryResultsWindow>() else {
            return;
        };
        // This runs every frame the results are open; with every expanded row
        // walked or being walked there is nothing to start.
        if window
            .expanded
            .iter()
            .all(|index| window.occurrences.contains_key(index) || window.loading.contains(index))
        {
            return;
        }
        let Some((group_tag, rel_path)) = window.results.ref_target.clone() else {
            return;
        };
        // The results belong to the kit they were found in. The window stays
        // open across a switch to another game, whose source cannot answer
        // for these keys.
        let kit = window.results.kit;
        let Some(kit_index) = self.model.kit_index(kit) else {
            return;
        };
        let pending: Vec<(usize, String)> = window
            .expanded
            .iter()
            .filter(|index| !window.occurrences.contains_key(index))
            .filter_map(|&index| {
                window
                    .results
                    .entries
                    .get(index)
                    .map(|entry| (index, entry.key.clone()))
            })
            .collect();

        let target = normalize_ref(&rel_path);
        for (index, key) in pending {
            let Some(window) = self.dialogs.get_mut::<QueryResultsWindow>() else {
                return;
            };
            if let Some(doc) = self.model.kits[kit_index].parsed_tags.get(&key) {
                let occurrences = ref_occurrences_in(doc.tag(), group_tag, &target);
                window.occurrences.insert(index, occurrences);
                continue;
            }
            // Not open: read and walk it on a worker. This used to go through
            // the tab loader, which drops results for tags without a tab, so
            // the row asked again as soon as each load finished — forever.
            if !window.loading.insert(index) {
                continue;
            }
            let Some(entry) = self.model.entry_for_key_in(kit_index, &key).cloned() else {
                window.loading.remove(&index);
                window.occurrences.insert(index, Vec::new());
                continue;
            };
            let Some(source_kind) = self.model.kits[kit_index].source.as_ref().map(|source| source.source.clone()) else {
                window.loading.remove(&index);
                continue;
            };
            // The results' own target, as `handle_ref_jump_occurrences`
            // compares it; the walk matches against the normalized form.
            let query_target = (group_tag, rel_path.clone());
            let normalized = target.clone();
            let (panic_key, panic_target) = (key.clone(), query_target.clone());
            spawn_worker(
                &self.tx,
                ctx,
                move || {
                    let target = query_target;
                    let result = crate::core::source::read_entry_scan(&source_kind, &entry)
                        .map(|tag| ref_occurrences_in(&tag, target.0, &normalized))
                        .map_err(|error| format!("{error:#}"));
                    WorkerMessage::RefJumpOccurrences {
                        kit,
                        index,
                        key,
                        target,
                        result,
                    }
                },
                move |error| WorkerMessage::RefJumpOccurrences {
                    kit,
                    index,
                    key: panic_key,
                    target: panic_target,
                    result: Err(error),
                },
            );
        }
    }

    /// Expanded rows cache field paths, which can shift even when the saved
    /// dependency graph still has exactly the same link.
    pub(in crate::app) fn reference_occurrences_changed(&mut self, batch: &crate::app::documents::changes::ChangeBatch) {
        let Some(window) = self.dialogs.get_mut::<QueryResultsWindow>() else { return };
        if window.results.kit != batch.kit || window.results.ref_target.is_none() {
            return;
        }
        for &index in window.expanded.iter().chain(&window.loading) {
            if window.results.entries.get(index).is_some_and(|entry| batch.entry(&entry.key).is_some()) {
                window.occurrences.remove(&index);
                window.unreadable.remove(&index);
                if window.loading.contains(&index) {
                    window.superseded_walks.insert(index);
                }
            }
        }
    }

    /// Applies `WorkerMessage::RefJumpOccurrences`. Dropped unless the results
    /// still show the same target with the same tag in that row.
    pub(in crate::app) fn handle_ref_jump_occurrences(
        &mut self,
        kit: KitId,
        index: usize,
        key: &str,
        target: &(u32, String),
        result: Result<Vec<RefOccurrence>, String>,
    ) {
        let Some(window) = self.dialogs.get_mut::<QueryResultsWindow>() else {
            return;
        };
        // A collapsed row dropped its cache so a re-expand reads fresh, and
        // a row of another window or target is someone else's walk. Only once
        // the message is known to be this row's does it clear the in-flight
        // marker: clearing it for a stale message would start a second read.
        let current = kit == window.results.kit
            && window.results.ref_target.as_ref() == Some(target)
            && window
                .results
                .entries
                .get(index)
                .is_some_and(|entry| entry.key == key);
        if !current {
            return;
        }
        window.loading.remove(&index);
        if window.superseded_walks.remove(&index) {
            return;
        }
        if !window.expanded.contains(&index) {
            return;
        }
        let occurrences = match result {
            Ok(occurrences) => occurrences,
            Err(error) => {
                self.model.error(format!("Could not read the referring tag: {error}"));
                window.unreadable.insert(index, error);
                Vec::new()
            }
        };
        window.occurrences.insert(index, occurrences);
    }

    /// Resolve a pending "Open referenced tag" request against its active
    /// source. Loose folders resolve a file path; Campaign Evolved resolves the
    /// existing stable entry from its mounted container catalog.
    pub(in crate::app) fn process_pending_open(&mut self, ctx: &egui::Context) {
        let Some((kit, req)) = self.references.pending_open.take() else {
            return;
        };
        // A kit closed since its pane asked takes the request with it.
        let Some(kit_index) = self.model.kit_index(kit) else {
            return;
        };
        // The asking pane's kit is the active one (focus follows the pane);
        // should another have become active since, the tag opens in the
        // kit it was referenced from.
        if kit_index != self.model.active {
            self.focus_kit(kit_index);
        }
        let active = self.model.active;
        let key = match self.reference_entry_key(active, req.group_tag, &req.rel_path) {
            Ok(key) => key,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        self.select_entry(key.clone(), &ctx.clone());
        // Alt-click asks for the tag beside the current one rather than as
        // another tab in the same group.
        if req.float {
            self.kit_and_view(self.model.active).open_tag_pane_beside(&key);
        }
    }

    /// The key of the tag a reference `(group_tag, rel_path)` names in the
    /// kit at `kit_index`, or why there is none. In a loose kit the tag is
    /// given an entry when the scan had none for it yet, so it can be
    /// loaded. Opening a referenced tag and the Material Editor's shaders go
    /// through here.
    pub(in crate::app) fn reference_entry_key(
        &mut self,
        kit_index: usize,
        group_tag: u32,
        rel_path: &str,
    ) -> Result<String, String> {
        let kit = &self.model.kits[kit_index];
        let Some(source) = kit.source.as_ref() else {
            return Err("No tags are loaded".to_owned());
        };
        if source.source.is_container_set() {
            return container_entry_for_reference(&source.entries, group_tag, rel_path, &kit.names)
                .map(|entry| entry.key.clone())
                .ok_or_else(|| {
                    format!(
                        "Referenced Campaign Evolved tag not found: {rel_path} (group {})",
                        blam_tags::format_group_tag(group_tag)
                    )
                });
        }
        let Some(root) = source.source.loose_root() else {
            return Err("Open requires a loose-folder source".to_owned());
        };
        let root = root.to_path_buf();
        // Resolve the file extension from the definitions name index first
        // (covers every group, e.g. collision_model/physics_model), falling
        // back to the built-in table.
        let ext = group_extension(&kit.names, group_tag).unwrap_or("");
        // Tolerate a path that already carries its extension (e.g. a shader
        // bitmap ref), so we don't double-append.
        let rel = strip_extension_ignore_ascii_case(rel_path, ext).to_owned();
        let abs = crate::core::group_folders::reference_file(&root, source.game, group_tag, &rel, ext);
        if !abs.exists() {
            return Err(format!(
                "Referenced tag not found: {} (group {})",
                abs.display(),
                blam_tags::format_group_tag(group_tag)
            ));
        }
        // Keyed as the scan spells the file, not as the reference does: a
        // reference in another letter case still opens it, but a tab under
        // that key lost its entry at the next index refresh.
        let abs = crate::core::source::path_spelled_on_disk(&root, &abs);
        let key = file_entry_key(&abs);
        // Ensure an entry exists so the tag can be loaded. Built by the
        // scanner's own constructor: this used to derive the display path
        // from the unstripped reference, which could double the extension.
        // A key with no entry would load nothing, silently, so a file that
        // is not a readable tag is an error here.
        if self.model.entry_for_key_in(kit_index, &key).is_none() {
            let entry = match loose_file_entry(&root, &abs, &kit.names) {
                Ok(Some(entry)) => entry,
                Ok(None) => return Err(format!("{} is not a tag file", abs.display())),
                Err(error) => return Err(format!("Could not read {}: {error:#}", abs.display())),
            };
            let kit = &mut self.model.kits[kit_index];
            let folder_seeds = kit.folder_seeds();
            if let Some(source) = kit.source.as_mut() {
                source.upsert_entry(entry, &folder_seeds);
            }
            kit.entries_changed();
        }
        Ok(key)
    }
}

/// Where `tag` points at the reference `(group_tag, target)`, one row per
/// referencing field. `target` is already normalized.
pub(in crate::app) fn ref_occurrences_in(tag: &TagFile, group_tag: u32, target: &str) -> Vec<RefOccurrence> {
    let mut refs = Vec::new();
    collect_tag_references(tag.root(), "", &mut refs);
    refs.into_iter()
        .filter(|reference| {
            reference.group_tag == group_tag && normalize_ref(&reference.rel_path) == target
        })
        .map(|reference| RefOccurrence {
            label: occurrence_label(&reference.field_path),
            field_path: reference.field_path,
        })
        .collect()
}

/// One place a referrer tag points at the "References to X" target, shown in the
/// popup's per-referrer expander. `field_path` is the exact indexed path handed
/// to `navigate_to_field`; `label` is its human breadcrumb.
pub(in crate::app) struct RefOccurrence {
    pub(in crate::app) label: String,
    pub(in crate::app) field_path: String,
}

/// A reference-jump awaiting its referrer tag to finish loading. Once that tag
/// is the focused tab and parsed, the application walks it for the exact field
/// referencing `(group_tag, rel_path)` and hands off to a [`FieldNav`].
#[derive(Clone)]
pub(in crate::app) struct PendingRefJump {
    /// The kit the referring tag belongs to.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) rel_path: String,
}

/// Active "jump to a referencing field" navigation: force the target field's
/// ancestor blocks open and glow the field until `glow_until` (egui time,
/// seconds). The scroll target is set once via egui temp-data when the nav is
/// created; element selection is applied by each pane as it draws the block.
pub(in crate::app) struct FieldNav {
    /// The kit holding the tag being navigated.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    /// Exact indexed field path, e.g. `custom references[3]/sounds[1]/melee sound`.
    pub(in crate::app) field_path: String,
    /// The element to select in each ancestor block, keyed by the block's drawn
    /// path. Applied by the renderer rather than written into egui memory up
    /// front: selection is keyed by the pane's view scope, and a tag can be
    /// open in any number of tiles whose scopes only the renderer knows.
    pub(in crate::app) block_indices: Vec<(String, usize)>,
    pub(in crate::app) glow_until: f64,
}

#[cfg(test)]
mod tests {
    //! The "References to X" popup's per-row occurrence walk.

    use super::*;
    use std::time::Duration;

    /// A reference that carries its own extension is stripped of it in any
    /// case; a mixed-case `.Bitmap` was left on and a second one appended.
    #[test]
    fn a_carried_extension_is_stripped_in_any_case() {
        for rel in [r"a\b.bitmap", r"a\b.BITMAP", r"a\b.Bitmap", r"a\b"] {
            assert_eq!(strip_extension_ignore_ascii_case(rel, "bitmap"), r"a\b", "{rel}");
        }
        assert_eq!(strip_extension_ignore_ascii_case(r"a\bbitmap", "bitmap"), r"a\bbitmap");
        assert_eq!(strip_extension_ignore_ascii_case("map", "bitmap"), "map");
    }

    fn scratch_root(name: &str) -> PathBuf {
        let root = crate::core::test_kits::unique_temp_dir(name);
        std::fs::create_dir_all(root.join("objects")).unwrap();
        root
    }

    /// A 64-byte header the folder probe recognises as a tag, and nothing after it.
    fn write_header_only_tag(path: &Path, group: [u8; 4]) {
        let mut bytes = [0u8; 64];
        bytes[48..52].copy_from_slice(&u32::from_be_bytes(group).to_le_bytes());
        bytes[60..64].copy_from_slice(b"MALB");
        std::fs::write(path, bytes).unwrap();
    }

    /// A bitmap opened through a reference written in another letter case
    /// than its folders is keyed as the scan keys it, so the next index
    /// refresh keeps its tab's entry. Keyed from the reference, the tab lost
    /// it and read "This tag is no longer in the source" (on Windows; macOS
    /// marked a file that was there as missing). Only where the file system
    /// ignores case, as Windows and macOS do: elsewhere the reference names
    /// no file.
    #[test]
    fn a_tag_opened_through_a_reference_in_another_case_survives_an_index_refresh() {
        let root = scratch_root("reference-case");
        let folder = root.join("Levels").join("A10").join("Bitmaps");
        std::fs::create_dir_all(&folder).unwrap();
        write_header_only_tag(&folder.join("Armor.bitmap"), *b"bitm");
        if !root.join("levels").join("a10").join("bitmaps").join("armor.bitmap").exists() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let names = TagNameIndex::default();
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            names: names.clone(),
            tree: crate::core::source::build_folder_directory_tree(&root).unwrap(),
            complete_scan: false,
            ..LoadedSourceData::loose_for_test(root.clone(), Vec::new())
        });

        let key = app
            .reference_entry_key(0, u32::from_be_bytes(*b"bitm"), r"levels\a10\bitmaps\armor")
            .unwrap();
        app.kit_and_view(0).open_tag_pane(&key);
        let scanned = crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        let scanned_key = scanned[0].key.clone();
        app.apply_entry_index_refresh(
            0,
            crate::core::source::EntryIndexRefresh::changed(scanned),
            &egui::Context::default(),
        );
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(key, scanned_key, "keyed as the scan spells the file");
        let kit = &app.model.kits[0];
        assert_eq!(kit.open_tabs, vec![key.clone()]);
        assert!(kit.entry_for_key(&key).is_some(), "the tab still has its entry");
        assert!(kit.disk.missing_entry(&key).is_none(), "and the file is not missing");
    }

    /// A Find hit waiting for its tag to load belongs to the kit it was found
    /// in. It used to fire in whichever kit next selected and loaded a tag
    /// under the same key, which is a different tag.
    #[test]
    fn a_waiting_find_jump_does_not_fire_in_another_kit() {
        let key = "file:/tags/objects/marine.biped".to_owned();
        let mut app = Baboon::for_test();
        let found_in = app.model.kits[0].id;
        app.add_kit();
        let definition = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions/haloce_evolved/biped.json");
        app.model.kits[1]
            .parsed_tags
            .insert(key.clone(), TagDocument::clean(TagFile::new(definition).unwrap()));
        app.kit_and_view(1).open_tag_pane(&key);
        let hit = crate::app::search::FindOccurrence {
            tag_key: key,
            field_path: "model".to_owned(),
            kind: crate::app::search::FindTargetKind::Label,
            text: "model".into(),
            range: 0..5,
        };
        app.search.pending_find_jump = Some((found_in, hit));
        let ctx = egui::Context::default();

        app.apply_field_nav(&ctx);
        assert!(app.search.pending_find_jump.is_some(), "still waiting for its own kit");
        assert!(app.references.field_nav.is_none(), "nothing navigated in the other kit");

        app.remove_kit(found_in);
        app.apply_field_nav(&ctx);
        assert!(app.search.pending_find_jump.is_none(), "dropped with its kit");
    }

    /// An app with one loose kit holding a referrer tag, and the "References
    /// to" window open on it with its row expanded.
    fn referrer_in_open_results(name: &str) -> (Baboon, PathBuf) {
        let root = scratch_root(name);
        let path = root.join("objects/referrer.model");
        write_header_only_tag(&path, *b"hlmt");
        let names = TagNameIndex::default();
        let entry = loose_file_entry(&root, &path, &names).unwrap().unwrap();

        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            names,
            tree: crate::core::source::build_folder_directory_tree(&root).unwrap(),
            group_tree: crate::core::source::build_group_tree(std::slice::from_ref(&entry)),
            complete_scan: false,
            ..LoadedSourceData::loose_for_test(root.clone(), vec![entry.clone()])
        });
        app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
            kit: app.model.active_kit_id(),
            title: "References to bitmaps/target".to_owned(),
            entries: vec![entry],
            annotations: Vec::new(),
            note: None,
            ref_target: Some((u32::from_be_bytes(*b"bitm"), "bitmaps/target".to_owned())),
        }));
        app.dialogs
            .get_mut::<QueryResultsWindow>()
            .unwrap()
            .expanded
            .insert(0);
        (app, root)
    }

    /// Three frames of the popup, each applying whatever the last one started
    /// before the next is drawn: the app's pump may leave some for a later
    /// frame, which would count here as another read. Installing the source starts
    /// unrelated background work too, so only reads of the referrer — through
    /// either path — are counted.
    fn reads_over_three_frames(app: &mut Baboon) -> usize {
        let ctx = egui::Context::default();
        let mut loads = 0;
        for frame in 0..3 {
            app.refresh_ref_jump_occurrences(&ctx);
            let mut wait = if frame == 0 {
                Duration::from_secs(10)
            } else {
                Duration::from_millis(300)
            };
            let mut received = Vec::new();
            while let Ok(message) = app.rx.recv_timeout(wait) {
                if matches!(
                    message,
                    WorkerMessage::RefJumpOccurrences { .. } | WorkerMessage::TagLoaded { .. }
                ) {
                    loads += 1;
                }
                received.push(message);
                wait = Duration::from_millis(300);
            }
            for message in received {
                app.apply_worker_message(message, &ctx);
            }
        }
        loads
    }

    fn row_settled(app: &Baboon) -> bool {
        app.dialogs
            .get::<QueryResultsWindow>()
            .is_some_and(|window| window.occurrences.contains_key(&0))
    }

    /// A referenced file that is not a readable tag is refused, rather than
    /// handing back a key with no entry, whose load then does nothing.
    #[test]
    fn a_reference_to_an_unreadable_file_is_an_error() {
        use crate::app::loose_fixture::{LooseKit, app};
        let fixture = LooseKit::new("ref-entry-unreadable", "halo3_mcc");
        fixture.write_mcc("objects\\crate", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let path = fixture.root.join("objects").join("junk.bitmap");
        std::fs::write(&path, b"not a tag").unwrap();
        let result = app.reference_entry_key(0, u32::from_be_bytes(*b"bitm"), "objects\\junk");
        assert!(result.is_err(), "{result:?}");
    }

    /// Jumping to a field of a referrer that was walked on a worker, and so
    /// never opened, waits for its load instead of navigating a tag that is
    /// not there yet.
    #[test]
    fn a_jump_into_an_unopened_referrer_waits_for_its_load() {
        let (mut app, root) = referrer_in_open_results("ref-jump-queued");
        let kit = app.model.active_kit_id();
        let key = app.dialogs.get::<QueryResultsWindow>().unwrap().results.entries[0].key.clone();
        let ctx = egui::Context::default();
        app.apply_query_result_action(
            kit,
            crate::app::search::QueryResultAction::Jump { key: key.clone(), field_path: "model".to_owned() },
            &ctx,
        );
        let queued = app.search.pending_find_jump.clone();
        crate::app::loose_fixture::drain_messages(&mut app, Duration::from_millis(300));
        std::fs::remove_dir_all(&root).unwrap();
        let (_, hit) = queued.expect("the jump waits for the referrer to load");
        assert_eq!(hit.tag_key, key);
        assert_eq!(hit.field_path, "model");
    }

    /// A queued jump goes when the user picks another tag in its kit, rather
    /// than firing whenever its tag is next selected and loaded.
    #[test]
    fn a_queued_jump_is_dropped_when_another_tag_is_picked() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.references.pending_ref_jump = Some(PendingRefJump {
            kit,
            tag_key: "file:/tags/a.model".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            rel_path: "bitmaps/target".to_owned(),
        });
        app.search.pending_find_jump = Some((
            kit,
            crate::app::search::FindOccurrence {
                tag_key: "file:/tags/a.model".to_owned(),
                field_path: "model".to_owned(),
                kind: crate::app::search::FindTargetKind::Value,
                text: "".into(),
                range: 0..0,
            },
        ));
        app.model.kits[0].selected_key = Some("file:/tags/b.model".to_owned());
        app.apply_field_nav(&egui::Context::default());
        assert!(app.references.pending_ref_jump.is_none());
        assert!(app.search.pending_find_jump.is_none());
    }

    /// A late answer for a row collapsed in the meantime is dropped, so the
    /// re-expand reads the tag again rather than showing the old walk.
    #[test]
    fn a_collapsed_rows_late_answer_is_not_kept() {
        let (mut app, root) = referrer_in_open_results("ref-jump-collapsed");
        let (kit, key, target) = {
            let window = app.dialogs.get_mut::<QueryResultsWindow>().unwrap();
            window.expanded.remove(&0);
            window.loading.insert(0);
            (
                window.results.kit,
                window.results.entries[0].key.clone(),
                window.results.ref_target.clone().unwrap(),
            )
        };
        app.handle_ref_jump_occurrences(kit, 0, &key, &target, Ok(Vec::new()));
        std::fs::remove_dir_all(&root).unwrap();
        let window = app.dialogs.get::<QueryResultsWindow>().unwrap();
        assert!(!window.occurrences.contains_key(&0), "the collapsed row keeps no walk");
        assert!(!window.loading.contains(&0), "its read has answered");
    }

    /// A message for another target leaves the current row's in-flight read
    /// marked, or the next frame would start a second read of the same tag.
    #[test]
    fn a_stale_answer_does_not_clear_the_current_rows_read() {
        let (mut app, root) = referrer_in_open_results("ref-jump-stale");
        let (kit, key) = {
            let window = app.dialogs.get_mut::<QueryResultsWindow>().unwrap();
            window.loading.insert(0);
            (window.results.kit, window.results.entries[0].key.clone())
        };
        let other = (u32::from_be_bytes(*b"bitm"), "bitmaps/other".to_owned());
        app.handle_ref_jump_occurrences(kit, 0, &key, &other, Ok(Vec::new()));
        std::fs::remove_dir_all(&root).unwrap();
        let window = app.dialogs.get::<QueryResultsWindow>().unwrap();
        assert!(window.loading.contains(&0), "the current row's read is still in flight");
        assert!(!window.occurrences.contains_key(&0));
    }

    #[test]
    fn a_walk_of_a_changed_referrer_is_retried() {
        let (mut app, root) = referrer_in_open_results("ref-jump-changed");
        let (kit, entry, target) = {
            let window = app.dialogs.get_mut::<QueryResultsWindow>().unwrap();
            window.loading.insert(0);
            (window.results.kit, window.results.entries[0].clone(), window.results.ref_target.clone().unwrap())
        };
        let tags = &app.model.kits[0].source.as_ref().unwrap().tags;
        let tag = crate::core::source::store::tag_key(tags, &entry);
        app.reference_occurrences_changed(&crate::app::documents::changes::ChangeBatch {
            kit,
            changes: vec![blam_tags::TagChange {
                tag,
                from: blam_tags::TagVersion::Document { id: 1, revision: 1 },
                to: blam_tags::TagVersion::Document { id: 1, revision: 2 },
                cause: blam_tags::ChangeCause::Edit,
                parts: blam_tags::ChangedParts::Whole,
                settled: true,
            }],
            entries: vec![Some(Arc::from(entry.key.as_str()))],
        });

        app.handle_ref_jump_occurrences(kit, 0, &entry.key, &target, Err("stale".into()));
        let window = app.dialogs.get::<QueryResultsWindow>().unwrap();
        assert!(!window.loading.contains(&0));
        assert!(!window.occurrences.contains_key(&0));
        assert!(!window.unreadable.contains_key(&0));
        assert_eq!(reads_over_three_frames(&mut app), 1, "a new walk was started");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A referrer that could not be read is marked so, rather than reading
    /// as a tag with no field pointing at the target.
    #[test]
    fn an_unreadable_referrer_is_not_shown_as_having_no_field() {
        let (mut app, root) = referrer_in_open_results("ref-jump-unreadable");
        let (kit, key, target) = {
            let window = app.dialogs.get::<QueryResultsWindow>().unwrap();
            (
                window.results.kit,
                window.results.entries[0].key.clone(),
                window.results.ref_target.clone().unwrap(),
            )
        };
        app.handle_ref_jump_occurrences(kit, 0, &key, &target, Err("truncated".to_owned()));
        std::fs::remove_dir_all(&root).unwrap();
        let window = app.dialogs.get::<QueryResultsWindow>().unwrap();
        assert_eq!(window.unreadable.get(&0).map(String::as_str), Some("truncated"));
    }

    /// An expanded row for a referrer that is not open must be read once. It used
    /// to go through the tab loader, which drops results for tags without a tab,
    /// so the row asked again as soon as each load finished — for as long as the
    /// popup stayed open.
    #[test]
    fn an_unopened_referrer_is_read_once_not_reloaded_forever() {
        let (mut app, root) = referrer_in_open_results("ref-jump");
        let loads = reads_over_three_frames(&mut app);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(loads, 1, "the referrer must be read exactly once");
        assert!(
            row_settled(&app),
            "the row must settle (here with no occurrences: the tag has no body)"
        );
    }

    /// The window stays open when the user moves to another game. Its rows
    /// are still read from the kit the results came from; they used to be
    /// looked up in the focused kit, which has no such tag, and settled empty
    /// without being read.
    #[test]
    fn a_row_expanded_from_another_game_reads_the_results_own_kit() {
        let (mut app, root) = referrer_in_open_results("ref-jump-other-kit");
        app.add_kit();
        assert_eq!(app.model.active, 1, "another game has focus");
        let loads = reads_over_three_frames(&mut app);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(loads, 1, "the referrer is read from its own kit");
        assert!(row_settled(&app));
    }
}
