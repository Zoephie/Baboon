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
//!   (resource tags and Halo 4 child scenarios merged, as Sapien loads them), every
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
//! - **Editing (P3-E).** New Instance creates the node's object type with the
//!   palette's current entry (C7) in front of the camera; Delete deletes the
//!   selection; both through the edit session (`edit::run`, P3-B), one undo
//!   step each. With Folders on (Halo 2 on), the folder tools add, rename
//!   and delete `editor folders` (a delete asks whether the folder's contents
//!   move up to its parent or go with it) and move the selection, or a row
//!   (its context menu), into a folder. Every folder edit is one labelled
//!   step (`edit::submit_ops`).

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario::{EditorFolder, PlacementSource};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::game::GameId;
use blam_tags::{TagBlock, TagField, TagFieldData, TagStruct, TagStructDefinition};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, REGISTRY, ToolbarMenu, palettes};
use blam_sim::camera::flying_camera::STAND_OFF_DISTANCE;
use crate::app::model_preview::next::editor::catalog::{self, CatalogRow, ElementPath, NodeKind};
use crate::app::model_preview::next::editor::edit;
use crate::app::model_preview::next::editor::selection::{ClickModifier, EditorTabState, Selection};
use blam_sim::scenario::scenario_subjects::{SubjectRef, SubjectSource};
use blam_render::render::render_visibility::VisibleSet;
use crate::app::ui_kit::{CheckboxUi as _, ThemedCheckbox};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, shortcut_menu_button};
use crate::app::ui_kit::style::text_dark;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockEdit, PendingFieldEdit};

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
    if state.folders {
        draw_folder_tools(ui, cx, game, &selection);
        ui.separator();
    }
    draw_instance_actions(ui, cx, game, listing.node.and_then(|key| catalog::row(game, key)), &selection);
    draw_instances(ui, cx, game, &listing, &mut state, &selection);
    ui.label(egui::RichText::new(format!("Instances Selected: {}", selection.len())).weak());
    cx.tab_state::<HierarchyState, _>(|held| *held = state);
}

/// The objective (and task) a row of the Objectives node (`aiob`) or of its
/// tasks (`tsk0`) names, by where it sits.
fn objective_row(node: &str, position: Option<ElementPath>) -> Option<(usize, Option<usize>)> {
    let at = position?;
    let at = at.as_slice();
    match (node, at) {
        ("aiob", [objective]) => Some((*objective as usize, None)),
        ("tsk0", [objective, task]) => Some((*objective as usize, Some(*task as usize))),
        _ => None,
    }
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
    let tag = cx.tag;
    let root = tag.root();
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
    // An objective's or a task's row: shown in the AI Objectives window.
    let mut show_objective: Option<(usize, Option<usize>)> = None;
    // A row's context menu moves it (or the selection it is in) into a
    // folder (P3-E).
    let folder_menu: Vec<FolderInfo> = if root.field(FOLDERS_BLOCK).is_some() { document_folders(root) } else { Vec::new() };
    let mut move_to: Option<(SubjectRef, Option<usize>)> = None;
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
                    let objective = objective_row(row.key, entry.position);
                    let response = match (entry.subject, objective) {
                        (None, Some(_)) => response.on_hover_text("Edit it in the AI Objectives window"),
                        (None, None) => response.on_hover_text("Not selectable in the view yet"),
                        _ => response,
                    };
                    if let (None, Some((objective, task))) = (entry.subject, objective)
                        && response.clicked()
                    {
                        show_objective = Some((objective, task));
                    }
                    if let Some(subject) = entry.subject {
                        if response.double_clicked() {
                            clicked = Some((subject, ui.input(|input| input.modifiers), true));
                        } else if response.clicked() {
                            clicked = Some((subject, ui.input(|input| input.modifiers), false));
                        }
                        if entry.position.is_some() {
                            response.context_menu(|ui| {
                                ui.menu_button("Move to folder", |ui| {
                                    if ui.button("(root)").clicked() {
                                        move_to = Some((subject, None));
                                        close_menu(ui);
                                    }
                                    for folder in &folder_menu {
                                        if ui.button(&folder.path).clicked() {
                                            move_to = Some((subject, Some(folder.index)));
                                            close_menu(ui);
                                        }
                                    }
                                    if folder_menu.is_empty() {
                                        ui.label(egui::RichText::new("No folders: add one with Folders on.").weak());
                                    }
                                });
                            });
                        }
                    }
                }
            }
        }
        });
    });
    if let Some((objective, task)) = show_objective {
        super::ai_objectives::show(&cx.ctx, cx.tab_key, objective, task);
    }
    if let Some((subject, folder)) = move_to {
        // The row's own element, or the whole selection when it is in it.
        let subjects: Vec<SubjectRef> = if selection.contains(&subject) { selection.subjects().to_vec() } else { vec![subject] };
        let elements: Vec<(String, usize)> = subjects.iter().filter_map(|subject| catalog::locate(root, game, subject)).collect();
        let (ops, skipped) = move_to_folder_ops(root, &elements, folder);
        for why in &skipped {
            cx.log(LogLevel::Warning, format!("Move to folder: {why}"));
        }
        if !ops.pending.is_empty() {
            let count = ops.pending.len();
            let into = folder.and_then(|i| folder_menu.get(i)).map_or("(root)".to_owned(), |folder| folder.path.clone());
            submit(cx, "Move to folder", ops, &format!("{count} element(s) into {into}"));
        }
    }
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

// ---------------------------------------------------------------------------
// Editing (P3-E): editor folders, New Instance and Delete.
// ---------------------------------------------------------------------------

/// The scenario's editor folder block (Halo 2 on; Halo CE keeps its filter
/// folders in Sapien's preferences, not the tag).
pub const FOLDERS_BLOCK: &str = "editor folders";

/// One editor folder of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub index: usize,
    pub name: String,
    pub parent: Option<usize>,
    /// Its path, outermost first (`props/crates`).
    pub path: String,
}

/// The document's editor folders, in block order; empty when it has none
/// (or no such block).
pub fn document_folders(root: TagStruct<'_>) -> Vec<FolderInfo> {
    let Some(block) = root.field(FOLDERS_BLOCK).and_then(|field| field.as_block()) else { return Vec::new() };
    let raw: Vec<(String, Option<usize>)> = block
        .iter()
        .map(|folder| {
            let name = folder.field("name").and_then(field_text).unwrap_or_default();
            let parent = folder.field("parent folder").and_then(|field| field.value()).and_then(|value| value.block_index()).and_then(|i| usize::try_from(i).ok());
            (name, parent)
        })
        .collect();
    let path_of = |index: usize| {
        let mut names = Vec::new();
        let mut at = Some(index);
        // The bound stops a folder that is its own ancestor.
        for _ in 0..raw.len() {
            let Some((name, parent)) = at.and_then(|i| raw.get(i)) else { break };
            names.push(name.as_str());
            at = *parent;
        }
        names.reverse();
        names.join("/")
    };
    raw.iter().enumerate().map(|(index, (name, parent))| FolderInfo { index, name: name.clone(), parent: *parent, path: path_of(index) }).collect()
}

/// The batch adding a folder `name` under `parent` (the root when `None`).
/// Refused when the name is empty or a sibling already has it.
pub fn folder_add_ops(root: TagStruct<'_>, name: &str, parent: Option<usize>) -> Result<DeferredOps, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("type the folder's name first".to_owned());
    }
    let block = root.field(FOLDERS_BLOCK).and_then(|field| field.as_block()).ok_or("this scenario has no editor folders")?;
    let folders = document_folders(root);
    if folders.iter().any(|folder| folder.parent == parent && folder.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a folder \"{name}\" is already there"));
    }
    let len = block.len();
    let parent_input = parent.map_or("-1".to_owned(), |p| p.to_string());
    // Two sets on the one new slot: the first appends it, the second finds
    // it there (`GrowAndSet` appends only up to `len`).
    let grow = |field: &str, input: String| BlockOp {
        path: FOLDERS_BLOCK.to_owned(),
        kind: BlockEdit::GrowAndSet { len: len + 1, index: len, field: field.to_owned(), input, fill: None },
    };
    Ok(DeferredOps { block_ops: vec![grow("name", name.to_owned()), grow("parent folder", parent_input)], ..DeferredOps::default() })
}

/// The batch renaming folder `index` to `name`.
pub fn folder_rename_ops(root: TagStruct<'_>, index: usize, name: &str) -> Result<DeferredOps, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("type the folder's new name first".to_owned());
    }
    let folders = document_folders(root);
    let folder = folders.get(index).ok_or("that folder is no longer in the scenario")?;
    if folders.iter().any(|other| other.index != index && other.parent == folder.parent && other.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a folder \"{name}\" is already there"));
    }
    Ok(crate::app::editor::field_edit_ops(&format!("{FOLDERS_BLOCK}[{index}]/name"), name))
}

/// What happens to a deleted folder's contents (Sapien asks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderDelete {
    /// Its elements and folders move up to its parent (the root at the top).
    MoveContents,
    /// Its elements and folders, and theirs, are deleted with it.
    DeleteContents,
}

/// An element's reference to an editor folder: the element (its block path
/// and index) and the field's positional path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderMember {
    pub block_path: String,
    pub index: usize,
    /// The folder field's path (`scenery[3]/object data#0/editor folder#1`).
    pub field_path: String,
    pub folder: usize,
}

/// Whether a struct of this definition can hold a reference to the block
/// named `target`, in itself or anything under it (arrays aside).
fn holds_folder_ref(def: TagStructDefinition<'_>, target: &str, memo: &mut HashMap<usize, bool>) -> bool {
    if let Some(&known) = memo.get(&def.index()) {
        return known;
    }
    // A struct reached again while it is being asked holds nothing new.
    memo.insert(def.index(), false);
    let found = def.fields().any(|field| {
        field.block_index_target().is_some_and(|block| block.name() == target)
            || field.as_struct().is_some_and(|inner| holds_folder_ref(inner, target, memo))
            || field.as_block().is_some_and(|block| block.name() != target && holds_folder_ref(block.struct_definition(), target, memo))
    });
    memo.insert(def.index(), found);
    found
}

/// Every element of the document whose editor folder is set, with the
/// field that says so: placements (`object data/editor folder`), volumes,
/// squads, cues, zones (`editor folder index`) and the rest, found by the
/// field's target block rather than by name.
pub fn folder_members(root: TagStruct<'_>) -> Vec<FolderMember> {
    let Some(target) = root.field(FOLDERS_BLOCK).and_then(|field| field.as_block()).map(|block| block.definition().name()) else { return Vec::new() };
    let mut memo = HashMap::new();
    let mut out = Vec::new();
    for field in root.fields() {
        let Some(block) = field.as_block() else { continue };
        if block.definition().name() == target || !holds_folder_ref(block.definition().struct_definition(), target, &mut memo) {
            continue;
        }
        let block_path = crate::core::document::value::append_field_path_for("", &field);
        walk_block(block, &block_path, target, &mut memo, &mut out);
    }
    out
}

fn walk_block(block: TagBlock<'_>, block_path: &str, target: &str, memo: &mut HashMap<usize, bool>, out: &mut Vec<FolderMember>) {
    for (index, element) in block.iter().enumerate() {
        let element_path = format!("{block_path}[{index}]");
        walk_struct(element, &element_path, (block_path, index), target, memo, out);
    }
}

fn walk_struct(s: TagStruct<'_>, prefix: &str, element: (&str, usize), target: &str, memo: &mut HashMap<usize, bool>, out: &mut Vec<FolderMember>) {
    for field in s.fields() {
        let definition = field.definition();
        if definition.block_index_target().is_some_and(|block| block.name() == target) {
            if let Some(folder) = field.value().and_then(|value| value.block_index()).and_then(|i| usize::try_from(i).ok()) {
                out.push(FolderMember {
                    block_path: element.0.to_owned(),
                    index: element.1,
                    field_path: crate::core::document::value::append_field_path_for(prefix, &field),
                    folder,
                });
            }
        } else if let Some(inner) = field.as_struct() {
            if holds_folder_ref(inner.definition(), target, memo) {
                let path = crate::core::document::value::append_field_path_for(prefix, &field);
                walk_struct(inner, &path, element, target, memo, out);
            }
        } else if let Some(block) = field.as_block()
            && block.definition().name() != target
            && holds_folder_ref(block.definition().struct_definition(), target, memo)
        {
            let path = crate::core::document::value::append_field_path_for(prefix, &field);
            walk_block(block, &path, target, memo, out);
        }
    }
}

/// What a folder's delete would take: its elements and the folders under
/// it, all the way down (the question's numbers).
pub fn folder_contents(root: TagStruct<'_>, index: usize) -> (usize, usize) {
    let folders = document_folders(root);
    let tree = folder_and_below(&folders, index);
    let elements = folder_members(root).iter().filter(|member| tree.contains(&member.folder)).count();
    (elements, tree.len().saturating_sub(1))
}

/// `index` and every folder under it.
fn folder_and_below(folders: &[FolderInfo], index: usize) -> BTreeSet<usize> {
    let mut tree = BTreeSet::from([index]);
    // Each pass takes one more level; the bound stops a cycle.
    for _ in 0..folders.len() {
        let before = tree.len();
        for folder in folders {
            if folder.parent.is_some_and(|parent| tree.contains(&parent)) {
                tree.insert(folder.index);
            }
        }
        if tree.len() == before {
            break;
        }
    }
    tree
}

/// The batch deleting folder `index`, its contents moved to its parent or
/// deleted with it. One step: field edits apply first (the moves), then
/// the deletes, nested elements before the elements they sit in and each
/// block's highest index first; the block ops' remap keeps every other
/// reference (folders after the deleted ones, placements' types) pointing
/// where it did.
pub fn folder_delete_ops(root: TagStruct<'_>, index: usize, mode: FolderDelete) -> Result<DeferredOps, String> {
    let folders = document_folders(root);
    let folder = folders.get(index).ok_or("that folder is no longer in the scenario")?;
    let mut ops = DeferredOps::default();
    match mode {
        FolderDelete::MoveContents => {
            let parent = folder.parent.map_or("-1".to_owned(), |p| p.to_string());
            for member in folder_members(root).into_iter().filter(|member| member.folder == index) {
                ops.pending.push(PendingFieldEdit { path: member.field_path, input: parent.clone() });
            }
            for child in folders.iter().filter(|child| child.parent == Some(index)) {
                ops.pending.push(PendingFieldEdit { path: format!("{FOLDERS_BLOCK}[{}]/parent folder", child.index), input: parent.clone() });
            }
            ops.block_ops.push(BlockOp { path: FOLDERS_BLOCK.to_owned(), kind: BlockEdit::Delete(index) });
        }
        FolderDelete::DeleteContents => {
            let tree = folder_and_below(&folders, index);
            let mut doomed: Vec<(String, usize)> =
                folder_members(root).into_iter().filter(|member| tree.contains(&member.folder)).map(|member| (member.block_path, member.index)).collect();
            doomed.sort();
            doomed.dedup();
            // Deepest blocks first (an element's nested ones before it),
            // then each block from its highest index down.
            doomed.sort_by(|a, b| b.0.matches('[').count().cmp(&a.0.matches('[').count()).then_with(|| b.0.cmp(&a.0)).then_with(|| b.1.cmp(&a.1)));
            for (block_path, i) in doomed {
                ops.block_ops.push(BlockOp { path: block_path, kind: BlockEdit::Delete(i) });
            }
            for folder in tree.into_iter().rev() {
                ops.block_ops.push(BlockOp { path: FOLDERS_BLOCK.to_owned(), kind: BlockEdit::Delete(folder) });
            }
        }
    }
    Ok(ops)
}

/// The folder field of one element: the field whose target is the editor
/// folder block, in the element or in a struct of it (`object data`).
fn element_folder_field(element: TagStruct<'_>, prefix: &str, target: &str) -> Option<String> {
    for field in element.fields() {
        if field.definition().block_index_target().is_some_and(|block| block.name() == target) {
            return Some(crate::core::document::value::append_field_path_for(prefix, &field));
        }
    }
    element.fields().filter_map(|field| {
        let inner = field.as_struct()?;
        let path = crate::core::document::value::append_field_path_for(prefix, &field);
        element_folder_field(inner, &path, target)
    }).next()
}

/// The batch moving `elements` (block path and index) into `folder` (the
/// root when `None`), and the ones that cannot go, each with why (an element
/// with no field pointing into the folders, or a scenario without folders).
pub fn move_to_folder_ops(root: TagStruct<'_>, elements: &[(String, usize)], folder: Option<usize>) -> (DeferredOps, Vec<String>) {
    let mut ops = DeferredOps::default();
    let mut skipped = Vec::new();
    let Some(target) = root.field(FOLDERS_BLOCK).and_then(|field| field.as_block()).map(|block| block.definition().name()) else {
        skipped.push("this scenario has no editor folders".to_owned());
        return (ops, skipped);
    };
    let input = folder.map_or("-1".to_owned(), |f| f.to_string());
    for (block_path, index) in elements {
        let element_path = format!("{block_path}[{index}]");
        let Some(element) = root.field_path(block_path).and_then(|field| field.as_block()).and_then(|block| block.element(*index)) else {
            skipped.push(format!("{element_path} is no longer in the scenario"));
            continue;
        };
        match element_folder_field(element, &element_path, target) {
            Some(path) => ops.pending.push(PendingFieldEdit { path, input: input.clone() }),
            None => skipped.push(format!("{element_path} has no editor folder in this game")),
        }
    }
    (ops, skipped)
}

/// The folder tools' per-tab state.
#[derive(Clone, Default)]
struct FolderTools {
    /// The folder picked (`None`: the root).
    picked: Option<usize>,
    /// The name field, and what it is for.
    text: String,
    naming: Option<Naming>,
    /// A delete waiting for its answer: the folder, its elements and its
    /// folders.
    confirm: Option<(usize, usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Naming {
    New,
    Rename,
}

/// The tab's selection as document elements (merged ones and clusters left
/// out).
fn selected_elements(root: TagStruct<'_>, game: GameId, selection: &Selection) -> Vec<(String, usize)> {
    selection.iter().filter_map(|subject| catalog::locate(root, game, subject)).collect()
}

/// Submit `ops` as one labelled step, logging `what` on success (the
/// session logs a refusal).
fn submit(cx: &mut CardCx<'_, '_>, label: &'static str, ops: DeferredOps, what: &str) -> bool {
    let queued = edit::submit_ops(cx, label, ops).is_ok();
    if queued {
        cx.log(LogLevel::Info, format!("{label}: {what}"));
    }
    queued
}

/// The folder tools over the Folders view (Halo 2 on): pick a folder, New
/// (under it), Rename, Delete (asks: move its contents up, or delete them
/// too), and Move the selection into it. Buttons only: nothing needs a
/// wheel or a middle button.
fn draw_folder_tools(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, game: GameId, selection: &Selection) {
    let tag = cx.tag;
    let root = tag.root();
    if root.field(FOLDERS_BLOCK).is_none() {
        ui.label(egui::RichText::new("Halo CE keeps its folders in Sapien's preferences, not the scenario: none to edit.").weak());
        return;
    }
    let folders = document_folders(root);
    let mut tools = cx.tab_state::<FolderTools, _>(|tools| tools.clone());
    if tools.picked.is_some_and(|i| i >= folders.len()) {
        tools.picked = None;
    }
    let structural = edit::why_refused(cx, &[], true);
    let values = edit::why_refused(cx, &[], false);
    let picked_path = tools.picked.and_then(|i| folders.get(i)).map_or("(root)".to_owned(), |folder| folder.path.clone());
    ui.horizontal(|ui| {
        ui.label("Folder");
        egui::ComboBox::from_id_salt(("scenario-hierarchy-folder", cx.tab_key)).selected_text(picked_path.clone()).width(ui.available_width() - 4.0).show_ui(ui, |ui| {
            if ui.selectable_label(tools.picked.is_none(), "(root)").clicked() {
                tools.picked = None;
            }
            let mut sorted: Vec<&FolderInfo> = folders.iter().collect();
            sorted.sort_by(|a, b| a.path.cmp(&b.path));
            for folder in sorted {
                if ui.selectable_label(tools.picked == Some(folder.index), &folder.path).clicked() {
                    tools.picked = Some(folder.index);
                }
            }
        });
    });
    let tip = |what: &str, why: &Option<String>| why.as_ref().map_or_else(|| what.to_owned(), |why| format!("{what}: refused, {why}"));
    ui.horizontal(|ui| {
        if icon_button(ui, ButtonIcon::Add, &tip("New folder under the picked one", &structural), structural.is_none(), text_dark()).clicked() {
            tools.naming = Some(Naming::New);
            tools.text.clear();
        }
        if icon_button(ui, ButtonIcon::Rename, &tip("Rename the picked folder", &values), values.is_none() && tools.picked.is_some(), text_dark()).clicked() {
            tools.naming = Some(Naming::Rename);
            tools.text = tools.picked.and_then(|i| folders.get(i)).map(|folder| folder.name.clone()).unwrap_or_default();
        }
        if icon_button(ui, ButtonIcon::Remove, &tip("Delete the picked folder (asks what happens to its contents)", &structural), structural.is_none() && tools.picked.is_some(), text_dark()).clicked()
            && let Some(index) = tools.picked
        {
            let (elements, below) = folder_contents(root, index);
            tools.confirm = Some((index, elements, below));
        }
        let selected = selected_elements(root, game, selection);
        let move_tip = tip(&format!("Move the {} selected into {picked_path}", selected.len()), &values);
        if ui.add_enabled(values.is_none() && !selected.is_empty(), egui::Button::new("Move selection here")).on_hover_text(move_tip).clicked() {
            let (ops, skipped) = move_to_folder_ops(root, &selected, tools.picked);
            for why in &skipped {
                cx.log(LogLevel::Warning, format!("Move to folder: {why}"));
            }
            if !ops.pending.is_empty() {
                let count = ops.pending.len();
                submit(cx, "Move to folder", ops, &format!("{count} element(s) into {picked_path}"));
            }
        }
    });
    if let Some(naming) = tools.naming {
        ui.horizontal(|ui| {
            let hint = if naming == Naming::New { "New folder's name" } else { "Folder's new name" };
            let field = ui.add(egui::TextEdit::singleline(&mut tools.text).hint_text(hint).desired_width(ui.available_width() - 120.0));
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ui.button("OK").clicked() || enter {
                let result = match (naming, tools.picked) {
                    (Naming::New, parent) => folder_add_ops(root, &tools.text, parent).map(|ops| ("New folder", ops)),
                    (Naming::Rename, Some(index)) => folder_rename_ops(root, index, &tools.text).map(|ops| ("Rename folder", ops)),
                    (Naming::Rename, None) => Err("pick a folder to rename".to_owned()),
                };
                match result {
                    Ok((label, ops)) => {
                        if submit(cx, label, ops, &format!("\"{}\"", tools.text.trim())) {
                            tools.naming = None;
                        }
                    }
                    Err(why) => cx.log(LogLevel::Warning, format!("Folders: {why}")),
                }
            }
            if ui.button("Cancel").clicked() {
                tools.naming = None;
            }
        });
    }
    if let Some((index, elements, below)) = tools.confirm {
        let name = folders.get(index).map_or_else(|| format!("folder {index}"), |folder| folder.path.clone());
        let parent = folders.get(index).and_then(|folder| folder.parent).and_then(|p| folders.get(p)).map_or("(root)".to_owned(), |folder| folder.path.clone());
        ui.label(egui::RichText::new(format!("Delete {name}? It holds {elements} element(s) and {below} folder(s).")).color(ui.visuals().warn_fg_color));
        ui.horizontal(|ui| {
            let mut answer = None;
            if ui.button(format!("Move them to {parent}")).clicked() {
                answer = Some(FolderDelete::MoveContents);
            }
            if ui.button("Delete them too").clicked() {
                answer = Some(FolderDelete::DeleteContents);
            }
            if ui.button("Cancel").clicked() {
                tools.confirm = None;
            }
            if let Some(mode) = answer {
                tools.confirm = None;
                match folder_delete_ops(root, index, mode) {
                    Ok(ops) => {
                        if submit(cx, "Delete folder", ops, &format!("{name} ({mode:?})")) {
                            tools.picked = None;
                            if mode == FolderDelete::DeleteContents && elements > 0 {
                                // Its elements went: the selection would
                                // name the elements that moved into their
                                // places.
                                cx.tab_state::<EditorTabState, _>(|editor| editor.select(Selection::new()));
                            }
                        }
                    }
                    Err(why) => cx.log(LogLevel::Warning, format!("Delete folder: {why}")),
                }
            }
        });
    }
    cx.tab_state::<FolderTools, _>(|held| *held = tools);
}

/// New Instance and Delete over the instance list (Sapien's hierarchy
/// buttons): New Instance creates the node's type with the palette's current
/// entry 2.5 units in front of the camera; Delete deletes the selection.
fn draw_instance_actions(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, game: GameId, row: Option<&'static CatalogRow>, selection: &Selection) {
    let kind = match row.map(|row| row.kind) {
        Some(NodeKind::Objects(kind)) => Some(kind),
        _ => None,
    };
    let selected: Vec<SubjectRef> = selection.subjects().to_vec();
    let create_refused = edit::why_refused(cx, &[], true);
    let delete_refused = if selected.is_empty() { Some("nothing is selected".to_owned()) } else { edit::why_refused(cx, &selected, true) };
    ui.horizontal(|ui| {
        let palette = kind.and_then(|kind| palettes::palette_of(game, kind));
        let entries = palette.as_ref().and_then(|palette| palettes::palette_entries(cx.tag.root(), palette)).map_or(0, |entries| entries.len());
        let new_why = match (kind, &create_refused) {
            (None, _) => Some("pick an object type's node".to_owned()),
            (_, Some(why)) => Some(why.clone()),
            (Some(_), None) if entries == 0 => Some("its palette is empty: add a tag in Edit Types".to_owned()),
            _ if cx.loaded.is_none() => Some("the level is not loaded".to_owned()),
            _ => None,
        };
        let tooltip = new_why.as_ref().map_or_else(|| "New Instance: the current palette entry, in front of the camera".to_owned(), |why| format!("New Instance: {why}"));
        if ui.add_enabled(new_why.is_none(), egui::Button::new("New Instance")).on_hover_text(tooltip).clicked()
            && let Some(kind) = kind
            && let Some(loaded) = cx.loaded.clone()
        {
            let entry = match palettes::current_entry(&cx.ctx, cx.tab_key) {
                Some((current, index)) if current == kind && index < entries => index,
                _ => 0,
            };
            let camera = match cx.view.camera {
                Some((id, camera)) if id == loaded.id => camera,
                _ => loaded.start_camera(),
            };
            let forward = camera.forward();
            let position = blam_tags::math::RealPoint3d {
                x: camera.position.x + forward[0] * STAND_OFF_DISTANCE,
                y: camera.position.y + forward[1] * STAND_OFF_DISTANCE,
                z: camera.position.z + forward[2] * STAND_OFF_DISTANCE,
            };
            let action = edit::EditAction::Create {
                kind,
                palette_index: u16::try_from(entry).unwrap_or(0),
                position,
                rotation: blam_tags::math::RealEulerAngles3d::default(),
                origin_bsp: None,
            };
            // A refusal is logged by the session.
            let _ = edit::run(cx, &action);
        }
        if entries == 0 && kind.is_some() && ui.small_button("Edit Types…").clicked() {
            if let Some(kind) = kind {
                palettes::set_current_entry(&cx.ctx, cx.tab_key, kind, None);
            }
            cx.reveal(palettes::PALETTES);
        }
        let tooltip = delete_refused.as_ref().map_or_else(|| format!("Delete the {} selected", selected.len()), |why| format!("Delete: {why}"));
        if icon_button(ui, ButtonIcon::Remove, &tooltip, delete_refused.is_none(), text_dark()).clicked() {
            let _ = edit::run(cx, &edit::EditAction::Delete(selected.clone()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use blam_sim::scenario::scenario_subjects::SubjectBlockId;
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
            let provider = crate::core::source::store::loose_tags(&tags, game, &definitions_root());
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

    /// Apply `ops` as the pane would, with the definitions' index targets.
    fn apply(tag: TagFile, game: GameId, mut ops: DeferredOps) -> TagFile {
        let mut doc = crate::core::document::TagDocument::clean(tag);
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(game), false));
        let applied = crate::core::document::apply::apply_deferred_ops(&mut doc, ops, "test", Some(game));
        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
        assert!(applied.status.as_deref().is_none_or(|status| !status.contains("failed")), "{:?}", applied.status);
        doc.tag().clone()
    }

    fn set_all(tag: TagFile, game: GameId, edits: &[(&str, &str)]) -> TagFile {
        let mut ops = DeferredOps::default();
        for (path, input) in edits {
            ops.pending.extend(crate::app::editor::field_edit_ops(path, input).pending);
        }
        apply(tag, game, ops)
    }

    fn int_at(tag: &TagFile, path: &str) -> i128 {
        tag.root().field_path(path).unwrap_or_else(|| panic!("{path}")).value().unwrap().block_index().map(i128::from).unwrap()
    }

    fn paths(tag: &TagFile) -> Vec<String> {
        document_folders(tag.root()).into_iter().map(|folder| folder.path).collect()
    }

    #[test]
    fn folders_are_added_under_their_parent_and_renamed() {
        let game = GameId::Halo3;
        let tag = fresh(game);
        let tag = apply(tag, game, folder_add_ops(fresh(game).root(), "props", None).unwrap());
        let tag = apply(tag.clone(), game, folder_add_ops(tag.root(), "crates", Some(0)).unwrap());
        assert_eq!(paths(&tag), ["props", "props/crates"]);
        assert_eq!(document_folders(tag.root())[0].parent, None, "a root folder's parent is NONE");
        // A sibling of the same name is refused; the same name elsewhere is not.
        assert!(folder_add_ops(tag.root(), "PROPS", None).is_err());
        assert!(folder_add_ops(tag.root(), "props", Some(0)).is_ok());
        assert!(folder_add_ops(tag.root(), "  ", None).is_err());
        let tag = apply(tag.clone(), game, folder_rename_ops(tag.root(), 0, "scenery").unwrap());
        assert_eq!(paths(&tag), ["scenery", "scenery/crates"]);
        // The control: renaming a folder that is not there is refused.
        assert!(folder_rename_ops(tag.root(), 5, "x").is_err());
    }

    /// Folders A (root), B (in A), C (root); scenery 0 in A, 1 in B, 2 in
    /// C, 3 in none; trigger volume 0 in B.
    fn foldered() -> TagFile {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        add(&mut tag, "editor folders", 3);
        add(&mut tag, "scenery", 4);
        add(&mut tag, "trigger volumes", 1);
        set_all(tag, game, &[
            ("editor folders[0]/name", "A"),
            ("editor folders[0]/parent folder", "-1"),
            ("editor folders[1]/name", "B"),
            ("editor folders[1]/parent folder", "0"),
            ("editor folders[2]/name", "C"),
            ("editor folders[2]/parent folder", "-1"),
            ("scenery[0]/object data/editor folder", "0"),
            ("scenery[1]/object data/editor folder", "1"),
            ("scenery[2]/object data/editor folder", "2"),
            ("scenery[3]/object data/editor folder", "-1"),
            ("trigger volumes[0]/editor folder", "1"),
        ])
    }

    fn scenery_folders(tag: &TagFile) -> Vec<i128> {
        let count = tag.root().field("scenery").unwrap().as_block().unwrap().len();
        (0..count).map(|i| int_at(tag, &format!("scenery[{i}]/object data/editor folder"))).collect()
    }

    #[test]
    fn folder_members_are_found_by_the_fields_target_block() {
        let tag = foldered();
        let members = folder_members(tag.root());
        println!("{members:?}");
        assert_eq!(members.len(), 4, "three scenery and the trigger volume (scenery 3 has none)");
        assert!(members.iter().any(|m| m.block_path.starts_with("trigger volumes") && m.folder == 1));
        assert_eq!(folder_contents(tag.root(), 0), (3, 1), "A holds scenery 0, and through B scenery 1 and the volume");
        // The control: C holds only scenery 2.
        assert_eq!(folder_contents(tag.root(), 2), (1, 0));
    }

    /// The delete's answer decides: Move sends A's contents to the root
    /// (B becomes a root folder); Delete takes A, B and all they hold.
    #[test]
    fn a_folder_delete_moves_or_deletes_its_contents_per_answer() {
        let game = GameId::Halo3;
        let tag = foldered();
        let moved = apply(tag.clone(), game, folder_delete_ops(tag.root(), 0, FolderDelete::MoveContents).unwrap());
        assert_eq!(paths(&moved), ["B", "C"]);
        assert_eq!(scenery_folders(&moved), [-1, 0, 1, -1], "scenery 0 to the root, the others follow their folders");
        assert_eq!(int_at(&moved, "trigger volumes[0]/editor folder"), 0);
        assert_eq!(moved.root().field("scenery").unwrap().as_block().unwrap().len(), 4, "nothing deleted");

        let deleted = apply(tag.clone(), game, folder_delete_ops(tag.root(), 0, FolderDelete::DeleteContents).unwrap());
        assert_eq!(paths(&deleted), ["C"]);
        assert_eq!(scenery_folders(&deleted), [0, -1], "scenery 2 (in C) and 3 (in none) are what is left");
        assert_eq!(deleted.root().field("trigger volumes").unwrap().as_block().unwrap().len(), 0);
        // The control: deleting C, which holds only scenery 2, leaves A's.
        let only_c = apply(tag.clone(), game, folder_delete_ops(tag.root(), 2, FolderDelete::DeleteContents).unwrap());
        assert_eq!(paths(&only_c), ["A", "A/B"]);
        assert_eq!(scenery_folders(&only_c), [0, 1, -1]);
        assert!(folder_delete_ops(tag.root(), 9, FolderDelete::MoveContents).is_err());
    }

    /// Moving into a folder sets each element's own folder field, found by
    /// the block it points into: Halo 2's placements carry one (unnamed in
    /// its layout, after `bsp policy`); Halo CE has no folders, and says so.
    #[test]
    fn moving_into_a_folder_sets_each_elements_field() {
        let game = GameId::Halo3;
        let tag = foldered();
        let elements = [("scenery".to_owned(), 3), ("trigger volumes".to_owned(), 0)];
        let (ops, skipped) = move_to_folder_ops(tag.root(), &elements, Some(2));
        assert!(skipped.is_empty(), "{skipped:?}");
        let tag = apply(tag, game, ops);
        assert_eq!(scenery_folders(&tag), [0, 1, 2, 2]);
        assert_eq!(int_at(&tag, "trigger volumes[0]/editor folder"), 2);
        let (_, skipped) = move_to_folder_ops(tag.root(), &[("scenery".to_owned(), 9)], None);
        assert_eq!(skipped.len(), 1, "an element past the end is skipped");

        let mut halo2 = fresh(GameId::Halo2);
        add(&mut halo2, "scenery", 1);
        add(&mut halo2, FOLDERS_BLOCK, 1);
        let (ops, skipped) = move_to_folder_ops(halo2.root(), &[("scenery".to_owned(), 0)], Some(0));
        assert!(skipped.is_empty(), "{skipped:?}");
        let path = ops.pending.first().map(|edit| edit.path.clone()).expect("Halo 2's scenery has a folder field");
        println!("Halo 2: {path}");
        let halo2 = apply(halo2, GameId::Halo2, ops);
        assert_eq!(int_at(&halo2, &path), 0);

        let mut halo1 = fresh(GameId::HaloCe);
        add(&mut halo1, "scenery", 1);
        let (ops, skipped) = move_to_folder_ops(halo1.root(), &[("scenery".to_owned(), 0)], Some(0));
        assert!(ops.pending.is_empty());
        println!("Halo CE: {skipped:?}");
        assert_eq!(skipped.len(), 1);
    }
}
