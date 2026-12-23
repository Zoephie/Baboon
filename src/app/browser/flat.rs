//! One current directory, rendered with the existing folder table columns.
use super::*;
use std::hash::{Hash, Hasher};
/// A row's key and name, the entry or folder it shows, and in a search the
/// folder path below this one that it is in.
/// One row of a flat listing.
struct FlatRow {
    key: String,
    name: String,
    item: FlatItem,
    /// The folder the row is in below the listed one, as shown before its
    /// name (`sub\`), when it is not the listed folder itself.
    shown_folder: Option<String>,
}

/// What a flat row lists: a tag, by its index in the source's entries, or a
/// folder, by its index in the listing's nodes.
#[derive(Clone, Copy)]
enum FlatItem {
    Tag(usize),
    Folder(usize),
}
struct FlatListing {
    rows: Vec<FlatRow>,
    nodes: Vec<TagTreeNode>,
    /// `rows` as the selection keeps them, built once per listing.
    selection_rows: Arc<Vec<(String, String)>>,
}

/// A folder's key in this listing: its tag path in lowercase. Named apart
/// from bulk rename's `path_key`, which is `tag_key::path_identity`.
fn folder_listing_key(path: &Path) -> String {
    tag_path::relative_tag_path(path).to_ascii_lowercase()
}
/// Whether `path` is `folder` or lies beneath it. Folder names compare
/// without regard to ASCII case, one component at a time, so the check
/// allocates nothing.
fn within_folder(path: &Path, folder: &Path) -> bool {
    let mut parts = path.components();
    folder.components().all(|part| {
        parts
            .next()
            .is_some_and(|other| other.as_os_str().eq_ignore_ascii_case(part.as_os_str()))
    })
}
/// The children of the folder at `path`. The listing asks for this every
/// frame, so it walks down the one branch that holds the folder rather than
/// searching the whole tree.
fn children<'a>(nodes: &'a [TagTreeNode], path: &Path) -> Option<&'a [TagTreeNode]> {
    let depth = path.components().count();
    let mut nodes = nodes;
    loop {
        let node = nodes
            .iter()
            .find(|node| within_folder(path, &node.rel_path))?;
        if node.rel_path.components().count() >= depth {
            return Some(&node.children);
        }
        nodes = &node.children;
    }
}
/// The folder with its whole subtree, as the folder menu needs it. Building
/// it walks every entry in the kit, and the menu draws every frame it is open,
/// so it is built once per folder and kit generation and kept in temp data.
fn folder_menu_node(
    ui: &Ui,
    kit: KitId,
    generation: u64,
    entries: &[TagEntry],
    node: &TagTreeNode,
) -> Arc<TagTreeNode> {
    let id = egui::Id::unique(("flat_folder_menu_tree", kit))
        .with((generation, entries.as_ptr() as usize, entries.len()))
        .with(folder_listing_key(&node.rel_path));
    if let Some(cached) = ui.data(|data| data.get_temp::<Arc<TagTreeNode>>(id)) {
        return cached;
    }
    let tree = crate::core::source::build_tree_beneath(entries, &node.rel_path);
    let menu_node = Arc::new(TagTreeNode {
        label: node.label.clone(),
        rel_path: node.rel_path.clone(),
        children: tree.children,
        entries: tree.entries,
        pending: node.pending,
        ..Default::default()
    });
    ui.data_mut(|data| data.insert_temp(id, menu_node.clone()));
    menu_node
}
pub(super) fn immediate_folders<'a>(
    pane: &'a FolderBrowserState,
    source: &'a LoadedSourceData,
) -> &'a [TagTreeNode] {
    if source.source.is_loose_folder() {
        &pane.tree.children
    } else if pane.rel_path.as_os_str().is_empty() {
        &source.tree.children
    } else {
        children(&source.tree.children, &pane.rel_path).unwrap_or(&[])
    }
}

pub(super) fn draw(
    ui: &mut Ui,
    pane: &mut FolderBrowserState,
    source: &LoadedSourceData,
    reads: &super::panel::FolderPaneTree<'_>,
    need_scan: &mut bool,
    action: &mut Option<BrowserAction>,
) {
    let super::panel::FolderPaneTree {
        pane_key,
        kit,
        generation,
        folders_before_tags: folders_first,
        double_click_to_open: double_click,
        favorite_keys: favorites,
        keywords,
        search_root,
        scanning,
        scan_failure,
        ..
    } = *reads;
    if source.source.is_loose_folder() && !source.complete_scan {
        // Asked for once: while the scan runs, asking every frame (the
        // spinner repaints) is a command per frame for nothing.
        *need_scan = !scanning;
        if scan_failure.is_none() {
            ui.spinner();
        }
        ui.label(super::panel::index_wait_label(scan_failure, "Indexing folder contents…"));
        return;
    }
    let prefix = folder_listing_key(&pane.rel_path);
    let entries = source.full_entry_set();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let sort = folder_table_sort_signature(ui);
    let query = pane.search_query();
    // A search runs as the Tree view's does, so it finds the same things:
    // folders by name or by their own keywords, empty ones too.
    let searching = !query.is_empty();
    if searching {
        pane.filter_cache.refresh_scoped_async(
            generation,
            &source.shared_full_entry_set(),
            ScopedSearch {
                query: &query,
                groups: false,
                folder: &pane.rel_path,
                root: search_root,
                scope: pane.search_scope,
            },
            keywords,
            ui.ctx(),
        );
        if pane.filter_cache.waiting_for_results() {
            pane.selection.rows = Arc::default();
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Searching…").color(subtle_dark()));
            });
            return;
        }
    }
    (
        generation,
        entries.as_ptr() as usize,
        entries.len(),
        &prefix,
        &query,
        pane.search_scope,
        pane.sort,
        folders_first,
        sort,
        Arc::as_ptr(keywords) as usize,
        searching.then_some(pane.filter_cache.serial),
        // The tab's own tree, which a loose folder's subfolders come from:
        // navigating empties it for a rebuild that lands next frame, and a
        // listing cached in between would keep missing the empty subfolders.
        pane.cached_generation,
    )
        .hash(&mut hasher);
    let signature = hasher.finish();
    let cache_id = egui::Id::unique(("flat_listing", kit, pane_key));
    let cached = ui.data(|data| data.get_temp::<Arc<(u64, FlatListing)>>(cache_id));
    let listing = if let Some(cached) = cached.filter(|cached| cached.0 == signature) {
        cached
    } else {
        invalidate_browser_navigation(ui.ctx());
        let mut folders = std::collections::BTreeMap::<String, PathBuf>::new();
        let folder_nodes = immediate_folders(pane, source);
        let pending: HashSet<_> = folder_nodes
            .iter()
            .filter(|node| folder_is_pending_and_empty(node))
            .map(|node| node.rel_path.clone())
            .collect();
        for node in folder_nodes {
            folders.insert(node.label.to_ascii_lowercase(), node.rel_path.clone());
        }
        // A search lists every match beneath this folder, not just its own,
        // each after the folder path it is in.
        let matched: HashSet<&str> =
            pane.filter_cache.entries.iter().map(|entry| entry.key.as_str()).collect();
        let mut indices = Vec::new();
        // The folder each listed tag is in, below this one ("" for this one).
        let mut tag_folder = HashMap::<usize, String>::new();
        // Built once: this walks every entry in the kit to list one folder,
        // and display paths already hold `\`, so nothing is allocated per
        // entry to test where it lies.
        let prefix_sep = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix}{}", tag_path::SEPARATOR)
        };
        for (index, entry) in entries.iter().enumerate() {
            let display = entry.display_path.as_str();
            let parent = tag_path::parent(display).unwrap_or("");
            if parent.eq_ignore_ascii_case(&prefix) {
                if !searching || matched.contains(entry.key.as_str()) {
                    indices.push(index);
                }
            } else if search_entry_is_beneath(entry, &prefix_sep) {
                let relative = &display[prefix_sep.len()..];
                if let Some((name, _)) = relative.split_once('\\') {
                    folders
                        .entry(name.to_ascii_lowercase())
                        .or_insert_with(|| pane.rel_path.join(name));
                }
                if !searching {
                    continue;
                }
                if matched.contains(entry.key.as_str()) {
                    let inside = tag_path::parent(relative).unwrap_or("");
                    indices.push(index);
                    tag_folder.insert(index, inside.to_owned());
                }
            }
        }
        // A search lists the folders it matched, at any depth beneath.
        if searching {
            folders = pane
                .filter_cache
                .found_folders
                .iter()
                .filter(|path| !paths_match_case_insensitive(path, &pane.rel_path))
                .map(|path| (folder_listing_key(path), path.clone()))
                .collect();
        }
        match pane.sort {
            BrowserSort::Natural => indices.sort_by_cached_key(|&i| {
                crate::core::source::natural_key(tag_path::name(&entries[i].display_path))
            }),
            BrowserSort::Name => indices
                .sort_by_cached_key(|&i| tag_path::name(&entries[i].display_path).to_lowercase()),
            BrowserSort::Type => indices.sort_by_cached_key(|&i| type_sort_key(&entries[i])),
        }
        if let Some(order) = table_order_entries(ui, &indices, entries) {
            indices = order;
        }
        let nodes: Vec<_> = folders
            .into_values()
            .map(|path| TagTreeNode {
                label: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                pending: pending.contains(&path),
                rel_path: path,
                ..Default::default()
            })
            .collect();
        let folder_order =
            table_order_folders(ui, &nodes).unwrap_or_else(|| (0..nodes.len()).collect());
        // The folder a listed folder is in, below this one, as shown.
        let node_folder = |node: &TagTreeNode| {
            let relative = tag_path::relative_tag_path(&node.rel_path);
            let relative = relative.get(prefix.len()..).unwrap_or("").trim_start_matches('\\');
            tag_path::parent(relative).unwrap_or("").to_owned()
        };
        let shown_path = |folder: &str| (!folder.is_empty()).then(|| format!("{folder}\\"));
        // Each row with the folder it is in, and whether it is a folder.
        let mut listed: Vec<(String, bool, FlatRow)> = folder_order
            .into_iter()
            .map(|i| {
                let folder = node_folder(&nodes[i]);
                let row = FlatRow {
                    key: folder_pane_key(&nodes[i].rel_path),
                    name: nodes[i].label.clone(),
                    item: FlatItem::Folder(i),
                    shown_folder: shown_path(&folder),
                };
                (folder, true, row)
            })
            .collect();
        let tags = indices.into_iter().map(|i| {
            let folder = tag_folder.remove(&i).unwrap_or_default();
            let row = FlatRow {
                key: entries[i].key.clone(),
                name: tag_path::name(&entries[i].display_path).into(),
                item: FlatItem::Tag(i),
                shown_folder: shown_path(&folder),
            };
            (folder, false, row)
        });
        if folders_first {
            listed.extend(tags);
        } else {
            listed.splice(0..0, tags);
        }
        // This folder's own results first, then each folder's in path
        // order; the sort keeps the order above within each folder.
        if searching {
            listed.sort_by_cached_key(|(folder, _, _)| {
                (!folder.is_empty(), crate::core::source::natural_key(folder))
            });
        }
        let rows: Vec<FlatRow> = listed.into_iter().map(|(_, _, row)| row).collect();
        let selection_rows = Arc::new(
            rows.iter()
                .map(|row| (row.key.clone(), row.name.clone()))
                .collect(),
        );
        let value = Arc::new((
            signature,
            FlatListing {
                rows,
                nodes,
                selection_rows,
            },
        ));
        ui.data_mut(|data| {
            data.insert_temp(cache_id, value.clone());
            // The signature hashes the keyword map's address. Held here for
            // as long as the listing is cached, so that address cannot be
            // freed and handed to a later map with other contents.
            data.insert_temp(cache_id.with("keywords"), Arc::clone(keywords));
        });
        value
    };
    let rows = &listing.1.rows;
    let nodes = &listing.1.nodes;
    // Pruning the selection builds a set of every row, so it runs when the
    // rows change, not every frame: a selection made among unchanged rows
    // holds nothing to prune.
    let rows_changed = !Arc::ptr_eq(&pane.selection.rows, &listing.1.selection_rows);
    pane.selection.rows = listing.1.selection_rows.clone();
    // An import's tags, selected once the refreshed index lists them. The
    // index is replaced whole, so the first listing holding any holds all.
    if let Some(wanted) = &pane.select_when_listed {
        let listed: Vec<String> = pane
            .selection
            .rows
            .iter()
            .filter(|row| wanted.contains(&crate::core::tag_key::key_identity(&row.0)))
            .map(|row| row.0.clone())
            .collect();
        if let Some(first) = listed.first().cloned() {
            pane.selection.clear();
            pane.selection.anchor = Some(first.clone());
            pane.selection.focus = Some(first.clone());
            pane.selection.keys = listed.into_iter().collect();
            pane.select_when_listed = None;
            // Named and scrolled to, as Alt+Up does: a landing folder longer
            // than the view otherwise selects rows the user cannot see, and
            // the single-selection paths would still read the row clicked
            // before.
            pane.selected_tag = Some(first.clone());
            // The panel reads the selected tag back from here after drawing.
            set_browser_selected_tag(ui, Some(first.clone()));
            request_browser_selection(ui.ctx(), egui::Id::unique(("folder_navigation", kit, pane_key)), first);
        }
    }
    if rows_changed {
        pane.selection.retain_rows();
    }
    begin_multi(ui, pane_key, kit, &pane.selection, false);
    // Whether drops may change this kit's files.
    let writable =
        source.source.is_loose_folder() && !operation_read_only(ui);
    let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let mut scroll = ScrollArea::vertical()
        .id_salt(("flat_folder", pane_key))
        .auto_shrink([false, false]);
    let viewport_id = egui::Id::unique(("flat_browser_viewport", kit, pane_key));
    if let Some((key, _)) = browser_navigation_target(ui)
        && let Some(index) = rows.iter().position(|row| row.key == key) {
            let (offset, height) = ui
                .data(|data| data.get_temp::<(f32, f32)>(viewport_id))
                .unwrap_or((0.0, ui.available_height()));
            let top = index as f32 * row_height;
            let bottom = top + row_height;
            let desired = if top < offset {
                Some(top)
            } else if bottom > offset + height {
                Some((bottom - height).max(0.0))
            } else {
                None
            };
            if let Some(offset) = desired {
                scroll = scroll.vertical_scroll_offset(offset);
            }
        }
    let output = scroll.show_rows(
        ui,
        row_height - ui.spacing().item_spacing.y,
        rows.len(),
        |ui, visible| {
            if browser_navigation_building(ui) {
                for FlatRow { key, name: label, item, .. } in rows {
                    let id = if matches!(item, FlatItem::Tag(_)) {
                        ui.make_persistent_id(("browser_tag", key))
                    } else {
                        ui.make_persistent_id(("flat_folder", key))
                    };
                    register_browser_navigation(ui, key, id);
                    register_browser_name(ui, key, label);
                }
            }
            let at_end = visible.end == rows.len();
            for FlatRow { key, name: label, item, shown_folder: path } in &rows[visible] {
                if let FlatItem::Tag(i) = item {
                    if let Some(request) = draw_entry_in(
                        ui,
                        &entries[*i],
                        path.as_deref(),
                        EntryRow {
                            double_click_to_open: double_click,
                            favorite_keys: Some(favorites),
                            game: source.game,
                            ..EntryRow::default()
                        },
                    ) {
                        *action = Some(request);
                    }
                } else if let FlatItem::Folder(i) = item {
                    let node = &nodes[*i];
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(
                            ui.available_width(),
                            row_height - ui.spacing().item_spacing.y,
                        ),
                        egui::Sense::hover(),
                    );
                    // Dragged to move or copy it, and a place to drop others.
                    let response = ui.interact(
                        rect,
                        ui.make_persistent_id(("flat_folder", key)),
                        egui::Sense::click_and_drag(),
                    );
                    #[cfg(test)]
                    record_tree_row_top(key, rect.top());
                    register_browser_folder(ui, response.id, None, &node.rel_path, label, false);
                    register_browser_name(ui, key, label);
                    let selected = select_browser_tag(ui, &response, key);
                    if response.drag_started() {
                        super::drag_move::start(ui, &response, key, None);
                    }
                    if let Some(drop) = super::drag_move::drop_target(
                        ui.ctx(),
                        ui.painter(),
                        ui.rect_contains_pointer(rect),
                        rect,
                        kit,
                        &node.rel_path,
                        writable,
                    ) {
                        *action = Some(drop);
                    }
                    if let Some(shape) = browser_row_hover_shape(ui, &response, rect, false) {
                        ui.painter().add(shape);
                    }
                    if selected {
                        paint_browser_selection_border(ui, rect);
                    }
                    let icon = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + FLAT_ROW_CONTENT_INSET + 8.0, rect.center().y),
                        egui::vec2(16.0, 16.0),
                    );
                    paint_button_icon_at(
                        ui,
                        ButtonIcon::FolderClosed,
                        icon,
                        disclosure_triangle_blue(),
                    );
                    let clip = folder_name_clip(ui).intersect(rect);
                    let left = rect.left() + FLAT_ROW_CONTENT_INSET + 21.0;
                    let galley = ui.painter().layout_job(path_and_name_job(
                        ui,
                        path.as_deref(),
                        label,
                        egui::TextStyle::Body.resolve(ui.style()),
                        text_dark(),
                        (clip.right() - left - 4.0).max(0.0),
                    ));
                    let top = rect.center().y - galley.size().y * 0.5;
                    ui.painter()
                        .with_clip_rect(clip)
                        .galley(egui::pos2(left, top), galley, text_dark());
                    paint_folder_columns(ui, rect, None, Some(&node.rel_path));
                    if response.double_clicked()
                        && !ui.input(|input| {
                            input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift
                        })
                    {
                        *action = Some(BrowserAction::OpenFolderBrowser {
                            rel_path: node.rel_path.clone(),
                            label: label.clone(),
                            open_in_new_tab: false,
                        });
                    }
                    context_menu(&response, |ui| {
                        if multi(ui).is_some_and(|state| state.selection.keys.len() > 1) {
                            if let Some(request) = draw_multi_menu(ui) {
                                *action = Some(request);
                            }
                        } else {
                            // Flat rows intentionally omit descendants, but the standard
                            // folder menu needs the complete subtree and matching indices.
                            let menu_node = folder_menu_node(ui, kit, generation, entries, node);
                            if let Some(request) = draw_folder_context_menu_contents(
                                ui,
                                &menu_node,
                                entries,
                                false,
                                source.source.is_container_set(),
                                browser_loose_source(ui).then_some(favorites),
                            ) {
                                *action = Some(request);
                            }
                        }
                    });
                }
            }
            if at_end && ui.cursor().top() < ui.clip_rect().bottom() {
                let rect = egui::Rect::from_min_max(ui.cursor().min, ui.clip_rect().max);
                let blank =
                    ui.interact(rect, ui.scope_id().with("flat_blank"), egui::Sense::click());
                clear_multi_on_blank(ui, &blank);
            }
        },
    );
    ui.data_mut(|data| {
        data.insert_temp(
            viewport_id,
            (output.state.clamped_offset().y, output.inner_rect.height()),
        )
    });
    // Anywhere else in the pane drops into the folder it shows. Rows drawn
    // above have already claimed a drop onto a folder row.
    let area = output.inner_rect;
    if let Some(drop) = super::drag_move::drop_target(
        ui.ctx(),
        ui.painter(),
        ui.rect_contains_pointer(area),
        area,
        kit,
        &pane.rel_path,
        writable,
    ) {
        *action = Some(drop);
    }
    if let Some(state) = end_multi(ui) {
        pane.selection = state.selection;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    #[test]
    fn the_folder_menu_builds_its_subtree_once_per_generation() {
        let entry = |path: &str| TagEntry {
            key: path.to_owned(),
            display_path: path.to_owned(),
            group_tag: 0,
            group_name: None,
            location: crate::core::source::TagEntryLocation::LooseFile(PathBuf::from(path)),
        };
        let entries = vec![
            entry("objects\\weapons\\rifle.model"),
            entry("objects\\weapons\\pistol.model"),
            entry("levels\\a10.scenario"),
        ];
        let node = TagTreeNode {
            label: "objects".into(),
            rel_path: PathBuf::from("objects"),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut built = Vec::new();
        for generation in [1, 1, 2] {
            crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                built.push(folder_menu_node(ui, KitId(7), generation, &entries, &node));
            });
        }
        assert!(Arc::ptr_eq(&built[0], &built[1]), "an open menu reuses its subtree");
        assert!(!Arc::ptr_eq(&built[1], &built[2]), "a new generation builds it again");
        assert_eq!(built[2].children.len(), 1, "only the weapons folder is beneath objects");
        assert_eq!(built[2].children[0].entries.len(), 2);
    }
    #[test]
    fn a_folder_is_found_down_its_own_branch_whatever_its_letter_case() {
        let folder = |path: &str, children: Vec<TagTreeNode>| TagTreeNode {
            label: path.rsplit('/').next().unwrap_or(path).into(),
            rel_path: path.split('/').collect(),
            children,
            ..Default::default()
        };
        let tree = vec![
            folder("levels", vec![folder("levels/a10", vec![folder("levels/a10/bsp", vec![])])]),
            folder(
                "objects",
                vec![
                    folder("objects/weapons", vec![folder("objects/weapons/rifle", vec![])]),
                    folder("objects/vehicles", vec![]),
                ],
            ),
        ];
        let path = |path: &str| path.split('/').collect::<PathBuf>();
        let found = children(&tree, &path("OBJECTS/Weapons")).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "rifle");
        assert_eq!(children(&tree, &path("levels")).unwrap()[0].label, "a10");
        assert!(children(&tree, &path("levels/a10/bsp")).unwrap().is_empty());
        // A folder whose name only starts the same is not the folder asked for.
        assert!(children(&tree, &path("objects/weapon")).is_none());
        assert!(children(&tree, &path("sound")).is_none());
    }
    struct Harness {
        app: Baboon,
        ctx: egui::Context,
        pane: String,
        source: LoadedSourceData,
        time: f64,
        keywords: Arc<std::collections::BTreeMap<String, Vec<String>>>,
        /// What the last frame's draw asked for.
        action: Option<BrowserAction>,
    }
    impl Harness {
        fn new(kit: &LooseKit) -> Self {
            let mut app = app();
            kit.install(&mut app);
            let ctx = ctx();
            Baboon::configure_context(&ctx);
            app.handle_browser_action(
                BrowserAction::OpenFolderBrowser {
                    rel_path: PathBuf::new(),
                    label: "Tags".into(),
                    open_in_new_tab: true,
                },
                ctx.clone(),
            );
            let pane = app.model.kits[0].current_pane.clone().unwrap();
            Self {
                app,
                ctx,
                pane,
                source: kit.source(),
                time: 1.0,
                keywords: Arc::default(),
                action: None,
            }
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.draw_frame(events, false);
        }
        fn rows(&mut self) -> HashMap<String, egui::Pos2> {
            self.draw_frame(Vec::new(), true);
            take_tree_row_tops()
                .into_iter()
                .map(|(key, top)| (key, egui::pos2(100.0, top + 8.0)))
                .collect()
        }
        fn draw_frame(&mut self, events: Vec<egui::Event>, capture_rows: bool) {
            self.time += 0.1;
            let kit = self.app.model.active_kit_id();
            crate::app::run_ui_test(
                &self.ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 200.0),
                    )),
                    events,
                    time: Some(self.time),
                    ..Default::default()
                },
                |ui| {
                    self.app.handle_browser_selection_input(&self.ctx);
                    self.app
                        .refresh_folder_browser_pane(0, &self.pane, &self.ctx);
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut pane = self.app.views[kit]
                            .browser
                            .folder_browsers
                            .remove(&self.pane)
                            .unwrap();
                        set_browser_is_folder_pane(ui, true);
                        set_browser_loose_source(ui, true);
                        // As the pane does: the kit's tags, and that it can change.
                        set_operation_entries(
                            ui,
                            kit,
                            1,
                            self.source.shared_full_entry_set(),
                            false,
                            true,
                        );
                        ui.data_mut(|data| {
                            data.insert_temp(
                                browser_selection_owner_id().with("drawing"),
                                (kit, self.pane.clone()),
                            )
                        });
                        set_browser_selected_tag(ui, pane.selected_tag.clone());
                        begin_browser_navigation(
                            ui,
                            egui::Id::unique(("folder_navigation", kit, &self.pane)),
                        );
                        if capture_rows {
                            start_tree_row_top_capture();
                        }
                        draw(
                            ui,
                            &mut pane,
                            &self.source,
                            &crate::app::browser::panel::FolderPaneTree {
                                pane_key: &self.pane,
                                kit,
                                generation: 1,
                                is_loose: false,
                                is_container: false,
                                scanning: false,
                                scan_failure: None,
                                selected: None,
                                show_prefixes: false,
                                folders_before_tags: true,
                                double_click_to_open: true,
                                favorite_keys: &HashSet::new(),
                                search_root: self.source.source.loose_root(),
                                keywords: &self.keywords,
                            },
                            &mut false,
                            &mut self.action,
                        );
                        finish_browser_navigation(ui);
                        pane.selected_tag = browser_selected_tag(ui);
                        self.app.views[kit]
                            .browser
                            .folder_browsers
                            .insert(self.pane.clone(), pane);
                    });
                },
            );
        }
        /// Draw the pane once over `source` and say whether it asked for
        /// the kit's full scan.
        fn asks_for_scan(&mut self, source: &LoadedSourceData, scanning: bool) -> bool {
            let kit = self.app.model.active_kit_id();
            let mut pane = self.app.views[kit].browser.folder_browsers.remove(&self.pane).unwrap();
            let mut need_scan = false;
            let mut action = None;
            crate::app::run_ui_test(&self.ctx, egui::RawInput::default(), |ui| {
                draw(
                    ui,
                    &mut pane,
                    source,
                    &crate::app::browser::panel::FolderPaneTree {
                        pane_key: &self.pane,
                        kit,
                        generation: 1,
                        is_loose: false,
                        is_container: false,
                        scanning,
                        scan_failure: None,
                        selected: None,
                        show_prefixes: false,
                        folders_before_tags: true,
                        double_click_to_open: true,
                        favorite_keys: &HashSet::new(),
                        search_root: None,
                        keywords: &self.keywords,
                    },
                    &mut need_scan,
                    &mut action,
                );
            });
            self.app.views[kit].browser.folder_browsers.insert(self.pane.clone(), pane);
            need_scan
        }
        fn click(&mut self, pos: egui::Pos2, mods: egui::Modifiers) {
            self.frame(vec![
                egui::Event::ModifiersChanged(mods),
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: mods,
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: mods,
            }]);
        }
        /// Press at `from`, drag past the threshold to `to`, and release there
        /// holding `mods`. Returns what the drop asked for.
        fn drag(
            &mut self,
            from: egui::Pos2,
            to: egui::Pos2,
            mods: egui::Modifiers,
        ) -> Option<BrowserAction> {
            self.action = None;
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![egui::Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.frame(vec![egui::Event::PointerMoved(from + egui::vec2(0.0, 6.0))]);
            self.frame(vec![egui::Event::PointerMoved(to)]);
            assert!(
                egui::DragAndDrop::has_any_payload(&self.ctx),
                "the drag never started"
            );
            self.frame(vec![
                egui::Event::ModifiersChanged(mods),
                egui::Event::PointerMoved(to),
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: mods,
            }]);
            self.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
            self.action.take()
        }
        fn selected(&self) -> &BrowserSelection {
            &self.app.views[self.app.model.active_kit_id()]
                .browser
                .folder_browsers[&self.pane]
                .selection
        }
    }
    fn dropped(action: Option<BrowserAction>) -> Option<(Vec<String>, bool, PathBuf)> {
        match action? {
            BrowserAction::DropItems {
                keys, copy, folder, ..
            } => Some((keys, copy, folder)),
            _ => None,
        }
    }
    fn drag_kit(name: &str) -> LooseKit {
        let kit = LooseKit::new(name, "halo3_mcc");
        kit.write_mcc("alpha", "model", |_| {});
        kit.write_mcc("beta", "model", |_| {});
        kit.write_mcc("dest/inside", "model", |_| {});
        kit.write_mcc("src/inside", "model", |_| {});
        kit
    }
    #[test]
    fn rows_waiting_to_be_selected_are_selected_once_listed() {
        use crate::core::tag_key::{file_entry_key, key_identity};
        let kit = drag_kit("flat-select-when-listed");
        let mut h = Harness::new(&kit);
        let alpha = file_entry_key(&kit.path("alpha.model"));
        let src = folder_pane_key(Path::new("src"));
        let pane = h.pane.clone();
        let kit_id = h.app.model.active_kit_id();
        // Asked for in another letter case, as a typed destination may be,
        // and with a row the listing doesn't have yet.
        h.app.views[kit_id].browser.folder_browsers.get_mut(&pane).unwrap().select_when_listed =
            Some(
                [alpha.to_uppercase(), src.clone(), "file:not-listed-yet.model".to_owned()]
                    .iter()
                    .map(|key| key_identity(key))
                    .collect(),
            );
        h.frame(Vec::new());
        let selected = h.selected().keys.clone();
        assert_eq!(selected, [alpha, src].into_iter().collect());
        assert!(
            h.app.views[kit_id].browser.folder_browsers[&pane].select_when_listed.is_none(),
            "selected once, so later clicks are the user's own"
        );
        assert!(
            h.app.views[kit_id].browser.folder_browsers[&pane].selected_tag.is_some(),
            "the first selected row is the pane's selected tag, so it is scrolled to and named"
        );
    }

    #[test]
    fn dragging_a_folder_onto_another_moves_it_there() {
        let kit = drag_kit("flat-drag-folder");
        let mut h = Harness::new(&kit);
        let rows = h.rows();
        let (src, dest) = (
            folder_pane_key(Path::new("src")),
            folder_pane_key(Path::new("dest")),
        );
        let dropped = dropped(h.drag(rows[&src], rows[&dest], egui::Modifiers::NONE));
        assert_eq!(
            dropped,
            Some((vec![src.clone()], false, PathBuf::from("dest")))
        );
        assert!(
            h.selected().keys.contains(&src),
            "the dragged folder became the selection"
        );
    }
    #[test]
    fn dragging_the_selection_with_ctrl_copies_every_selected_item() {
        let kit = drag_kit("flat-drag-copy");
        let mut h = Harness::new(&kit);
        let rows = h.rows();
        let (alpha, beta) = (kit.key("alpha.model"), kit.key("beta.model"));
        h.click(rows[&alpha], egui::Modifiers::NONE);
        h.click(rows[&beta], egui::Modifiers::CTRL);
        let dest = folder_pane_key(Path::new("dest"));
        let (keys, copy, folder) =
            dropped(h.drag(rows[&beta], rows[&dest], egui::Modifiers::CTRL)).expect("a drop");
        assert_eq!((copy, folder), (true, PathBuf::from("dest")));
        assert_eq!(keys.len(), 2, "both selected tags go: {keys:?}");
        assert!(keys.contains(&alpha) && keys.contains(&beta));
    }
    #[test]
    fn a_folder_dropped_on_itself_or_its_own_folder_does_nothing() {
        let kit = drag_kit("flat-drag-refused");
        let mut h = Harness::new(&kit);
        let rows = h.rows();
        let src = folder_pane_key(Path::new("src"));
        // Back onto its own row: a folder can't go inside itself.
        assert!(
            dropped(h.drag(
                rows[&src],
                rows[&src] + egui::vec2(30.0, 0.0),
                egui::Modifiers::NONE
            ))
            .is_none()
        );
        // Onto a tag beside it, which drops into the folder this pane shows,
        // where it already is.
        let alpha = kit.key("alpha.model");
        assert!(dropped(h.drag(rows[&src], rows[&alpha], egui::Modifiers::NONE)).is_none());
        // With Ctrl the same drop duplicates it in place.
        let (keys, copy, folder) =
            dropped(h.drag(rows[&src], rows[&alpha], egui::Modifiers::CTRL)).expect("a copy");
        assert_eq!((keys, copy, folder), (vec![src], true, PathBuf::new()));
    }
    #[test]
    fn flat_listing_selects_mixed_siblings_and_never_selects_hidden_descendants() {
        let kit = LooseKit::new("flat-mixed-ui", "halo3_mcc");
        kit.write_mcc("alpha", "model", |_| {});
        kit.write_mcc("beta", "model", |_| {});
        kit.write_mcc("sub/hidden", "model", |_| {});
        std::fs::create_dir_all(kit.path("empty")).unwrap();
        let mut h = Harness::new(&kit);
        h.frame(vec![]);
        let rows = h.rows();
        let a = kit.key("alpha.model");
        let b = kit.key("beta.model");
        let folder = folder_pane_key(Path::new("sub"));
        assert!(!rows.contains_key(&kit.key("sub/hidden.model")));
        assert!(rows.contains_key(&folder_pane_key(Path::new("empty"))));
        h.click(rows[&folder], egui::Modifiers::NONE);
        h.click(rows[&a], egui::Modifiers::CTRL);
        assert_eq!(h.selected().keys.len(), 2);
        assert!(h.selected().keys.contains(&folder));
        h.frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            },
        ]);
        assert_eq!(h.selected().keys.len(), 4);
        h.frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            egui::Event::Text("b".into()),
        ]);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        assert_eq!(h.selected().ordered_keys(), vec![b]);
        assert!(
            h.app.model.kits[0].parsed_tags.is_empty(),
            "typing must not open a tag"
        );
    }
    #[test]
    fn type_ahead_reaches_offscreen_items_and_builds_a_prefix() {
        let kit = LooseKit::new("flat-typeahead-ui", "halo3_mcc");
        for i in 0..40 {
            kit.write_mcc(&format!("a{i:02}"), "model", |_| {});
        }
        kit.write_mcc("beta", "model", |_| {});
        kit.write_mcc("bravo", "model", |_| {});
        let mut h = Harness::new(&kit);
        h.frame(vec![]);
        let rows = h.rows();
        h.click(rows[&kit.key("a00.model")], egui::Modifiers::NONE);
        h.frame(vec![egui::Event::Text("b".into())]);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        assert_eq!(h.selected().ordered_keys(), vec![kit.key("beta.model")]);
        h.frame(vec![egui::Event::Text("r".into())]);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        assert_eq!(h.selected().ordered_keys(), vec![kit.key("bravo.model")]);
    }
    #[test]
    fn shift_ranges_use_visible_order_and_escape_leaves_typeahead_available() {
        let kit = LooseKit::new("flat-shift-escape", "halo3_mcc");
        for name in ["alpha", "beta", "gamma"] {
            kit.write_mcc(name, "model", |_| {});
        }
        let mut h = Harness::new(&kit);
        h.frame(vec![]);
        let rows = h.rows();
        h.click(rows[&kit.key("alpha.model")], egui::Modifiers::NONE);
        h.click(rows[&kit.key("gamma.model")], egui::Modifiers::SHIFT);
        assert_eq!(h.selected().keys.len(), 3);
        h.frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(h.selected().keys.is_empty());
        h.frame(vec![egui::Event::Text("b".into())]);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        assert_eq!(h.selected().ordered_keys(), vec![kit.key("beta.model")]);
    }
    #[test]
    fn flat_navigation_includes_empty_children_of_an_unexpanded_sidebar_folder() {
        let kit = LooseKit::new("flat-nested-empty", "halo3_mcc");
        std::fs::create_dir_all(kit.path("unopened/empty/deep")).unwrap();
        let mut h = Harness::new(&kit);
        assert!(h.source.tree.children[0].children.is_empty());
        let id = h.app.model.active_kit_id();
        crate::app::shell::frame::pane_header::navigate_folder_browser(
            h.app.views[id]
                .browser
                .folder_browsers
                .get_mut(&h.pane)
                .unwrap(),
            PathBuf::from("unopened"),
            "unopened".into(),
        );
        h.frame(vec![]);
        let rows = h.rows();
        assert!(rows.contains_key(&folder_pane_key(Path::new("unopened/empty"))));
    }
    #[test]
    fn typing_to_an_already_visible_row_does_not_move_the_listing() {
        let kit = LooseKit::new("flat-typeahead-stable-viewport", "halo3_mcc");
        for index in 0..20 {
            kit.write_mcc(&format!("alpha{index:02}"), "model", |_| {});
        }
        let mut h = Harness::new(&kit);
        h.frame(vec![]);
        let before = h.rows();
        let first = kit.key("alpha00.model");
        h.click(before[&first], egui::Modifiers::NONE);
        h.frame(vec![egui::Event::Text("a".into())]);
        for _ in 0..4 {
            let rows = h.rows();
            assert!(
                rows.get(&first)
                    .is_some_and(|position| (position.y - before[&first].y).abs() < 0.5),
                "typing to a visible item moved the entire listing: before={:?}, after={:?}",
                before[&first],
                rows.get(&first)
            );
        }
        assert_eq!(h.selected().ordered_keys(), vec![kit.key("alpha01.model")]);
    }
    /// Alt+Up works without the browser holding focus, so it must act on the
    /// kit being worked in, not on a pane last clicked in another kit.
    #[test]
    fn alt_up_acts_on_the_active_kit_not_the_last_clicked_pane() {
        let kit_a = LooseKit::new("flat-up-kit-a", "halo3_mcc");
        std::fs::create_dir_all(kit_a.path("a/inner")).unwrap();
        let kit_b = LooseKit::new("flat-up-kit-b", "halo3_mcc");
        std::fs::create_dir_all(kit_b.path("b/inner")).unwrap();
        let mut app = app();
        let ctx = ctx();
        let open = |app: &mut Baboon, rel: &str| {
            app.handle_browser_action(
                BrowserAction::OpenFolderBrowser {
                    rel_path: PathBuf::from(rel),
                    label: rel.into(),
                    open_in_new_tab: true,
                },
                ctx.clone(),
            );
            app.model.kits[app.model.active]
                .current_pane
                .clone()
                .unwrap()
        };
        kit_a.install(&mut app);
        let pane_a = open(&mut app, "a/inner");
        let a = app.model.active_kit_id();
        app.add_kit();
        kit_b.install(&mut app);
        let pane_b = open(&mut app, "b/inner");
        let b = app.model.active_kit_id();
        // A Flat row was clicked in kit B, then work moved to kit A.
        ctx.data_mut(|data| {
            data.insert_temp(
                browser_selection_owner_id().with("pane"),
                (b, pane_b.clone()),
            )
        });
        app.focus_kit(0);
        let alt_up = egui::Event::Key {
            key: egui::Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        };
        let input = egui::RawInput {
            events: vec![alt_up],
            ..Default::default()
        };
        let _ = crate::app::run_ui_test(&ctx, input, |_| app.handle_browser_selection_input(&ctx));
        assert_eq!(
            app.views[b].browser.folder_browsers[&pane_b].rel_path,
            PathBuf::from("b/inner"),
            "kit B untouched"
        );
        assert_eq!(
            app.views[a].browser.folder_browsers[&pane_a].rel_path,
            PathBuf::from("a"),
            "kit A went up"
        );
    }
    fn press_alt_up(app: &mut Baboon, ctx: &egui::Context) {
        let alt_up = egui::Event::Key {
            key: egui::Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        };
        let input = egui::RawInput {
            events: vec![alt_up],
            ..Default::default()
        };
        let _ = crate::app::run_ui_test(ctx, input, |_| app.handle_browser_selection_input(ctx));
    }

    fn open_folder_tab(app: &mut Baboon, ctx: &egui::Context, rel: &str) -> String {
        app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: PathBuf::from(rel),
                label: rel.into(),
                open_in_new_tab: true,
            },
            ctx.clone(),
        );
        app.model.kits[app.model.active].current_pane.clone().unwrap()
    }

    /// A pane last clicked in a kit that has since closed must not stop Alt+Up
    /// from working in the kit still open, and going up to the top of the tags
    /// folder names the tab "tags" rather than leaving it blank.
    #[test]
    fn alt_up_still_works_after_the_last_clicked_kit_closes_and_names_the_root_tags() {
        let kit_a = LooseKit::new("flat-up-closed-a", "halo3_mcc");
        std::fs::create_dir_all(kit_a.path("a/inner")).unwrap();
        let kit_b = LooseKit::new("flat-up-closed-b", "halo3_mcc");
        std::fs::create_dir_all(kit_b.path("b/inner")).unwrap();
        let mut app = app();
        let ctx = ctx();
        kit_a.install(&mut app);
        let pane_a = open_folder_tab(&mut app, &ctx, "a");
        let a = app.model.active_kit_id();
        app.add_kit();
        kit_b.install(&mut app);
        let pane_b = open_folder_tab(&mut app, &ctx, "b/inner");
        let b = app.model.active_kit_id();
        ctx.data_mut(|data| {
            data.insert_temp(browser_selection_owner_id().with("pane"), (b, pane_b.clone()));
        });
        app.remove_kit(b);
        let index_a = app.model.kit_index(a).unwrap();
        app.focus_kit(index_a);
        press_alt_up(&mut app, &ctx);
        let pane = &app.views[a].browser.folder_browsers[&pane_a];
        assert_eq!(pane.rel_path, PathBuf::new(), "kit A went up");
        assert_eq!(pane.label, "tags");
    }

    /// The last-clicked pane only takes Alt+Up while it is on screen: once
    /// another tab of the same group is brought to the front, that tab moves.
    #[test]
    fn alt_up_moves_the_tab_in_front_not_a_hidden_last_clicked_one() {
        let kit = LooseKit::new("flat-up-hidden-owner", "halo3_mcc");
        std::fs::create_dir_all(kit.path("a/first")).unwrap();
        std::fs::create_dir_all(kit.path("a/second")).unwrap();
        let mut app = app();
        let ctx = ctx();
        kit.install(&mut app);
        let id = app.model.active_kit_id();
        let first = open_folder_tab(&mut app, &ctx, "a/first");
        let second = open_folder_tab(&mut app, &ctx, "a/second");
        assert!(!app.views[id].shows_pane(&first), "the second tab covers the first");
        ctx.data_mut(|data| {
            data.insert_temp(browser_selection_owner_id().with("pane"), (id, first.clone()));
        });
        press_alt_up(&mut app, &ctx);
        let panes = &app.views[id].browser.folder_browsers;
        assert_eq!(panes[&first].rel_path, PathBuf::from("a/first"), "hidden tab untouched");
        assert_eq!(panes[&second].rel_path, PathBuf::from("a"), "front tab went up");
    }

    #[test]
    fn alt_up_reselects_and_reveals_the_departed_folder_with_keyboard_focus() {
        let kit = LooseKit::new("flat-up-selection", "halo3_mcc");
        for index in 0..30 {
            std::fs::create_dir_all(kit.path(&format!("folder{index:02}"))).unwrap();
        }
        std::fs::create_dir_all(kit.path("z_child/empty")).unwrap();
        let mut h = Harness::new(&kit);
        let id = h.app.model.active_kit_id();
        crate::app::shell::frame::pane_header::navigate_folder_browser(
            h.app.views[id]
                .browser
                .folder_browsers
                .get_mut(&h.pane)
                .unwrap(),
            PathBuf::from("z_child"),
            "z_child".into(),
        );
        h.frame(vec![]);
        let rows = h.rows();
        h.click(
            rows[&folder_pane_key(Path::new("z_child/empty"))],
            egui::Modifiers::NONE,
        );
        h.frame(vec![egui::Event::Key {
            key: egui::Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        let visible = h.rows();
        let selected = folder_pane_key(Path::new("z_child"));
        assert_eq!(h.selected().ordered_keys(), vec![selected.clone()]);
        assert!(
            h.app.views[id].browser.folder_browsers[&h.pane]
                .rel_path
                .as_os_str()
                .is_empty()
        );
        assert!(
            visible
                .get(&selected)
                .is_some_and(|position| (0.0..200.0).contains(&position.y)),
            "selected folder should be visible: {visible:?}"
        );
        let owner = h
            .ctx
            .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(browser_selection_owner_id()))
            .unwrap()
            .0;
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(owner));
        assert_eq!(h.app.views[id].browser.folder_browsers.len(), 1);
    }

    /// A Flat search lists matches from every folder beneath, this folder's
    /// own first and then each folder's in path order, with matched folders
    /// among them; Open Tag Folder opens a result's folder with it selected.
    #[test]
    fn a_flat_search_lists_every_folder_beneath_in_path_order() {
        let kit = LooseKit::new("flat-search-deep", "halo3_mcc");
        for rel in [
            "zz_here",
            "scenarios\\zz_three",
            "objects\\deep\\zz_two",
            "objects\\deep\\other",
            "objects\\zz_one",
        ] {
            kit.write_mcc(rel, "scenery", |_| {});
        }
        std::fs::create_dir_all(kit.root.join("objects").join("empty_deep")).unwrap();
        let mut h = Harness::new(&kit);
        let kit_id = h.app.model.active_kit_id();
        let key = |h: &Harness, name: &str| {
            h.source
                .full_entry_set()
                .iter()
                .find(|entry| entry.display_path.contains(name))
                .unwrap()
                .key
                .clone()
        };
        // The search runs on a worker, as the Tree view's does.
        let settle = |h: &mut Harness| {
            for _ in 0..400 {
                h.frame(Vec::new());
                if !h.app.views[kit_id].browser.folder_browsers[&h.pane].filter_cache.is_searching() {
                    h.frame(Vec::new());
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the search never answered");
        };
        let pane = h.app.views[kit_id].browser.folder_browsers.get_mut(&h.pane).unwrap();
        pane.filter = "zz".into();
        settle(&mut h);
        let rows = |h: &Harness| -> Vec<String> {
            h.app.views[kit_id].browser.folder_browsers[&h.pane]
                .selection
                .rows
                .iter()
                .map(|row| row.0.clone())
                .collect()
        };
        assert_eq!(
            rows(&h),
            [key(&h, "zz_here"), key(&h, "zz_one"), key(&h, "zz_two"), key(&h, "zz_three")]
        );

        // Folders found by name are listed in their own folder's place.
        let pane = h.app.views[kit_id].browser.folder_browsers.get_mut(&h.pane).unwrap();
        pane.filter = "deep".into();
        pane.search_scope.folders = true;
        settle(&mut h);
        let listed = rows(&h);
        assert_eq!(listed[0], folder_pane_key(Path::new("objects").join("deep").as_path()));
        assert!(listed.contains(&key(&h, "other")), "{listed:?}");

        // A folder found by its own keyword is listed too, though nothing
        // in it matches, and an empty folder is found by name.
        let mut keywords = std::collections::BTreeMap::new();
        keywords.insert(
            crate::core::tag_key::key_identity(&crate::core::tag_key::folder_entry_key(
                &kit.root,
                "scenarios",
            )),
            vec!["needs work".to_owned()],
        );
        h.keywords = Arc::new(keywords);
        let pane = h.app.views[kit_id].browser.folder_browsers.get_mut(&h.pane).unwrap();
        pane.filter = "deep".into();
        settle(&mut h);
        let listed = rows(&h);
        assert!(
            listed.contains(&folder_pane_key(Path::new("objects").join("empty_deep").as_path())),
            "{listed:?}"
        );
        let pane = h.app.views[kit_id].browser.folder_browsers.get_mut(&h.pane).unwrap();
        pane.filter.clear();
        pane.keyword_terms = vec!["needs work".to_owned()];
        pane.search_scope.folders = false;
        settle(&mut h);
        assert_eq!(rows(&h), [folder_pane_key(Path::new("scenarios"))]);

        let wanted = key(&h, "zz_two");
        let ctx = h.ctx.clone();
        h.app.handle_browser_action(BrowserAction::OpenTagFolder(wanted.clone()), ctx);
        let opened = h.app.views[kit_id]
            .browser
            .folder_browsers
            .values()
            .find(|pane| tag_path::relative_tag_path(&pane.rel_path).eq_ignore_ascii_case("objects\\deep"))
            .expect("a tab for the tag's folder");
        assert!(opened.selection.keys.contains(&wanted));
        assert_eq!(opened.selected_tag.as_ref(), Some(&wanted), "the keyboard actions act on it");
    }
    /// A Flat pane over a loose kit that is still being indexed asks for the
    /// scan only when none is running; asking every frame refocused the kit.
    #[test]
    fn a_flat_pane_does_not_ask_again_for_a_scan_already_running() {
        let kit = LooseKit::new("flat-scan-once", "halo3_mcc");
        let mut h = Harness::new(&kit);
        let mut source = kit.source();
        source.complete_scan = false;
        assert!(!h.asks_for_scan(&source, true));
        assert!(h.asks_for_scan(&source, false));
    }
}
