//! The content explorer: browsing a tag's references and referrers, with
//! history.

use super::*;

use crate::app::ui_kit::review_rows::{BoxedList, draw_links_box, draw_tag_band, padded_body};

/// The lists' shortest height: the window can't be dragged smaller than this.
const EXPLORER_MIN_BOX_HEIGHT: f32 = 160.0;
/// The tooltip line under a row's path.
const EXPLORE_HINT: &str = "Click to explore this tag's references";

/// The Content Explorer window, while it is open.
impl Dialog for ContentExplorer {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let mut act: Option<ExplorerAct> = None;
        let explorer_kit = self.kit;
        // The graph is one kit's; with that kit gone there is nothing to
        // show, and another kit's game or index would describe the wrong one.
        let Some(explorer_kit_index) = cx.model.resolve_kit(explorer_kit) else {
            return false;
        };
        let mut filter = self.filter.clone();
        let game = cx.model.kits[explorer_kit_index].source.as_ref().and_then(|source| source.source.game());
        {
            let explorer = &*self;
            WindowHeader::new("Content Explorer").icon(ButtonIcon::Find).close(&mut open).no_gap().show(ctx, |window| window
                .constrain_to(window_work_area(ctx))
                .id(egui::Id::unique("content_explorer"))
                .frame(egui::Frame::window(&ctx.global_style()))
                .resizable(true)
                .default_width(window_width(ctx, 720.0))
                .default_height(560.0),
                |ui| {
                    // The tag being explored, on the band the Move and Rename
                    // windows show their folder on.
                    draw_tag_band(ui, explorer.focus.group_tag, game, &explorer.focus.display_path);
                    ui.add_space(10.0);
                    padded_body(ui, |ui| {
                        ui.horizontal(|ui| {
                            if icon_text_button(ui, ButtonIcon::JumpBack, "Back", !explorer.back.is_empty()).clicked() {
                                act = Some(ExplorerAct::Back);
                            }
                            if icon_text_button(ui, ButtonIcon::JumpTo, "Forward", !explorer.forward.is_empty()).clicked() {
                                act = Some(ExplorerAct::Forward);
                            }
                            ui.separator();
                            if icon_text_button(ui, ButtonIcon::Open, "Open in Editor", true).clicked() {
                                act = Some(ExplorerAct::Open(explorer.focus.key.clone()));
                            }
                            if icon_text_button(ui, ButtonIcon::NavigationPane, "Reveal in Browser", true).clicked() {
                                act = Some(ExplorerAct::Reveal(explorer.focus.key.clone()));
                            }
                            ui.separator();
                            ui.add(
                                crate::app::ui_kit::singleline_text_edit(&mut filter)
                                    .hint_text(placeholder_text("filter"))
                                    .desired_width(140.0),
                            );
                        });
                        if explorer.index_unavailable {
                            let note = if cx.model.kits[explorer_kit_index]
                                .index_jobs
                                .building_references
                                || cx.model.kits[explorer_kit_index].scanning_entries
                            {
                                "Reference index is building — reopen this in a moment."
                            } else {
                                "Reference index unavailable — run Tools → Build Reference Index."
                            };
                            ui.add_space(6.0);
                            ui.label(RichText::new(note).color(subtle_dark()));
                        }
                        ui.add_space(12.0);
                        let query = filter.trim();
                        // The rows each list shows (their positions in the
                        // explorer's lists, and path and group to draw),
                        // built when the tag or filter changes rather than
                        // copied every frame.
                        // One slot holds the lists with what they were
                        // built for: keyed by revision and filter text, each
                        // tag and each filter typed left an entry behind.
                        let lists = {
                            let id = egui::Id::unique("ce_rows");
                            let cached = ui.data(|data| data.get_temp::<(u64, Arc<str>, Arc<[ExplorerRows; 2]>)>(id));
                            match cached {
                                Some((revision, built_for, lists))
                                    if revision == explorer.revision && *built_for == *query =>
                                {
                                    lists
                                }
                                _ => {
                                    let lists = Arc::new([explorer_rows(&explorer.parents, query), explorer_rows(&explorer.children, query)]);
                                    let built_for: Arc<str> = Arc::from(query);
                                    ui.data_mut(|data| data.insert_temp(id, (explorer.revision, built_for, lists.clone())));
                                    lists
                                }
                            }
                        };
                        let gap = 20.0;
                        let column = ((ui.available_width() - gap) / 2.0).floor();
                        // The lists fill what is left of the window, so
                        // dragging its edge makes them taller or shorter.
                        let box_height = (ui.available_height() - 20.0).floor().max(EXPLORER_MIN_BOX_HEIGHT);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (id, title, (positions, rows), entries, empty) in [
                                ("ce_parents", "Referenced By", &lists[0], &explorer.parents, "No tags reference this tag."),
                                ("ce_children", "References", &lists[1], &explorer.children, "This tag references no other tags."),
                            ] {
                                let total = entries.len();
                                ui.allocate_ui_with_layout(
                                    Vec2::new(column, box_height),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(column);
                                        let count = if rows.len() == total {
                                            format!("({total})")
                                        } else {
                                            format!("({} of {total})", rows.len())
                                        };
                                        let missing = if id == "ce_children" { explorer.missing_children.as_slice() } else { &[] };
                                        let mut notes = match (rows.len(), total) {
                                            (0, 0) if missing.is_empty() => vec![empty.to_owned()],
                                            (0, 0) => Vec::new(),
                                            (0, _) => vec!["None match the filter.".to_owned()],
                                            _ => Vec::new(),
                                        };
                                        if !missing.is_empty() {
                                            notes.push(missing_references_note(missing));
                                        }
                                        if let Some(row) = draw_links_box(
                                            ui,
                                            BoxedList { id, title: &format!("{title} {count}"), height: box_height },
                                            &notes,
                                            rows,
                                            EXPLORE_HINT,
                                            game,
                                        ) {
                                            act = Some(ExplorerAct::Navigate(entries[positions[row]].clone()));
                                        }
                                    },
                                );
                            }
                        });
                    });
                    ui.add_space(8.0);
                });
        }
        self.filter = filter;
        if let Some(act) = act {
            cx.send(ReferencesCommand::Explorer {
                kit: explorer_kit,
                act,
            });
        }
        open
    }
}

impl Baboon {
    /// Carry out what the Content Explorer over `kit` asked for. The graph
    /// belongs to one kit; go back to it before acting, and close the window
    /// if that kit has gone.
    pub(in crate::app) fn apply_explorer_act(&mut self, kit: KitId, act: ExplorerAct, ctx: &egui::Context) {
        if !self.focus_navigation_kit(kit) {
            self.dialogs.close::<ContentExplorer>();
            self.model.warning("That workspace has been closed");
            return;
        }
        match act {
            ExplorerAct::Navigate(entry) => self.content_explorer_navigate(entry),
            ExplorerAct::Back => self.content_explorer_back(),
            ExplorerAct::Forward => self.content_explorer_forward(),
            ExplorerAct::Open(key) => self.select_entry(key, &ctx.clone()),
            ExplorerAct::Reveal(key) => self.reveal_in_browser(&key),
        }
    }
}

/// The tags around a Content Explorer focus.
pub(in crate::app) struct ExplorerGraph {
    pub(in crate::app) parents: Vec<TagEntry>,
    pub(in crate::app) children: Vec<TagEntry>,
    pub(in crate::app) missing_children: Vec<String>,
    /// Neither the reverse index nor the focus's own references could be read.
    pub(in crate::app) unavailable: bool,
}

/// What the Content Explorer can ask for.
pub(in crate::app) enum ExplorerAct {
    Navigate(TagEntry),
    Back,
    Forward,
    Open(String),
    Reveal(String),
}

impl Baboon {
    /// Open the Content Explorer centered on `key`.
    pub(in crate::app) fn open_content_explorer(&mut self, key: &str) {
        let Some(focus) = self.model.entry_for_key(key).cloned() else {
            return;
        };
        let graph = self.model.explorer_graph(&focus, key);
        self.dialogs.open(ContentExplorer {
            kit: self.model.active_kit_id(),
            focus,
            parents: graph.parents,
            children: graph.children,
            filter: String::new(),
            index_unavailable: graph.unavailable,
            back: Vec::new(),
            forward: Vec::new(),
            revision: next_explorer_revision(),
            missing_children: graph.missing_children,
        });
    }

    /// Re-center the open Content Explorer on `entry`, recording history.
    pub(in crate::app) fn content_explorer_navigate(&mut self, entry: TagEntry) {
        let graph = self.model.explorer_graph(&entry, &entry.key);
        if let Some(explorer) = self.dialogs.get_mut::<ContentExplorer>() {
            explorer.back.push(explorer.focus.clone());
            explorer.forward.clear();
            explorer.focus = entry;
            explorer.parents = graph.parents;
            explorer.children = graph.children;
            explorer.revision = next_explorer_revision();
            explorer.missing_children = graph.missing_children;
            explorer.index_unavailable = graph.unavailable;
        }
    }

    pub(in crate::app) fn content_explorer_back(&mut self) {
        let Some(prev) = self
            .dialogs
            .get_mut::<ContentExplorer>()
            .and_then(|explorer| explorer.back.pop())
        else {
            return;
        };
        self.recenter_explorer(prev, true);
    }

    pub(in crate::app) fn content_explorer_forward(&mut self) {
        let Some(next) = self
            .dialogs
            .get_mut::<ContentExplorer>()
            .and_then(|explorer| explorer.forward.pop())
        else {
            return;
        };
        self.recenter_explorer(next, false);
    }

    /// Re-center without clearing history; pushes the current focus onto the
    /// opposite stack (used by back/forward).
    pub(in crate::app) fn recenter_explorer(&mut self, entry: TagEntry, going_back: bool) {
        let graph = self.model.explorer_graph(&entry, &entry.key);
        if let Some(explorer) = self.dialogs.get_mut::<ContentExplorer>() {
            let current = std::mem::replace(&mut explorer.focus, entry);
            if going_back {
                explorer.forward.push(current);
            } else {
                explorer.back.push(current);
            }
            explorer.parents = graph.parents;
            explorer.children = graph.children;
            explorer.revision = next_explorer_revision();
            explorer.missing_children = graph.missing_children;
            explorer.index_unavailable = graph.unavailable;
        }
    }

    pub(in crate::app) fn show_references_for(&mut self, key: &str) {
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            return;
        };
        // Fresh query — drop any expander state from a previous references popup.
        let title = format!("References to {}", entry.display_path);
        // The referenced tag's dependency path, so a clicked row can jump to the
        // exact field that points here.
        let ref_target =
            Some((entry.group_tag, dependency_entry_reference_path(&entry, self.model.names())));
        match self.model.references_to_entry(&entry) {
            Some(entries) => {
                let note = entries
                    .is_empty()
                    .then(|| "No other tags reference this tag.".to_owned());
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                    kit: self.model.active_kit_id(),
                    title,
                    entries,
                    annotations: Vec::new(),
                    note,
                    ref_target,
                }));
            }
            None => {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults::note_only(
                    self.model.active_kit_id(),
                    title,
                    self.model.reference_index_unavailable_note(),
                )));
            }
        }
    }
}

impl Model {
    /// What the Content Explorer shows around `entry` (whose key is `key`):
    /// the tags referencing it, the tags it references and the references it
    /// names that no tag answers.
    pub(in crate::app) fn explorer_graph(&self, entry: &TagEntry, key: &str) -> ExplorerGraph {
        let (parents, parents_unavailable) = match self.references_to_entry(entry) {
            Some(parents) => (parents, false),
            None => (Vec::new(), true),
        };
        let (children, missing_children, children_unavailable) = self.children_of_entry(key);
        ExplorerGraph {
            parents,
            children,
            missing_children,
            unavailable: parents_unavailable && children_unavailable,
        }
    }

    pub(in crate::app) fn references_to_entry(&self, entry: &TagEntry) -> Option<Vec<TagEntry>> {
        let source = self.source()?;
        let index = source.reverse_dependencies.as_ref()?;
        let rel = dependency_entry_reference_path(entry, self.names());
        let referrer_keys = index
            .dependents_for(entry.group_tag, &rel)
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let mut out: Vec<TagEntry> = source
            .full_entry_set()
            .iter()
            .filter(|entry| referrer_keys.contains(entry.key.as_str()))
            .cloned()
            .collect();
        out.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
        Some(out)
    }

    /// All tags that nothing references (orphans / roots). `None` when no index
    /// is available.
    pub(in crate::app) fn unreferenced_entries(&self) -> Option<Vec<TagEntry>> {
        let source = self.source()?;
        let index = source.reverse_dependencies.as_ref()?;
        let mut out: Vec<TagEntry> = source
            .full_entry_set()
            .iter()
            .filter(|entry| {
                index.dependents_for(entry.group_tag, &dependency_entry_reference_path(entry, self.names())).is_empty()
            })
            .cloned()
            .collect();
        out.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
        Some(out)
    }

    /// Resolve the dependencies a tag declares (children) into browseable
    /// entries, via a one-shot dependency-key → entry lookup over all entries.
    /// The tags `key` references, the references that name no tag in the
    /// source (as paths), and whether no reference index was available.
    pub(in crate::app) fn children_of_entry(&self, key: &str) -> (Vec<TagEntry>, Vec<String>, bool) {
        let Some(source) = self.source() else {
            return (Vec::new(), Vec::new(), true);
        };
        let Some(index) = source.reverse_dependencies.as_ref() else {
            return (Vec::new(), Vec::new(), true);
        };
        let deps = index.dependencies_of(key);
        // Only the tags of the groups `key` references can answer it, and
        // the first entry of each wanted key wins, as a map of every entry
        // by key gave; building that map for the whole kit was most of a
        // query's cost (25 ms on H3EK's 57,418 tags for 19 references).
        let mut wanted: HashMap<String, Option<&TagEntry>> = deps
            .iter()
            .map(|dep| (crate::core::source::dependency_key(dep.group_tag, &dep.rel_path), None))
            .collect();
        let groups: HashSet<u32> = deps.iter().map(|dep| dep.group_tag).collect();
        for entry in source.full_entry_set() {
            if !groups.contains(&entry.group_tag) {
                continue;
            }
            let rel = dependency_entry_reference_path(entry, self.names());
            if let Some(slot @ None) = wanted.get_mut(&crate::core::source::dependency_key(entry.group_tag, &rel)) {
                *slot = Some(entry);
            }
        }
        let mut children: Vec<TagEntry> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        for dep in deps {
            match wanted.get(&crate::core::source::dependency_key(dep.group_tag, &dep.rel_path)).copied().flatten() {
                Some(entry) => children.push(entry.clone()),
                None => missing.push(format_reference_path(
                    self.names(),
                    dep.group_tag,
                    &dep.rel_path,
                )),
            }
        }
        children.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
        children.dedup_by(|a, b| a.key == b.key);
        missing.sort_by_cached_key(|path| crate::core::source::natural_key(path));
        missing.dedup();
        (children, missing, false)
    }
}

/// The note under References naming the references that resolve to no tag,
/// the first few by path.
fn missing_references_note(missing: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut note = format!(
        "{} missing: {}",
        missing.len(),
        missing.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(", ")
    );
    if missing.len() > SHOWN {
        note.push_str(", …");
    }
    note
}

/// One Content Explorer list as drawn: each shown row's position in the
/// explorer's list, and its path and group.
type ExplorerRows = (Vec<usize>, Vec<(String, u32)>);

fn explorer_rows(entries: &[TagEntry], query: &str) -> ExplorerRows {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| contains_ignore_ascii_case(&entry.display_path, query))
        .map(|(position, entry)| (position, (entry.display_path.clone(), entry.group_tag)))
        .unzip()
}

/// Reference-graph navigator centered on one tag: who references it (parents)
/// and what it references (children). Navigating to a parent/child re-centers
/// and records back/forward history.
pub(in crate::app) struct ContentExplorer {
    /// The kit whose reference graph this is.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) focus: TagEntry,
    pub(in crate::app) parents: Vec<TagEntry>,
    pub(in crate::app) children: Vec<TagEntry>,
    /// Substring filter applied to both the parents and children lists.
    pub(in crate::app) filter: String,
    /// True when no reverse-dependency index was available to build the view.
    pub(in crate::app) index_unavailable: bool,
    pub(in crate::app) back: Vec<TagEntry>,
    pub(in crate::app) forward: Vec<TagEntry>,
    /// Changes whenever `parents` and `children` are rebuilt, so the rows
    /// drawn from them are cached by what they hold, not by their lengths:
    /// coming Back to a tag whose referrers changed but kept their count
    /// drew the old rows, and a click opened the new list's tag.
    pub(in crate::app) revision: u64,
    /// The references of `focus` that name no tag in the source, as paths:
    /// listed beside the References, where a user looks for broken links,
    /// rather than dropped from it.
    pub(in crate::app) missing_children: Vec<String>,
}

/// A revision no other Content Explorer list has had.
pub(in crate::app) fn next_explorer_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, app};

    /// Every recenter rebuilds the lists, so each gets a revision of its own:
    /// the drawn rows are cached by it, and Back to a tag whose lists changed
    /// but kept their lengths must not find the old rows.
    #[test]
    fn every_recenter_gives_the_lists_a_new_revision() {
        let fixture = LooseKit::new("explorer-revision", "halo3_mcc");
        fixture.write_mcc("a", "model", |_| {});
        fixture.write_mcc("b", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let a = fixture.key("a.model");
        let b = app.model.entry_for_key(&fixture.key("b.model")).unwrap().clone();
        app.open_content_explorer(&a);
        let revision = |app: &Baboon| app.dialogs.get::<ContentExplorer>().expect("open").revision;
        let opened = revision(&app);
        app.content_explorer_navigate(b);
        let navigated = revision(&app);
        app.content_explorer_back();
        let back = revision(&app);
        assert_ne!(opened, navigated);
        assert_ne!(opened, back, "back on the same tag still rebuilt its lists");
        assert_ne!(navigated, back);
    }

    /// A reference to a tag the source does not have is reported as missing,
    /// not dropped: a reference browser is where broken links are looked for.
    #[test]
    fn a_reference_to_a_missing_tag_is_listed_as_missing() {
        use crate::core::source::{DependencyRef, ReverseDependencyIndex};
        let fixture = LooseKit::new("explorer-missing", "halo3_mcc");
        fixture.write_mcc("a", "model", |_| {});
        let key = fixture.key("a.model");
        let mut index = ReverseDependencyIndex::default();
        index.set_tag_dependencies(
            key.clone(),
            vec![DependencyRef { group_tag: u32::from_be_bytes(*b"mode"), rel_path: "objects\\gone".to_owned() }],
        );
        let mut source = fixture.source();
        source.reverse_dependencies = Some(std::sync::Arc::new(index));
        let mut app = app();
        app.install_loaded_source(source);
        let (children, missing, unavailable) = app.model.children_of_entry(&key);
        assert!(!unavailable);
        assert!(children.is_empty());
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].starts_with("objects\\gone"), "{missing:?}");
    }
    /// A reference finds its tag by group and path in any letter case, and
    /// never a tag of another group at the same path; the one that names no
    /// tag is still listed as missing beside it.
    #[test]
    fn children_resolve_by_group_and_path_only() {
        use crate::core::source::{DependencyRef, ReverseDependencyIndex};
        let fixture = LooseKit::new("explorer-children", "halo3_mcc");
        fixture.write_mcc("a", "model", |_| {});
        fixture.write_mcc("b", "model", |_| {});
        fixture.write_mcc("b", "bitmap", |_| {});
        let key = fixture.key("a.model");
        let mut index = ReverseDependencyIndex::default();
        index.set_tag_dependencies(
            key.clone(),
            vec![
                // A `.model` is the `hlmt` group (`mode` is a render model).
                DependencyRef { group_tag: u32::from_be_bytes(*b"hlmt"), rel_path: "B".to_owned() },
                DependencyRef { group_tag: u32::from_be_bytes(*b"jmad"), rel_path: "b".to_owned() },
            ],
        );
        let mut source = fixture.source();
        source.reverse_dependencies = Some(std::sync::Arc::new(index));
        let mut app = app();
        app.install_loaded_source(source);
        let (children, missing, _) = app.model.children_of_entry(&key);
        assert_eq!(children.iter().map(|entry| entry.key.clone()).collect::<Vec<_>>(), [fixture.key("b.model")]);
        assert_eq!(missing.len(), 1, "the animation reference names no tag: {missing:?}");
    }
}
