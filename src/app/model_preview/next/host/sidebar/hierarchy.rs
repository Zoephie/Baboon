//! C3 Hierarchy (P1-D): Sapien's Hierarchy view (`CHierarchyMainFrame`: a
//! tree of scenario subjects over an instance list, every census report's
//! §3) as a sidebar card.
//!
//! - **The tree** is the game's own (`editor::catalog`, plan §1.6), each node
//!   with its element count; a folder counts what is under it. A node's
//!   checkbox shows or hides it: a hidden node's placements leave the view
//!   ([`retain_shown`]; a lead line in the panel's walk) and its markers the
//!   overlays ([`hides`], for P2), a hidden folder hiding all under it.
//!   Picking a node lists its elements; a node that switches Sapien's tool
//!   (`aiob`, `deco`, `pvs!`, `rul!`, …) opens the card that holds it.
//! - **The instance list** is virtualized (only the rows in view are laid
//!   out: a Halo 3 level's scenery runs to thousands). A placement row's name
//!   is its object name, an element's its `name` field, else the label the
//!   game's editor gives the element. Placements come from the loaded level
//!   (resource tags and child scenarios merged, as Sapien loads them), every
//!   other block from the document; before the level loads, placements come
//!   from the document too.
//! - **Selection, both ways.** A click selects the row's subject in the
//!   viewport through the editor's selection (`editor::selection`, Sapien's
//!   modifiers: Shift adds, Cmd on macOS / Ctrl elsewhere toggles); when the
//!   viewport's selection moves to another subject, the card opens its node
//!   and scrolls to its row. A double-click, or Go To, puts the camera 2.5
//!   world units back from the selection (CE's Go To Selection; the button
//!   is hidden in every later Sapien, live here).
//! - **Find** (Edit > Find, Ctrl+F, Halo 4's Find window) filters the
//!   node's rows by name or index. **Folders** shows the placements under
//!   their `editor folders` (Halo 2 on), read-only; Halo CE's filter folders
//!   live in Sapien's preferences, not the tag, so CE has none.
//! - "Instances Selected: N" closes the card, as Sapien's palette status.
//!
//! New Instance, Delete and the folder actions are edits (P3-E).

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario::{EditorFolder, PlacementSource};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::game::GameId;
use blam_tags::{TagBlock, TagField, TagFieldData, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, REGISTRY, ToolbarMenu};
use crate::app::model_preview::next::camera::free::STAND_OFF_DISTANCE;
use crate::app::model_preview::next::editor::catalog::{self, CatalogRow, ElementPath, NodeKind};
use crate::app::model_preview::next::editor::selection::{ClickModifier, EditorTabState, Selection};
use crate::app::model_preview::next::editor::subjects::{SubjectRef, SubjectSource};
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::ui_kit::{CheckboxUi as _, ThemedCheckbox};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, shortcut_menu_button};
use crate::app::ui_kit::style::text_dark;

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: CardId::HIERARCHY,
    title: "Hierarchy",
    icon: ButtonIcon::Group,
    games: GameSet::ALL,
    default_open: true,
    // The tree and the document's blocks need no level; placements and Go
    // To use it once it is there.
    needs_level: false,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
};

/// The tallest the tree grows before it scrolls.
const TREE_HEIGHT: f32 = 240.0;
/// The tallest the instance list grows before it scrolls.
const LIST_HEIGHT: f32 = 260.0;
/// A tree level's indent.
const INDENT: f32 = 14.0;

#[cfg(test)]
thread_local! {
    /// Instance rows laid out this thread, for the virtualization test.
    static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One instance row.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// What selecting it selects; `None` for a block the engine's subject
    /// table does not read (squads, zones, hints, palettes): listed, not
    /// selectable.
    pub subject: Option<SubjectRef>,
    /// Where it sits in the document; `None` for a merged placement.
    pub position: Option<ElementPath>,
    /// Its object name or `name` field, if it has one.
    pub name: Option<String>,
    /// Its editor folder's path (`outer/inner`), placements only.
    pub folder: Option<String>,
    /// The tag a merged placement lives in.
    pub lives_in: Option<String>,
}

impl Entry {
    /// The row's index text: its own index, a nested element's parents'
    /// before it (`3/1`).
    pub fn index_text(&self) -> String {
        match self.position {
            Some(position) => {
                let mut text = String::new();
                for (i, index) in position.as_slice().iter().enumerate() {
                    if i > 0 {
                        text.push('/');
                    }
                    let _ = write!(text, "{index}");
                }
                text
            }
            None => self.subject.and_then(|subject| subject.index()).map(|i| i.to_string()).unwrap_or_default(),
        }
    }

    /// Whether the row matches the Find text (lower case): its name, its
    /// index, or the tag it lives in.
    fn matches(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.name.as_ref().is_some_and(|name| name.to_ascii_lowercase().contains(needle))
            || self.index_text() == needle
            || self.lives_in.as_ref().is_some_and(|tag| tag.to_ascii_lowercase().contains(needle))
    }
}

/// What the card lists: every node's count, and the current node's rows.
#[derive(Debug, Default)]
pub struct Listing {
    pub counts: HashMap<&'static str, usize>,
    pub node: Option<&'static str>,
    pub entries: Vec<Entry>,
}

impl Listing {
    /// A node's count.
    pub fn count(&self, key: &str) -> usize {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

/// When the listing was built: the document's revision (and address, for a
/// caller with no edit context), the level, the game and the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ListingKey {
    document: (u64, u64),
    tag: usize,
    level: Option<u64>,
    game: GameId,
    node: Option<&'static str>,
}

/// One line of the instance list: a folder heading or an entry.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Folder(String),
    Entry(usize),
}

/// The card's per-tab state.
#[derive(Clone, Default)]
pub struct HierarchyState {
    /// The node whose elements are listed (Sapien's current node).
    pub node: Option<&'static str>,
    /// Nodes opened in the tree.
    pub expanded: BTreeSet<&'static str>,
    /// The tree has had its first nodes opened.
    opened: bool,
    /// Nodes hidden from the view (and everything under them).
    pub hidden: BTreeSet<&'static str>,
    /// The Find text.
    pub search: String,
    /// Focus the Find field next pass (Edit > Find, a reveal).
    pub focus_search: bool,
    /// List placements under their editor folders.
    pub folders: bool,
    /// The selection's anchor the card last followed.
    last_anchor: Option<SubjectRef>,
    /// Scroll the list to this subject's row next pass.
    scroll_to: Option<SubjectRef>,
    listing: Option<(ListingKey, Arc<Listing>)>,
    lines: Option<(usize, String, bool, Arc<Vec<Line>>)>,
}

impl HierarchyState {
    /// Whether `key`, or a node above it, is hidden in `game`'s tree.
    pub fn is_hidden(&self, game: GameId, key: &str) -> bool {
        self.hidden.iter().any(|hidden| catalog::is_under(game, key, hidden))
    }

    /// The placement types the hidden nodes take out of the view.
    pub fn hidden_types(&self, game: GameId) -> Vec<ObjectType> {
        catalog::hidden_object_types(game, &self.hidden.iter().copied())
    }

    /// Show or hide a node.
    pub fn set_hidden(&mut self, key: &'static str, hidden: bool) {
        if hidden {
            self.hidden.insert(key);
        } else {
            self.hidden.remove(key);
        }
    }

    /// Open `key` and every node above it, so its row shows.
    fn reveal_node(&mut self, game: GameId, key: &'static str) {
        let mut at = catalog::row(game, key).and_then(|row| row.parent);
        while let Some(parent) = at {
            self.expanded.insert(parent);
            at = catalog::row(game, parent).and_then(|row| row.parent);
        }
    }

    /// Follow the viewport's selection: when its anchor moved to another
    /// subject, open that subject's node and scroll to its row. Whether it
    /// moved.
    pub fn follow(&mut self, game: GameId, selection: &Selection) -> bool {
        let anchor = selection.anchor();
        if anchor == self.last_anchor {
            return false;
        }
        self.last_anchor = anchor;
        let Some(subject) = anchor else { return false };
        let Some(row) = catalog::row_of_subject(game, &subject) else { return false };
        self.node = Some(row.key);
        self.reveal_node(game, row.key);
        self.scroll_to = Some(subject);
        true
    }
}

/// Whether the tab's hierarchy hides `subject` (its node or one above it):
/// for the overlays, which draw markers the tree lists.
pub fn hides(ctx: &egui::Context, tab_key: &str, game: GameId, subject: &SubjectRef) -> bool {
    let Some(row) = catalog::row_of_subject(game, subject) else { return false };
    crate::app::model_preview::next::host::state::with_tab_state::<HierarchyState, _>(ctx, tab_key, |state| state.is_hidden(game, row.key))
}

/// The placement types the tab's hierarchy hides.
pub fn hidden_types(ctx: &egui::Context, tab_key: &str, game: GameId) -> Vec<ObjectType> {
    crate::app::model_preview::next::host::state::with_tab_state::<HierarchyState, _>(ctx, tab_key, |state| state.hidden_types(game))
}

/// Take the instances of hidden placement types out of a visible set:
/// `subject_of` names an instance's subject (P1-C's
/// `PlacementIndex::subject_of_instance`). Structure and anything that is no
/// placement stay.
pub fn retain_shown(visible: &mut VisibleSet, hidden: &[ObjectType], mut subject_of: impl FnMut(u32) -> Option<SubjectRef>) {
    if hidden.is_empty() {
        return;
    }
    visible.instances.retain(|&(instance, _)| match subject_of(instance) {
        Some(SubjectRef::Placement { kind, .. }) => !hidden.contains(&kind),
        _ => true,
    });
}

/// Build what the card lists for `node` of `game`: counts for every node,
/// rows for `node`. Placement nodes read `level`'s placements when there is
/// a level, the document's blocks when not; every other node reads the
/// document `root`.
pub fn build_listing(root: TagStruct<'_>, game: GameId, level: Option<&Level>, node: Option<&'static str>) -> Listing {
    let rows: Vec<&'static CatalogRow> = catalog::rows(game).collect();
    let mut counts = HashMap::with_capacity(rows.len());
    for row in &rows {
        let count = match (row.kind, level) {
            (NodeKind::Folder, _) => 0,
            (NodeKind::Objects(kind), Some(level)) => level.scenario.placements.iter().filter(|p| p.kind == kind).count(),
            _ => row.block.and_then(|path| catalog::count(root, path)).unwrap_or(0),
        };
        counts.insert(row.key, count);
    }
    // A folder counts its children; a child row always comes after its
    // parent, so walking backwards sums inner folders first.
    for row in rows.iter().rev() {
        if row.kind == NodeKind::Folder {
            let sum = catalog::children(game, row.key).map(|child| counts.get(child.key).copied().unwrap_or(0)).sum();
            counts.insert(row.key, sum);
        }
    }
    let entries = node
        .and_then(|key| catalog::row(game, key))
        .map(|row| match (row.kind, level) {
            (NodeKind::Objects(kind), Some(level)) => placement_entries(level, kind),
            _ => document_entries(root, game, row),
        })
        .unwrap_or_default();
    Listing { counts, node, entries }
}

/// The level's placements of `kind`, merged ones included.
fn placement_entries(level: &Level, kind: ObjectType) -> Vec<Entry> {
    let model = &level.scenario;
    model
        .placements
        .iter()
        .filter(|p| p.kind == kind)
        .map(|p| Entry {
            subject: Some(SubjectRef::of_placement(p)),
            position: (p.source == PlacementSource::Scenario).then(|| ElementPath::top(p.block_index)),
            name: p.name.and_then(|i| model.object_names.get(usize::from(i))).map(|n| n.name.clone()).filter(|n| !n.is_empty()),
            folder: p.editor_folder.map(|i| folder_path(&model.editor_folders, i)),
            lives_in: match p.source {
                PlacementSource::Merged(i) => model.merges.sources.get(usize::from(i)).map(|source| source.path.clone()),
                PlacementSource::Scenario => None,
            },
        })
        .collect()
}

/// An editor folder's path, outermost first.
fn folder_path(folders: &[EditorFolder], index: u16) -> String {
    let mut names = Vec::new();
    let mut at = Some(index);
    // The bound stops a folder that is its own ancestor.
    for _ in 0..folders.len() {
        let Some(folder) = at.and_then(|i| folders.get(usize::from(i))) else { break };
        names.push(folder.name.as_str());
        at = folder.parent;
    }
    names.reverse();
    names.join("/")
}

/// The document's elements of `row`'s block.
fn document_entries(root: TagStruct<'_>, game: GameId, row: &CatalogRow) -> Vec<Entry> {
    let Some(path) = row.block else { return Vec::new() };
    let names = root.field("object names").and_then(|field| field.as_block());
    let mut entries = Vec::new();
    catalog::for_each_element(root, path, |position, element| {
        let name = match row.kind {
            NodeKind::Objects(_) => object_name(names, element),
            _ => element.field("name").and_then(field_text),
        };
        let subject = catalog::subject_of(game, row, &position);
        entries.push(Entry { subject, position: Some(position), name, folder: None, lives_in: None });
    });
    entries
}

/// A text field's text: a string, a long string or a string id; `None`
/// when empty or not text.
fn field_text(field: TagField<'_>) -> Option<String> {
    match field.value()? {
        TagFieldData::String(text) | TagFieldData::LongString(text) => Some(text),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => Some(id.string),
        _ => None,
    }
    .filter(|text| !text.is_empty())
}

/// A document placement's object name: its `name` index into `object names`.
fn object_name(names: Option<TagBlock<'_>>, element: TagStruct<'_>) -> Option<String> {
    let value = element.field("name")?.value()?;
    // A block index (older layouts: a short integer); -1 is NONE.
    let index = value.block_index().or(match value {
        TagFieldData::ShortInteger(v) => Some(i64::from(v)),
        _ => None,
    })?;
    let index = usize::try_from(index).ok()?;
    names?.element(index)?.field("name").and_then(field_text)
}

/// The world point Go To stands back from: a placement's position from the
/// level, an element's `position` field from the document.
pub fn subject_point(root: TagStruct<'_>, game: GameId, level: Option<&Level>, subject: &SubjectRef) -> Option<[f32; 3]> {
    if let SubjectRef::Placement { kind, block_index, source } = *subject
        && let Some(level) = level
    {
        let placement = level
            .scenario
            .placements
            .iter()
            .find(|p| p.kind == kind && p.block_index == block_index && SubjectSource::from(p.source) == source)?;
        return Some([placement.position.x, placement.position.y, placement.position.z]);
    }
    let (block_path, index) = catalog::locate(root, game, subject)?;
    let element = root.field_path(&block_path)?.as_block()?.element(index)?;
    // Placements keep it under `object data` from Halo 2 on.
    let field = element.field("position").or_else(|| element.field_path("object data/position"))?;
    match field.value()? {
        TagFieldData::RealPoint3d(p) => Some([p.x, p.y, p.z]),
        _ => None,
    }
}

/// The click modifier for a row click: Shift adds, Cmd (macOS) / Ctrl
/// toggles (Halo 3 on, `sapien_selection_click_mcc` 0x1400E5EE0).
fn row_modifier(modifiers: egui::Modifiers) -> ClickModifier {
    ClickModifier::from_keys(modifiers.shift, modifiers.command, false)
}

fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let selected = cx.tab_state::<EditorTabState, _>(|state| !state.selection.is_empty());
    let can = selected && cx.loaded.is_some();
    if icon_button(ui, ButtonIcon::JumpTo, "Go To Selection (F): the camera 2.5 units back from the selection", can, text_dark()).clicked() {
        go_to_selection(cx);
    }
    let mut folders = cx.tab_state::<HierarchyState, _>(|state| state.folders);
    if ui.baboon_checkbox(&mut folders, "Folders").changed() {
        cx.tab_state::<HierarchyState, _>(|state| state.folders = folders);
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::Edit {
        return;
    }
    if shortcut_menu_button(ui, "Find", Some(ButtonIcon::Find), egui::Modifiers::COMMAND, egui::Key::F, true).clicked() {
        cx.tab_state::<HierarchyState, _>(|state| state.focus_search = true);
        cx.reveal(CardId::HIERARCHY);
        close_menu(ui);
    }
}

/// Put the camera back from the selection's anchor.
fn go_to_selection(cx: &mut CardCx<'_, '_>) {
    let Some(game) = cx.game else { return };
    let Some(loaded) = cx.loaded.clone() else { return };
    let Some(anchor) = cx.tab_state::<EditorTabState, _>(|state| state.selection.anchor()) else { return };
    match subject_point(cx.tag.root(), game, Some(&loaded.level), &anchor) {
        Some(point) => {
            let mut camera = match cx.view.camera {
                Some((id, camera)) if id == loaded.id => camera,
                _ => loaded.start_camera(),
            };
            camera.stand_off(point, STAND_OFF_DISTANCE);
            cx.view.camera = Some((loaded.id, camera));
        }
        None => cx.log(LogLevel::Warning, format!("Go To: {} has no position to go to", anchor.label())),
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(game) = cx.game else {
        ui.label(egui::RichText::new("The tag's game is not known.").weak());
        return;
    };
    let selection = cx.tab_state::<EditorTabState, _>(|state| state.selection.clone());
    let level_id = cx.loaded.as_ref().map(|loaded| loaded.id);
    let key_base = ListingKey {
        document: cx.edit.as_ref().map_or((0, 0), |edit| edit.document_revision),
        tag: std::ptr::from_ref(cx.tag) as usize,
        level: level_id,
        game,
        node: None,
    };
    let revealed = cx.revealed;
    let mut state = cx.tab_state::<HierarchyState, _>(|state| {
        if !state.opened {
            state.opened = true;
            if let Some(root) = catalog::root(game) {
                state.expanded.insert(root.key);
                state.expanded.insert("obj ");
            }
        }
        state.follow(game, &selection);
        if revealed {
            state.focus_search = true;
        }
        std::mem::take(state)
    });
    let key = ListingKey { node: state.node, ..key_base };
    let listing = match &state.listing {
        Some((held, listing)) if *held == key => Arc::clone(listing),
        _ => {
            let level = cx.loaded.as_ref().map(|loaded| &loaded.level);
            let listing = Arc::new(build_listing(cx.tag.root(), game, level, state.node));
            state.listing = Some((key, Arc::clone(&listing)));
            state.lines = None;
            listing
        }
    };

    // Find.
    let search = ui.add(egui::TextEdit::singleline(&mut state.search).hint_text("Find (Ctrl+F)").desired_width(f32::INFINITY));
    if std::mem::take(&mut state.focus_search) {
        search.request_focus();
    }

    // The tree.
    let mut picked_node = None;
    egui::ScrollArea::vertical().id_salt("scenario-hierarchy-tree").max_height(TREE_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
        if let Some(root) = catalog::root(game) {
            draw_node(ui, game, root, 0, &listing, &mut state, &mut picked_node);
        }
    });
    if let Some(row) = picked_node {
        state.node = Some(row.key);
        state.scroll_to = None;
        if let NodeKind::Tool(card) = row.kind {
            let id = card.card();
            if REGISTRY.iter().any(|registered| registered.id == id) {
                cx.reveal(id);
            } else {
                cx.log(LogLevel::Info, format!("{}: Sapien's tool for this node opens in the {} card, which is not built yet", row.label, card.title()));
            }
        }
    }

    ui.separator();
    draw_instances(ui, cx, game, &listing, &mut state, &selection);
    ui.label(egui::RichText::new(format!("Instances Selected: {}", selection.len())).weak());
    cx.tab_state::<HierarchyState, _>(|held| *held = state);
}

/// One tree node and, if open, its children.
fn draw_node(
    ui: &mut egui::Ui,
    game: GameId,
    row: &'static CatalogRow,
    depth: usize,
    listing: &Listing,
    state: &mut HierarchyState,
    picked: &mut Option<&'static CatalogRow>,
) {
    let children: Vec<&'static CatalogRow> = catalog::children(game, row.key).collect();
    let open = state.expanded.contains(row.key);
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * INDENT);
        if children.is_empty() {
            ui.add_space(ui.spacing().interact_size.y);
        } else {
            let arrow = if open { "⏷" } else { "⏵" };
            let button = egui::Button::new(arrow).frame(false).min_size(egui::vec2(ui.spacing().interact_size.y, 0.0));
            if ui.add(button).on_hover_text(if open { "Collapse" } else { "Expand" }).clicked() {
                if open {
                    state.expanded.remove(row.key);
                } else {
                    state.expanded.insert(row.key);
                }
            }
        }
        let mut shown = !state.hidden.contains(row.key);
        let hidden_above = !shown || state.is_hidden(game, row.key);
        if ui
            .add_enabled(!hidden_above || !shown, ThemedCheckbox::without_text(&mut shown))
            .on_hover_text("Show this node's elements in the view")
            .changed()
        {
            state.set_hidden(row.key, !shown);
        }
        let text = match row.kind {
            NodeKind::Folder | NodeKind::Objects(_) | NodeKind::Elements => format!("{} ({})", row.label, listing.count(row.key)),
            NodeKind::Tool(card) if row.block.is_some() => format!("{} ({}) ▸ {}", row.label, listing.count(row.key), card.title()),
            NodeKind::Tool(card) => format!("{} ▸ {}", row.label, card.title()),
        };
        let mut label = egui::RichText::new(text);
        if hidden_above {
            label = label.weak();
        }
        if ui.selectable_label(state.node == Some(row.key), label).clicked() {
            *picked = Some(row);
        }
    });
    if open {
        for child in children {
            draw_node(ui, game, child, depth + 1, listing, state, picked);
        }
    }
}

/// The lines the list shows: the entries matching Find, under folder
/// headings when the folders view is on.
fn list_lines(entries: &[Entry], search: &str, folders: bool) -> Vec<Line> {
    let needle = search.trim().to_ascii_lowercase();
    let matching = entries.iter().enumerate().filter(|(_, entry)| entry.matches(&needle));
    if !folders {
        return matching.map(|(i, _)| Line::Entry(i)).collect();
    }
    let mut grouped: Vec<(&str, usize)> = matching.map(|(i, entry)| (entry.folder.as_deref().unwrap_or(""), i)).collect();
    grouped.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
    let mut lines = Vec::with_capacity(grouped.len() + 8);
    let mut current: Option<&str> = None;
    for (folder, i) in grouped {
        if current != Some(folder) {
            current = Some(folder);
            lines.push(Line::Folder(if folder.is_empty() { "(no folder)".to_owned() } else { folder.to_owned() }));
        }
        lines.push(Line::Entry(i));
    }
    lines
}

/// The current node's rows, virtualized.
fn draw_instances(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, game: GameId, listing: &Arc<Listing>, state: &mut HierarchyState, selection: &Selection) {
    let Some(row) = listing.node.and_then(|key| catalog::row(game, key)) else {
        ui.label(egui::RichText::new("Pick a node to list its elements.").weak());
        return;
    };
    if row.block.is_none() {
        let text = match row.kind {
            NodeKind::Tool(card) => format!("{} works in the {} card.", row.label, card.title()),
            _ => format!("{}: {} under it.", row.label, listing.count(row.key)),
        };
        ui.label(egui::RichText::new(text).weak());
        return;
    }
    let listing_id = Arc::as_ptr(listing) as usize;
    let lines = match &state.lines {
        Some((id, search, folders, lines)) if *id == listing_id && *search == state.search && *folders == state.folders => Arc::clone(lines),
        _ => {
            let lines = Arc::new(list_lines(&listing.entries, &state.search, state.folders));
            state.lines = Some((listing_id, state.search.clone(), state.folders, Arc::clone(&lines)));
            lines
        }
    };
    ui.label(egui::RichText::new(format!("{}: {} of {}", row.label, lines.iter().filter(|line| matches!(line, Line::Entry(_))).count(), listing.entries.len())).strong());
    if lines.is_empty() {
        ui.label(egui::RichText::new(if listing.entries.is_empty() { "No elements." } else { "Nothing matches." }).weak());
        return;
    }
    // Labels for unnamed rows, from the game's editor rules: built once per
    // pass, used for the rows in view only.
    let definitions_root = cx.edit.as_ref().and_then(|edit| edit.definitions_root);
    let rules = crate::app::editor::element_labels(definitions_root, Some(game));
    let root = cx.tag.root();
    let row_height = ui.spacing().interact_size.y;
    let mut area = egui::ScrollArea::vertical().id_salt(("scenario-hierarchy-list", row.key)).max_height(LIST_HEIGHT).auto_shrink([false, true]);
    if let Some(target) = state.scroll_to.take()
        && let Some(line) = lines.iter().position(|line| matches!(line, Line::Entry(i) if listing.entries[*i].subject == Some(target)))
    {
        let spacing = ui.spacing().item_spacing.y;
        let top = line as f32 * (row_height + spacing);
        area = area.vertical_scroll_offset((top - LIST_HEIGHT * 0.5).max(0.0));
    }
    let mut clicked: Option<(SubjectRef, egui::Modifiers, bool)> = None;
    area.show_rows(ui, row_height, lines.len(), |ui, range| {
        // Justified: every row spans the list, its text at the left.
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
        for line in &lines[range] {
            #[cfg(test)]
            ROWS_BUILT.with(|built| built.set(built.get() + 1));
            match line {
                Line::Folder(name) => {
                    ui.label(egui::RichText::new(name).strong());
                }
                Line::Entry(i) => {
                    let entry = &listing.entries[*i];
                    let text = entry_text(root, row, entry, rules.as_deref());
                    let selected = entry.subject.is_some_and(|subject| selection.contains(&subject));
                    let response = ui.add(egui::Button::selectable(selected, text));
                    let response = match &entry.lives_in {
                        Some(tag) => response.on_hover_text(format!("Lives in {tag}: open it to edit")),
                        None => response,
                    };
                    let response = if entry.subject.is_none() { response.on_hover_text("Not selectable in the view yet") } else { response };
                    if let Some(subject) = entry.subject {
                        if response.double_clicked() {
                            clicked = Some((subject, ui.input(|input| input.modifiers), true));
                        } else if response.clicked() {
                            clicked = Some((subject, ui.input(|input| input.modifiers), false));
                        }
                    }
                }
            }
        }
        });
    });
    if let Some((subject, modifiers, double)) = clicked {
        // A double-click's first click already selected the row: go to it.
        let modifier = if double { ClickModifier::Replace } else { row_modifier(modifiers) };
        cx.tab_state::<EditorTabState, _>(|editor| editor.click(Some(subject), modifier));
        // The card made this selection: it does not need to follow it.
        state.last_anchor = cx.tab_state::<EditorTabState, _>(|editor| editor.selection.anchor());
        if double {
            go_to_selection(cx);
        }
    }
}

/// A row's text: its index, then its name, else the game's label for the
/// element; a merged row says where it lives.
fn entry_text(root: TagStruct<'_>, row: &CatalogRow, entry: &Entry, rules: Option<&blam_tags::element_label::ElementLabels>) -> String {
    let mut text = entry.index_text();
    text.push_str(". ");
    match (&entry.name, rules, row.block) {
        (Some(name), _, _) => text.push_str(name),
        (None, Some(rules), Some(path)) if entry.position.is_some() => {
            let position = entry.position.unwrap_or_default();
            let label = catalog::element_block_path(root, path, &position).and_then(|(block_path, index)| {
                let context = blam_tags::element_label::Context { group: Some(u32::from_be_bytes(*b"scnr")) };
                rules.label_at_in(context, root, &block_path, index as i64)
            });
            text.push_str(label.as_deref().map(strip_index).unwrap_or(row.label));
        }
        _ => text.push_str(row.label),
    }
    if let Some(tag) = &entry.lives_in {
        let short = tag.rsplit('\\').next().unwrap_or(tag);
        let _ = write!(text, "  ({short})");
    }
    text
}

/// A label without the `N. ` the editors' fallback starts with.
fn strip_index(label: &str) -> &str {
    match label.split_once(". ") {
        Some((index, rest)) if !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::editor::subjects::{ElementIndex, SubjectBlockId};
    use crate::app::model_preview::next::host::panel::LevelViewInner;
    use crate::app::model_preview::next::host::sidebar::PanelRequests;
    use blam_tags::TagFile;
    use std::path::{Path, PathBuf};

    fn definitions_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    fn fresh(game: GameId) -> TagFile {
        TagFile::new(definitions_root().join(game.as_str()).join("scenario.json")).expect("a fresh scenario")
    }

    fn add(tag: &mut TagFile, path: &str, count: usize) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(path).unwrap_or_else(|| panic!("{path}"));
        let mut block = field.as_block_mut().expect("a block");
        for _ in 0..count {
            block.add_element();
        }
    }

    /// A Halo 3 scenario with a few elements in placement, marker and
    /// nested blocks.
    fn sample() -> TagFile {
        let mut tag = fresh(GameId::Halo3);
        add(&mut tag, "scenery", 4);
        add(&mut tag, "bipeds", 2);
        add(&mut tag, "player starting locations", 3);
        add(&mut tag, "trigger volumes", 1);
        add(&mut tag, "squads", 2);
        add(&mut tag, "squads[1]/fire-teams", 2);
        add(&mut tag, "squads[1]/fire-teams[0]/starting locations", 5);
        add(&mut tag, "cutscene flags", 2);
        tag
    }

    #[test]
    fn counts_are_the_documents_and_folders_sum_their_children() {
        let tag = sample();
        let listing = build_listing(tag.root(), GameId::Halo3, None, None);
        assert_eq!(listing.count("scen"), 4);
        assert_eq!(listing.count("bipd"), 2);
        assert_eq!(listing.count("unit"), 2, "Units: bipeds + vehicles + giants");
        assert_eq!(listing.count("obj "), 6);
        assert_eq!(listing.count("pstp"), 3);
        assert_eq!(listing.count("aspt"), 5, "nested under every squad's fire teams");
        assert_eq!(listing.count("ftdf"), 2);
        // The control: a block with nothing in it counts none, a node of
        // another game is not counted at all.
        assert_eq!(listing.count("vehi"), 0);
        assert!(!listing.counts.contains_key("_disp"));
    }

    #[test]
    fn counts_equal_the_engine_subject_tables() {
        use blam_sim::scenario::scenario_subjects::read_subjects;
        let tag = sample();
        let game = GameId::Halo3;
        let listing = build_listing(tag.root(), game, None, None);
        let table = read_subjects(tag.root(), game);
        let mut compared = 0;
        for row in catalog::rows(game) {
            let Some(id) = catalog::engine_subject(game, row) else { continue };
            if table.block(id).is_none() {
                continue;
            }
            assert_eq!(listing.count(row.key), table.count(id), "{:?} ({})", row.key, row.label);
            compared += 1;
        }
        println!("{compared} nodes compared with the subject table");
        assert!(compared >= 4, "only {compared} nodes compared");
        // The control: the table sees the five starting locations the
        // hierarchy counts, not the two squads above them.
        assert_eq!(listing.count("pstp"), 3);
    }

    #[test]
    fn kit_counts_equal_the_engine_subject_tables() {
        use blam_sim::scenario::scenario_subjects::read_subjects;
        use blam_sim::tag_files::TagProvider as _;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        let levels = [
            (GameId::HaloCe, "levels\\a10\\a10"),
            (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity"),
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
            (GameId::Halo4, "levels\\multi\\wraparound\\wraparound"),
        ];
        for (game, path) in levels {
            let Some(tags) = crate::app::model_preview::harness::kit::kit_root(game) else { continue };
            let mut provider = SourceProvider::loose(&tags, game, &definitions_root());
            let tag = match provider.read_tag("scenario", path) {
                Ok(tag) => tag,
                Err(error) => {
                    println!("{game:?} {path}: skipped, {error:?}");
                    continue;
                }
            };
            let listing = build_listing(tag.root(), game, None, None);
            let table = read_subjects(tag.root(), game);
            let mut compared = 0;
            for row in catalog::rows(game) {
                if let Some(id) = catalog::engine_subject(game, row)
                    && table.block(id).is_some()
                {
                    assert_eq!(listing.count(row.key), table.count(id), "{game:?} {path}: {:?} ({})", row.key, row.label);
                    compared += 1;
                }
            }
            let total: usize = catalog::rows(game).filter(|row| row.block.is_some()).map(|row| listing.count(row.key)).sum();
            println!("{game:?} {path}: {compared} nodes equal the subject table; {total} elements listed");
        }
    }

    #[test]
    fn a_nested_row_selects_its_index_per_hop_and_locates_back() {
        let tag = sample();
        let game = GameId::Halo3;
        let listing = build_listing(tag.root(), game, None, Some("aspt"));
        assert_eq!(listing.entries.len(), 5);
        let third = &listing.entries[2];
        let expected = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::SquadStartingLocation, ElementIndex::new(&[1, 0, 2]));
        assert_eq!(third.subject, Some(expected));
        assert_eq!(third.index_text(), "1/0/2");
        assert_eq!(
            catalog::locate(tag.root(), game, &expected),
            Some(("squads[1]/fire-teams[0]/starting locations".to_owned(), 2))
        );
        // A placement row is its own index in its block.
        let scenery = build_listing(tag.root(), game, None, Some("scen"));
        assert_eq!(scenery.entries[3].subject, Some(SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: 3 }));
        // A squad is listed but selects nothing: the subject table has no squads.
        let squads = build_listing(tag.root(), game, None, Some("sqad"));
        assert_eq!(squads.entries.len(), 2);
        assert!(squads.entries.iter().all(|entry| entry.subject.is_none()));
        // The control: past the end locates nothing.
        let past = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::SquadStartingLocation, ElementIndex::new(&[1, 0, 5]));
        assert_eq!(catalog::locate(tag.root(), game, &past), None);
    }

    #[test]
    fn the_viewport_selection_opens_its_node_and_scrolls_to_it() {
        let game = GameId::Halo3;
        let mut state = HierarchyState::default();
        let subject = SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Vehicle, block_index: 1 };
        assert!(state.follow(game, &Selection::single(subject)));
        assert_eq!(state.node, Some("vehi"));
        assert!(state.expanded.contains("unit") && state.expanded.contains("obj ") && state.expanded.contains("miss"));
        assert_eq!(state.scroll_to, Some(subject));
        // The control: the same anchor again moves nothing, and a selection
        // the card made itself is not followed.
        state.node = Some("scen");
        assert!(!state.follow(game, &Selection::single(subject)));
        assert_eq!(state.node, Some("scen"));
    }

    #[test]
    fn hiding_a_node_takes_its_instances_out_of_the_visible_set_and_showing_restores() {
        let game = GameId::Halo3;
        let subject_of = |instance: u32| match instance {
            0 => Some(SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: 0 }),
            1 => Some(SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Biped, block_index: 0 }),
            2 => Some(SubjectRef::Placement { source: SubjectSource::Merged(0), kind: ObjectType::Scenery, block_index: 5 }),
            _ => None, // structure
        };
        let all = VisibleSet { instances: (0..4).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let shown = |state: &HierarchyState| {
            let mut visible = all.clone();
            retain_shown(&mut visible, &state.hidden_types(game), subject_of);
            visible.instances.iter().map(|&(i, _)| i).collect::<Vec<_>>()
        };
        let mut state = HierarchyState::default();
        assert_eq!(shown(&state), [0, 1, 2, 3]);
        state.set_hidden("scen", true);
        assert_eq!(shown(&state), [1, 3], "both scenery (scenario and merged) gone, the biped and structure kept");
        state.set_hidden("scen", false);
        assert_eq!(shown(&state), [0, 1, 2, 3], "showing it again restores them");
        state.set_hidden("obj ", true);
        assert_eq!(shown(&state), [3]);
        assert!(state.is_hidden(game, "bipd"));
        assert!(!state.is_hidden(game, "trvl"), "the control: Game Data is not under Objects");
    }

    /// One headless pass of the card's body over `tag`.
    fn run_body(ctx: &egui::Context, tag: &TagFile, input: egui::RawInput) -> egui::FullOutput {
        let mut view = LevelViewInner::default();
        let mut requests = PanelRequests::default();
        crate::app::run_ui_test(ctx, input, |ui| {
            let mut cx = CardCx {
                ctx: ui.ctx().clone(),
                tab_key: "test-tab",
                game: Some(GameId::Halo3),
                tag,
                loaded: None,
                view: &mut view,
                edit: None,
                revealed: false,
                in_flyout: false,
                requests: &mut requests,
            };
            draw_body(ui, &mut cx);
        })
    }

    fn frame(time: f64, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 900.0))),
            time: Some(time),
            events,
            ..Default::default()
        }
    }

    #[test]
    fn a_long_list_lays_out_only_the_rows_in_view() {
        let mut tag = fresh(GameId::Halo3);
        add(&mut tag, "player starting locations", 5000);
        let ctx = egui::Context::default();
        crate::app::model_preview::next::host::state::with_tab_state::<HierarchyState, _>(&ctx, "test-tab", |state| state.node = Some("pstp"));
        let _ = run_body(&ctx, &tag, frame(0.0, Vec::new()));
        ROWS_BUILT.with(|built| built.set(0));
        let _ = run_body(&ctx, &tag, frame(1.0 / 60.0, Vec::new()));
        let built = ROWS_BUILT.with(std::cell::Cell::get);
        println!("{built} of 5000 rows laid out");
        assert!(built > 0, "the control: the list draws rows at all");
        assert!(built < 100, "{built} rows laid out of 5000");
    }

    #[test]
    fn clicking_a_row_selects_its_subject_in_the_viewport() {
        let tag = sample();
        let ctx = egui::Context::default();
        let key = "test-tab";
        crate::app::model_preview::next::host::state::with_tab_state::<HierarchyState, _>(&ctx, key, |state| state.node = Some("trvl"));
        let mut time = 0.0;
        let mut step = |events: Vec<egui::Event>| {
            let output = run_body(&ctx, &tag, frame(time, events));
            time += 1.0 / 60.0;
            output
        };
        step(Vec::new());
        let output = step(Vec::new());
        let before = crate::app::model_preview::next::host::state::with_tab_state::<EditorTabState, _>(&ctx, key, |state| state.selection.clone());
        assert!(before.is_empty(), "the control: drawing the list selects nothing");
        // The list's only row: find it from the painted text.
        let target = text_centre(&output, "0. ").expect("the trigger volume's row");
        // Slide onto it over three frames, then press and release.
        for k in 1..=3 {
            let t = k as f32 / 3.0;
            let at = egui::pos2(target.x - 40.0 * (1.0 - t), target.y);
            step(vec![egui::Event::PointerMoved(at)]);
        }
        let press = |pressed| egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        step(vec![press(true)]);
        step(vec![press(false)]);
        let selection = crate::app::model_preview::next::host::state::with_tab_state::<EditorTabState, _>(&ctx, key, |state| state.selection.clone());
        let volume = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[0]));
        assert_eq!(selection.subjects(), [volume]);
        // The card made that selection, so it did not jump to another node.
        let state = crate::app::model_preview::next::host::state::with_tab_state::<HierarchyState, _>(&ctx, key, |state| state.node);
        assert_eq!(state, Some("trvl"));
    }

    /// The centre of the first painted text starting with `prefix`.
    fn text_centre(output: &egui::FullOutput, prefix: &str) -> Option<egui::Pos2> {
        crate::app::painted_texts(output).into_iter().find(|(text, _)| text.starts_with(prefix)).map(|(_, rect)| rect.center())
    }

    #[test]
    fn find_filters_by_name_or_index_and_folders_group() {
        let entry = |i: u32, name: Option<&str>, folder: Option<&str>| Entry {
            subject: Some(SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }),
            position: Some(ElementPath::top(i)),
            name: name.map(str::to_owned),
            folder: folder.map(str::to_owned),
            lives_in: None,
        };
        let entries = [entry(0, Some("crate_a"), Some("props")), entry(1, Some("Rock"), None), entry(2, None, Some("props"))];
        assert_eq!(list_lines(&entries, "", false), [Line::Entry(0), Line::Entry(1), Line::Entry(2)]);
        assert_eq!(list_lines(&entries, "ROCK", false), [Line::Entry(1)]);
        assert_eq!(list_lines(&entries, "2", false), [Line::Entry(2)]);
        assert!(list_lines(&entries, "nothing", false).is_empty(), "the control: no match lists nothing");
        assert_eq!(
            list_lines(&entries, "", true),
            [Line::Folder("(no folder)".to_owned()), Line::Entry(1), Line::Folder("props".to_owned()), Line::Entry(0), Line::Entry(2)]
        );
        assert_eq!(strip_index("12. warthog"), "warthog");
        assert_eq!(strip_index("v1. 2"), "v1. 2");
    }
}
