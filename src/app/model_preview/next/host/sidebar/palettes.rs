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
//! - **Delete** removes the entry with `BlockOpKind::Delete`, whose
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

use blam_sim::scenario::scenario_subjects::{PaletteFields, SubjectBlockId as EngineBlockId, rows_for};
use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, ToolbarMenu};
use crate::app::editor::{FieldEditContext, OpenTagRequest, format_tag_reference_input, tag_reference_input_in_game, tag_reference_relative_path};
use crate::app::help::{DefDocs, DefEntry};
use crate::app::model_preview::next::editor::edit;
use crate::app::model_preview::next::editor::subjects::ObjectType;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, shortcut_menu_button};
use crate::app::ui_kit::style::text_dark;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockOpKind};

/// The card's key.
pub const PALETTES: CardId = CardId("palettes");

/// The card, as the sidebar's registry lists it.
pub const CARD: CardDef = CardDef {
    id: PALETTES,
    title: "Palettes",
    icon: ButtonIcon::Tag,
    games: GameSet::ALL,
    default_open: false,
    // The palettes are the document's: no level needed.
    needs_level: false,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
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

/// One palette entry as the card lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    /// The referenced group and `\` path; `None` for an empty reference.
    pub tag: Option<(u32, String)>,
    /// How many of the block's placements use it.
    pub uses: usize,
}

/// The entries of `palette` in the document under `root`, each with its
/// count of placements. `None` when the scenario has no such block.
pub fn palette_entries(root: TagStruct<'_>, palette: &PaletteKind) -> Option<Vec<PaletteEntry>> {
    let block = root.field(palette.palette.block)?.as_block()?;
    let mut uses = vec![0usize; block.len()];
    if let Some(placements) = root.field(palette.block).and_then(|field| field.as_block()) {
        for element in placements.iter() {
            if let Some(i) = element.read_int_any(palette.palette.index).and_then(|i| usize::try_from(i).ok())
                && let Some(count) = uses.get_mut(i)
            {
                *count += 1;
            }
        }
    }
    Some(block.iter().zip(uses).map(|(entry, uses)| PaletteEntry { tag: entry.read_tag_ref_with_group(palette.palette.reference), uses }).collect())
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
            kind: BlockOpKind::GrowAndSet { len: len + 1, index: len, field: palette.palette.reference.to_owned(), input: written.clone(), fill: None },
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
    DeferredOps { block_ops: vec![BlockOp { path: palette.palette.block.to_owned(), kind: BlockOpKind::Delete(index) }], ..DeferredOps::default() }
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
}

/// The tab's current palette entry: the type and index Place mode and New
/// Instance create (P3-B, P3-D). `None` until one is picked.
pub fn current_entry(ctx: &egui::Context, tab_key: &str) -> Option<(ObjectType, usize)> {
    crate::app::model_preview::next::host::state::with_tab_state::<PaletteState, _>(ctx, tab_key, |state| Some((state.kind?, state.entry?)))
}

/// Pick `kind`'s entry `index` as the tab's current one (the Hierarchy's
/// New Instance asks for a type's palette this way).
pub fn set_current_entry(ctx: &egui::Context, tab_key: &str, kind: ObjectType, index: Option<usize>) {
    crate::app::model_preview::next::host::state::with_tab_state::<PaletteState, _>(ctx, tab_key, |state| {
        state.kind = Some(kind);
        state.entry = index;
    });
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
    let Some(game) = cx.game else {
        ui.label(egui::RichText::new("The tag's game is not known.").weak());
        return;
    };
    let kinds = palette_kinds(game);
    let tag: &TagFile = cx.tag;
    let root = tag.root();
    let kinds: Vec<PaletteKind> = kinds.into_iter().filter(|kind| root.field(kind.palette.block).is_some()).collect();
    if kinds.is_empty() {
        ui.label(egui::RichText::new("This scenario has no object palettes.").weak());
        return;
    }
    let mut state = cx.tab_state::<PaletteState, _>(|state| state.clone());
    let before_kind = state.kind;
    let palette = *state.kind.and_then(|kind| kinds.iter().find(|p| p.kind == kind)).unwrap_or(&kinds[0]);
    state.kind = Some(palette.kind);

    // The type.
    let counts = |p: &PaletteKind| root.field(p.palette.block).and_then(|f| f.as_block()).map_or(0, |b| b.len());
    egui::ComboBox::from_id_salt(("scenario-palettes-kind", cx.tab_key))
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
    let entries = palette_entries(root, &palette).unwrap_or_default();
    if state.entry.is_some_and(|i| i >= entries.len()) {
        state.entry = None;
    }

    // The entries; tags dropped from the browser are added.
    let mut dropped: Vec<String> = Vec::new();
    let kit = cx.edit.as_ref().and_then(|edit| edit.kit);
    let frame = egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(("scenario-palettes-list", cx.tab_key, palette.palette.block)).max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
            if entries.is_empty() {
                ui.label(egui::RichText::new("Empty: add a tag to place this type.").weak());
            }
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                for (i, entry) in entries.iter().enumerate() {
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
        dropped.push(payload.input.clone());
    }

    // Actions.
    // Adds and deletes change the palette's count: the edit session says
    // whether the tab may (read-only view, structure lock).
    let structural: Option<String> = if cx.edit.is_some() { edit::why_refused(cx, &[], true) } else { Some("no editor context".to_owned()) };
    let picked = state.entry.and_then(|i| entries.get(i).map(|entry| (i, entry.clone())));
    let mut add_inputs: Vec<String> = dropped;
    ui.horizontal(|ui| {
        let can = structural.is_none();
        let tooltip = |what: &str| structural.as_ref().map_or_else(|| what.to_owned(), |why| format!("{what}: refused, {why}"));
        let browse = cx.edit.as_ref().and_then(|edit| edit.tags_root).is_some();
        if icon_button(ui, ButtonIcon::Browse, &tooltip("Add tag(s) from the kit's tags folder"), can && browse, text_dark()).clicked()
            && let Some(edit) = cx.edit.as_deref()
        {
            add_inputs.extend(browse_tags(edit, &palette, root));
        }
        if icon_button(ui, ButtonIcon::Remove, &tooltip("Delete the picked entry"), can && picked.is_some(), text_dark()).clicked()
            && let Some((i, entry)) = &picked
        {
            if entry.uses > 0 {
                state.confirm_delete = Some((palette.kind, *i, entry.uses));
            } else {
                state.message = Some(match edit::submit_ops(cx, "Delete palette entry", palette_delete_ops(&palette, *i)) {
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
                if ui.button("Delete").clicked() {
                    state.message = Some(match edit::submit_ops(cx, "Delete palette entry", palette_delete_ops(&palette, i)) {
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
                let add = cx.edit.as_deref().map(|edit| {
                    let allowed = allowed_groups(edit.docs, root, &palette);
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
                    let queued = if add.added.is_empty() { Ok(()) } else { edit::submit_ops(cx, "Add palette tags", add.ops) };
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
    if structural.is_some() {
        ui.label(egui::RichText::new("Read only here: the palette is shown, not edited.").weak().small());
    }
    cx.tab_state::<PaletteState, _>(|held| *held = state);
}

/// The Browse… dialog over the kit's tags folder, many files at once,
/// filtered to the palette's groups. Each picked file as `group:path`; a
/// file outside the tags folder or of an unknown extension is passed on as
/// typed so the add refuses it by name.
fn browse_tags(edit: &FieldEditContext<'_>, palette: &PaletteKind, root: TagStruct<'_>) -> Vec<String> {
    let Some(tags_root) = edit.tags_root else { return Vec::new() };
    let mut dialog = rfd::FileDialog::new().set_title("Add tags to the palette").set_directory(tags_root);
    if let (Some(allowed), Some(names)) = (allowed_groups(edit.docs, root, palette), edit.names) {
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
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::TagDocument;
    use crate::core::document::apply::apply_deferred_ops;

    fn scenario(game: GameId) -> TagFile {
        TagFile::new(locate_definitions_root().join(game.as_str()).join("scenario.json")).unwrap()
    }

    fn docs(game: GameId) -> DefDocs {
        crate::app::help::build_def_docs(&locate_definitions_root(), game, "scenario")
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
        let entries = palette_entries(tag.root(), &scenery).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].tag, Some((u32::from_be_bytes(*b"scen"), r"objects\props\crate".to_owned())));
        // The control: the biped palette was not touched.
        let bipeds = palette_of(game, ObjectType::Biped).unwrap();
        assert!(palette_entries(tag.root(), &bipeds).unwrap().is_empty());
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
        assert_eq!(palette_entries(tag.root(), &scenery).unwrap().iter().map(|e| e.uses).collect::<Vec<_>>(), [1, 1, 1]);
        let tag = apply(tag, game, palette_delete_ops(&scenery, 1));
        let types: Vec<i128> = (0..3).map(|i| tag.root().field_path(&format!("scenery[{i}]/type")).unwrap().value().unwrap().block_index().map(i128::from).unwrap()).collect();
        assert_eq!(types, [0, -1, 1]);
        assert_eq!(palette_entries(tag.root(), &scenery).unwrap().len(), 2);
    }
}
