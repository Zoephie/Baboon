//! C3 Hierarchy (P1-D): Sapien's Hierarchy view (`CHierarchyMainFrame`: a
//! tree of scenario subjects over an instance list, every census report's
//! §3) as a sidebar card.
//!
//! - **The tree** is the game's own (`editor::catalog`, plan §1.6), each node
//!   with its element count; a folder counts what is under it. A node's
//!   checkbox shows or hides it: a hidden node's placements leave the view
//!   ([`HierarchyState::hidden_types`]) and its markers the overlays, a hidden
//!   folder hiding all under it.
//!   Picking a node lists its elements; a node that switches Sapien's tool
//!   (`aiob`, `deco`, `pvs!`, `rul!`, …) opens the card that holds it.
//! - **The instance list** is virtualized (only the rows in view are laid
//!   out: a Halo 3 level's scenery runs to thousands). A placement row's name
//!   is its object name, an element's its `name` field, else the label the
//!   game's editor gives the element. Rows come from the shown level, in the
//!   order of their owning layers.
//! - **Selection, both ways.** A click selects the row's subject in the
//!   viewport through the editor's selection (`editor::selection`, Sapien's
//!   modifiers: Shift adds, Cmd on macOS / Ctrl elsewhere toggles); when the
//!   viewport's selection moves to another subject, the card opens its node
//!   and scrolls to its row. A double-click, or Go To, frames the selected
//!   subject in the viewport.
//! - **Find** (Edit > Find, Ctrl+F, Halo 4's Find window) filters the
//!   node's rows by name or index. **Group by folder** shows the placements
//!   under their `editor folders` (Halo 2 on); Halo CE's filter folders live
//!   in Sapien's preferences, not the tag, so CE has none.
//! - **Two layouts** (the header's View menu): the tree in a box above the
//!   picked node's elements in another, split by a handle that drags; or one
//!   Single list, where a node opens to its folders and elements, as layers
//!   do. The tree is drawn as the tag browser's: chevrons, type icons and
//!   guide lines. In the single list a folder's checkbox hides its
//!   placements (and its inner folders') in the view
//!   ([`HierarchyState::hidden_folders`]), and its right-click edits it.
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
use std::sync::{Arc, Mutex};

use blam_render::main::preview_load::LoadError;
use blam_sim::camera::flying_camera::STAND_OFF_DISTANCE;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario::{EditorFolder, PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_edit::{subject_paths, target_for_new, target_of};
use blam_sim::scenario::scenario_layers::Category;
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectRef};
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::game::GameId;
use blam_tags::{TagBlock, TagField, TagFieldData, TagFile, TagKey, TagStruct, TagStructDefinition};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, REGISTRY, ToolbarMenu, focus_of, go_to, note, palettes};
use crate::app::editor::shader::OpenTagLookup;
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::editor::catalog::{self, CatalogRow, NodeKind};
use crate::app::model_preview::next::editor::edit;
use crate::app::model_preview::next::editor::lists;
use crate::app::model_preview::next::editor::selection::{ClickModifier, Selection};
use crate::app::ui_kit::{CheckboxUi as _, ThemedCheckbox, ValueComboBox};
use crate::app::ui_kit::button_icons::{
    ButtonIcon, close_menu, icon_button, paint_button_icon_at, paint_disclosure_chevron, right_aligned_icon_text_dropdown_button,
    shortcut_menu_button,
};
use crate::app::ui_kit::style::{style_list_menu, text_dark};
use crate::app::ui_kit::tag_icons::paint_tag_icon_at;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockEdit, PendingFieldEdit};

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: CardId::HIERARCHY,
    title: "Hierarchy",
    icon: ButtonIcon::Hierarchy,
    games: GameSet::ALL,
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// The least either box (the tree, the instances) is given when the split
/// between them is dragged.
const BOX_MIN: f32 = 96.0;
/// The split's drag handle between the two boxes.
const SPLIT_HANDLE: f32 = 8.0;
/// The boxes' corner radius and inner margin.
const BOX_RADIUS: u8 = 4;
const BOX_MARGIN: i8 = 4;
/// The tree's icons and chevrons, as the tag browser's.
const TREE_ICON: f32 = 16.0;
/// The room between a row's chevron, icon and name.
const TREE_GAP: f32 = 4.0;
/// How far each depth steps in: a child's chevron sits under its parent's
/// icon.
const TREE_STEP: f32 = TREE_ICON + TREE_GAP;

#[cfg(test)]
thread_local! {
    /// Single-list entry rows laid out, for the tests: only the rows in
    /// view are.
    static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One instance row.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    /// What selecting it selects; `None` for a block the engine's subject
    /// table does not read (squads, zones, hints, palettes): listed, not
    /// selectable.
    subject: Option<SubjectRef>,
    source: PlacementSource,
    position: ElementIndex,
    /// Its object name or `name` field, if it has one.
    name: Option<String>,
    /// Its editor folder's path (`outer/inner`), placements only.
    folder: Option<String>,
}

impl Entry {
    /// The row's index text: its own index, a nested element's parents'
    /// before it (`3/1`).
    fn index_text(&self) -> String {
        let mut text = String::new();
        for (i, index) in self.position.as_slice().iter().enumerate() {
            if i > 0 {
                text.push('/');
            }
            let _ = write!(text, "{index}");
        }
        text
    }

    /// Whether the row matches the Find text (lower case): its name, its
    /// index, or the tag it lives in.
    fn matches(&self, model: &ScenarioModel, needle: &str) -> bool {
        needle.is_empty()
            || self.name.as_ref().is_some_and(|name| name.to_ascii_lowercase().contains(needle))
            || self.index_text() == needle
            || model.layer(self.source).key.name.as_str().contains(needle)
    }
}

/// What the card lists: every node's count and its owning layers' rows.
#[derive(Debug, Default)]
struct Listing {
    counts: HashMap<&'static str, usize>,
    entries: HashMap<&'static str, Vec<Entry>>,
}

impl Listing {
    /// A node's count.
    fn count(&self, key: &str) -> usize {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

#[derive(Default)]
struct ListingCache {
    generation: u64,
    job: Option<LoadJob<Listing>>,
    listing: Option<Arc<Listing>>,
    failed: bool,
}

/// One line of the instance list: a folder heading or an entry.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Layer(PlacementSource),
    Folder(String),
    Entry(usize),
}

/// How the Hierarchy lays out its tree and its elements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HierarchyLayout {
    /// The tree in one box, the picked node's elements in another below it.
    #[default]
    Split,
    /// One list: a node opens to its folders and elements, as layers do;
    /// a right-click edits the folders.
    Single,
}

/// One line of the single list.
enum TreeLine {
    Node { row: &'static CatalogRow, depth: usize, expandable: bool },
    /// A folder group under a node's elements: its path, the layer whose
    /// folder it is, and the first of its entries, whose own folder field
    /// says which of the layer's folders the group is (`name` is the merged
    /// folders' path, which can spell it differently).
    Folder { node: &'static CatalogRow, name: String, source: PlacementSource, first: usize, depth: usize, open: bool },
    /// The node's entry at `index` in the listing.
    Entry { node: &'static CatalogRow, index: usize, depth: usize },
}

/// The filtered rows and their count excluding folder headings.
struct InstanceLines {
    rows: Vec<Line>,
    matches: usize,
    subjects: HashMap<SubjectRef, usize>,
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
    /// The tree above the instances, or one list holding both.
    pub layout: HierarchyLayout,
    /// The single list's folder groups the user closed (`node/folder`).
    closed_folders: BTreeSet<String>,
    /// The editor folders (by path, `outer/inner`, which a folder keeps
    /// when others are added or deleted) whose placements, and those of the
    /// folders under them, the view hides.
    pub hidden_folders: BTreeSet<String>,
    /// The tree box's share of the room below Find (the instances box has
    /// the rest); `None` until dragged, an even split.
    split: Option<f32>,
    /// The single list's lines.
    single: Option<SingleLines>,
    /// The selection's anchor the card last followed.
    last_anchor: Option<SubjectRef>,
    /// Scroll the list to this subject's row next pass.
    scroll_to: Option<SubjectRef>,
    listing: Arc<Mutex<ListingCache>>,
    lines: Option<(u64, &'static str, String, bool, Arc<InstanceLines>)>,
    folder_tools: FolderTools,
}

impl HierarchyState {
    /// The subjects listed under `node`, once the listing is built.
    #[cfg(test)]
    pub fn listed(&self, node: &str) -> Option<Vec<SubjectRef>> {
        let cache = self.listing.lock().ok()?;
        let listing = cache.listing.as_ref()?;
        Some(listing.entries.get(node).map(|entries| entries.iter().filter_map(|entry| entry.subject).collect()).unwrap_or_default())
    }

    /// Whether `key`, or a node above it, is hidden in `game`'s tree.
    pub fn is_hidden(&self, game: GameId, key: &str) -> bool {
        self.hidden.iter().any(|hidden| catalog::is_under(game, key, hidden))
    }

    /// The placement types the hidden nodes take out of the view.
    pub fn hidden_types(&self, game: GameId) -> Vec<ObjectType> {
        catalog::hidden_object_types(game, &self.hidden.iter().copied())
    }

    /// The placements the hidden editor folders take out of the view:
    /// those in a hidden folder or one under it.
    pub fn hidden_subjects(&self, model: &ScenarioModel) -> Vec<SubjectRef> {
        if self.hidden_folders.is_empty() {
            return Vec::new();
        }
        let folders = &model.editor_folders;
        let hidden = hidden_folder_indices(folders, &self.hidden_folders);
        let in_hidden = |folder: u16| {
            let mut at = Some(folder);
            // The bound stops a folder that is its own ancestor.
            for _ in 0..=folders.len() {
                let Some(index) = at else { return false };
                if hidden.contains(&index) {
                    return true;
                }
                at = folders.get(usize::from(index)).and_then(|folder| folder.parent);
            }
            false
        };
        model.placements.living().filter(|(_, p)| p.editor_folder.is_some_and(in_hidden)).map(|(_, p)| SubjectRef::of_placement(p)).collect()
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

fn listing_from_model(
    model: &ScenarioModel,
    tags: &Tags,
    cancelled: impl Fn() -> bool,
) -> Result<Listing, LoadError> {
    let game = model.game;
    let rows: Vec<_> = catalog::rows(game).collect();
    let kinds: HashMap<_, _> = rows.iter().filter_map(|row| Some((row.object_type()?, row.key))).collect();
    let blocks: HashMap<_, _> = rows.iter().filter_map(|row| Some((row.subject?, row.key))).collect();
    let mut listing = Listing::default();
    for (_, placement) in model.placements.living() {
        let Some(&key) = kinds.get(&placement.kind) else { continue };
        let subject = SubjectRef::of_placement(placement);
        let name = placement.name.and_then(|index| model.object_names.get(usize::from(index)))
            .map(|name| name.name.clone()).filter(|name| !name.is_empty());
        listing.entries.entry(key).or_default().push(Entry {
            subject: Some(subject),
            position: ElementIndex::new(&[placement.block_index]),
            source: placement.source,
            name: name.or_else(|| placement.definition.as_ref().map(|tag| super::leaf(&tag.path).to_owned())),
            folder: placement.editor_folder.map(|index| folder_path(&model.editor_folders, index)),
        });
    }
    for block in &model.subjects.blocks {
        if matches!(block.row.id, blam_sim::scenario::scenario_subjects::SubjectBlockId::Object(_)) {
            continue;
        }
        let Some(&key) = blocks.get(&block.row.id) else { continue };
        let entries = listing.entries.entry(key).or_default();
        for element in &block.elements {
            let subject = SubjectRef::element(element.source, block.row.id, element.index);
            entries.push(Entry {
                subject: Some(subject),
                position: element.index,
                source: element.source,
                name: element.name.clone().filter(|name| !name.is_empty())
                    .or_else(|| element.definition.as_ref().map(|tag| super::leaf(&tag.path).to_owned())),
                folder: None,
            });
        }
    }
    let unselectable: Vec<_> = rows.iter().filter(|row| row.subject.is_none())
        .filter_map(|row| row.block(game).map(|path| (*row, path))).collect();
    let labels = crate::app::editor::element_labels(Some(tags.kit().definitions_root()), Some(game));
    let mut limits = HashMap::new();
    for entries in listing.entries.values_mut() {
        entries.sort_by_key(|entry| (entry.source, entry.position));
    }
    for layer in model.layers.iter() {
        if cancelled() {
            return Err(LoadError::Cancelled);
        }
        let tag = lists::read_layer(tags, layer)?;
        let root = tag.root();
        let label = |path: &str, position: &ElementIndex| {
            let (block, index) = catalog::element_block_path(root, path, position)?;
            let context = blam_tags::element_label::Context { group: Some(layer.key.group) };
            let label = labels.as_ref()?.label_at_in(context, root, &block, index as i64)?;
            let text = label.split_once(". ").filter(|(prefix, _)| prefix.parse::<usize>().is_ok()).map_or(label.as_str(), |(_, text)| text);
            Some(text.to_owned())
        };
        for (row, path) in &unselectable {
            if !layer.categories.contains(&catalog_category(path)) {
                continue;
            }
            // Halo 4 appends to the first tag's block capacity (0x1408E2740).
            let path = owner_block_path(path, layer.kind);
            let limit = if GameSet::H4.contains(game) && !path.starts_with("scripting data") {
                let top = path.split('/').next().unwrap_or(&path);
                let Some(block) = root.field(top).and_then(|field| field.as_block()) else { continue };
                let (offset, capacity) = limits.entry(row.key).or_insert((0usize, block.definition().max_count() as usize));
                let remaining = capacity.saturating_sub(*offset);
                *offset += block.len().min(remaining);
                remaining
            } else {
                usize::MAX
            };
            let entries = listing.entries.entry(row.key).or_default();
            lists::each_element(root, &path, |position, element| {
                if position.as_slice().first().is_some_and(|index| (*index as usize) < limit) {
                    entries.push(Entry {
                        subject: None,
                        position,
                        source: layer.source,
                        name: lists::element_name(element).or_else(|| label(&path, &position)),
                        folder: None,
                    });
                }
            });
        }
        if labels.is_some() {
            for row in rows.iter().filter(|row| row.subject.is_some()) {
                let Some(entries) = listing.entries.get_mut(row.key) else { continue };
                let start = entries.partition_point(|entry| entry.source < layer.source);
                let end = entries.partition_point(|entry| entry.source <= layer.source);
                let Some(path) = row.block(game) else { continue };
                let path = owner_block_path(&path, layer.kind);
                for entry in entries[start..end].iter_mut().filter(|entry| entry.name.is_none()) {
                    entry.name = label(&path, &entry.position);
                }
            }
        }
    }
    for row in &rows {
        let count = listing.entries.get(row.key).map_or(0, Vec::len);
        listing.counts.insert(row.key, count);
    }
    // A folder counts its children; a child row always comes after its
    // parent, so walking backwards sums inner folders first.
    for row in rows.iter().rev() {
        if row.kind == NodeKind::Folder {
            let sum = catalog::children(game, row.key).map(|child| listing.count(child.key)).sum();
            listing.counts.insert(row.key, sum);
        }
    }
    Ok(listing)
}

/// The `hidden` folder paths as `folders` numbers them now.
fn hidden_folder_indices(folders: &[EditorFolder], hidden: &BTreeSet<String>) -> std::collections::HashSet<u16> {
    (0..folders.len()).filter_map(|index| u16::try_from(index).ok()).filter(|index| hidden.contains(&folder_path(folders, *index))).collect()
}

/// Whether folder path `path` is `folder` or a folder under it.
fn is_at_or_under(path: &str, folder: &str) -> bool {
    path == folder || path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// Forget the hidden folder paths at or under `folder`: a folder deleted,
/// or a name a new or renamed folder takes, which an old hidden path left
/// over (by Undo, say) must not hide.
fn forget_hidden_folders(hidden: &mut BTreeSet<String>, folder: &str) {
    hidden.retain(|path| !is_at_or_under(path, folder));
}

/// The hidden folder paths at or under `from`, moved to `to`. Any left at
/// `to` were another folder's, gone since.
fn rename_hidden_folders(hidden: &mut BTreeSet<String>, from: &str, to: &str) {
    let moved: Vec<String> = hidden.iter().filter(|path| is_at_or_under(path, from)).cloned().collect();
    forget_hidden_folders(hidden, to);
    for path in moved {
        hidden.remove(&path);
        hidden.insert(format!("{to}{}", &path[from.len()..]));
    }
}

fn catalog_category(path: &str) -> Category {
    match path.split('/').next().unwrap_or(path) {
        "squads" | "squad groups" | "zones" | "ai objectives" | "mission scenes" | "character palette" | "ai conversations"
        | "ai animation references" | "ai script references" | "ai recording references" | "scripting data" | "squad patrols"
        | "Orders" | "Triggers" | "flocks" => Category::Ai,
        "skies" => Category::Skies,
        "cinematics" | "recorded animations" => Category::Cinematics,
        "thespian" | "performances" => Category::Performances,
        "device groups" => Category::Devices,
        "decorator palette" | "decorators" => Category::Decorators,
        "decal palette" => Category::Decals,
        "structure bsp lighting" => Category::StructureLighting,
        "scenario cluster data" | "background sound palette" | "acoustics palette" | "sound environment palette"
        | "weather palette" | "atmospheric fog palette" | "atmosphere" | "camera fx palette" => Category::ClusterData,
        _ => Category::Scenario,
    }
}

fn owner_block_path(path: &str, kind: blam_sim::scenario::scenario_layers::LayerKind) -> std::borrow::Cow<'_, str> {
    use blam_sim::scenario::scenario_layers::LayerKind;
    if matches!(kind, LayerKind::Scenario | LayerKind::Child) {
        return path.into();
    }
    let (top, rest) = path.split_once('/').map_or((path, None), |(top, rest)| (top, Some(rest)));
    let field = match top {
        "ai objectives" => "objectives",
        "mission scenes" => "mission dialogue scenes",
        "scenario cluster data" => "cluster data",
        "structure bsp lighting" => "structure lighting",
        "atmosphere" => "atmosphere palette",
        _ => return path.into(),
    };
    rest.map_or_else(|| field.into(), |rest| format!("{field}/{rest}").into())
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

/// The click modifier for a row click: Shift adds, Cmd (macOS) / Ctrl
/// toggles (Halo 3 on, `sapien_selection_click_mcc` 0x1400E5EE0).
fn row_modifier(modifiers: egui::Modifiers) -> ClickModifier {
    ClickModifier::from_keys(modifiers.shift, modifiers.command, false)
}

fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let can = !cx.tab.editor.selection.is_empty() && cx.level().is_some();
    if icon_button(ui, ButtonIcon::JumpTo, "Go To Selection", can, text_dark()).clicked() {
        go_to_selection(cx);
    }
    let state = &mut cx.tab.hierarchy;
    const WIDTH: f32 = 200.0;
    right_aligned_icon_text_dropdown_button(ui, ButtonIcon::View, "View", WIDTH, |ui| {
        ui.set_width(WIDTH);
        ui.scope(|ui| {
            style_list_menu(ui);
            ui.label(egui::RichText::new("Layout").strong().color(text_dark()));
            ui.selectable_value(&mut state.layout, HierarchyLayout::Split, "Tree and list")
                .on_hover_text("The tree above, the picked node's elements in a box below it.");
            ui.selectable_value(&mut state.layout, HierarchyLayout::Single, "Single list")
                .on_hover_text("One list: a node opens to its elements, as layers do.");
        });
        // The single list always shows the folders.
        if state.layout == HierarchyLayout::Split {
            crate::app::browser::context_menu_separator(ui);
            ui.baboon_checkbox(&mut state.folders, "Group by folder")
                .on_hover_text("List placements under the scenario's editor folders, with the folder tools.");
        }
    });
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::Edit {
        return;
    }
    if shortcut_menu_button(ui, "Find", Some(ButtonIcon::Find), egui::Modifiers::COMMAND, egui::Key::F, true).clicked() {
        cx.tab.hierarchy.focus_search = true;
        cx.reveal(CardId::HIERARCHY);
        close_menu(ui);
    }
}

/// Put the camera back from the selection's anchor.
fn go_to_selection(cx: &mut CardCx<'_, '_>) {
    let Some(anchor) = cx.tab.editor.selection.anchor() else { return };
    match focus_of(cx, &anchor) {
        Some(focus) => go_to(cx, focus),
        None => cx.log(LogLevel::Warning, format!("Go To: {} has no position to go to", anchor.label())),
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(shown) = cx.shown() else { return };
    let scenario = &shown.level.scenario;
    let game = scenario.game;
    let mut state = std::mem::take(&mut cx.tab.hierarchy);
    if !state.opened {
        state.opened = true;
        if let Some(root) = catalog::root(game) {
            state.expanded.insert(root.key);
            state.expanded.insert("obj ");
        }
    }
    state.follow(game, &cx.tab.editor.selection);
    state.focus_search |= cx.revealed;
    let listing = hierarchy_listing(cx, &state, shown.generation, scenario);
    if GameSet::H4.contains(game) {
        draw_layers(ui, cx, scenario);
    }
    if let Some(listing) = listing {
        draw_listing(ui, cx, scenario, &mut state, shown.generation, &listing);
    } else {
        let cache = state.listing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        note(ui, if cache.failed { "Could not read the hierarchy." } else { "Reading the hierarchy…" });
    }
    cx.tab.hierarchy = state;
}

fn hierarchy_listing(cx: &mut CardCx<'_, '_>, state: &HierarchyState, generation: u64, model: &Arc<ScenarioModel>) -> Option<Arc<Listing>> {
    let mut cache = state.listing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cache.generation != generation {
        *cache = ListingCache { generation, ..ListingCache::default() };
    }
    if cache.job.is_none() && cache.listing.is_none() && !cache.failed {
        let model = Arc::clone(model);
        let kit: TagKit = cx.page.tags.clone();
        cache.job = Some(LoadJob::start(&cx.ctx, JobKind::Small, true, move |job| {
            listing_from_model(&model, &kit.tags(), || job.cancel.is_set())
        }));
    }
    if let Some(answer) = cache.job.as_mut().and_then(LoadJob::poll) {
        cache.job = None;
        match answer {
            Ok(listing) => cache.listing = Some(Arc::new(listing)),
            Err(error) => {
                cache.failed = true;
                cx.log(LogLevel::Warning, format!("Hierarchy: {error}"));
            }
        }
    }
    cache.listing.clone()
}

fn draw_layers(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, scenario: &ScenarioModel) {
    let active = &mut cx.tab.editor.active_layer;
    let label = |source| {
        let path = scenario.layer(source).key.name.as_str();
        if source == PlacementSource::Scenario { format!("{path} (root)") } else { path.to_owned() }
    };
    let before = *active;
    ui.label("Scenario Layers");
    ValueComboBox::from_id_salt("hierarchy-scenario-layers").selected_text(label(*active)).width(ui.available_width()).show_ui(ui, |ui| {
        for layer in scenario.layers.iter() {
            ui.selectable_value(active, layer.source, label(layer.source));
        }
    });
    if before != *active {
        cx.tab.palettes.entry = None;
        cx.tab.palettes.confirm_delete = None;
    }
}

fn draw_listing(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, scenario: &ScenarioModel, state: &mut HierarchyState, generation: u64, listing: &Listing) {
    let game = scenario.game;
    // Find.
    let search = ui.add(egui::TextEdit::singleline(&mut state.search).hint_text("Find (Ctrl+F)").desired_width(f32::INFINITY));
    if std::mem::take(&mut state.focus_search) {
        search.request_focus();
    }

    if state.layout == HierarchyLayout::Single {
        if let Some(row) = draw_single(ui, cx, scenario, state, generation, listing) {
            pick_node(cx, state, row);
        }
        return;
    }

    // Two boxes share the room below Find, the tree above the instances,
    // split by a handle that drags (an even split to start).
    let room = ui.available_height();
    let room = if room.is_finite() { room } else { 2.0 * BOX_MIN + 240.0 };
    let shared = (room - SPLIT_HANDLE - ui.spacing().item_spacing.y * 2.0).max(2.0 * BOX_MIN);
    let tree_height = (shared * state.split.unwrap_or(0.5)).clamp(BOX_MIN, (shared - BOX_MIN).max(BOX_MIN));
    let list_height = shared - tree_height;
    let mut picked_node = None;
    hierarchy_box(ui, tree_height, |ui| {
        crate::app::ScrollArea::vertical().id_salt("scenario-hierarchy-tree").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(root) = catalog::root(game) {
                draw_node(ui, game, root, 0, listing, state, &mut picked_node);
            }
        });
    });
    // The handle between the boxes.
    let (handle, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), SPLIT_HANDLE), egui::Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        let x = handle.center().x;
        ui.painter().hline(x - 16.0..=x + 16.0, handle.center().y, egui::Stroke::new(2.0, ui.visuals().widgets.hovered.fg_stroke.color));
    }
    if response.dragged() {
        let share = (tree_height + response.drag_delta().y) / shared;
        state.split = Some(share.clamp(BOX_MIN / shared, 1.0 - BOX_MIN / shared));
    }
    if response.double_clicked() {
        state.split = None;
    }
    if let Some(row) = picked_node {
        pick_node(cx, state, row);
    }

    hierarchy_box(ui, list_height, |ui| {
        if state.folders {
            draw_folder_tools(ui, cx, scenario, generation, &mut state.folder_tools, &mut state.hidden_folders, true);
            ui.separator();
        } else if !state.hidden_folders.is_empty() {
            // The folders' own checkboxes aren't here: say what they hide.
            let count = state.hidden_folders.len();
            ui.horizontal(|ui| {
                note(ui, format!("{count} hidden folder{}", if count == 1 { "" } else { "s" }));
                if ui.link("Show All").on_hover_text("Show the placements in every editor folder again.").clicked() {
                    state.hidden_folders.clear();
                }
            });
        }
        let row = state.node.and_then(|key| catalog::row(game, key));
        draw_instance_actions(ui, cx, scenario, row);
        draw_instances(ui, cx, scenario, generation, listing, state, row);
        // The count sits at the box's foot, the list filling above it.
        let selected = cx.tab.editor.selection.len();
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| note(ui, format!("Instances Selected: {selected}")));
    });
}

/// Pick a tree node: list it, or open its tool's card.
fn pick_node(cx: &mut CardCx<'_, '_>, state: &mut HierarchyState, row: &'static CatalogRow) {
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

/// A bordered box `height` tall (border included) across the card, its
/// contents inset and clipped to it.
fn hierarchy_box(ui: &mut egui::Ui, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    let inner = (height - 2.0 * f32::from(BOX_MARGIN) - 2.0).max(0.0);
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, crate::app::ui_kit::style::foundation_group_edge()))
        .corner_radius(BOX_RADIUS)
        .inner_margin(BOX_MARGIN)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(inner);
            ui.set_max_height(inner);
            add(ui);
        });
}

/// The objective (and task) a row of the Objectives node (`aiob`) or of its
/// tasks (`tsk0`) names, by where it sits.
fn objective_row(node: &str, position: ElementIndex) -> Option<(usize, Option<usize>)> {
    let at = position.as_slice();
    match (node, at) {
        ("aiob", [objective]) => Some((*objective as usize, None)),
        ("tsk0", [objective, task]) => Some((*objective as usize, Some(*task as usize))),
        _ => None,
    }
}

/// The single list: one list, the folder prompts and New Instance at its
/// top, then every open node with its elements under their folders, drawn
/// only where in view. The node picked, if any.
fn draw_single(
    ui: &mut egui::Ui,
    cx: &mut CardCx<'_, '_>,
    model: &ScenarioModel,
    state: &mut HierarchyState,
    generation: u64,
    listing: &Listing,
) -> Option<&'static CatalogRow> {
    let game = model.game;
    let room = ui.available_height();
    let room = if room.is_finite() { room } else { 480.0 };
    // Following the view's selection opens the node it is in.
    if state.scroll_to.is_some()
        && let Some(node) = state.node
    {
        state.expanded.insert(node);
    }
    let lines = match &state.single {
        Some(held) if held.generation == generation && held.search == state.search && held.expanded == state.expanded && held.closed == state.closed_folders => {
            Arc::clone(&held.lines)
        }
        _ => {
            let lines = Arc::new(single_lines(model, listing, state));
            state.single = Some(SingleLines {
                generation,
                search: state.search.clone(),
                expanded: state.expanded.clone(),
                closed: state.closed_folders.clone(),
                lines: Arc::clone(&lines),
            });
            lines
        }
    };
    let entry_of = |node: &CatalogRow, index: usize| listing.entries.get(node.key).and_then(|entries| entries.get(index));
    let mut picked = None;
    // A folder row's menu: what it asked for, and an element of the folder
    // (none: the layer's root).
    let mut folder_action: Option<(FolderAction, PlacementSource, String, Option<SubjectRef>)> = None;
    let mut actions = RowActions::default();
    let open_tags = cx.edit.as_ref().and_then(|edit| edit.open_tags);
    let root_tag: &TagFile = cx.page.tag;
    let rows_ready = cx.tab.rows_ready();
    let edit_allowed = card_refusal(cx, &[], false).is_none();
    ui.allocate_ui(egui::vec2(ui.available_width(), room), |ui| {
        ui.set_height(room);
        ui.set_max_height(room);
        // A folder name or a delete's answer, asked for from a row's menu.
        draw_folder_tools(ui, cx, model, generation, &mut state.folder_tools, &mut state.hidden_folders, false);
        draw_instance_actions(ui, cx, model, state.node.and_then(|key| catalog::row(game, key)));
        ui.separator();
        let selection = &cx.tab.editor.selection;
        let row_height = ui.spacing().interact_size.y + 2.0;
        let label_height = ui.spacing().interact_size.y;
        let list_height = (ui.available_height() - label_height - ui.spacing().item_spacing.y).max(row_height);
        let mut area = crate::app::ScrollArea::vertical().id_salt("scenario-hierarchy-single").max_height(list_height).auto_shrink([false, false]);
        if let Some(target) = state.scroll_to.take()
            && let Some(at) = lines.iter().position(|line| matches!(line, TreeLine::Entry { node, index, .. } if entry_of(node, *index).and_then(|entry| entry.subject) == Some(target)))
        {
            area = area.vertical_scroll_offset((at as f32 * row_height - list_height * 0.5).max(0.0));
        }
        // The rows touch: `show_rows` counts the spacing it is shown with
        // between rows, so it is none here too, or the list's measured
        // length runs past its last row and leaves blank room below it.
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, row_height, lines.len(), |ui, range| {
            for line in &lines[range] {
                match line {
                    TreeLine::Node { row, depth, expandable } => {
                        let (rect, response) = paint_node_row(ui, game, row, *depth, *expandable, listing, state, &mut picked);
                        paint_guides(ui, rect, *depth, *expandable);
                        if matches!(row.kind, NodeKind::Objects(_)) && edit_allowed && game != GameId::HaloCe {
                            response.context_menu(|ui| {
                                if crate::app::browser::context_menu_icon_button(ui, ButtonIcon::NewFolder, "New Folder…").clicked() {
                                    folder_action = Some((FolderAction::New, cx.tab.editor.active_layer, String::new(), None));
                                    close_menu(ui);
                                }
                            });
                        }
                    }
                    TreeLine::Folder { node, name, source, first, depth, open } => {
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), egui::Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
                        }
                        let left = rect.left() + *depth as f32 * TREE_STEP;
                        let chevron = egui::Rect::from_center_size(egui::pos2(left + TREE_ICON * 0.5, rect.center().y), egui::Vec2::splat(TREE_ICON));
                        let icon = chevron.translate(egui::vec2(TREE_STEP, 0.0));
                        paint_disclosure_chevron(ui, chevron.center(), if *open { 1.0 } else { 0.0 });
                        paint_button_icon_at(ui, if *open { ButtonIcon::FolderOpen } else { ButtonIcon::FolderClosed }, icon, text_dark());
                        // Its checkbox shows or hides its placements (and
                        // its inner folders') in the view, in every type.
                        let check = egui::Rect::from_min_max(egui::pos2(rect.right() - row_height, rect.top()), rect.max);
                        let node_hidden = state.is_hidden(game, node.key);
                        let mut shown = !state.hidden_folders.contains(name);
                        let colour = if node_hidden || !shown { ui.visuals().weak_text_color() } else { ui.visuals().text_color() };
                        let text_clip = egui::Rect::from_min_max(rect.min, egui::pos2(check.left() - TREE_GAP, rect.bottom()));
                        paint_row_text(ui, text_clip, icon, name.clone(), colour);
                        let toggled = ui
                            .scope_builder(egui::UiBuilder::new().max_rect(check).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)), |ui| {
                                if node_hidden {
                                    ui.disable();
                                }
                                ui.add(ThemedCheckbox::without_text(&mut shown)).on_hover_text("Show this folder's elements in the view").changed()
                            })
                            .inner;
                        if toggled {
                            if shown {
                                state.hidden_folders.remove(name);
                            } else {
                                state.hidden_folders.insert(name.clone());
                            }
                        }
                        paint_guides(ui, rect, *depth, true);
                        if edit_allowed {
                            response.context_menu(|ui| {
                                for (action, icon, label) in [
                                    (FolderAction::New, ButtonIcon::NewFolder, "New Folder Inside…"),
                                    (FolderAction::Rename, ButtonIcon::Rename, "Rename…"),
                                    (FolderAction::MoveHere, ButtonIcon::Move, "Move Selection Here"),
                                    (FolderAction::Delete, ButtonIcon::DeleteFolder, "Delete…"),
                                ] {
                                    let enabled = action != FolderAction::MoveHere || !selection.is_empty();
                                    let row = ui.add_enabled_ui(enabled, |ui| crate::app::browser::context_menu_icon_button(ui, icon, label));
                                    if row.inner.clicked() {
                                        let member = entry_of(node, *first).and_then(|entry| entry.subject);
                                        folder_action = Some((action, *source, name.clone(), member));
                                        close_menu(ui);
                                    }
                                }
                            });
                        }
                        if response.clicked() {
                            let key = format!("{}/{name}", node.key);
                            if *open {
                                state.closed_folders.insert(key);
                            } else {
                                state.closed_folders.remove(&key);
                            }
                        }
                    }
                    TreeLine::Entry { node, index, depth } => {
                        #[cfg(test)]
                        ROWS_BUILT.with(|built| built.set(built.get() + 1));
                        let Some(entry) = entry_of(node, *index) else { continue };
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), egui::Sense::click());
                        let selected = entry.subject.is_some_and(|subject| selection.contains(&subject));
                        if selected {
                            ui.painter().rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
                        } else if response.hovered() {
                            ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
                        }
                        // No icon: an element's type is its node's. Its name
                        // starts where a sibling folder's icon does.
                        let left = rect.left() + *depth as f32 * TREE_STEP + TREE_STEP;
                        let before = egui::Rect::from_min_max(egui::pos2(left - TREE_GAP - 2.0, rect.top()), egui::pos2(left - TREE_GAP - 2.0, rect.bottom()));
                        let text = format!("{}. {}", entry.index_text(), entry.name.as_deref().unwrap_or(node.label));
                        paint_row_text(ui, rect, before, text, ui.visuals().text_color());
                        paint_guides(ui, rect, *depth, false);
                        let objective = objective_row(node.key, entry.position);
                        if !rows_ready {
                            continue;
                        }
                        if let (None, Some((objective, task))) = (entry.subject, objective) {
                            if response.on_hover_text("Edit it in the AI Objectives window").clicked() {
                                actions.show_objective = Some((entry.source, objective, task));
                            }
                            continue;
                        }
                        let Some(subject) = entry.subject else {
                            response.on_hover_text("Not selectable in the view yet");
                            continue;
                        };
                        if response.double_clicked() {
                            actions.clicked = Some((subject, ui.input(|input| input.modifiers), true));
                        } else if response.clicked() {
                            actions.clicked = Some((subject, ui.input(|input| input.modifiers), false));
                            state.node = Some(node.key);
                        }
                        if edit_allowed {
                            let menu = FolderMenu { root: root_tag, open: open_tags, model, generation };
                            move_to_folder_menu(&response, &menu, &mut state.folder_tools, entry.source, subject, &mut actions);
                        }
                    }
                }
            }
        });
        ui.spacing_mut().item_spacing.y = spacing;
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| note(ui, format!("Instances Selected: {}", selection.len())));
    });
    apply_row_actions(cx, model, state, &actions);
    if let Some((action, source, folder, member)) = folder_action {
        start_folder_action(cx, model, generation, &mut state.folder_tools, (action, source, &folder, member));
    }
    picked
}

/// The single list's lines, kept until the listing, Find or what is open
/// changes.
#[derive(Clone)]
struct SingleLines {
    generation: u64,
    search: String,
    expanded: BTreeSet<&'static str>,
    closed: BTreeSet<String>,
    lines: Arc<Vec<TreeLine>>,
}

/// What a folder row's menu asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FolderAction {
    New,
    Rename,
    MoveHere,
    Delete,
}

/// Start a folder row's menu pick on the folder at `path` of the layer
/// `source`, the one `member` (an element listed under it) is in, or the
/// root without one: a name or a delete's answer is asked for at the list's
/// top (the split view's folder tools' own prompts); a move goes now.
///
/// The folder is found from `member`'s own folder field, never from `path`:
/// the rows' paths are the level's folders merged by name, which a layer
/// can spell in another letter case or under another parent. A folder
/// that can't be found that way is refused, not taken for the root.
fn start_folder_action(
    cx: &mut CardCx<'_, '_>,
    model: &ScenarioModel,
    generation: u64,
    tools: &mut FolderTools,
    (action, source, path, member): (FolderAction, PlacementSource, &str, Option<SubjectRef>),
) {
    let Some(tag) = owner_document(cx.page.tag, cx.edit.as_ref().and_then(|edit| edit.open_tags), model, source) else {
        hold_owner(cx, model, source);
        cx.log(LogLevel::Info, "Folders: loading this layer's folders; try again in a moment");
        return;
    };
    let root = tag.root();
    let folders = tools.folders_of(generation, source, root);
    let folder = match member {
        None => None,
        Some(member) => match member_folder(root, model, source, member).filter(|&index| index < folders.len()) {
            Some(index) => Some(index),
            None => {
                cx.log(LogLevel::Warning, format!("Folders: couldn't tell which of this layer's folders {path} is; use the Folders view instead"));
                return;
            }
        },
    };
    if action == FolderAction::MoveHere {
        let elements = selected_elements(root, model, source, cx.tab.editor.selection.subjects());
        let (ops, skipped) = move_to_folder_ops(root, &elements, folder);
        for why in &skipped {
            cx.log(LogLevel::Warning, format!("Move to folder: {why}"));
        }
        if !ops.pending.is_empty() {
            let count = ops.pending.len();
            let into = if path.is_empty() { "(root)" } else { path };
            submit(cx, source, "Move to folder", ops, &format!("{count} element(s) into {into}"));
        }
        return;
    }
    tools.pinned = Some(source);
    // The prompt is for this generation's folders: an edit before it is
    // answered (an Undo, say) may number them afresh, so it then closes.
    tools.owner = Some((source, model.layer(source).key.clone(), generation));
    tools.picked = folder;
    tools.naming = None;
    tools.confirm = None;
    match action {
        FolderAction::New => {
            tools.naming = Some(Naming::New);
            tools.text.clear();
        }
        FolderAction::Rename => {
            tools.naming = Some(Naming::Rename);
            tools.text = folder.and_then(|i| folders.get(i)).map(|folder| folder.name.clone()).unwrap_or_default();
        }
        FolderAction::Delete => {
            if let Some(index) = folder {
                let (elements, below) = folder_contents(root, index);
                tools.confirm = Some((index, elements, below));
            }
        }
        FolderAction::MoveHere => {}
    }
}

/// The single list's lines: the tree's open nodes, and under an open node
/// with elements its elements matching Find, under their folders.
fn single_lines(model: &ScenarioModel, listing: &Listing, state: &HierarchyState) -> Vec<TreeLine> {
    let game = model.game;
    let needle = state.search.trim().to_ascii_lowercase();
    let mut lines = Vec::new();
    let mut stack: Vec<(&'static CatalogRow, usize)> = catalog::root(game).map(|row| (row, 0)).into_iter().collect();
    while let Some((row, depth)) = stack.pop() {
        let children: Vec<&'static CatalogRow> = catalog::children(game, row.key).collect();
        let has_elements = children.is_empty() && row.block(game).is_some() && !matches!(row.kind, NodeKind::Tool(_));
        let expandable = !children.is_empty() || has_elements;
        lines.push(TreeLine::Node { row, depth, expandable });
        if !state.expanded.contains(row.key) {
            continue;
        }
        // Children push in reverse so they pop in order.
        for child in children.into_iter().rev() {
            stack.push((child, depth + 1));
        }
        if !has_elements {
            continue;
        }
        let entries = listing.entries.get(row.key).map_or(&[][..], Vec::as_slice);
        // Its folders first, each holding its elements; then the elements
        // in no folder, straight under the node.
        let mut grouped: Vec<(PlacementSource, &str, usize)> = (0..entries.len())
            .filter(|&i| entries[i].matches(model, &needle))
            .map(|i| (entries[i].source, entries[i].folder.as_deref().unwrap_or(""), i))
            .collect();
        grouped.sort_by(|a, b| (a.1.is_empty(), a.0, a.1).cmp(&(b.1.is_empty(), b.0, b.1)).then(a.2.cmp(&b.2)));
        let mut current: Option<(PlacementSource, &str, bool)> = None;
        for (source, folder, index) in grouped {
            if folder.is_empty() {
                lines.push(TreeLine::Entry { node: row, index, depth: depth + 1 });
                continue;
            }
            if current.is_none_or(|(at, name, _)| at != source || name != folder) {
                let open = !state.closed_folders.contains(&format!("{}/{folder}", row.key));
                lines.push(TreeLine::Folder { node: row, name: folder.to_owned(), source, first: index, depth: depth + 1, open });
                current = Some((source, folder, open));
            }
            if current.is_some_and(|(_, _, open)| open) {
                lines.push(TreeLine::Entry { node: row, index, depth: depth + 2 });
            }
        }
    }
    lines
}

/// A tree folder's colour: the theme's ink, but Units, Items and Devices
/// take the colour of the tag icons of what they hold (bipeds and vehicles,
/// weapons and equipment, machines and controls).
fn folder_colour(game: GameId, key: &str) -> egui::Color32 {
    let group = match key {
        "unit" => *b"bipd",
        "item" => *b"weap",
        "devi" => *b"mach",
        _ => return text_dark(),
    };
    crate::app::ui_kit::tag_icons::tag_icon_colour(u32::from_be_bytes(group), Some(game)).unwrap_or_else(text_dark)
}

/// A row's name after its icon, clipped to the row.
fn paint_row_text(ui: &egui::Ui, rect: egui::Rect, icon: egui::Rect, text: String, colour: egui::Color32) {
    let name_left = icon.right() + TREE_GAP + 2.0;
    let galley = ui.painter().layout_no_wrap(text, egui::TextStyle::Body.resolve(ui.style()), colour);
    let clip = egui::Rect::from_min_max(egui::pos2(name_left, rect.top()), egui::pos2(rect.right() - TREE_GAP, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley(egui::pos2(name_left, rect.center().y - galley.size().y * 0.5), galley, colour);
}

/// A single-list row's guide lines: one under each open ancestor's icon,
/// broken where the row's own chevron sits on its parent's.
fn paint_guides(ui: &egui::Ui, rect: egui::Rect, depth: usize, chevron: bool) {
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    for level in 0..depth {
        let x = rect.left() + level as f32 * TREE_STEP + TREE_STEP + TREE_ICON * 0.5 - 2.0;
        if chevron && level + 1 == depth {
            let gap = TREE_ICON * 0.5 + 1.0;
            ui.painter().vline(x, rect.top()..=rect.center().y - gap, stroke);
            ui.painter().vline(x, rect.center().y + gap..=rect.bottom(), stroke);
        } else {
            ui.painter().vline(x, rect.y_range(), stroke);
        }
    }
}

/// Where a row's Move to folder menu finds its layer's folders.
struct FolderMenu<'a> {
    root: &'a TagFile,
    open: Option<&'a dyn OpenTagLookup>,
    model: &'a ScenarioModel,
    generation: u64,
}

/// A row's Move to folder menu: its layer's folders, or a button that loads
/// the layer.
fn move_to_folder_menu(response: &egui::Response, menu: &FolderMenu<'_>, tools: &mut FolderTools, source: PlacementSource, subject: SubjectRef, actions: &mut RowActions) {
    response.context_menu(|ui| {
        ui.menu_button("Move to folder", |ui| {
            let Some(tag) = owner_document(menu.root, menu.open, menu.model, source) else {
                if ui.button("Load this layer's folders").clicked() {
                    actions.hold = Some(source);
                }
                return;
            };
            let folders = tools.folders_of(menu.generation, source, tag.root());
            if ui.button("(root)").clicked() {
                actions.move_to = Some((subject, None));
                close_menu(ui);
            }
            for folder in folders.iter() {
                if ui.button(&folder.path).clicked() {
                    actions.move_to = Some((subject, Some(folder.index)));
                    close_menu(ui);
                }
            }
            if folders.is_empty() {
                ui.label(egui::RichText::new("No folders: add one from a type's right-click menu.").weak());
            }
        });
    });
}

/// One tree node and, if open, its children: laid out as the tag browser's
/// tree, a child's chevron under its parent's icon, with a guide line down
/// from an open node's icon beside its children. The node's checkbox sits
/// at the row's right, as a layer's eye does.
fn draw_node(
    ui: &mut egui::Ui,
    game: GameId,
    row: &'static CatalogRow,
    depth: usize,
    listing: &Listing,
    state: &mut HierarchyState,
    picked: &mut Option<&'static CatalogRow>,
) -> egui::Rect {
    let children: Vec<&'static CatalogRow> = catalog::children(game, row.key).collect();
    let open = state.expanded.contains(row.key) && !children.is_empty();
    let (rect, _) = paint_node_row(ui, game, row, depth, !children.is_empty(), listing, state, picked);
    if open {
        let mut chevrons = Vec::new();
        for child in children {
            let child_rect = draw_node(ui, game, child, depth + 1, listing, state, picked);
            if catalog::children(game, child.key).next().is_some() {
                chevrons.push(child_rect.center().y);
            }
        }
        // The guide, under this node's icon, broken where a child's chevron
        // sits on it.
        let x = rect.left() + depth as f32 * TREE_STEP + TREE_STEP + TREE_ICON * 0.5 - 2.0;
        let bottom = ui.cursor().top() - 2.0;
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        let mut top = rect.bottom();
        for y in chevrons {
            let gap = TREE_ICON * 0.5 + 1.0;
            if y - gap > top {
                ui.painter().vline(x, top..=y - gap, stroke);
            }
            top = y + gap;
        }
        if bottom > top {
            ui.painter().vline(x, top..=bottom, stroke);
        }
    }
    rect
}

/// A tree node's own row: its fill, chevron (when `expandable`), icon, name
/// and checkbox. A click on the chevron opens or closes it; elsewhere it
/// picks it.
#[allow(clippy::too_many_arguments)]
fn paint_node_row(
    ui: &mut egui::Ui,
    game: GameId,
    row: &'static CatalogRow,
    depth: usize,
    expandable: bool,
    listing: &Listing,
    state: &mut HierarchyState,
    picked: &mut Option<&'static CatalogRow>,
) -> (egui::Rect, egui::Response) {
    let open = expandable && state.expanded.contains(row.key);
    let height = ui.spacing().interact_size.y + 2.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let left = rect.left() + depth as f32 * TREE_STEP;
    let chevron = egui::Rect::from_center_size(egui::pos2(left + TREE_ICON * 0.5, rect.center().y), egui::Vec2::splat(TREE_ICON));
    let icon = chevron.translate(egui::vec2(TREE_STEP, 0.0));
    let check = egui::Rect::from_min_max(egui::pos2(rect.right() - height, rect.top()), rect.max);
    // The row's fill: picked, or hovered.
    if state.node == Some(row.key) {
        ui.painter().rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    if expandable {
        paint_disclosure_chevron(ui, chevron.center(), if open { 1.0 } else { 0.0 });
    }
    // An object placement's tag type icon, as the tag browser shows it;
    // every other node is a folder, open while its children show.
    match row.kind {
        NodeKind::Objects(kind) => paint_tag_icon_at(ui, Some(u32::from_be_bytes(object_group(kind))), Some(game), icon),
        _ => paint_button_icon_at(ui, if open { ButtonIcon::FolderOpen } else { ButtonIcon::FolderClosed }, icon, folder_colour(game, row.key)),
    }
    let mut shown = !state.hidden.contains(row.key);
    let hidden_above = !shown || state.is_hidden(game, row.key);
    let text = match row.kind {
        NodeKind::Folder | NodeKind::Objects(_) | NodeKind::Elements => format!("{} ({})", row.label, listing.count(row.key)),
        NodeKind::Tool(card) if row.block(game).is_some() => format!("{} ({}) ▸ {}", row.label, listing.count(row.key), card.title()),
        NodeKind::Tool(card) => format!("{} ▸ {}", row.label, card.title()),
    };
    let colour = if hidden_above { ui.visuals().weak_text_color() } else { ui.visuals().text_color() };
    let text_clip = egui::Rect::from_min_max(rect.min, egui::pos2(check.left() - TREE_GAP, rect.bottom()));
    paint_row_text(ui, text_clip, icon, text, colour);
    // The checkbox: shows or hides the node's elements in the view.
    let toggled = ui
        .scope_builder(egui::UiBuilder::new().max_rect(check).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)), |ui| {
            if hidden_above && shown {
                ui.disable();
            }
            ui.add(ThemedCheckbox::without_text(&mut shown)).on_hover_text("Show this node's elements in the view").changed()
        })
        .inner;
    if toggled {
        state.set_hidden(row.key, !shown);
    }
    if response.clicked() {
        let on_chevron = response.interact_pointer_pos().is_some_and(|at| at.x < chevron.right() + TREE_GAP * 0.5);
        if on_chevron && expandable {
            if open {
                state.expanded.remove(row.key);
            } else {
                state.expanded.insert(row.key);
            }
        } else {
            *picked = Some(row);
        }
    }
    (rect, response)
}

/// The tag group of an object placement's type, for its icon.
fn object_group(kind: ObjectType) -> [u8; 4] {
    match kind {
        ObjectType::Biped => *b"bipd",
        ObjectType::Vehicle => *b"vehi",
        ObjectType::Weapon => *b"weap",
        ObjectType::Equipment => *b"eqip",
        ObjectType::Scenery => *b"scen",
        ObjectType::Machine => *b"mach",
        ObjectType::Control => *b"ctrl",
        ObjectType::Terminal => *b"term",
        ObjectType::SoundScenery => *b"ssce",
        ObjectType::Crate => *b"bloc",
        ObjectType::Creature => *b"crea",
        ObjectType::Giant => *b"gint",
        ObjectType::EffectScenery => *b"efsc",
        ObjectType::LightFixture => *b"lifi",
        ObjectType::ArgDevice => *b"argd",
        ObjectType::Dispenser => *b"dspn",
        ObjectType::Spawner => *b"spwn",
        ObjectType::Garbage => *b"garb",
        ObjectType::Projectile => *b"proj",
        // Halo CE's stand-ins for an object of no type: drawn as scenery.
        ObjectType::Placeholder => *b"scen",
    }
}

/// The lines the list shows: the entries matching Find, under folder
/// headings when the folders view is on.
fn list_lines(model: &ScenarioModel, entries: &[Entry], search: &str, folders: bool) -> InstanceLines {
    let needle = search.trim().to_ascii_lowercase();
    let mut grouped: Vec<_> = entries.iter().enumerate().filter(|(_, entry)| entry.matches(model, &needle)).collect();
    if folders {
        grouped.sort_by_key(|(index, entry)| (entry.source, entry.folder.as_deref(), *index));
    }
    let matches = grouped.len();
    let mut rows = Vec::with_capacity(matches + 8);
    let mut subjects = HashMap::new();
    let mut layer = None;
    let mut current = None;
    for (index, entry) in grouped {
        if model.layers.len() > 1 && layer != Some(entry.source) {
            layer = Some(entry.source);
            current = None;
            rows.push(Line::Layer(entry.source));
        }
        let folder = entry.folder.as_deref().filter(|folder| !folder.is_empty()).unwrap_or("(no folder)");
        if folders && current != Some(folder) {
            current = Some(folder);
            rows.push(Line::Folder(folder.to_owned()));
        }
        if let Some(subject) = entry.subject {
            subjects.insert(subject, rows.len());
        }
        rows.push(Line::Entry(index));
    }
    InstanceLines { rows, matches, subjects }
}

/// The current node's rows, virtualized.
fn draw_instances(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, model: &ScenarioModel, generation: u64, listing: &Listing, state: &mut HierarchyState, row: Option<&CatalogRow>) {
    let Some(row) = row else {
        note(ui, "Pick a node to list its elements.");
        return;
    };
    if row.block(model.game).is_none() {
        let text = match row.kind {
            NodeKind::Tool(card) => format!("{} works in the {} card.", row.label, card.title()),
            _ => format!("{}: {} under it.", row.label, listing.count(row.key)),
        };
        ui.label(egui::RichText::new(text).weak());
        return;
    }
    let entries = listing.entries.get(row.key).map_or(&[][..], Vec::as_slice);
    let lines = match &state.lines {
        Some((held, node, search, folders, lines))
            if *held == generation && *node == row.key && *search == state.search && *folders == state.folders => Arc::clone(lines),
        _ => {
            let lines = Arc::new(list_lines(model, entries, &state.search, state.folders));
            state.lines = Some((generation, row.key, state.search.clone(), state.folders, Arc::clone(&lines)));
            lines
        }
    };
    ui.label(egui::RichText::new(format!("{}: {} of {}", row.label, lines.matches, entries.len())).strong());
    if lines.rows.is_empty() {
        note(ui, if entries.is_empty() { "No elements." } else { "Nothing matches." });
        return;
    }
    let row_height = ui.spacing().interact_size.y;
    // The list fills the box down to the count at its foot.
    let list_height = (ui.available_height() - row_height - ui.spacing().item_spacing.y).max(row_height);
    let mut area = crate::app::ScrollArea::vertical().id_salt(("scenario-hierarchy-list", row.key)).max_height(list_height).auto_shrink([false, false]);
    if let Some(target) = state.scroll_to.take()
        && let Some(&line) = lines.subjects.get(&target)
    {
        let spacing = ui.spacing().item_spacing.y;
        let top = line as f32 * (row_height + spacing);
        area = area.vertical_scroll_offset((top - list_height * 0.5).max(0.0));
    }
    let mut actions = RowActions::default();
    let open = cx.edit.as_ref().and_then(|edit| edit.open_tags);
    let root_tag: &TagFile = cx.page.tag;
    let selection = &cx.tab.editor.selection;
    let rows_ready = cx.tab.rows_ready();
    let edit_allowed = card_refusal(cx, &[], false).is_none();
    area.show_rows(ui, row_height, lines.rows.len(), |ui, range| {
        // Justified: every row spans the list, its text at the left.
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
        for line in &lines.rows[range] {
            match line {
                Line::Layer(source) => {
                    ui.label(egui::RichText::new(model.layer(*source).key.name.as_str()).strong());
                }
                Line::Folder(name) => {
                    ui.label(egui::RichText::new(name).strong());
                }
                Line::Entry(i) => {
                    let entry = &entries[*i];
                    let text = format!("{}. {}", entry.index_text(), entry.name.as_deref().unwrap_or(row.label));
                    let selected = entry.subject.is_some_and(|subject| selection.contains(&subject));
                    let response = ui.add(egui::Button::selectable(selected, text));
                    let objective = objective_row(row.key, entry.position);
                    let response = match (entry.subject, objective) {
                        (None, Some(_)) => response.on_hover_text("Edit it in the AI Objectives window"),
                        (None, None) => response.on_hover_text("Not selectable in the view yet"),
                        _ => response,
                    };
                    if rows_ready && let (None, Some((objective, task))) = (entry.subject, objective)
                        && response.clicked()
                    {
                        actions.show_objective = Some((entry.source, objective, task));
                    }
                    if rows_ready && let Some(subject) = entry.subject {
                        if response.double_clicked() {
                            actions.clicked = Some((subject, ui.input(|input| input.modifiers), true));
                        } else if response.clicked() {
                            actions.clicked = Some((subject, ui.input(|input| input.modifiers), false));
                        }
                        if edit_allowed {
                            let menu = FolderMenu { root: root_tag, open, model, generation };
                            move_to_folder_menu(&response, &menu, &mut state.folder_tools, entry.source, subject, &mut actions);
                        }
                    }
                }
            }
        }
        });
    });
    apply_row_actions(cx, model, state, &actions);
}

/// What a list's rows asked for as they drew.
#[derive(Clone, Copy, Default)]
struct RowActions {
    clicked: Option<(SubjectRef, egui::Modifiers, bool)>,
    show_objective: Option<(PlacementSource, usize, Option<usize>)>,
    hold: Option<PlacementSource>,
    move_to: Option<(SubjectRef, Option<usize>)>,
}

/// A list's row clicks and Move to folder picks, after it drew.
fn apply_row_actions(cx: &mut CardCx<'_, '_>, model: &ScenarioModel, state: &mut HierarchyState, actions: &RowActions) {
    let RowActions { clicked, show_objective, hold, move_to } = *actions;
    let open = cx.edit.as_ref().and_then(|edit| edit.open_tags);
    let root_tag: &TagFile = cx.page.tag;
    if let Some((source, objective, task)) = show_objective {
        if source.is_scenario() {
            super::ai_objectives::show(cx.tab, objective, task);
        } else if let Some(layer) = model.layers.get(source.layer()) {
            super::ai_objectives::show_layer(cx.tab, layer.key.clone(), objective, task);
        }
    }
    if let Some(source) = hold {
        hold_owner(cx, model, source);
    }
    if let Some((subject, folder)) = move_to
        && let Some(source) = subject.source()
        && let Some(tag) = owner_document(root_tag, open, model, source)
    {
        let root = tag.root();
        let selection = &cx.tab.editor.selection;
        let subjects = if selection.contains(&subject) { selection.subjects() } else { std::slice::from_ref(&subject) };
        let elements = selected_elements(root, model, source, subjects);
        let (ops, skipped) = move_to_folder_ops(root, &elements, folder);
        for why in &skipped {
            cx.log(LogLevel::Warning, format!("Move to folder: {why}"));
        }
        if !ops.pending.is_empty() {
            let count = ops.pending.len();
            submit(cx, source, "Move to folder", ops, &format!("{count} element(s)"));
        }
    }
    if let Some((subject, modifiers, double)) = clicked {
        // A double-click's first click already selected the row: go to it.
        let modifier = if double { ClickModifier::Replace } else { row_modifier(modifiers) };
        cx.tab.editor.click(Some(subject), modifier);
        // The card made this selection: it does not need to follow it.
        state.last_anchor = cx.tab.editor.selection.anchor();
        cx.ctx.request_repaint();
        if double {
            go_to_selection(cx);
        }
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
    owner: Option<(PlacementSource, TagKey, u64)>,
    folders: HashMap<PlacementSource, (u64, Arc<[FolderInfo]>)>,
    /// The layer a single-list folder menu asked about, until its name or
    /// answer is given.
    pinned: Option<PlacementSource>,
}

impl FolderTools {
    fn folders_of(&mut self, generation: u64, source: PlacementSource, root: TagStruct<'_>) -> Arc<[FolderInfo]> {
        let kept = self.folders.entry(source).or_insert_with(|| (generation, document_folders(root).into()));
        if kept.0 == generation {
            return Arc::clone(&kept.1);
        }
        let folders = document_folders(root).into();
        *kept = (generation, Arc::clone(&folders));
        folders
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Naming {
    New,
    Rename,
}

/// The folder of `source`'s document that `member` is in, as its own folder
/// field says.
fn member_folder(root: TagStruct<'_>, model: &ScenarioModel, source: PlacementSource, member: SubjectRef) -> Option<usize> {
    let target = root.field(FOLDERS_BLOCK)?.as_block()?.definition().name();
    let (block_path, index) = selected_elements(root, model, source, &[member]).pop()?;
    let element_path = format!("{block_path}[{index}]");
    let element = root.field_path(&block_path)?.as_block()?.element(index)?;
    let field_path = element_folder_field(element, &element_path, target)?;
    let value = root.field_path(&field_path)?.value()?.block_index()?;
    usize::try_from(value).ok()
}

/// Resolve only subjects owned by the document containing the destination folder.
fn selected_elements(root: TagStruct<'_>, model: &ScenarioModel, source: PlacementSource, selection: &[SubjectRef]) -> Vec<(String, usize)> {
    selection.iter().filter_map(|subject| {
        let target = target_of(model, subject)?;
        if target.source != source {
            return None;
        }
        let path = subject_paths(model.game, subject.block_id()?, target.role)?.element_path(&subject.element_index()?);
        let (block, index) = path.rsplit_once('[')?;
        let index = index.strip_suffix(']')?.parse::<usize>().ok()?;
        root.field_path(block)?.as_block()?.element(index)?;
        Some((block.to_owned(), index))
    }).collect()
}

pub(super) fn owner_document<'a>(root: &'a TagFile, open: Option<&'a dyn OpenTagLookup>, model: &ScenarioModel, source: PlacementSource) -> Option<&'a TagFile> {
    if source == PlacementSource::Scenario {
        return Some(root);
    }
    let key = &model.layer(source).key;
    open?.open_tag(key.group, key.name.as_str())
}

pub(super) fn hold_owner(cx: &mut CardCx<'_, '_>, model: &ScenarioModel, source: PlacementSource) {
    if let Some(edit) = cx.edit.as_deref_mut() {
        let key = &model.layer(source).key;
        if !edit.out.hold_documents.contains(key) {
            edit.out.hold_documents.push(key.clone());
        }
    }
}

/// Submit `ops` as one labelled step, logging `what` on success (the
/// session logs a refusal).
fn submit(cx: &mut CardCx<'_, '_>, source: PlacementSource, label: &'static str, ops: DeferredOps, what: &str) -> bool {
    let queued = edit::submit_ops(cx, label, source, ops).is_ok();
    if queued {
        cx.log(LogLevel::Info, format!("{label}: {what}"));
    }
    queued
}

/// The folder tools over the Folders view (Halo 2 on): pick a folder, New
/// (under it), Rename, Delete (asks: move its contents up, or delete them
/// too), and Move the selection into it. Buttons only: nothing needs a
/// wheel or a middle button.
///
/// Without `toolbar`, only a name or a delete's answer while one is asked
/// for (the single list's folder menus ask for them).
fn draw_folder_tools(
    ui: &mut egui::Ui,
    cx: &mut CardCx<'_, '_>,
    model: &ScenarioModel,
    generation: u64,
    tools: &mut FolderTools,
    hidden_folders: &mut BTreeSet<String>,
    toolbar: bool,
) {
    if toolbar || (tools.naming.is_none() && tools.confirm.is_none()) {
        tools.pinned = None;
    }
    if !toolbar && tools.naming.is_none() && tools.confirm.is_none() {
        return;
    }
    let source = if let Some(source) = tools.pinned {
        source
    } else if GameSet::H4.contains(model.game) {
        cx.tab.editor.active_layer
    } else {
        cx.tab.editor.selection.anchor().and_then(|subject| target_of(model, &subject)).map_or(PlacementSource::Scenario, |target| target.source)
    };
    let owner = (source, model.layer(source).key.clone(), generation);
    if tools.owner.as_ref() != Some(&owner) {
        // Another layer, or its folders changed under the prompt: a
        // folder index picked before may name another folder now.
        tools.owner = Some(owner);
        tools.picked = None;
        tools.naming = None;
        tools.confirm = None;
        if tools.pinned.take().is_some() {
            return;
        }
    }
    let Some(tag) = owner_document(cx.page.tag, cx.edit.as_ref().and_then(|edit| edit.open_tags), model, source) else {
        if ui.add_enabled(cx.edit.is_some(), egui::Button::new("Load this layer's folders")).clicked() {
            hold_owner(cx, model, source);
        }
        return;
    };
    let root = tag.root();
    if root.field(FOLDERS_BLOCK).is_none() {
        note(ui, if model.game == GameId::HaloCe { "Halo CE keeps its folders in Sapien's preferences." } else { "This layer has no editor folders." });
        return;
    }
    let folders = tools.folders_of(generation, source, root);
    if tools.picked.is_some_and(|i| i >= folders.len()) {
        tools.picked = None;
    }
    let structural = card_refusal(cx, &[], true);
    let values = card_refusal(cx, &[], false);
    let picked_path = tools.picked.and_then(|i| folders.get(i)).map_or("(root)".to_owned(), |folder| folder.path.clone());
    if toolbar {
    ui.horizontal(|ui| {
        ui.label("Folder");
        ValueComboBox::from_id_salt(("scenario-hierarchy-folder", cx.page.key)).selected_text(picked_path.clone()).width(ui.available_width() - 4.0).show_ui(ui, |ui| {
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
        if icon_button(ui, ButtonIcon::NewFolder, &tip("New folder under the picked one", &structural), structural.is_none(), text_dark()).clicked() {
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
        let move_tip = tip(&format!("Move the selection in this layer into {picked_path}"), &values);
        if ui.add_enabled(values.is_none() && !cx.tab.editor.selection.is_empty(), egui::Button::new("Move selection here")).on_hover_text(move_tip).clicked() {
            let selected = selected_elements(root, model, source, cx.tab.editor.selection.subjects());
            let (ops, skipped) = move_to_folder_ops(root, &selected, tools.picked);
            for why in &skipped {
                cx.log(LogLevel::Warning, format!("Move to folder: {why}"));
            }
            if !ops.pending.is_empty() {
                let count = ops.pending.len();
                submit(cx, source, "Move to folder", ops, &format!("{count} element(s) into {picked_path}"));
            }
        }
    });
    }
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
                        if submit(cx, source, label, ops, &format!("\"{}\"", tools.text.trim())) {
                            // A folder hidden in the view stays hidden renamed,
                            // and so do the folders under it; a new folder
                            // shows, whatever was hidden by its name before.
                            let picked = tools.picked.and_then(|index| folders.get(index));
                            let under = |parent: Option<&FolderInfo>| {
                                parent.map_or_else(|| tools.text.trim().to_owned(), |parent| format!("{}/{}", parent.path, tools.text.trim()))
                            };
                            match (naming, picked) {
                                (Naming::Rename, Some(folder)) => {
                                    let to = under(folder.parent.and_then(|parent| folders.get(parent)));
                                    rename_hidden_folders(hidden_folders, &folder.path, &to);
                                }
                                (Naming::New, parent) => forget_hidden_folders(hidden_folders, &under(parent)),
                                (Naming::Rename, None) => {}
                            }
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
                        if submit(cx, source, "Delete folder", ops, &format!("{name} ({mode:?})")) {
                            tools.picked = None;
                            forget_hidden_folders(hidden_folders, &name);
                            if mode == FolderDelete::DeleteContents && elements > 0 {
                                // Its elements went: the selection would
                                // name the elements that moved into their
                                // places.
                                cx.tab.editor.select(Selection::new());
                            }
                        }
                    }
                    Err(why) => cx.log(LogLevel::Warning, format!("Delete folder: {why}")),
                }
            }
        });
    }
}

/// New Instance and Delete over the instance list (Sapien's hierarchy
/// buttons): New Instance creates the node's type with the palette's current
/// entry 2.5 units in front of the camera; Delete deletes the selection.
fn draw_instance_actions(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, model: &ScenarioModel, row: Option<&'static CatalogRow>) {
    let kind = match row.map(|row| row.kind) {
        Some(NodeKind::Objects(kind)) => Some(kind),
        _ => None,
    };
    let selected = cx.tab.editor.selection.subjects();
    let create_refused = card_refusal(cx, &[], true);
    let delete_refused = if selected.is_empty() { Some("nothing is selected".to_owned()) } else { card_refusal(cx, selected, true) };
    ui.horizontal(|ui| {
        let entries = kind.map_or(0, |kind| {
            let target = target_for_new(model, Category::of_object(kind), None, cx.tab.editor.active_layer);
            model.palettes.get(target.source, kind).len()
        });
        let new_why = match (kind, &create_refused) {
            (None, _) => Some("pick an object type's node".to_owned()),
            (_, Some(why)) => Some(why.clone()),
            (Some(_), None) if entries == 0 => Some("its palette is empty: add a tag in Edit Types".to_owned()),
            _ if cx.tab.flying().is_none() => Some("the flying camera is unavailable".to_owned()),
            _ => None,
        };
        let tooltip = new_why.as_ref().map_or_else(|| "New Instance: the current palette entry, in front of the camera".to_owned(), |why| format!("New Instance: {why}"));
        if ui.add_enabled(new_why.is_none(), egui::Button::new("New Instance")).on_hover_text(tooltip).clicked()
            && let Some(kind) = kind
            && let Some(camera) = cx.tab.flying()
        {
            let entry = match cx.tab.palettes.current_entry() {
                Some((current, index)) if current == kind && index < entries => index,
                _ => 0,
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
            let _ = edit::run(cx, action);
        }
        if entries == 0 && kind.is_some() && ui.small_button("Edit Types…").clicked() {
            if let Some(kind) = kind {
                cx.tab.palettes.set_current_entry(kind, None);
            }
            cx.reveal(palettes::PALETTES);
        }
        let tooltip = delete_refused.as_ref().map_or_else(|| format!("Delete the {} selected", cx.tab.editor.selection.len()), |why| format!("Delete: {why}"));
        if icon_button(ui, ButtonIcon::Remove, &tooltip, delete_refused.is_none(), text_dark()).clicked() {
            let action = edit::EditAction::Delete(cx.tab.editor.selection.subjects().to_vec());
            let _ = edit::run(cx, action);
        }
    });
}

fn card_refusal(cx: &CardCx<'_, '_>, subjects: &[SubjectRef], structural: bool) -> Option<String> {
    if !cx.tab.rows_ready() {
        return Some("the scenario is updating".to_owned());
    }
    edit::why_refused(cx, subjects, structural)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_subjects::SubjectBlockId;
    use blam_sim::tag_files::test_kits;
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

    fn model_and_listing(game: GameId, tag: TagFile) -> (ScenarioModel, Listing) {
        let path = "test";
        let kit = test_kits::documents(game, vec![(b"scnr", path, tag)]);
        let tags = kit.tags();
        let model = ScenarioModel::load(&tags, path).expect("a scenario model from the document");
        let listing = listing_from_model(&model, &tags, || false).expect("a listing from the model");
        (model, listing)
    }

    #[test]
    fn counts_are_the_documents_and_folders_sum_their_children() {
        let tag = sample();
        let (_, listing) = model_and_listing(GameId::Halo3, tag);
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
        let (_, listing) = model_and_listing(game, tag.clone());
        let table = read_subjects(tag.root(), game);
        let mut compared = 0;
        for row in catalog::rows(game) {
            let Some(id) = row.subject else { continue };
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
            let Some(kit) = test_kits::kit(game) else { continue };
            let tags = kit.tags();
            let tag = match tags.tag((b"scnr", path)) {
                Ok(tag) => tag,
                Err(error) => {
                    println!("{game:?} {path}: skipped, {error:?}");
                    continue;
                }
            };
            let model = ScenarioModel::load(&tags, path).expect("the kit scenario model");
            let listing = listing_from_model(&model, &tags, || false).expect("the kit scenario's hierarchy");
            let table = read_subjects(tag.root(), game);
            let mut compared = 0;
            for row in catalog::rows(game) {
                if let Some(id) = row.subject
                    && let Some(root) = table.block(id)
                    && model.layers[0].categories.contains(&root.row.category)
                    && !model.layers.iter().skip(1).any(|layer| layer.categories.contains(&root.row.category))
                    && !matches!(id, SubjectBlockId::Object(_))
                {
                    assert_eq!(listing.count(row.key), table.count(id), "{game:?} {path}: {:?} ({})", row.key, row.label);
                    compared += 1;
                }
            }
            let total: usize = catalog::rows(game).filter(|row| row.block(game).is_some()).map(|row| listing.count(row.key)).sum();
            println!("{game:?} {path}: {compared} nodes equal the subject table; {total} elements listed");
        }
    }

    #[test]
    fn a_nested_row_selects_its_index_per_hop_and_locates_back() {
        let tag = sample();
        let game = GameId::Halo3;
        let (model, listing) = model_and_listing(game, tag.clone());
        let start_points = &listing.entries["aspt"];
        assert_eq!(start_points.len(), 5);
        let third = &start_points[2];
        let expected = SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::SquadStartingLocation, ElementIndex::new(&[1, 0, 2]));
        assert_eq!(third.subject, Some(expected));
        assert_eq!(third.index_text(), "1/0/2");
        assert_eq!(
            selected_elements(tag.root(), &model, PlacementSource::Scenario, &[expected]),
            [("squads[1]/fire-teams[0]/starting locations".to_owned(), 2)]
        );
        // A placement row is its own index in its block.
        assert_eq!(listing.entries["scen"][3].subject, Some(SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: 3 }));
        // A squad is listed but selects nothing: the subject table has no squads.
        let squads = &listing.entries["sqad"];
        assert_eq!(squads.len(), 2);
        assert!(squads.iter().all(|entry| entry.subject.is_none()));
        // The control: past the end locates nothing.
        let past = SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::SquadStartingLocation, ElementIndex::new(&[1, 0, 5]));
        assert!(selected_elements(tag.root(), &model, PlacementSource::Scenario, &[past]).is_empty());
    }

    #[test]
    fn the_viewport_selection_opens_its_node_and_scrolls_to_it() {
        let game = GameId::Halo3;
        let mut state = HierarchyState::default();
        let subject = SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Vehicle, block_index: 1 };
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
    fn hiding_a_node_hides_its_object_types_and_showing_it_restores_them() {
        let game = GameId::Halo3;
        let mut state = HierarchyState::default();
        assert!(state.hidden_types(game).is_empty());
        state.set_hidden("scen", true);
        assert_eq!(state.hidden_types(game), [ObjectType::Scenery], "not the bipeds");
        state.set_hidden("scen", false);
        assert!(state.hidden_types(game).is_empty(), "showing it again restores them");
        state.set_hidden("obj ", true);
        let all = state.hidden_types(game);
        assert!(all.contains(&ObjectType::Scenery) && all.contains(&ObjectType::Biped), "a folder hides all under it");
        assert!(state.is_hidden(game, "bipd"));
        assert!(!state.is_hidden(game, "trvl"), "the control: Game Data is not under Objects");
    }

    #[test]
    fn child_rows_keep_their_own_indices_and_folder_target() {
        let game = GameId::Halo4;
        let mut root = fresh(game);
        let mut child = fresh(game);
        add(&mut root, "child scenarios", 1);
        let root = set_all(root, game, &[("child scenarios[0]/tag", "scnr:test_child")]);
        add(&mut child, "trigger volumes", 1);
        add(&mut child, "editor folders", 1);
        let kit = test_kits::documents(game, vec![(b"scnr", "test", root.clone()), (b"scnr", "test_child", child.clone())]);
        let tags = kit.tags();
        let model = ScenarioModel::load(&tags, "test").expect("scenario with child");
        let listing = listing_from_model(&model, &tags, || false).expect("hierarchy with child");
        let volume = SubjectRef::element(PlacementSource::Merged(0), SubjectBlockId::TriggerVolume, ElementIndex::new(&[0]));
        assert_eq!(listing.entries["trvl"][0].subject, Some(volume));
        assert!(selected_elements(root.root(), &model, PlacementSource::Scenario, &[volume]).is_empty());
        assert_eq!(selected_elements(child.root(), &model, PlacementSource::Merged(0), &[volume]), [("trigger volumes".to_owned(), 0)]);
    }

    #[test]
    fn find_filters_by_name_or_index_and_folders_group() {
        let (model, _) = model_and_listing(GameId::Halo3, sample());
        let entry = |i: u32, name: Option<&str>, folder: Option<&str>| Entry {
            subject: Some(SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: i }),
            source: PlacementSource::Scenario,
            position: ElementIndex::new(&[i]),
            name: name.map(str::to_owned),
            folder: folder.map(str::to_owned),
        };
        let entries = [entry(0, Some("crate_a"), Some("props")), entry(1, Some("Rock"), None), entry(2, None, Some("props"))];
        assert_eq!(list_lines(&model, &entries, "", false).rows, [Line::Entry(0), Line::Entry(1), Line::Entry(2)]);
        let rock = list_lines(&model, &entries, "ROCK", false);
        assert_eq!(rock.rows, [Line::Entry(1)]);
        assert_eq!(rock.subjects.get(&entries[1].subject.expect("Rock is selectable")), Some(&0));
        assert_eq!(list_lines(&model, &entries, "2", false).rows, [Line::Entry(2)]);
        assert!(list_lines(&model, &entries, "nothing", false).rows.is_empty(), "the control: no match lists nothing");
        assert_eq!(
            list_lines(&model, &entries, "", true).rows,
            [Line::Folder("(no folder)".to_owned()), Line::Entry(1), Line::Folder("props".to_owned()), Line::Entry(0), Line::Entry(2)]
        );
        for search in ["", "ROCK", "2", "nothing"] {
            for folders in [false, true] {
                let lines = list_lines(&model, &entries, search, folders);
                assert_eq!(lines.matches, lines.rows.iter().filter(|line| matches!(line, Line::Entry(_))).count());
            }
        }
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
    fn hidden_folders_follow_their_folder() {
        let folder = |name: &str, parent| EditorFolder { name: name.to_owned(), parent };
        let mut hidden = BTreeSet::from(["outer/inner".to_owned()]);
        let before = [folder("outer", None), folder("spare", None), folder("inner", Some(0))];
        assert_eq!(hidden_folder_indices(&before, &hidden), [2].into());
        // "spare" deleted: "inner" is now index 1, and still the hidden one.
        let after = [folder("outer", None), folder("inner", Some(0))];
        assert_eq!(hidden_folder_indices(&after, &hidden), [1].into());
        // Renaming its parent keeps it hidden; another folder starting with
        // the same letters isn't touched.
        hidden.insert("outermost".to_owned());
        rename_hidden_folders(&mut hidden, "outer", "shell");
        assert_eq!(hidden, BTreeSet::from(["shell/inner".to_owned(), "outermost".to_owned()]));
    }

    /// A hidden path left over once its folder is gone (deleted, or its
    /// rename undone) hides no folder that later takes the name; control:
    /// a hidden folder renamed still drops a stale path at its new name.
    #[test]
    fn a_stale_hidden_folder_hides_no_new_folder() {
        let mut hidden = BTreeSet::from(["cover".to_owned(), "cover/inner".to_owned(), "covered".to_owned()]);
        // Deleted: it and the folders under it forgotten, not its neighbour.
        forget_hidden_folders(&mut hidden, "cover");
        assert_eq!(hidden, BTreeSet::from(["covered".to_owned()]));
        // Undo left "crates" hidden; a hidden folder renamed to it now.
        hidden.insert("crates/old".to_owned());
        hidden.insert("props".to_owned());
        rename_hidden_folders(&mut hidden, "props", "crates");
        assert_eq!(hidden, BTreeSet::from(["covered".to_owned(), "crates".to_owned()]));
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
