//! Properties: the selected element's fields through the Tag Fields tab's own rows (`editor::draw_struct_fields_inline`),
//! so a placement, marker or volume reads and edits exactly as it does there:
//! the same labels, block-index names, units, help, expert gate and undo.
//!
//! - **What is shown.** One selected element: its rows. Several of one kind
//!   of block (the same block, or the same nested block under different
//!   parents, e.g. two squads' cells): the "Instances Selected: N" header and
//!   the anchor's rows, every field being common to them. Several of mixed
//!   kinds: the header only, as Sapien's multi-select keeps only the fields
//!   the selected structs share and two different blocks share none.
//! - **Identity, not position.** An element is read by its block path and
//!   index in the document, again whenever that changes: one deleted from
//!   under the selection shows "no longer in the scenario", never the element
//!   that moved into its place.
//! - **Editing.** The rows are live when the tab's context is editable. One
//!   element: what a row queues goes to the pane with its own edits,
//!   coalesced as the Tag Fields tab's typing is. Several of one kind
//!   (`multiselect_update_object.cpp`): every edit a row queued under the
//!   anchor is copied to each other selected element ([`fan_out`]) and the
//!   lot is one labelled step (`edit::submit_ops`). A resource or child
//!   scenario's rows use that document's field paths and edit context.
//! - **Sapien's custom rows** over the field rows: the object name (a picker
//!   over `object names`, with New name; one element only, a name being one
//!   object's), the type (a picker over the palette), and the variant (a
//!   picker over the object's model's variants, read from the kit). Type and
//!   variant fan out like any row.
//! - **Expert mode** is the editor's own preference (`FieldEditContext::
//!   expert_mode`): the card's header and Edit > Expert mode flip it on the
//!   context, and the pane stores it in preferences after the draw. It
//!   unlocks the read-only fields here as in the Tag Fields tab.
//! - **Saving** is refused, not the edit: the toolbar's badge says why a
//!   scenario cannot be saved ([`note_unsaveable`], [`unsaveable`]).

use std::borrow::Cow;
use std::sync::Arc;

use blam_sim::effects::flare_world::FlareSourceKind;
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_subjects::{SubjectRef, row as subject_row};
use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};
use blam_tags_definitions::runtime::TagReference;
use eframe::egui;

use super::palettes::{PaletteKind, palette_kinds};
use super::{CardCx, CardDef, CardId, CardStates, GameSet, ToolbarMenu};
use crate::app::editor::{
    BlockLabeler, EditSinks, FieldEditContext, FieldScope, RowsView, clean_field_name,
    draw_struct_fields_inline, strip_node_indices,
};
use crate::app::model_preview::next::editor::edit;
use crate::app::model_preview::next::editor::facts::{SelectionFacts, SubjectFact};
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::next::host::level_tab::LevelTab;
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
use crate::core::document::ContentStamp;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockEdit, BlockOp, FunctionDataOp, PendingFieldEdit};

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: CardId::PROPERTIES,
    title: "Properties",
    icon: ButtonIcon::ToolInspect,
    games: GameSet::ALL,
    // Nothing can be selected before the level is shown.
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// The view scope the card's rows draw under: their widget ids are not the
/// Tag Fields pane's.
pub const PROPERTIES_SCOPE: &str = "scenario-properties";

/// What the Expert toggle says on hover.
const EXPERT_HINT: &str = "Expert mode: show the fields the definitions hide, and edit the read-only ones. The editor's own setting.";

/// The undo label of a multi-select row edit.
pub const EDIT_LABEL: &str = "Edit properties";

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
    /// An element of another tag (a resource, a child scenario).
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
    /// Its fields live in another tag.
    Elsewhere { label: String, lives_in: String, selected: usize },
    /// Something with no scenario fields.
    Other { label: String, selected: usize },
    /// Elements of `kinds` different kinds: only the shared header.
    Mixed { selected: usize, kinds: usize },
}

impl PropertiesPlan {
    /// How many elements are selected.
    fn selected(&self) -> usize {
        match self {
            PropertiesPlan::Empty => 0,
            PropertiesPlan::Element { selected, .. }
            | PropertiesPlan::Missing { selected, .. }
            | PropertiesPlan::Elsewhere { selected, .. }
            | PropertiesPlan::Other { selected, .. }
            | PropertiesPlan::Mixed { selected, .. } => *selected,
        }
    }
}

/// The element at `index` of the block at `block_path` under `root`, if the
/// block has one there. A path that names no block, or an index past its
/// end, is `None` (never another element).
pub fn element_struct<'t>(root: TagStruct<'t>, block_path: &str, index: usize) -> Option<TagStruct<'t>> {
    root.field_path(block_path)?.as_block()?.element(index)
}

/// What the card keeps between frames.
#[derive(Default)]
pub(super) struct PropertiesCardState {
    reading: Option<Kept>,
    /// What is typed as an object's new name.
    new_name: String,
}

/// A [`Reading`], and what it was made from.
struct Kept {
    facts: Arc<SelectionFacts>,
    anchor: Option<usize>,
    source: PlacementSource,
    stamp: ContentStamp,
    reading: Arc<Reading>,
}

/// The selection in one content of the document. Walks every selected
/// element, so it is made once per selection and content.
struct Reading {
    plan: PropertiesPlan,
    /// The element paths of the other selected elements that are still there:
    /// the targets of a [`fan_out`].
    others: Vec<String>,
}

impl Reading {
    fn of(root: TagStruct<'_>, targets: &[PropertiesTarget], anchor: Option<usize>) -> Self {
        let plan = plan_properties(root, targets, anchor);
        let mut others = Vec::new();
        if let PropertiesPlan::Element { block_path: shown, index: at, .. } = &plan {
            others.extend(targets.iter().filter_map(|target| match target {
                PropertiesTarget::Element { block_path, index }
                    if (block_path, index) != (shown, at) && element_struct(root, block_path, *index).is_some() =>
                {
                    Some(format!("{block_path}[{index}]"))
                }
                _ => None,
            }));
        }
        Reading { plan, others }
    }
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

/// Sapien's custom rows for a placement, as text: its object name (the
/// `object names` entry its `name` indexes, or NONE), its type (the tag of
/// the `palette` entry its type field indexes) and its variant. Only the
/// rows the element has; an element with no palette (a nested block, a
/// marker) has no type.
pub fn custom_rows(root: TagStruct<'_>, element: TagStruct<'_>, palette: Option<&PaletteKind>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    // A block-index `name` (placements); a string or string_id `name`
    // (volumes, flags) reads no integer and has no such row.
    if let Some(name) = element.read_int_any("name") {
        let named = usize::try_from(name).ok().and_then(|i| object_name(root, i));
        rows.push(("Object name", named.unwrap_or_else(|| "NONE".to_owned())));
    }
    if let Some(palette) = palette
        && let Some(kind) = element.read_int_any(palette.palette.index)
    {
        let tag = usize::try_from(kind)
            .ok()
            .and_then(|i| root.field(palette.palette.block)?.as_block()?.element(i))
            .and_then(|entry| entry.read_tag_ref_path(palette.palette.reference));
        rows.push(("Type", tag.unwrap_or_else(|| "NONE".to_owned())));
    }
    if let Some(variant) = element.field_path(VARIANT_FIELD).and_then(|field| field.value()).and_then(|value| match value {
        blam_tags::TagFieldData::StringId(id) | blam_tags::TagFieldData::OldStringId(id) => Some(id.string),
        _ => None,
    }) {
        rows.push(("Variant", variant));
    }
    rows
}

/// A placement's variant, from Halo 2 on (Halo CE picks a permutation by
/// number, an ordinary row).
pub const VARIANT_FIELD: &str = "permutation data/variant name";

/// The block of object names under `root`: the scenario's `object names`,
/// or a resource tag's own `names`.
fn names_block(root: TagStruct<'_>) -> &'static str {
    if root.field("object names").is_some() { "object names" } else { "names" }
}

/// `object names[i]`'s name: a string, or a string id from Reach on.
fn object_name(root: TagStruct<'_>, i: usize) -> Option<String> {
    let entry = root.field(names_block(root))?.as_block()?.element(i)?;
    entry.read_string("name").or_else(|| entry.read_string_id("name"))
}

/// The edits a row queued under the anchor `from` (an element path,
/// `scenery[3]`), each copied to every element of `to` (same kind, so the
/// same fields): Sapien's multi-select update. Field edits, block ops and
/// function data under the element are copied; anything else (none of the
/// scenario's rows makes it) stays the anchor's alone. The anchor's own ops
/// come first, as queued.
pub fn fan_out(ops: &DeferredOps, from: &str, to: &[String]) -> DeferredOps {
    let under = |path: &str| -> Option<usize> {
        let rest = path.strip_prefix(from)?;
        (rest.is_empty() || rest.starts_with('/')).then_some(from.len())
    };
    let moved = |path: &str, at: usize, target: &str| format!("{target}{}", &path[at..]);
    let mut out = ops.clone();
    for target in to.iter().filter(|target| target.as_str() != from) {
        for edit in &ops.pending {
            if let Some(at) = under(&edit.path) {
                out.pending.push(PendingFieldEdit { path: moved(&edit.path, at, target), input: edit.input.clone() });
            }
        }
        for op in &ops.block_ops {
            if let Some(at) = under(&op.path) {
                out.block_ops.push(BlockOp { path: moved(&op.path, at, target), kind: op.kind.clone() });
            }
        }
        for op in &ops.function_data_ops {
            if let Some(at) = under(&op.block_path) {
                out.function_data_ops.push(FunctionDataOp { block_path: moved(&op.block_path, at, target), data: op.data.clone() });
            }
        }
    }
    out
}

/// Append every op of `from` to `into`, each kind to its own list.
pub(in crate::app) fn merge_ops(into: &mut DeferredOps, from: DeferredOps) {
    // Destructured without `..`: a new kind of op fails to compile here
    // until it is carried along.
    let DeferredOps {
        pending,
        block_ops,
        index_targets,
        shader_ops,
        shader_param_ops,
        h2_shader_param_ops,
        model_variant_ops,
        function_data_ops,
        string_list_ops,
        objective_ops,
    } = from;
    into.pending.extend(pending);
    into.block_ops.extend(block_ops);
    if into.index_targets.is_none() {
        into.index_targets = index_targets;
    }
    into.shader_ops.extend(shader_ops);
    into.shader_param_ops.extend(shader_param_ops);
    into.h2_shader_param_ops.extend(h2_shader_param_ops);
    into.model_variant_ops.extend(model_variant_ops);
    into.function_data_ops.extend(function_data_ops);
    into.string_list_ops.extend(string_list_ops);
    into.objective_ops.extend(objective_ops);
}

/// The batch setting `field` (a path under each element) to `input` in
/// every element of `elements`.
pub fn set_field_ops(elements: &[String], field: &str, input: &str) -> DeferredOps {
    DeferredOps {
        pending: elements.iter().map(|element| PendingFieldEdit { path: format!("{element}/{field}"), input: input.to_owned() }).collect(),
        ..DeferredOps::default()
    }
}

/// The batch giving the placement at `element` a new object name `text`:
/// the name appended to `object names` and the placement's `name` set to
/// it, in one step. Refused when the text is empty, already a name (pick
/// it instead), or the block is full. The new entry's other fields keep
/// the block's defaults (Halo 3 on: `object_type` and
/// `scenario_datum_index` NONE).
pub fn new_object_name_ops(root: TagStruct<'_>, element: &str, text: &str) -> Result<DeferredOps, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("type the name first".to_owned());
    }
    let block = names_block(root);
    let names = root.field(block).and_then(|field| field.as_block()).ok_or("this tag has no object names")?;
    if let Some(i) = (0..names.len()).find(|&i| object_name(root, i).is_some_and(|name| name.eq_ignore_ascii_case(text))) {
        return Err(format!("\"{text}\" is already name {i}: pick it from the list"));
    }
    let len = names.len();
    let max = names.definition().max_count() as usize;
    if len >= max {
        return Err(format!("the tag holds {max} object names at most"));
    }
    // Field edits apply before block ops: the index is written first and
    // the name appended after it; appending moves no index.
    Ok(DeferredOps {
        pending: vec![PendingFieldEdit { path: format!("{element}/name"), input: len.to_string() }],
        block_ops: vec![BlockOp {
            path: block.to_owned(),
            kind: BlockEdit::GrowAndSet { len: len + 1, index: len, field: "name".to_owned(), input: text.to_owned(), fill: None },
        }],
        ..DeferredOps::default()
    })
}

/// What the card drew and asks for.
pub struct PropertiesDrawn {
    /// What the field rows queued, already copied to every other selected
    /// element when several are.
    pub row_ops: DeferredOps,
    /// Whether `row_ops` were fanned out to other elements (one labelled
    /// step) rather than the anchor's alone (coalesced with the pane's).
    pub fanned: bool,
    /// The custom rows' edits, each its own labelled step.
    pub actions: Vec<(&'static str, DeferredOps)>,
}

type VariantLookup<'a> = dyn FnMut(&TagReference) -> Option<Arc<[Arc<str>]>> + 'a;

/// What the custom rows take from beside the document.
struct RowSources<'a> {
    /// The object tag that all selected placements place, if it is one.
    definition: Option<&'a TagReference>,
    /// Its variants' names; `None` while they are read.
    variants: &'a mut VariantLookup<'a>,
    new_name: &'a mut String,
}

/// Draw the card's contents for `reading`, made from `tag`, the tab's
/// document, with its field-edit context `edit`: editable when the context
/// is, read-only otherwise. `palettes` are the game's (for the type row). The
/// edits it made, which the caller hands to the edit session; the pane's own
/// queued ops are left as they were.
fn draw_properties(
    ui: &mut egui::Ui,
    tag: &TagFile,
    reading: &Reading,
    palettes: &[PaletteKind],
    sources: RowSources<'_>,
    edit: &mut FieldEditContext<'_>,
) -> PropertiesDrawn {
    let root = tag.root();
    let Reading { plan, others } = reading;
    let mut drawn = PropertiesDrawn { row_ops: DeferredOps::default(), fanned: false, actions: Vec::new() };
    let weak = ui.visuals().weak_text_color();
    let selected = plan.selected();
    if selected > 1 {
        ui.label(egui::RichText::new(format!("Instances Selected: {selected}")).strong());
    }
    match plan {
        PropertiesPlan::Empty => {
            ui.label(egui::RichText::new("Nothing selected: click an object in the view, or an element in the Hierarchy.").color(weak));
        }
        PropertiesPlan::Missing { element_path, .. } => {
            ui.label(egui::RichText::new(format!("The selected element ({element_path}) is no longer in the scenario.")).color(weak));
        }
        PropertiesPlan::Elsewhere { label, lives_in, .. } => {
            ui.label(egui::RichText::new(format!("{label} lives in {lives_in}.")).color(weak));
        }
        PropertiesPlan::Other { label, .. } => {
            ui.label(egui::RichText::new(format!("{label} has no scenario fields.")).color(weak));
        }
        PropertiesPlan::Mixed { kinds, .. } => {
            ui.label(egui::RichText::new(format!("{kinds} kinds of element are selected: they share no fields. Select one kind to see its fields.")).color(weak));
        }
        PropertiesPlan::Element { block_path, index, selected } => {
            let Some(element) = element_struct(root, block_path, *index) else {
                return drawn;
            };
            let element_path = format!("{block_path}[{index}]");
            let editable = edit.editable;
            let title = element_title(root, block_path, *index, edit);
            ui.label(egui::RichText::new(title).strong());
            if *selected > 1 {
                let note = if editable {
                    format!("Showing the anchor's values; an edit is made to all {} selected.", others.len() + 1)
                } else {
                    "Showing the anchor's values; every field is common to the selection.".to_owned()
                };
                ui.label(egui::RichText::new(note).color(weak).small());
            }
            let palette = (!block_path.contains('/')).then(|| palettes.iter().find(|palette| palette.block == block_path.as_str())).flatten();
            let rows = custom_rows(root, element, palette);
            if !rows.is_empty() {
                if editable {
                    drawn.actions = draw_custom_rows_editable(ui, root, element, &element_path, others, palette, sources, edit);
                } else {
                    egui::Grid::new("scenario-properties-custom").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                        for (label, value) in rows {
                            ui.label(egui::RichText::new(label).color(weak));
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                }
                ui.separator();
            }
            // The card scrolls its whole body, so the rows take what height
            // they need rather than a box of their own inside it.
            let queued = draw_rows(ui, element, &element_path, editable, edit);
            if editable && !others.is_empty() && !queued.is_empty() {
                drawn.row_ops = fan_out(&queued, &element_path, others);
                drawn.fanned = true;
            } else if editable {
                drawn.row_ops = queued;
            }
        }
    }
    drawn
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

/// The element's rows, as the Tag Fields tab draws a block element, under
/// the card's own view scope and with the pane's row culling, Find filter
/// and marks set aside, all put back after. What the rows queued, taken out
/// of the context (the pane's own queued ops stay as they were); nothing
/// when not `editable`, the rows then drawn read-only.
fn draw_rows(ui: &mut egui::Ui, element: TagStruct<'_>, element_path: &str, editable: bool, edit: &mut FieldEditContext<'_>) -> DeferredOps {
    let nested_default = edit.rows.nested_default;
    let still_editable = editable && edit.editable;
    let was_editable = std::mem::replace(&mut edit.editable, still_editable);
    let view_scope = std::mem::replace(&mut edit.view_scope, PROPERTIES_SCOPE);
    // The pane's row heights, Find filter and marks are the Tag Fields
    // pane's: none of them apply to these rows.
    let rows = std::mem::replace(&mut edit.rows, RowsView { nested_default, ..RowsView::default() });
    let held = std::mem::take(&mut *edit.ops);
    draw_struct_fields_inline(ui, element, FieldScope { depth: 0, path_prefix: element_path }, edit);
    let queued = std::mem::replace(&mut *edit.ops, held);
    edit.rows = rows;
    edit.view_scope = view_scope;
    edit.editable = was_editable;
    if editable { queued } else { DeferredOps::default() }
}

/// The custom rows, live: object name (one element only), type and
/// variant (to every element of `others` too). Each change is one action.
#[allow(clippy::too_many_arguments, reason = "the owner, anchor, and other selected rows have distinct roles in these edits")]
fn draw_custom_rows_editable(
    ui: &mut egui::Ui,
    root: TagStruct<'_>,
    element: TagStruct<'_>,
    element_path: &str,
    others: &[String],
    palette: Option<&PaletteKind>,
    sources: RowSources<'_>,
    edit: &mut FieldEditContext<'_>,
) -> Vec<(&'static str, DeferredOps)> {
    let RowSources { definition, variants, new_name } = sources;
    let mut actions = Vec::new();
    let weak = ui.visuals().weak_text_color();
    let all: Vec<String> = std::iter::once(element_path.to_owned()).chain(others.iter().cloned()).collect();
    // A grid's cell takes the whole card's width for its own, its label's
    // included: each control is as wide as the labels leave it.
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_width = ["Object name", "Type", "Variant"]
        .map(|label| ui.painter().layout_no_wrap(label.to_owned(), font.clone(), weak).size().x)
        .into_iter()
        .fold(0.0, f32::max);
    let width = (ui.available_width() - label_width - CUSTOM_ROW_GAP).max(40.0);
    egui::Grid::new("scenario-properties-custom").num_columns(2).spacing([CUSTOM_ROW_GAP, 4.0]).show(ui, |ui| {
        // The object name.
        if let Some(name) = element.read_int_any("name") {
            ui.label(egui::RichText::new("Object name").color(weak));
            let current = usize::try_from(name).ok();
            let shown = current.and_then(|i| object_name(root, i)).unwrap_or_else(|| "NONE".to_owned());
            if others.is_empty() {
                ui.vertical(|ui| {
                    let count = root.field(names_block(root)).and_then(|f| f.as_block()).map_or(0, |b| b.len());
                    egui::ComboBox::from_id_salt("scenario-properties-name").selected_text(shown).width(width).truncate().show_ui(ui, |ui| {
                        if ui.selectable_label(current.is_none(), "NONE").clicked() {
                            actions.push(("Name object", set_field_ops(&all, "name", "-1")));
                        }
                        for i in 0..count {
                            let text = format!("{i}. {}", object_name(root, i).unwrap_or_default());
                            if ui.selectable_label(current == Some(i), text).clicked() && current != Some(i) {
                                actions.push(("Name object", set_field_ops(&all, "name", &i.to_string())));
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let field = ui.add(egui::TextEdit::singleline(new_name).hint_text("New name").desired_width(width - 56.0));
                        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        let typed = !new_name.trim().is_empty();
                        if ui.add_enabled(typed, egui::Button::new("Name")).clicked() || (enter && typed) {
                            match new_object_name_ops(root, element_path, new_name) {
                                Ok(ops) => {
                                    actions.push(("Name object", ops));
                                    new_name.clear();
                                }
                                Err(why) => {
                                    if let Some(status) = edit.status.as_deref_mut() {
                                        *status = crate::app::Status::error(format!("New name refused: {why}"));
                                    }
                                }
                            }
                        }
                    });
                });
            } else {
                let _ = ui.label(shown).on_hover_text("An object name is one object's: select a single object to name it.");
            }
            ui.end_row();
        }
        // The type.
        if let Some(palette) = palette
            && let Some(kind) = element.read_int_any(palette.palette.index)
        {
            ui.label(egui::RichText::new("Type").color(weak));
            let entries = root.field(palette.palette.block).and_then(|field| field.as_block());
            let count = entries.as_ref().map_or(0, |block| block.len());
            let current = usize::try_from(kind).ok();
            let path = |i: usize| {
                let entry = entries.as_ref().and_then(|block| block.element(i));
                entry.and_then(|entry| entry.read_tag_ref_path(palette.palette.reference)).filter(|path| !path.is_empty()).unwrap_or_else(|| "NONE".to_owned())
            };
            let _ = egui::ComboBox::from_id_salt("scenario-properties-type")
                .selected_text(current.map_or("NONE".to_owned(), path))
                .width(width).truncate()
                .show_ui(ui, |ui| {
                    for i in 0..count {
                        if ui.selectable_label(current == Some(i), format!("{i}. {}", path(i))).clicked() && current != Some(i) {
                            actions.push(("Set type", set_field_ops(&all, palette.palette.index, &i.to_string())));
                        }
                    }
                })
                .response
                .on_hover_text("The palette entry it places (Edit Types adds more)");
            ui.end_row();
        }
        // The variant.
        if let Some(variant) = custom_rows(root, element, None).into_iter().find(|(label, _)| *label == "Variant").map(|(_, value)| value) {
            ui.label(egui::RichText::new("Variant").color(weak));
            let shown = if variant.is_empty() { "default".to_owned() } else { variant.clone() };
            if let Some(object) = definition.filter(|object| !object.is_none()) {
                let response = egui::ComboBox::from_id_salt("scenario-properties-variant").selected_text(shown).width(width).truncate().show_ui(ui, |ui| {
                    if ui.selectable_label(variant.is_empty(), "default").clicked() && !variant.is_empty() {
                        actions.push(("Set variant", set_field_ops(&all, VARIANT_FIELD, "")));
                    }
                    let Some(names) = variants(object) else {
                        ui.label(egui::RichText::new("Reading the model's variants…").weak());
                        return;
                    };
                    for name in names.iter() {
                        if ui.selectable_label(**name == *variant, &**name).clicked() && **name != *variant {
                            actions.push(("Set variant", set_field_ops(&all, VARIANT_FIELD, name)));
                        }
                    }
                    if names.is_empty() {
                        ui.label(egui::RichText::new("The object's model has no variants.").weak());
                    }
                });
                let _ = response.response.on_hover_text("The model's variant this object is created with");
            } else {
                let why = if others.is_empty() { "the object has no type" } else { "the selected objects are of different types" };
                let _ = ui.label(shown).on_hover_text(format!("Edit the variant name in the rows below: {why}."));
            }
            ui.end_row();
        }
    });
    actions
}

/// Notes why the tab's scenario cannot be saved (`None`: it can). The page
/// asks `core::document::value::unsaveable_reason`, which knows the tag
/// entry's location as well as the tag.
pub fn note_unsaveable(tab: &mut LevelTab, reason: Option<&'static str>) {
    tab.cards.unsaveable = reason;
}

/// Why the tab's scenario cannot be saved, as last noted: the toolbar's
/// badge.
pub fn unsaveable(tab: &LevelTab) -> Option<&'static str> {
    tab.cards.unsaveable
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
    if !cx.tab.rows_ready() {
        super::note(ui, "Waiting for the level's rows to catch up…");
        return;
    }
    effect_flares(ui, cx);
    let target = cx.tab.editor.selection.anchor()
        .and_then(|anchor| cx.facts.subjects.iter().find(|fact| fact.subject == anchor))
        .and_then(|fact| fact.target.clone());
    let source = target.as_ref().map_or(PlacementSource::Scenario, |target| target.source);
    let document = if let Some(target) = target.as_ref().filter(|target| target.source != PlacementSource::Scenario) {
        let key = &target.key;
        let document = cx.edit.as_deref().and_then(|edit| edit.open_tags).and_then(|open| {
            let extension = blam_tags::paths::group_tag_to_extension(key.group)?;
            open.open_document(extension, key.name.as_str())
        });
        let Some(document) = document else {
            if let Some(edit) = cx.edit.as_deref_mut().filter(|edit| edit.editable && edit.open_tags.is_some()) {
                super::note(ui, format!("Loading fields from {}…", key.name));
                edit.out.hold_documents.push(key.clone());
            } else {
                super::note(ui, format!("Fields from {} are unavailable.", key.name));
            }
            return;
        };
        Some(document)
    } else {
        None
    };
    let (tag, stamp) = document.as_ref().map_or((cx.page.tag.as_ref(), cx.page.stamp), |document| {
        let (document_id, revision) = document.revision;
        (document.tag, ContentStamp { document: document_id, revision })
    });
    let group = target.as_ref().map_or(u32::from_be_bytes(*b"scnr"), |target| target.key.group);
    let reading = reading(cx, source, tag, stamp);
    let palettes = cx.game().map(palette_kinds).unwrap_or_default();
    let (shown, facts) = (cx.shown(), Arc::clone(&cx.facts));
    let (tags, game) = (cx.page.tags, cx.page.game);
    let CardStates { lists, properties, .. } = &mut cx.tab.cards;
    if let Some(shown) = &shown {
        lists.follow(shown);
    }
    let sources = RowSources {
        definition: facts.definition.as_ref(),
        variants: &mut |object| lists.variants(&cx.ctx, tags, object),
        new_name: &mut properties.new_name,
    };
    let Some(edit) = cx.edit.as_deref_mut() else {
        // Nothing can be written now: rows drawn from the document alone,
        // read-only.
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, PROPERTIES_SCOPE, cx.page.key);
        edit.game = game;
        edit.group_tag = group;
        edit.root = Some(tag.root());
        draw_properties(ui, tag, &reading, &palettes, sources, &mut edit);
        return;
    };
    let drawn = if let Some(document) = document.as_ref() {
        let mut sinks = EditSinks::default();
        let mut fields = FieldEditContext::read_only(&mut sinks, PROPERTIES_SCOPE, &document.key);
        fields.kit = edit.kit;
        fields.root = Some(tag.root());
        fields.group_tag = group;
        fields.game = game;
        fields.document_revision = document.revision;
        fields.definitions_root = edit.definitions_root;
        fields.names = edit.names;
        fields.tags_root = edit.tags_root;
        fields.kit_layout = edit.kit_layout;
        fields.open_tags = edit.open_tags;
        fields.tags = edit.tags;
        fields.thumbnails = edit.thumbnails;
        fields.editable = edit.editable;
        fields.structure_locked = edit.structure_locked;
        fields.expert_mode = edit.expert_mode;
        fields.status = edit.status.as_deref_mut();
        fields.buffers = &mut *edit.buffers;
        fields.out = &mut *edit.out;
        ui.push_id(stamp.document, |ui| draw_properties(ui, tag, &reading, &palettes, sources, &mut fields)).inner
    } else {
        draw_properties(ui, tag, &reading, &palettes, sources, edit)
    };
    if (drawn.fanned || source != PlacementSource::Scenario) && !drawn.row_ops.is_empty() {
        let _ = edit::submit_ops(cx, EDIT_LABEL, source, drawn.row_ops);
    } else if source == PlacementSource::Scenario && let Some(edit) = cx.edit.as_deref_mut() {
        // One element: with the pane's own edits, coalesced as typing in
        // the Tag Fields tab is.
        merge_ops(edit.ops, drawn.row_ops);
    }
    for (label, ops) in drawn.actions {
        let _ = edit::submit_ops(cx, label, source, ops);
    }
}

fn effect_flares(ui: &mut egui::Ui, cx: &CardCx<'_, '_>) {
    if !GameSet::H4.admits(cx.game()) || cx.facts.subjects.is_empty() {
        return;
    }
    let Some(shown) = &cx.tab.shown else { return };
    let mut flares = shown.world.sim.effects.flares.iter().filter(|flare| {
        flare.source == FlareSourceKind::Effect
            && flare.object.is_some_and(|object| cx.facts.subjects.iter().any(|fact| fact.object == Some(object)))
    }).peekable();
    if flares.peek().is_some() {
        egui::CollapsingHeader::new("Active effect flares").show(ui, |ui| {
            for flare in flares {
                let path = &flare.definition.tag.path;
                ui.label(super::leaf(path)).on_hover_text(path.as_str());
            }
        });
    }
}

/// The gap between the object rows' labels and their controls.
const CUSTOM_ROW_GAP: f32 = 12.0;

/// The selection as the document has it now.
fn reading(cx: &mut CardCx<'_, '_>, source: PlacementSource, tag: &TagFile, stamp: ContentStamp) -> Arc<Reading> {
    let anchor = cx.tab.editor.selection.anchor();
    let anchor = anchor.and_then(|anchor| cx.facts.subjects.iter().position(|fact| fact.subject == anchor));
    let kept = &cx.tab.cards.properties.reading;
    if let Some(kept) = kept.as_ref().filter(|kept| Arc::ptr_eq(&kept.facts, &cx.facts) && kept.anchor == anchor && kept.source == source && kept.stamp == stamp) {
        return Arc::clone(&kept.reading);
    }
    let shown = cx.shown();
    let targets: Vec<PropertiesTarget> = cx.facts.subjects.iter().map(|fact| target_of(source, cx.game(), shown.as_deref(), fact)).collect();
    let reading = Arc::new(Reading::of(tag.root(), &targets, anchor));
    let facts = Arc::clone(&cx.facts);
    cx.tab.cards.properties.reading = Some(Kept { facts, anchor, source, stamp, reading: Arc::clone(&reading) });
    reading
}

/// What the card reads for one selected subject.
fn target_of(owner: PlacementSource, game: Option<GameId>, shown: Option<&ShownLevel>, fact: &SubjectFact) -> PropertiesTarget {
    let subject = &fact.subject;
    let other = || PropertiesTarget::Other { label: subject.label() };
    match subject {
        // Its number says that the game made the row, not a tag.
        SubjectRef::Placement { block_index, .. } if u16::try_from(*block_index).is_err() => return other(),
        SubjectRef::Placement { .. } | SubjectRef::Element { .. } | SubjectRef::Cluster { .. } => {}
    }
    match fact.target.as_ref().map(|target| target.source).or_else(|| subject.source()) {
        None => other(),
        Some(source) if source == owner => {
            // An element made a moment ago is in the document and not yet in
            // the level: its path is the subject table's then.
            let path = fact.path.as_deref().map(Cow::Borrowed).or_else(|| {
                if source != PlacementSource::Scenario {
                    return None;
                }
                let row = subject_row(game?, subject.block_id()?)?;
                Some(Cow::Owned(row.element_path(&subject.element_index()?)))
            });
            path.as_deref().and_then(split_element_path).map_or_else(other, |(block_path, index)| PropertiesTarget::element(block_path, index))
        }
        Some(source) => {
            let lives_in = shown.map_or_else(
                || "another tag".to_owned(),
                |shown| {
                    let key = fact.target.as_ref().map(|target| &target.key)
                        .or_else(|| shown.level.scenario.layers.get(source.layer()).map(|layer| &layer.key));
                    key.map_or_else(
                        || "another tag".to_owned(),
                        |key| format!("{}.{}", key.name, blam_tags::paths::group_tag_to_extension(key.group).unwrap_or("tag")),
                    )
                },
            );
            PropertiesTarget::Merged { label: fact.name.to_string(), lives_in }
        }
    }
}

/// The block path and index of an element path: `squads[3]/spawn points[1]`
/// is element 1 of `squads[3]/spawn points`.
fn split_element_path(path: &str) -> Option<(&str, usize)> {
    let (block_path, index) = path.strip_suffix(']')?.rsplit_once('[')?;
    Some((block_path, index.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_placement::ObjectType;

    use super::*;
    use crate::app::editor::field_display_meta;
    use crate::app::help::DefEntry;
    use crate::core::bundled::locate_definitions_root;
    use blam_tags::{StringIdData, TagFieldData, TagReferenceData};

    const STARTS: &str = "player starting locations";

    fn scenario() -> TagFile {
        TagFile::new(locate_definitions_root().join("halo3_mcc/scenario.json")).unwrap()
    }

    #[test]
    fn a_resource_selection_uses_its_own_field_path() {
        use blam_sim::scenario::scenario_edit::{TagRole, WriteTarget};
        use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId};
        use blam_tags::{StoreId, TagKey, TagName};

        let source = PlacementSource::Merged(1);
        let fact = SubjectFact {
            subject: SubjectRef::element(source, SubjectBlockId::PlayerStartingLocation, ElementIndex::new(&[1])),
            object: None,
            name: Arc::from("Start 1"),
            target: Some(WriteTarget {
                source,
                key: TagKey { store: StoreId::of(std::path::Path::new("."), None, None), group: u32::from_be_bytes(*b"scnr"), name: TagName::new("child") },
                role: TagRole::Scenario,
                editing_bsp: None,
            }),
            path: Some(Arc::from("player starting locations[1]")),
        };
        assert_eq!(target_of(source, Some(GameId::Halo4), None, &fact), PropertiesTarget::element(STARTS, 1));
        assert!(matches!(target_of(PlacementSource::Scenario, Some(GameId::Halo4), None, &fact), PropertiesTarget::Merged { .. }));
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

    /// The card's contents with nothing read from beside the document.
    fn draw_with(ui: &mut egui::Ui, tag: &TagFile, reading: &Reading, palettes: &[PaletteKind], edit: &mut FieldEditContext<'_>) -> PropertiesDrawn {
        let sources = RowSources { definition: None, variants: &mut |_| None, new_name: &mut String::new() };
        draw_properties(ui, tag, reading, palettes, sources, edit)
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
                    let palettes = palette_kinds(GameId::Halo3);
                    let reading = Reading::of(tag.root(), targets, None);
                    draw_with(ui, tag, &reading, &palettes, &mut edit);
                    plan = Some(reading.plan);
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
        let scenery = super::super::palettes::palette_of(GameId::Halo3, ObjectType::Scenery);
        let first = custom_rows(root, element_struct(root, "scenery", 0).unwrap(), scenery.as_ref());
        println!("{first:?}");
        assert!(first.contains(&("Object name", "crate_a".to_owned())), "{first:?}");
        assert!(first.iter().any(|(label, value)| *label == "Type" && value.contains(r"objects\props\crate")), "{first:?}");
        assert!(first.contains(&("Variant", "blue".to_owned())), "{first:?}");
        let second = custom_rows(root, element_struct(root, "scenery", 1).unwrap(), scenery.as_ref());
        assert!(second.contains(&("Object name", "NONE".to_owned())), "{second:?}");
        assert!(second.contains(&("Type", "NONE".to_owned())), "{second:?}");
        // A player start has none of them.
        let mut starts = scenario();
        add(&mut starts, STARTS, 1);
        let root = starts.root();
        assert!(custom_rows(root, element_struct(root, STARTS, 0).unwrap(), None).is_empty());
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

    /// Apply `ops` as the pane would, with the definitions' index targets.
    fn apply(tag: TagFile, mut ops: DeferredOps) -> TagFile {
        let mut doc = crate::core::document::TagDocument::clean(tag);
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(GameId::Halo3), false));
        let applied = crate::core::document::apply::apply_deferred_ops(&mut doc, ops, "test", Some(GameId::Halo3));
        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
        doc.tag().clone()
    }

    fn scale(tag: &TagFile, i: usize) -> f32 {
        match tag.root().field_path(&format!("scenery[{i}]/object data/scale")).unwrap().value().unwrap() {
            TagFieldData::Real(v) => v,
            other => panic!("{other:?}"),
        }
    }

    /// An edit a row queued under the anchor is made to every selected
    /// element, and to no other.
    #[test]
    fn a_multi_select_edit_writes_every_selected_element_and_no_other() {
        let mut tag = scenario();
        add(&mut tag, "scenery", 4);
        let before: Vec<f32> = (0..4).map(|i| scale(&tag, i)).collect();
        let queued = crate::app::editor::field_edit_ops("scenery[0]/object data/scale", "2.5");
        let fanned = fan_out(&queued, "scenery[0]", &["scenery[2]".to_owned(), "scenery[3]".to_owned()]);
        let paths: Vec<&str> = fanned.pending.iter().map(|edit| edit.path.as_str()).collect();
        assert_eq!(paths, ["scenery[0]/object data/scale", "scenery[2]/object data/scale", "scenery[3]/object data/scale"]);
        let tag = apply(tag, fanned);
        let after: Vec<f32> = (0..4).map(|i| scale(&tag, i)).collect();
        println!("scale before {before:?}, after {after:?}");
        assert_eq!([after[0], after[2], after[3]], [2.5, 2.5, 2.5]);
        // The control: the unselected element keeps its value.
        assert_eq!(after[1], before[1]);
        assert_ne!(after[1], 2.5);
    }

    /// The anchor's prefix is a whole element: `scenery[1]` is not the
    /// start of `scenery[12]`, and an op outside the element stays alone.
    #[test]
    fn the_fan_out_copies_only_what_is_under_the_anchor() {
        let mut queued = crate::app::editor::field_edit_ops("scenery[12]/object data/scale", "2");
        queued.pending.extend(crate::app::editor::field_edit_ops("object names[0]/name", "a").pending);
        queued.pending.extend(crate::app::editor::field_edit_ops("scenery[1]", "x").pending);
        let fanned = fan_out(&queued, "scenery[1]", &["scenery[5]".to_owned(), "scenery[1]".to_owned()]);
        let paths: Vec<&str> = fanned.pending.iter().map(|edit| edit.path.as_str()).collect();
        assert_eq!(paths, ["scenery[12]/object data/scale", "object names[0]/name", "scenery[1]", "scenery[5]"]);
        // Nested elements under different parents.
        let nested = fan_out(&crate::app::editor::field_edit_ops("squads[0]/cells[2]/count", "3"), "squads[0]/cells[2]", &["squads[4]/cells[0]".to_owned()]);
        assert_eq!(nested.pending[1].path, "squads[4]/cells[0]/count");
        // Block ops under the element are copied too.
        let mut ops = DeferredOps::default();
        ops.block_ops.push(BlockOp { path: "squads[0]/cells[2]/inner".to_owned(), kind: BlockEdit::Add });
        assert_eq!(fan_out(&ops, "squads[0]/cells[2]", &["squads[1]/cells[0]".to_owned()]).block_ops.len(), 2);
    }

    /// New name: the name appended and the placement pointed at it, in one
    /// batch; a name already there, or none, is refused.
    #[test]
    fn a_new_object_name_is_appended_and_given_to_the_one_object() {
        let mut tag = scenario();
        add(&mut tag, "scenery", 2);
        let other_before = element_struct(tag.root(), "scenery", 1).unwrap().read_int_any("name");
        let ops = new_object_name_ops(tag.root(), "scenery[0]", " crate_a ").unwrap();
        let tag = apply(tag, ops);
        let root = tag.root();
        assert_eq!(object_name(root, 0).as_deref(), Some("crate_a"));
        assert_eq!(element_struct(root, "scenery", 0).unwrap().read_int_any("name"), Some(0));
        // The control: the other scenery is not named.
        assert_eq!(element_struct(root, "scenery", 1).unwrap().read_int_any("name"), other_before);
        assert!(new_object_name_ops(root, "scenery[1]", "CRATE_A").is_err(), "a name is one object's");
        assert!(new_object_name_ops(root, "scenery[1]", "  ").is_err());
        let rows = custom_rows(root, element_struct(root, "scenery", 0).unwrap(), None);
        assert!(rows.contains(&("Object name", "crate_a".to_owned())), "{rows:?}");
    }

    /// The badge reads the reason noted for the tab, until it is taken back.
    #[test]
    fn the_save_badge_reads_the_noted_reason() {
        let mut tab = LevelTab::default();
        assert_eq!(unsaveable(&tab), None);
        note_unsaveable(&mut tab, Some("read out of a monolithic build"));
        assert_eq!(unsaveable(&tab), Some("read out of a monolithic build"));
        note_unsaveable(&mut tab, None);
        assert_eq!(unsaveable(&tab), None);
    }

    /// The fan-out goes to the other elements that are still there: neither
    /// the one shown nor one deleted from under the selection.
    #[test]
    fn the_others_are_the_selected_elements_still_there() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 3);
        let targets = [0, 2, 7].map(|index| PropertiesTarget::element(STARTS, index));
        let reading = Reading::of(tag.root(), &targets, Some(1));
        assert_eq!(reading.plan, PropertiesPlan::Element { block_path: STARTS.to_owned(), index: 2, selected: 3 });
        assert_eq!(reading.others, [format!("{STARTS}[0]")]);
    }

    #[test]
    fn an_element_path_splits_at_its_own_index() {
        assert_eq!(split_element_path("scenery[12]"), Some(("scenery", 12)));
        assert_eq!(split_element_path("squads[3]/spawn points[1]"), Some(("squads[3]/spawn points", 1)));
        assert_eq!(split_element_path("squads[3]/name"), None);
    }

    /// Editable, untouched: the card hands nothing on and the pane's own
    /// queued edits stay.
    #[test]
    fn an_editable_card_left_alone_queues_nothing() {
        let mut tag = scenario();
        add(&mut tag, STARTS, 2);
        let ctx = egui::Context::default();
        ctx.set_global_style(crate::app::ui_kit::style::foundation_style());
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        edit.editable = true;
        edit.game = Some(GameId::Halo3);
        edit.group_tag = u32::from_be_bytes(*b"scnr");
        edit.root = Some(tag.root());
        edit.ops.pending.extend(crate::app::editor::field_edit_ops("scenery[0]/scale", "1").pending);
        let targets = [PropertiesTarget::element(STARTS, 0), PropertiesTarget::element(STARTS, 1)];
        let mut drawn = None;
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                drawn = Some(draw_with(ui, &tag, &Reading::of(tag.root(), &targets, None), &[], &mut edit));
            });
        });
        let drawn = drawn.unwrap();
        assert!(drawn.row_ops.is_empty() && drawn.actions.is_empty() && !drawn.fanned);
        assert_eq!(edit.ops.pending.len(), 1, "the pane's own edit is still queued");
    }
}
