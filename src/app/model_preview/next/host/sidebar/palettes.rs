//! C7 Palettes (P3-E): Sapien's Edit Types window (Ctrl+E, every census
//! report's palette dialog) as a sidebar card: the object palette of each
//! placement type the game has, with Add tag(s), Delete and Edit.
//!
//! - **Which palettes.** One per placement row of the engine's subject table
//!   (`scenario_subjects`, P1-E) that names a palette: the same `(block,
//!   palette, index, reference)` names `read_placements` reads, so the card
//!   and the loader never drift (Halo 3's crates use `crate palette`, not
//!   `crates palette`).
//! - **Add tag(s)** takes typed paths (`objects\props\crate.scenery`, several
//!   split by `;` or new lines), a Browse… dialog with many files at once,
//!   or tags dropped from the browser. Each is checked before anything is
//!   queued: the group must be one the palette's reference takes (the
//!   definitions' `allowed` list, through the editor's docs), the tag must
//!   exist in the kit when the kit is a folder, an entry already in the
//!   palette is skipped with a warning, and nothing goes past the block's
//!   maximum. The accepted ones become one batch: `GrowAndSet` per entry.
//! - **Delete** removes the entry with `BlockEdit::Delete`, whose
//!   reference remap turns every placement of that type to NONE and moves
//!   the later types down; when placements use it the card asks first.
//! - **Edit** opens the entry's tag in its own tab.
//! - **The current entry** is what Place mode and New Instance create
//!   ([`current_entry`]).
//! - **Writeability** (memory: refuse the save, not the edit): adds and
//!   deletes change block counts, so they are refused only when the edit
//!   session says the tab cannot (`edit::why_refused`: a read-only view or
//!   `structure_locked`); the save badge says why a scenario cannot be
//!   saved. Each add or delete is one labelled undo step
//!   (`edit::submit_ops`, P3-B).
//!
//! Cluster palettes (fog, sound, weather, atmosphere, camera FX) are P4-B's.

use std::sync::Arc;

use blam_sim::scenario::scenario::{PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_edit::{TagRole, target_for_new};
use blam_sim::scenario::scenario_layers::Category;
use blam_sim::scenario::scenario_subjects::{PaletteFields, SubjectBlockId as EngineBlockId, row, rows_for};
use blam_tags::game::GameId;
use blam_tags::{TagKey, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, ToolbarMenu};
use super::hierarchy::{hold_owner, owner_document};
use crate::app::editor::{FieldEditContext, OpenTagRequest, format_tag_reference_input, tag_reference_input_in_game, tag_reference_relative_path};
use crate::app::help::{DefDocs, DefEntry};
use crate::app::model_preview::next::editor::edit;
use crate::app::model_preview::next::editor::sync::ShownLevel;
use blam_sim::objects::object_placement::ObjectType;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, shortcut_menu_button};
use crate::app::ui_kit::style::text_dark;
use crate::app::ui_kit::ValueComboBox;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockEdit};

/// The card's key.
pub const PALETTES: CardId = CardId("palettes");

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: PALETTES,
    title: "Palettes",
    icon: ButtonIcon::Tag,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// The tallest the entry list grows before it scrolls.
const LIST_HEIGHT: f32 = 220.0;

/// One placement type's palette in a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteKind {
    pub kind: ObjectType,
    /// The subject table's label ("Scenery").
    pub label: &'static str,
    /// The placement block ("scenery").
    pub block: &'static str,
    /// The placement's palette index field, the palette block and the
    /// reference in a palette entry.
    pub palette: PaletteFields,
}

/// The palettes `game`'s scenario has: every top-level placement row of the
/// subject table that names one, in the table's order.
pub fn palette_kinds(game: GameId) -> Vec<PaletteKind> {
    rows_for(game)
        .filter_map(|row| match (row.id, row.palette) {
            (EngineBlockId::Object(kind), Some(palette)) if row.depth() == 1 => {
                Some(PaletteKind { kind, label: row.label, block: row.block[0], palette })
            }
            _ => None,
        })
        .collect()
}

/// The palette of `kind` in `game`, if it has one.
pub fn palette_of(game: GameId, kind: ObjectType) -> Option<PaletteKind> {
    palette_kinds(game).into_iter().find(|palette| palette.kind == kind)
}

fn palette_in(role: TagRole, game: GameId, mut palette: PaletteKind) -> PaletteKind {
    if let TagRole::Resource(group) = role
        && let Some(resource) = row(game, EngineBlockId::Object(palette.kind)).and_then(|row| row.resource)
        && resource.group == group
    {
        palette.block = resource.block;
        palette.palette.block = resource.palette.unwrap_or(palette.palette.block);
    }
    palette
}

/// Library drops carry an existing tag from this kit. Resolve the palette
/// from the owner document that the edit session has held open.
pub(in crate::app) fn palette_drop_ops(tag: &blam_tags::TagFile, game: GameId, role: TagRole, kind: ObjectType, input: &str) -> Result<(DeferredOps, String), String> {
    let group = match role {
        TagRole::Scenario => "scenario",
        TagRole::Resource(group) => group,
    };
    let palette = palette_in(role, game, palette_of(game, kind).ok_or("the game has no palette for this kind")?);
    let docs = crate::app::help::build_def_docs(&crate::core::bundled::locate_definitions_root(), game, group);
    let root = tag.root();
    let allowed = allowed_groups(Some(&docs), root, &palette);
    let add = palette_add_ops(root, &palette, &[input.to_owned()], allowed.as_deref(), Some(game), |_, _| true);
    let summary = add.summary(&palette);
    if !add.refused.is_empty() {
        return Err(summary);
    }
    Ok((add.ops, summary))
}

/// One palette entry as the card lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    /// The referenced group and `\` path; `None` for an empty reference.
    pub tag: Option<(u32, String)>,
    /// How many of the block's placements use it.
    pub uses: usize,
}

/// Palette numbers are local to the owner, even when several layers use a
/// tag of the same name.
pub fn palette_entries(shown: &ShownLevel, source: PlacementSource, palette: &PaletteKind) -> Vec<PaletteEntry> {
    entries_of(&shown.level.scenario, source, palette.kind)
}

fn entries_of(model: &ScenarioModel, source: PlacementSource, kind: ObjectType) -> Vec<PaletteEntry> {
    let refs = model.palettes.get(source, kind);
    let mut uses = vec![0usize; refs.len()];
    for (_, placement) in model.placements.living() {
        if placement.kind == kind && placement.source == source
            && let Some(count) = placement.palette.and_then(|i| uses.get_mut(usize::from(i)))
        {
            *count += 1;
        }
    }
    refs.iter().zip(uses).map(|(entry, uses)| PaletteEntry {
        tag: entry.as_ref().and_then(|tag| Some((tag.group?, tag.path.clone()))),
        uses,
    }).collect()
}

/// The groups the palette's reference takes, from the definitions' docs
/// (the layout in a tag has lost them). `None` when the docs do not say.
pub fn allowed_groups(docs: Option<&DefDocs>, root: TagStruct<'_>, palette: &PaletteKind) -> Option<Arc<[u32]>> {
    let docs = docs?;
    let block = root.field(palette.palette.block)?.as_block()?;
    let entry = block.definition().struct_definition();
    docs.entries_for(entry.guid(), entry.name()).iter().find_map(|doc| match doc {
        DefEntry::Field { clean_name, tag_reference_allowed, .. } if clean_name == palette.palette.reference && !tag_reference_allowed.is_empty() => {
            Some(Arc::clone(tag_reference_allowed))
        }
        _ => None,
    })
}

/// What an Add tag(s) came to.
#[derive(Clone, Default)]
pub struct PaletteAdd {
    /// One batch: a `GrowAndSet` per accepted tag, in order.
    pub ops: DeferredOps,
    /// The accepted tags, as written (`scen:objects\props\crate`).
    pub added: Vec<String>,
    /// Each refused input and why.
    pub refused: Vec<(String, String)>,
    /// Inputs skipped without harm (already in the palette).
    pub warnings: Vec<String>,
}

impl PaletteAdd {
    /// One line for the status and the Log.
    pub fn summary(&self, palette: &PaletteKind) -> String {
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!("added {} to the {} palette", self.added.len(), palette.label.to_ascii_lowercase()));
        }
        for (input, why) in &self.refused {
            parts.push(format!("refused {input}: {why}"));
        }
        parts.extend(self.warnings.iter().cloned());
        if parts.is_empty() {
            "nothing to add".to_owned()
        } else {
            parts.join("; ")
        }
    }
}

/// The batch adding `inputs` to `palette` in the document under `root`:
/// each typed path or `group:path` checked against `allowed` (refused when
/// `None`: the palette's groups are not known), against `exists` (the kit's
/// own check that the tag is there), against the entries already in the
/// palette, and against the block's maximum.
pub fn palette_add_ops(
    root: TagStruct<'_>,
    palette: &PaletteKind,
    inputs: &[String],
    allowed: Option<&[u32]>,
    game: Option<GameId>,
    exists: impl Fn(u32, &str) -> bool,
) -> PaletteAdd {
    let mut out = PaletteAdd::default();
    let Some(block) = root.field(palette.palette.block).and_then(|field| field.as_block()) else {
        out.refused.extend(inputs.iter().map(|input| (input.clone(), format!("this scenario has no {}", palette.palette.block))));
        return out;
    };
    let max = block.definition().max_count() as usize;
    let mut held: Vec<(u32, String)> =
        block.iter().filter_map(|entry| entry.read_tag_ref_with_group(palette.palette.reference)).map(|(group, path)| (group, path.to_ascii_lowercase())).collect();
    let mut len = block.len();
    for input in inputs {
        let input = input.trim();
        if input.is_empty() {
            continue;
        }
        let typed = tag_reference_input_in_game(input, game);
        let parsed = match crate::core::document::value::parse_tag_reference(&typed) {
            Ok(parsed) => parsed,
            Err(error) => {
                out.refused.push((input.to_owned(), format!("not a tag reference ({error})")));
                continue;
            }
        };
        let Some((group, path)) = parsed.group_tag_and_name.filter(|(_, path)| !path.trim().is_empty()) else {
            out.refused.push((input.to_owned(), "give the tag with its extension".to_owned()));
            continue;
        };
        match allowed {
            None => {
                out.refused.push((input.to_owned(), "the groups this palette takes are not known (no definitions)".to_owned()));
                continue;
            }
            Some(allowed) if !allowed.contains(&group) => {
                let wanted: Vec<String> = allowed.iter().map(|&g| group_text(g)).collect();
                out.refused.push((input.to_owned(), format!("a {} tag does not go in this palette (it takes {})", group_text(group), wanted.join(", "))));
                continue;
            }
            Some(_) => {}
        }
        if !exists(group, &path) {
            out.refused.push((input.to_owned(), "no such tag in the kit".to_owned()));
            continue;
        }
        let key = (group, path.to_ascii_lowercase());
        if held.contains(&key) {
            out.warnings.push(format!("{input} is already in the palette"));
            continue;
        }
        if len >= max {
            out.refused.push((input.to_owned(), format!("the palette is full ({max} entries at most)")));
            continue;
        }
        let written = format_tag_reference_input(group, &path);
        out.ops.block_ops.push(BlockOp {
            path: palette.palette.block.to_owned(),
            kind: BlockEdit::GrowAndSet { len: len + 1, index: len, field: palette.palette.reference.to_owned(), input: written.clone(), fill: None },
        });
        held.push(key);
        len += 1;
        out.added.push(written);
    }
    out
}

/// The batch deleting entry `index` of `palette`. The block op's reference
/// remap turns the placements of that type to NONE and moves later types
/// down one.
pub fn palette_delete_ops(palette: &PaletteKind, index: usize) -> DeferredOps {
    DeferredOps { block_ops: vec![BlockOp { path: palette.palette.block.to_owned(), kind: BlockEdit::Delete(index) }], ..DeferredOps::default() }
}

/// A group tag as its four letters.
fn group_text(group: u32) -> String {
    String::from_utf8_lossy(&group.to_be_bytes()).trim_end().to_owned()
}

/// The card's per-tab state.
#[derive(Clone, Default)]
pub struct PaletteState {
    /// The palette shown.
    pub kind: Option<ObjectType>,
    /// The entry picked in it: what Place and New Instance create.
    pub entry: Option<usize>,
    /// The Add field's text.
    pub input: String,
    /// A delete waiting for its answer: the entry and its placements.
    pub confirm_delete: Option<(ObjectType, usize, usize)>,
    /// The last add's or delete's outcome, shown under the list.
    pub message: Option<String>,
    entries: Option<(u64, TagKey, ObjectType, Arc<[PaletteEntry]>)>,
}

impl PaletteState {
    /// The type and the owner's local index that Place and New Instance create.
    pub fn current_entry(&self) -> Option<(ObjectType, usize)> {
        Some((self.kind?, self.entry?))
    }

    pub fn set_current_entry(&mut self, kind: ObjectType, index: Option<usize>) {
        if self.kind != Some(kind) || self.entry != index {
            self.confirm_delete = None;
        }
        self.kind = Some(kind);
        self.entry = index;
    }

    /// Check the stored row against its owner even with the card closed.
    pub(in crate::app) fn follow_owner(&mut self, model: &ScenarioModel, active: PlacementSource) {
        let Some((kind, index)) = self.current_entry() else { return };
        let Some((_, owner, _, entries)) = &self.entries else { return };
        let target = target_for_new(model, Category::of_object(kind), None, active);
        let same_entry = model.palettes.get(target.source, kind).get(index).zip(entries.get(index)).is_some_and(|(current, previous)| {
            let current = current.as_ref().and_then(|tag| Some((tag.group?, tag.path.as_str())));
            let previous = previous.tag.as_ref().map(|(group, path)| (*group, path.as_str()));
            current == previous
        });
        if target.key != *owner || !same_entry {
            self.set_current_entry(kind, None);
        }
    }
}

/// Edit > Edit Types… (Ctrl+E): open the card.
fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::Edit {
        return;
    }
    if shortcut_menu_button(ui, "Edit Types…", Some(ButtonIcon::Tag), egui::Modifiers::COMMAND, egui::Key::E, true).clicked() {
        cx.reveal(PALETTES);
        close_menu(ui);
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(shown) = cx.shown() else { return };
    let model = &shown.level.scenario;
    let game = model.game;
    let active = cx.tab.editor.active_layer;
    let target = |kind| target_for_new(model, Category::of_object(kind), None, active);
    let kinds = palette_kinds(game);
    let Some(first) = kinds.first() else {
        super::note(ui, "This scenario has no object palettes.");
        return;
    };
    let mut state = std::mem::take(&mut cx.tab.palettes);
    state.follow_owner(model, active);
    let before_kind = state.kind;
    let palette = *state.kind.and_then(|kind| kinds.iter().find(|p| p.kind == kind)).unwrap_or(first);
    state.kind = Some(palette.kind);

    // The type.
    let counts = |p: &PaletteKind| model.palettes.get(target(p.kind).source, p.kind).len();
    ValueComboBox::from_id_salt(("scenario-palettes-kind", cx.page.key))
        .selected_text(format!("{} ({})", palette.label, counts(&palette)))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for kind in &kinds {
                if ui.selectable_label(kind.kind == palette.kind, format!("{} ({})", kind.label, counts(kind))).clicked() {
                    state.kind = Some(kind.kind);
                }
            }
        });
    if state.kind != before_kind && before_kind.is_some() {
        state.entry = None;
        state.confirm_delete = None;
    }
    let palette = *kinds.iter().find(|p| Some(p.kind) == state.kind).unwrap_or(&palette);
    let target = target(palette.kind);
    let palette = palette_in(target.role, game, palette);
    let source = target.source;
    if !source.is_scenario() {
        super::note(ui, model.layer(source).key.name.as_str());
    }
    let entries = match &state.entries {
        Some((generation, owner, kind, entries))
            if *generation == shown.generation && *owner == target.key && *kind == palette.kind => Arc::clone(entries),
        _ => {
            if state.entries.as_ref().is_some_and(|(_, owner, _kind, _)| *owner != target.key) {
                state.entry = None;
            }
            state.confirm_delete = None;
            let entries: Arc<[PaletteEntry]> = palette_entries(&shown, source, &palette).into();
            state.entries = Some((shown.generation, target.key.clone(), palette.kind, Arc::clone(&entries)));
            entries
        }
    };
    if state.entry.is_some_and(|i| i >= entries.len()) {
        state.entry = None;
    }

    // The entries; tags dropped from the browser are added.
    let kit = cx.edit.as_ref().and_then(|edit| edit.kit);
    let frame = egui::Frame::group(ui.style()).show(ui, |ui| {
        if entries.is_empty() {
            super::note(ui, "Empty: add a tag to place this type.");
        }
        let row_height = ui.spacing().interact_size.y;
        crate::app::ScrollArea::vertical().id_salt(("scenario-palettes-list", cx.page.key, source, palette.palette.block)).max_height(LIST_HEIGHT).auto_shrink([false, true]).show_rows(ui, row_height, entries.len(), |ui, range| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                for i in range {
                    let entry = &entries[i];
                    let path = entry.tag.as_ref().map_or("NONE", |(_, path)| path.as_str());
                    let text = format!("{i}. {path}  ({} placed)", entry.uses);
                    if ui.add(egui::Button::selectable(state.entry == Some(i), text)).clicked() {
                        state.entry = Some(i);
                    }
                }
            });
        });
    });
    if let Some(payload) = crate::app::browser::drag_move::released_tag(&frame.response.interact(egui::Sense::hover()))
        && payload.fits_kit(kit)
    {
        let action = edit::EditAction::AddPaletteTag {
            owner: target.key.clone(), kind: palette.kind, input: payload.input.clone(), file: payload.file_path.clone(),
        };
        state.message = edit::run(cx, action).err().map(|why| format!("Add refused: {why}"));
    }

    let root = owner_document(cx.page.tag, cx.edit.as_ref().and_then(|edit| edit.open_tags), model, source).map(|tag| tag.root());
    let rows_ready = cx.tab.rows_ready();
    let allowed_edit = if model.layer(source).categories.contains(&Category::of_object(palette.kind)) {
        edit::why_refused(cx, &[], true)
    } else {
        Some("the scenario has no loaded owner for this palette".to_owned())
    };
    if allowed_edit.is_none() && root.is_none() && rows_ready && ui.button("Load this layer's palette for editing").clicked() {
        hold_owner(cx, model, source);
    }
    let structural = if let Some(why) = allowed_edit {
        Some(why)
    } else if !rows_ready {
        Some("the scenario is updating".to_owned())
    } else {
        root.is_none().then(|| "the palette's document is not open".to_owned())
    };
    let groups = |edit: &FieldEditContext<'_>, root| {
        let existing = allowed_groups(edit.docs, root, &palette);
        if let (None, TagRole::Resource(group), Some(definitions)) = (&existing, target.role, edit.definitions_root) {
            let docs = crate::app::help::build_def_docs(definitions, game, group);
            return allowed_groups(Some(&docs), root, &palette);
        }
        existing
    };
    let picked = state.entry.and_then(|i| entries.get(i).map(|entry| (i, entry.clone())));
    let mut add_inputs = Vec::new();
    ui.horizontal(|ui| {
        let can = structural.is_none();
        let tooltip = |what: &str| structural.as_ref().map_or_else(|| what.to_owned(), |why| format!("{what}: refused, {why}"));
        let browse = cx.edit.as_ref().and_then(|edit| edit.tags_root).is_some();
        if icon_button(ui, ButtonIcon::Browse, &tooltip("Add tag(s) from the kit's tags folder"), can && browse, text_dark()).clicked()
            && let Some(edit) = cx.edit.as_deref()
            && let Some(root) = root
        {
            add_inputs.extend(browse_tags(edit, &palette, groups(edit, root).as_deref()));
        }
        if icon_button(ui, ButtonIcon::Remove, &tooltip("Delete the picked entry"), can && picked.is_some(), text_dark()).clicked()
            && let Some((i, entry)) = &picked
        {
            if entry.uses > 0 {
                state.confirm_delete = Some((palette.kind, *i, entry.uses));
            } else {
                state.message = Some(match edit::submit_ops(cx, "Delete palette entry", source, palette_delete_ops(&palette, *i)) {
                    Ok(()) => format!("deleted entry {i} from the {} palette", palette.label.to_ascii_lowercase()),
                    Err(why) => format!("Delete refused: {why}"),
                });
                state.entry = None;
            }
        }
        let can_open = picked.as_ref().is_some_and(|(_, entry)| entry.tag.is_some()) && cx.edit.is_some();
        if icon_button(ui, ButtonIcon::Open, "Edit: open the picked entry's tag", can_open, text_dark()).clicked()
            && let Some((_, PaletteEntry { tag: Some((group, path)), .. })) = &picked
            && let Some(edit) = cx.edit.as_deref_mut()
        {
            edit.out.open_request = Some(OpenTagRequest { group_tag: *group, rel_path: path.clone(), float: false });
        }
    });

    // The delete's question.
    if let Some((kind, i, uses)) = state.confirm_delete {
        if kind != palette.kind {
            state.confirm_delete = None;
        } else {
            ui.label(egui::RichText::new(format!("{uses} placement(s) use entry {i}: deleting it leaves them with no type (NONE).")).color(ui.visuals().warn_fg_color));
            ui.horizontal(|ui| {
                if ui.add_enabled(structural.is_none(), egui::Button::new("Delete")).clicked() {
                    state.message = Some(match edit::submit_ops(cx, "Delete palette entry", source, palette_delete_ops(&palette, i)) {
                        Ok(()) => format!("deleted entry {i} from the {} palette; {uses} placement(s) now have no type", palette.label.to_ascii_lowercase()),
                        Err(why) => format!("Delete refused: {why}"),
                    });
                    state.confirm_delete = None;
                    state.entry = None;
                }
                if ui.button("Cancel").clicked() {
                    state.confirm_delete = None;
                }
            });
        }
    }

    // Typed paths.
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut state.input)
                .hint_text("objects\\…\\name.scenery; …")
                .desired_width(ui.available_width() - 48.0),
        );
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if (ui.add_enabled(structural.is_none() && !state.input.trim().is_empty(), egui::Button::new("Add")).clicked() || enter)
            && structural.is_none()
        {
            add_inputs.extend(state.input.split([';', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned));
            state.input.clear();
        }
    });

    if !add_inputs.is_empty() {
        match &structural {
            Some(why) => state.message = Some(format!("Add refused: {why}")),
            None => {
                let add = cx.edit.as_deref().zip(root).map(|(edit, root)| {
                    let allowed = groups(edit, root);
                    let tags_root = edit.tags_root;
                    let names = edit.names;
                    let exists = |group: u32, path: &str| match (tags_root, names.and_then(|names| names.name_for(group))) {
                        (Some(root), Some(extension)) => blam_tags::paths::resolve_tag_path(root, path, extension).exists(),
                        // A container kit, or a group with no name here:
                        // the kit cannot be asked.
                        _ => true,
                    };
                    palette_add_ops(root, &palette, &add_inputs, allowed.as_deref(), Some(game), exists)
                });
                if let Some(add) = add {
                    let summary = add.summary(&palette);
                    let level = if add.refused.is_empty() { LogLevel::Info } else { LogLevel::Warning };
                    // The session logs its own refusal.
                    let queued = if add.added.is_empty() { Ok(()) } else { edit::submit_ops(cx, "Add palette tags", source, add.ops) };
                    match queued {
                        Ok(()) => {
                            cx.log(level, format!("Edit Types: {summary}"));
                            state.message = Some(summary);
                        }
                        Err(why) => state.message = Some(format!("Add refused: {why}")),
                    }
                }
            }
        }
    }

    if let Some(message) = &state.message {
        ui.label(egui::RichText::new(message).weak().small());
    }
    if let Some(why) = structural {
        super::note(ui, why);
    }
    cx.tab.palettes = state;
}

/// The Browse… dialog over the kit's tags folder, many files at once,
/// filtered to the palette's groups. Each picked file as `group:path`; a
/// file outside the tags folder or of an unknown extension is passed on as
/// typed so the add refuses it by name.
fn browse_tags(edit: &FieldEditContext<'_>, palette: &PaletteKind, allowed: Option<&[u32]>) -> Vec<String> {
    let Some(tags_root) = edit.tags_root else { return Vec::new() };
    let mut dialog = rfd::FileDialog::new().set_title("Add tags to the palette").set_directory(tags_root);
    if let (Some(allowed), Some(names)) = (allowed, edit.names) {
        let extensions: Vec<&str> = allowed.iter().filter_map(|&group| names.name_for(group)).collect();
        if !extensions.is_empty() {
            dialog = dialog.add_filter(palette.label, &extensions);
        }
    }
    let Some(picked) = dialog.pick_files() else { return Vec::new() };
    picked
        .iter()
        .map(|file| match tag_reference_relative_path(file, tags_root) {
            Ok(rel) => {
                let extension = rel.extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_owned();
                let path = blam_tags::paths::relative_tag_path(&rel.with_extension(""));
                match edit.names.and_then(|names| names.group_tag_for(&extension)) {
                    Some(group) => format_tag_reference_input(group, &path),
                    None => format!("{path}.{extension}"),
                }
            }
            Err(_) => file.display().to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::test_kits;
    use blam_tags::TagFile;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::TagDocument;
    use crate::core::document::apply::apply_deferred_ops;

    fn scenario(game: GameId) -> TagFile {
        TagFile::new(locate_definitions_root().join(game.as_str()).join("scenario.json")).unwrap()
    }

    fn docs(game: GameId) -> DefDocs {
        crate::app::help::build_def_docs(&locate_definitions_root(), game, "scenario")
    }

    fn model(game: GameId, tag: TagFile) -> ScenarioModel {
        let tags = test_kits::documents(game, vec![(b"scnr", "test", tag)]).tags();
        ScenarioModel::load(&tags, "test").expect("scenario model")
    }

    /// Apply `ops` as the pane would, with the definitions' index targets.
    fn apply(tag: TagFile, game: GameId, mut ops: DeferredOps) -> TagFile {
        let mut doc = TagDocument::clean(tag);
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(game), false));
        let applied = apply_deferred_ops(&mut doc, ops, "test", Some(game));
        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
        doc.tag().clone()
    }

    fn inputs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Every game's palettes resolve in its scenario definition; Halo 3's
    /// crates use `crate palette`.
    #[test]
    fn every_palette_resolves_in_its_games_scenario() {
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            let tag = scenario(game);
            let kinds = palette_kinds(game);
            assert!(!kinds.is_empty(), "{game:?}");
            for kind in &kinds {
                assert!(tag.root().field(kind.palette.block).and_then(|f| f.as_block()).is_some(), "{game:?} {:?}", kind.palette.block);
            }
            println!("{game:?}: {} palettes", kinds.len());
        }
        let crates = palette_of(GameId::Halo3, ObjectType::Crate).unwrap();
        assert_eq!(crates.palette.block, "crate palette");
        // The control: a type the game lacks has no palette.
        assert!(palette_of(GameId::Halo3, ObjectType::Dispenser).is_none());
    }

    /// A scenery tag goes into the scenery palette; a biped is refused by
    /// its group, and nothing is queued for it.
    #[test]
    fn a_wrong_group_tag_is_refused_and_a_right_one_added() {
        let game = GameId::Halo3;
        let tag = scenario(game);
        let docs = docs(game);
        let scenery = palette_of(game, ObjectType::Scenery).unwrap();
        let allowed = allowed_groups(Some(&docs), tag.root(), &scenery).expect("the docs say what the scenery palette takes");
        assert_eq!(&*allowed, &[u32::from_be_bytes(*b"scen")]);

        let add = palette_add_ops(tag.root(), &scenery, &inputs(&[r"objects\characters\marine\marine.biped"]), Some(&allowed), Some(game), |_, _| true);
        assert!(add.added.is_empty() && add.ops.block_ops.is_empty(), "{}", add.summary(&scenery));
        assert_eq!(add.refused.len(), 1);
        println!("{}", add.summary(&scenery));

        let add = palette_add_ops(tag.root(), &scenery, &inputs(&[r"objects\props\crate.scenery"]), Some(&allowed), Some(game), |_, _| true);
        assert_eq!(add.added.len(), 1, "{}", add.summary(&scenery));
        let tag = apply(tag, game, add.ops);
        let model = model(game, tag);
        let entries = entries_of(&model, PlacementSource::Scenario, scenery.kind);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].tag, Some((u32::from_be_bytes(*b"scen"), r"objects\props\crate".to_owned())));
        // The control: the biped palette was not touched.
        let bipeds = palette_of(game, ObjectType::Biped).unwrap();
        assert!(entries_of(&model, PlacementSource::Scenario, bipeds.kind).is_empty());
    }

    #[test]
    fn palette_counts_keep_the_same_index_in_different_layers_separate() {
        let game = GameId::Halo4;
        let scenery = palette_of(game, ObjectType::Scenery).expect("scenery palette");
        let make = |path: &str, placements| {
            let tag = scenario(game);
            let allowed = [u32::from_be_bytes(*b"scen")];
            let add = palette_add_ops(tag.root(), &scenery, &[format!("{path}.scenery")], Some(&allowed), Some(game), |_, _| true);
            let mut tag = apply(tag, game, add.ops);
            for index in 0..placements {
                tag.root_mut().field_mut(scenery.block).unwrap().as_block_mut().unwrap().add_element();
                tag.root_mut().field_path_mut(&format!("{}[{index}]/type", scenery.block))
                    .unwrap().set(blam_tags::TagFieldData::ShortBlockIndex(0)).unwrap();
            }
            tag
        };
        let mut root = make("root_scenery", 1);
        let child = make("child_scenery", 2);
        root.root_mut().field_mut("child scenarios").unwrap().as_block_mut().unwrap().add_element();
        root.root_mut().field_path_mut("child scenarios[0]/tag").unwrap().set(blam_tags::TagFieldData::TagReference(blam_tags::TagReferenceData {
            group_tag_and_name: Some((u32::from_be_bytes(*b"scnr"), "child".to_owned())),
        })).unwrap();
        let tags = test_kits::documents(game, vec![(b"scnr", "root", root), (b"scnr", "child", child)]).tags();
        let model = ScenarioModel::load(&tags, "root").expect("scenario model");
        let child_source = target_for_new(&model, Category::Scenery, None, PlacementSource::Merged(0)).source;
        let root = entries_of(&model, PlacementSource::Scenario, scenery.kind);
        let child = entries_of(&model, child_source, scenery.kind);
        assert_eq!(root, [PaletteEntry { tag: Some((u32::from_be_bytes(*b"scen"), "root_scenery".to_owned())), uses: 1 }]);
        assert_eq!(child, [PaletteEntry { tag: Some((u32::from_be_bytes(*b"scen"), "child_scenery".to_owned())), uses: 2 }]);
        let child_key = model.layer(child_source).key.clone();
        let mut state = PaletteState { entries: Some((1, child_key, scenery.kind, child.into())), ..PaletteState::default() };
        state.set_current_entry(scenery.kind, Some(0));
        state.follow_owner(&model, child_source);
        assert_eq!(state.current_entry(), Some((scenery.kind, 0)));
        state.follow_owner(&model, PlacementSource::Scenario);
        assert_eq!(state.current_entry(), None, "a layer reset invalidates the selection even when the root has that index");
    }

    /// Unknown groups, a missing tag, a duplicate and a full palette.
    #[test]
    fn an_add_checks_presence_duplicates_and_capacity() {
        let game = GameId::Halo3;
        let tag = scenario(game);
        let scenery = palette_of(game, ObjectType::Scenery).unwrap();
        let scen = [u32::from_be_bytes(*b"scen")];
        let first = palette_add_ops(tag.root(), &scenery, &inputs(&[r"a\b.scenery", r" a\B.scenery ", r"a\c.scenery"]), Some(&scen), Some(game), |_, _| true);
        // `a\B` is `a\b` again (paths ignore case), in the same add.
        assert_eq!(first.added.len(), 2, "{}", first.summary(&scenery));
        assert_eq!(first.warnings.len(), 1);
        let tag = apply(tag, game, first.ops);
        let again = palette_add_ops(tag.root(), &scenery, &inputs(&[r"a\c.scenery"]), Some(&scen), Some(game), |_, _| true);
        assert!(again.added.is_empty() && again.warnings.len() == 1);
        let missing = palette_add_ops(tag.root(), &scenery, &inputs(&[r"a\d.scenery"]), Some(&scen), Some(game), |_, path| path != r"a\d");
        assert_eq!(missing.refused.len(), 1);
        let unknown = palette_add_ops(tag.root(), &scenery, &inputs(&[r"a\e.scenery"]), None, Some(game), |_, _| true);
        assert_eq!(unknown.refused.len(), 1, "no allowed list: refused, not guessed");
        // Full: the scenery palette holds 256.
        let max = tag.root().field(scenery.palette.block).unwrap().as_block().unwrap().definition().max_count() as usize;
        let many: Vec<String> = (0..max).map(|i| format!(r"m\t{i}.scenery")).collect();
        let full = palette_add_ops(tag.root(), &scenery, &many, Some(&scen), Some(game), |_, _| true);
        assert_eq!(full.added.len(), max - 2, "two are already there");
        assert_eq!(full.refused.len(), 2);
    }

    /// Deleting an entry turns its placements to NONE and moves the later
    /// type down; the earlier type is kept.
    #[test]
    fn a_delete_remaps_the_placements_types() {
        let game = GameId::Halo3;
        let mut tag = scenario(game);
        let scenery = palette_of(game, ObjectType::Scenery).unwrap();
        {
            let mut root = tag.root_mut();
            for block in [scenery.palette.block, scenery.block] {
                let mut field = root.field_mut(block).unwrap();
                let mut block = field.as_block_mut().unwrap();
                for _ in 0..3 {
                    block.add_element();
                }
            }
        }
        for i in 0..3 {
            tag.root_mut().field_path_mut(&format!("scenery[{i}]/type")).unwrap().set(blam_tags::TagFieldData::ShortBlockIndex(i)).unwrap();
        }
        assert_eq!(entries_of(&model(game, tag.clone()), PlacementSource::Scenario, scenery.kind).iter().map(|e| e.uses).collect::<Vec<_>>(), [1, 1, 1]);
        let tag = apply(tag, game, palette_delete_ops(&scenery, 1));
        let types: Vec<i128> = (0..3).map(|i| tag.root().field_path(&format!("scenery[{i}]/type")).unwrap().value().unwrap().block_index().map(i128::from).unwrap()).collect();
        assert_eq!(types, [0, -1, 1]);
        assert_eq!(entries_of(&model(game, tag), PlacementSource::Scenario, scenery.kind).len(), 2);
    }
}
