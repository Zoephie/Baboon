//! C4 Properties (P1-F): the selected element's fields, read-only, through
//! the Tag Fields tab's own rows (`editor::draw_struct_fields_inline`), so a
//! placement, marker or volume reads exactly as it does there: the same
//! labels, block-index names, units, help and expert gate.
//!
//! - **What is shown.** One selected element: its rows. Several of one kind
//!   of block (the same block, or the same nested block under different
//!   parents, e.g. two squads' cells): the "Instances Selected: N" header and
//!   the anchor's rows, every field being common to them. Several of mixed
//!   kinds: the header only, as Sapien's multi-select keeps only the fields
//!   the selected structs share and two different blocks share none.
//! - **Identity, not position.** An element is read by its block path and
//!   index in the document every frame: one deleted from under the selection
//!   shows "no longer in the scenario", never the element that moved into its
//!   place (P3-B rewrites the selection through the edit's remap).
//! - **Read-only in P1.** The rows are drawn with the tab's field-edit
//!   context made read-only for the call: `editable` off, a view scope of its
//!   own, no row culling or Find filter from the Tag Fields pane, and any op
//!   a row queued thrown away while the pane's own queued ops are kept as they
//!   were. P3-E turns `editable` back on and fans edits out per element.
//! - **Sapien's custom rows** (object name, palette type, variant) show as a
//!   read-only summary over the rows, read from the document by field name.
//! - **Expert mode** is the editor's own preference (`FieldEditContext::
//!   expert_mode`): the card's header and Edit > Expert mode flip it on the
//!   context, and the pane stores it in preferences after the draw (a lead
//!   line, `notes-p1-f.md`). Baboon has no hex-integer display mode, so there
//!   is no Hex toggle yet (the plan's §5: P5).

use std::borrow::Cow;

use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId as EngineBlockId, row as subject_row};
use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, ToolbarMenu};
use crate::app::editor::{
    BlockLabeler, EditSinks, FieldEditContext, FieldScope, RowsView, clean_field_name,
    draw_struct_fields_inline, strip_node_indices,
};
use crate::app::model_preview::next::editor::selection::EditorTabState;
use crate::app::model_preview::next::editor::subjects::{ObjectType, SubjectRef, SubjectSource};
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: CardId::PROPERTIES,
    title: "Properties",
    icon: ButtonIcon::ToolInspect,
    games: GameSet::ALL,
    default_open: true,
    // Nothing can be selected before the level is shown.
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
};

/// The view scope the card's rows draw under: their widget ids are not the
/// Tag Fields pane's.
pub const PROPERTIES_SCOPE: &str = "scenario-properties";

/// The tallest the rows' scroll area grows before it scrolls.
const ROWS_MAX_HEIGHT: f32 = 480.0;

/// What the Expert toggle says on hover.
const EXPERT_HINT: &str = "Expert mode: show the fields the definitions hide, and (once editing arrives) edit the read-only ones. The editor's own setting.";

/// One selected element, as the card reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertiesTarget {
    /// An element of the scenario document.
    Element {
        /// The block's path in the document, every parent block with its
        /// element index (`scenery`, `squads[3]/cells`).
        block_path: String,
        index: usize,
    },
    /// A placement merged from another tag (a resource, a child scenario).
    Merged { label: String, lives_in: String },
    /// Something with no scenario element (a cluster).
    Other { label: String },
}

impl PropertiesTarget {
    /// An element of the document's block at `block_path`.
    pub fn element(block_path: impl Into<String>, index: usize) -> Self {
        PropertiesTarget::Element { block_path: block_path.into(), index }
    }

    /// Which kind of struct it is: the block path without its parents'
    /// indices (two squads' cells are one kind). `None` for a target with no
    /// element here.
    fn kind(&self) -> Option<Cow<'_, str>> {
        match self {
            PropertiesTarget::Element { block_path, .. } => Some(strip_node_indices(block_path)),
            _ => None,
        }
    }
}

/// What the card showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertiesPlan {
    /// Nothing is selected.
    Empty,
    /// The rows of one element: the only one selected, or the anchor of
    /// `selected` elements of one kind.
    Element { block_path: String, index: usize, selected: usize },
    /// The element shown is not in the document (deleted from under the
    /// selection, or never there).
    Missing { element_path: String, selected: usize },
    /// A merged placement: its fields live in another tag.
    Elsewhere { label: String, lives_in: String, selected: usize },
    /// Something with no scenario fields.
    Other { label: String, selected: usize },
    /// Elements of `kinds` different kinds: only the shared header.
    Mixed { selected: usize, kinds: usize },
}

/// The element at `index` of the block at `block_path` under `root`, if the
/// block has one there. A path that names no block, or an index past its
/// end, is `None` (never another element).
pub fn element_struct<'t>(root: TagStruct<'t>, block_path: &str, index: usize) -> Option<TagStruct<'t>> {
    root.field_path(block_path)?.as_block()?.element(index)
}

/// What the card shows for `targets` in the document under `root`, the
/// `anchor`th shown when several share a kind (the first without one).
pub fn plan_properties(root: TagStruct<'_>, targets: &[PropertiesTarget], anchor: Option<usize>) -> PropertiesPlan {
    let selected = targets.len();
    if selected == 0 {
        return PropertiesPlan::Empty;
    }
    if selected > 1 {
        let kinds: Vec<Option<Cow<'_, str>>> = targets.iter().map(PropertiesTarget::kind).collect();
        let first = &kinds[0];
        if first.is_none() || kinds.iter().any(|kind| kind != first) {
            let mut distinct: Vec<&Option<Cow<'_, str>>> = Vec::new();
            for kind in &kinds {
                // Targets with no element here are each their own kind.
                if kind.is_none() || !distinct.contains(&kind) {
                    distinct.push(kind);
                }
            }
            return PropertiesPlan::Mixed { selected, kinds: distinct.len() };
        }
    }
    let shown = &targets[anchor.filter(|&a| a < selected).unwrap_or(0)];
    match shown {
        PropertiesTarget::Element { block_path, index } => {
            if element_struct(root, block_path, *index).is_some() {
                PropertiesPlan::Element { block_path: block_path.clone(), index: *index, selected }
            } else {
                PropertiesPlan::Missing { element_path: format!("{block_path}[{index}]"), selected }
            }
        }
        PropertiesTarget::Merged { label, lives_in } => {
            PropertiesPlan::Elsewhere { label: label.clone(), lives_in: lives_in.clone(), selected }
        }
        PropertiesTarget::Other { label } => PropertiesPlan::Other { label: label.clone(), selected },
    }
}

/// Sapien's custom rows for a placement, read-only: its object name (the
/// `object names` entry its `name` indexes, or NONE), its type (the tag of
/// the palette entry its `type` indexes) and its variant. Only the rows the
/// element has; a nested block has no palette beside it, so no type.
pub fn custom_rows(root: TagStruct<'_>, block_path: &str, element: TagStruct<'_>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    // A block-index `name` (placements); a string or string_id `name`
    // (volumes, flags) reads no integer and has no such row.
    if let Some(name) = element.read_int_any("name") {
        let named = usize::try_from(name)
            .ok()
            .and_then(|i| root.field("object names")?.as_block()?.element(i))
            .and_then(|entry| entry.read_string("name").or_else(|| entry.read_string_id("name")));
        rows.push(("Object name", named.unwrap_or_else(|| "NONE".to_owned())));
    }
    if !block_path.contains('/')
        && let Some(kind) = element.read_int_any("type")
    {
        let palette = format!("{block_path} palette");
        let tag = usize::try_from(kind)
            .ok()
            .and_then(|i| root.field(&palette)?.as_block()?.element(i))
            .and_then(|entry| entry.read_tag_ref_path("name"));
        rows.push(("Type", tag.unwrap_or_else(|| "NONE".to_owned())));
    }
    if let Some(variant) = element
        .field("permutation data")
        .and_then(|field| field.as_struct())
        .and_then(|permutation| permutation.read_string_id("variant name"))
    {
        rows.push(("Variant", variant));
    }
    rows
}

/// Draw the card's contents for `targets` in `tag`, the tab's document, with
/// its field-edit context `edit`, read-only. What it showed.
pub(in crate::app) fn draw_properties(
    ui: &mut egui::Ui,
    tag: &TagFile,
    targets: &[PropertiesTarget],
    anchor: Option<usize>,
    edit: &mut FieldEditContext<'_>,
) -> PropertiesPlan {
    let root = tag.root();
    let plan = plan_properties(root, targets, anchor);
    let weak = ui.visuals().weak_text_color();
    let selected = targets.len();
    if selected > 1 {
        ui.label(egui::RichText::new(format!("Instances Selected: {selected}")).strong());
    }
    match &plan {
        PropertiesPlan::Empty => {
            ui.label(egui::RichText::new("Nothing selected: click an object in the view, or an element in the Hierarchy.").color(weak));
        }
        PropertiesPlan::Missing { element_path, .. } => {
            ui.label(egui::RichText::new(format!("The selected element ({element_path}) is no longer in the scenario.")).color(weak));
        }
        PropertiesPlan::Elsewhere { label, lives_in, .. } => {
            ui.label(egui::RichText::new(format!("{label} lives in {lives_in}: open that tag to see its fields.")).color(weak));
        }
        PropertiesPlan::Other { label, .. } => {
            ui.label(egui::RichText::new(format!("{label} has no scenario fields.")).color(weak));
        }
        PropertiesPlan::Mixed { kinds, .. } => {
            ui.label(egui::RichText::new(format!("{kinds} kinds of element are selected: they share no fields. Select one kind to see its fields.")).color(weak));
        }
        PropertiesPlan::Element { block_path, index, selected } => {
            let Some(element) = element_struct(root, block_path, *index) else {
                return plan;
            };
            let title = element_title(root, block_path, *index, edit);
            ui.label(egui::RichText::new(title).strong());
            if *selected > 1 {
                ui.label(egui::RichText::new("Showing the anchor's values; every field is common to the selection.").color(weak).small());
            }
            let custom = custom_rows(root, block_path, element);
            if !custom.is_empty() {
                egui::Grid::new(("scenario-properties-custom", edit.tag_key)).num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                    for (label, value) in custom {
                        ui.label(egui::RichText::new(label).color(weak));
                        ui.label(value);
                        ui.end_row();
                    }
                });
                ui.separator();
            }
            let element_path = format!("{block_path}[{index}]");
            egui::ScrollArea::vertical()
                .id_salt(("scenario-properties-rows", edit.tag_key))
                .max_height(ROWS_MAX_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| draw_rows_read_only(ui, element, &element_path, edit));
        }
    }
    plan
}

/// "<Block> · <the editor's element label>", e.g. "Scenery · 12. crate_small".
fn element_title(root: TagStruct<'_>, block_path: &str, index: usize, edit: &FieldEditContext<'_>) -> String {
    let field = root.field_path(block_path);
    let block_name = field.map_or_else(|| block_path.to_owned(), |field| clean_field_name(field.name()));
    let label = field.and_then(|field| field.as_block()).map(|block| BlockLabeler::new(edit, edit.names()).label(block_path, block, index));
    let mut title = block_name;
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    match label {
        Some(label) => format!("{title} · {label}"),
        None => format!("{title} · {index}"),
    }
}

/// The element's rows, as the Tag Fields tab draws a block element, with
/// `edit` read-only for the call and put back as it was after it.
fn draw_rows_read_only(ui: &mut egui::Ui, element: TagStruct<'_>, element_path: &str, edit: &mut FieldEditContext<'_>) {
    let nested_default = edit.rows.nested_default;
    let editable = std::mem::replace(&mut edit.editable, false);
    let view_scope = std::mem::replace(&mut edit.view_scope, PROPERTIES_SCOPE);
    // The pane's row heights, Find filter and marks are the Tag Fields
    // pane's: none of them apply to these rows.
    let rows = std::mem::replace(&mut edit.rows, RowsView { nested_default, ..RowsView::default() });
    let held = std::mem::take(&mut *edit.ops);
    draw_struct_fields_inline(ui, element, FieldScope { depth: 0, path_prefix: element_path }, edit);
    // Read-only: whatever a row queued goes; the pane's own ops come back.
    *edit.ops = held;
    edit.rows = rows;
    edit.view_scope = view_scope;
    edit.editable = editable;
}

/// The Expert toggle at the right of the card's header.
fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(edit) = cx.edit.as_deref_mut() else { return };
    let mut expert = edit.expert_mode;
    ui.baboon_checkbox(&mut expert, "Expert").on_hover_text(EXPERT_HINT);
    edit.expert_mode = expert;
}

/// Edit > Expert mode.
fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if !matches!(menu, ToolbarMenu::Edit) {
        return;
    }
    let Some(edit) = cx.edit.as_deref_mut() else { return };
    let mut expert = edit.expert_mode;
    ui.baboon_checkbox(&mut expert, "Expert mode").on_hover_text(EXPERT_HINT);
    if expert != edit.expert_mode {
        edit.expert_mode = expert;
        close_menu(ui);
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let (subjects, anchor) = cx.tab_state::<EditorTabState, _>(|state| {
        (state.selection.subjects().to_vec(), state.selection.anchor())
    });
    let anchor = anchor.and_then(|anchor| subjects.iter().position(|subject| *subject == anchor));
    let targets: Vec<PropertiesTarget> = subjects.iter().map(|subject| target_of(cx, subject)).collect();
    let tag = cx.tag;
    if let Some(edit) = cx.edit.as_deref_mut() {
        draw_properties(ui, tag, &targets, anchor, edit);
        return;
    }
    // No tab context (a headless view): rows drawn from the document alone.
    let mut sinks = EditSinks::default();
    let mut edit = FieldEditContext::read_only(&mut sinks, PROPERTIES_SCOPE, cx.tab_key);
    edit.game = cx.game;
    edit.group_tag = u32::from_be_bytes(*b"scnr");
    edit.root = Some(tag.root());
    draw_properties(ui, tag, &targets, anchor, &mut edit);
}

/// What the card reads for one selected subject.
fn target_of(cx: &CardCx<'_, '_>, subject: &SubjectRef) -> PropertiesTarget {
    let merged = |i: u16| -> String {
        cx.loaded
            .as_ref()
            .and_then(|loaded| loaded.level.scenario.merges.sources.get(usize::from(i)).map(|source| format!("{}.{}", source.path, source.group)))
            .unwrap_or_else(|| "another tag".to_owned())
    };
    match *subject {
        SubjectRef::Placement { source: SubjectSource::Merged(i), .. } | SubjectRef::Element { source: SubjectSource::Merged(i), .. } => {
            PropertiesTarget::Merged { label: subject.label(), lives_in: merged(i) }
        }
        SubjectRef::Cluster { .. } => PropertiesTarget::Other { label: subject.label() },
        SubjectRef::Placement { source: SubjectSource::Scenario, kind, block_index } => {
            match placement_block_path(cx.game, kind) {
                Some(block_path) => PropertiesTarget::element(block_path, block_index as usize),
                None => PropertiesTarget::Other { label: subject.label() },
            }
        }
        SubjectRef::Element { source: SubjectSource::Scenario, block, index } => {
            match element_block_path(cx.game, block, index) {
                Some((block_path, index)) => PropertiesTarget::element(block_path, index),
                None => PropertiesTarget::Other { label: subject.label() },
            }
        }
    }
}

/// The document block path of a scenario placement of `kind`: the engine
/// subject table's row for it (P1-E), the same `(block, palette)` names
/// `read_placements` reads.
fn placement_block_path(game: Option<GameId>, kind: ObjectType) -> Option<String> {
    let row = subject_row(game?, EngineBlockId::Object(kind))?;
    // A placement block is one hop from the root.
    (row.depth() == 1).then(|| row.block[0].to_owned())
}

/// The document block path and index of a marker, volume or AI element:
/// the engine subject table's row for its block id (P1-E), with the
/// parents' indices for a nested row (`squads[3]/spawn points`, 1).
fn element_block_path(game: Option<GameId>, block: EngineBlockId, index: ElementIndex) -> Option<(String, usize)> {
    let row = subject_row(game?, block)?;
    let path = row.element_path(&index); // "squads[3]/spawn points[1]"
    let (block_path, _) = path.rsplit_once('[')?;
    Some((block_path.to_owned(), index.own() as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::editor::field_display_meta;
    use crate::app::help::DefEntry;
    use crate::core::bundled::locate_definitions_root;
    use blam_tags::{StringIdData, TagFieldData, TagReferenceData};

    const STARTS: &str = "player starting locations";

    fn scenario() -> TagFile {
        TagFile::new(locate_definitions_root().join("halo3_mcc/scenario.json")).unwrap()
    }

    fn add(tag: &mut TagFile, block: &str, count: usize) {
        let mut root = tag.root_mut();
        let mut field = root.field_mut(block).unwrap();
        let mut block = field.as_block_mut().unwrap();
        for _ in 0..count {
            block.add_element();
        }
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        tag.root_mut().field_path_mut(path).unwrap_or_else(|| panic!("{path}")).set(value).unwrap();
    }

    /// One pass of the card over `targets`, wide enough that no label is
    /// cut: what it planned, every text it painted, and the paths of the
    /// pane's queued field edits after it (`queued` were queued before).
    fn draw(tag: &TagFile, targets: &[PropertiesTarget], expert: bool, queued: &[&str]) -> (PropertiesPlan, Vec<String>, Vec<String>) {
        let ctx = egui::Context::default();
        ctx.set_global_style(crate::app::ui_kit::style::foundation_style());
        let definitions = locate_definitions_root();
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        edit.game = Some(GameId::Halo3);
        edit.group_tag = u32::from_be_bytes(*b"scnr");
        edit.definitions_root = Some(definitions.as_path());
        edit.root = Some(tag.root());
        edit.docs = Some(docs());
        edit.expert_mode = expert;
        for path in queued {
            edit.ops.pending.extend(crate::app::editor::field_edit_ops(path, "1").pending);
        }
        let mut plan = None;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    plan = Some(draw_properties(ui, tag, targets, None, &mut edit));
                });
            },
        );
        let texts = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect();
        let pending = edit.ops.pending.iter().map(|edit| edit.path.clone()).collect();
        (plan.unwrap(), texts, pending)
    }

    /// The labels of the element's rows the editor shows: every named field,
    /// the hidden (`!`) ones only in expert mode.
    fn row_labels(tag: &TagFile, block: &str, index: usize, expert: bool) -> Vec<String> {
        let element = element_struct(tag.root(), block, index).unwrap();
        // The tag's own names have lost the schema's `!`: the definition's
        // entries carry it, as the pane's rows read it.
        let entries = docs().entries_for_struct(&element);
        let hidden_in_schema = |name: &str| {
            entries.iter().any(|entry| matches!(entry, DefEntry::Field { clean_name, hidden: true, .. } if clean_name == name))
        };
        element
            .fields()
            .filter_map(|field| {
                let meta = field_display_meta(field.name());
                let advanced = meta.advanced || hidden_in_schema(field.name());
                (!meta.label.is_empty() && (expert || !advanced)).then(|| meta.label.to_string())
            })
            .collect()
    }

    /// Halo 3's scenario definition docs, as the pane hands the card its
    /// edit context with them.
    fn docs() -> &'static crate::app::help::DefDocs {
        static DOCS: std::sync::OnceLock<crate::app::help::DefDocs> = std::sync::OnceLock::new();
        DOCS.get_or_init(|| crate::app::help::build_def_docs(&locate_definitions_root(), GameId::Halo3, "scenario"))
    }

    fn shown(texts: &[String], labels: &[String]) -> usize {
        labels.iter().filter(|label| texts.iter().any(|text| text.trim().eq_ignore_ascii_case(label))).count()
    }

    /// The rows shown are the element's fields, one each, by the editor's
    /// expert gate (Halo 3's `bsp index!` only in expert mode); an element
    /// deleted from under the selection shows none, not the next one's.
    #[test]
    fn rows_shown_are_the_elements_fields_and_a_deleted_element_shows_none() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 2);
        for expert in [false, true] {
            let labels = row_labels(&tag, STARTS, 1, expert);
            let (plan, texts, _) = draw(&tag, &[PropertiesTarget::element(STARTS, 1)], expert, &[]);
            assert_eq!(plan, PropertiesPlan::Element { block_path: STARTS.to_owned(), index: 1, selected: 1 });
            println!("expert {expert}: {} of {} rows shown", shown(&texts, &labels), labels.len());
            assert!(!labels.is_empty());
            assert_eq!(shown(&texts, &labels), labels.len(), "expert {expert}: {labels:?} in {texts:?}");
        }
        assert!(
            row_labels(&tag, STARTS, 1, false).len() < row_labels(&tag, STARTS, 1, true).len(),
            "expert mode shows the hidden field"
        );
        // Index 2 of two: gone. Nothing of element 1 (or 0) stands in.
        let labels = row_labels(&tag, STARTS, 1, true);
        let (plan, texts, _) = draw(&tag, &[PropertiesTarget::element(STARTS, 2)], true, &[]);
        assert_eq!(plan, PropertiesPlan::Missing { element_path: format!("{STARTS}[2]"), selected: 1 });
        assert_eq!(shown(&texts, &labels), 0, "{texts:?}");
    }

    /// Several of one block: the shared header and every field. Mixed
    /// blocks: the shared header only.
    #[test]
    fn a_multi_select_of_mixed_blocks_shows_only_the_shared_header() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 2);
        add(&mut tag, "scenery", 1);
        let labels = row_labels(&tag, STARTS, 0, false);
        let header = "Instances Selected: 2";

        let mixed = [PropertiesTarget::element("scenery", 0), PropertiesTarget::element(STARTS, 0)];
        let (plan, texts, _) = draw(&tag, &mixed, false, &[]);
        assert_eq!(plan, PropertiesPlan::Mixed { selected: 2, kinds: 2 });
        assert!(texts.iter().any(|text| text == header), "{texts:?}");
        assert_eq!(shown(&texts, &labels), 0, "{texts:?}");

        let same = [PropertiesTarget::element(STARTS, 0), PropertiesTarget::element(STARTS, 1)];
        let (plan, texts, _) = draw(&tag, &same, false, &[]);
        assert_eq!(plan, PropertiesPlan::Element { block_path: STARTS.to_owned(), index: 0, selected: 2 });
        assert!(texts.iter().any(|text| text == header), "{texts:?}");
        assert_eq!(shown(&texts, &labels), labels.len(), "{texts:?}");

        // One element alone has no header.
        let (_, texts, _) = draw(&tag, &same[..1], false, &[]);
        assert!(!texts.iter().any(|text| text.starts_with("Instances Selected")), "{texts:?}");
    }

    /// The kind ignores parents' indices: two squads' cells are one kind,
    /// cells and groups are two; a merged placement is a kind of its own.
    #[test]
    fn nested_elements_under_different_parents_are_one_kind() {
        let tag = scenario();
        let root = tag.root();
        let cells = [PropertiesTarget::element("squads[0]/cells", 0), PropertiesTarget::element("squads[1]/cells", 2)];
        // One kind: the anchor (absent here) is planned, not a mix.
        assert_eq!(plan_properties(root, &cells, Some(1)), PropertiesPlan::Missing { element_path: "squads[1]/cells[2]".to_owned(), selected: 2 });
        let mixed = [PropertiesTarget::element("squads[0]/cells", 0), PropertiesTarget::element("squads[0]/groups", 0)];
        assert_eq!(plan_properties(root, &mixed, None), PropertiesPlan::Mixed { selected: 2, kinds: 2 });
        let merged = PropertiesTarget::Merged { label: "scenery@1[0]".to_owned(), lives_in: "a.scenario_scenery_resource".to_owned() };
        assert_eq!(
            plan_properties(root, &[merged.clone(), merged.clone()], None),
            PropertiesPlan::Mixed { selected: 2, kinds: 2 }
        );
        assert_eq!(
            plan_properties(root, &[merged], None),
            PropertiesPlan::Elsewhere { label: "scenery@1[0]".to_owned(), lives_in: "a.scenario_scenery_resource".to_owned(), selected: 1 }
        );
        assert_eq!(plan_properties(root, &[], None), PropertiesPlan::Empty);
    }

    /// The custom rows read the entries the element indexes; a NONE name
    /// reads NONE, not the first name.
    #[test]
    fn custom_rows_name_the_object_its_type_and_variant() {
        let mut tag = scenario();
        add(&mut tag, "object names", 1);
        add(&mut tag, "scenery palette", 1);
        add(&mut tag, "scenery", 2);
        set(&mut tag, "object names[0]/name", TagFieldData::String("crate_a".to_owned()));
        set(
            &mut tag,
            "scenery palette[0]/name",
            TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((u32::from_be_bytes(*b"scen"), r"objects\props\crate".to_owned())),
            }),
        );
        set(&mut tag, "scenery[0]/name", TagFieldData::ShortBlockIndex(0));
        set(&mut tag, "scenery[0]/type", TagFieldData::ShortBlockIndex(0));
        set(&mut tag, "scenery[0]/permutation data/variant name", TagFieldData::StringId(StringIdData { string: "blue".to_owned() }));
        set(&mut tag, "scenery[1]/name", TagFieldData::ShortBlockIndex(-1));
        set(&mut tag, "scenery[1]/type", TagFieldData::ShortBlockIndex(-1));
        let root = tag.root();
        let first = custom_rows(root, "scenery", element_struct(root, "scenery", 0).unwrap());
        println!("{first:?}");
        assert!(first.contains(&("Object name", "crate_a".to_owned())), "{first:?}");
        assert!(first.iter().any(|(label, value)| *label == "Type" && value.contains(r"objects\props\crate")), "{first:?}");
        assert!(first.contains(&("Variant", "blue".to_owned())), "{first:?}");
        let second = custom_rows(root, "scenery", element_struct(root, "scenery", 1).unwrap());
        assert!(second.contains(&("Object name", "NONE".to_owned())), "{second:?}");
        assert!(second.contains(&("Type", "NONE".to_owned())), "{second:?}");
        // A player start has none of them.
        let mut starts = scenario();
        add(&mut starts, STARTS, 1);
        let root = starts.root();
        assert!(custom_rows(root, STARTS, element_struct(root, STARTS, 0).unwrap()).is_empty());
    }

    /// Read-only: the card queues nothing, and the edits the pane queued
    /// before it are still queued after it.
    #[test]
    fn the_card_queues_nothing_and_keeps_the_panes_queued_edits() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 1);
        let (_, _, pending) = draw(&tag, &[PropertiesTarget::element(STARTS, 0)], true, &["scenery[0]/scale"]);
        assert_eq!(pending, ["scenery[0]/scale"]);
        let (_, _, pending) = draw(&tag, &[PropertiesTarget::element(STARTS, 0)], true, &[]);
        assert!(pending.is_empty(), "{pending:?}");
    }

    /// A path naming no block, and an index past the end, read nothing.
    #[test]
    fn element_struct_never_reads_another_element() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 1);
        let root = tag.root();
        assert!(element_struct(root, STARTS, 0).is_some());
        assert!(element_struct(root, STARTS, 1).is_none());
        assert!(element_struct(root, "no such block", 0).is_none());
    }
}
