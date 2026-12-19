//! The HUD Preview's Details card: the fields of the widget (or widget
//! group) picked in the preview, from the HUD definition it comes from,
//! edited as on that tag's own page.
//!
//! As the Model Preview's Materials card does for shaders, the card's room
//! is left by the preview's sidebar (`HudPreviewState::details_slot`) and
//! filled by the tag pane once its own drawing is done, with
//! [`draw_tag_body`] narrowed to the picked widget's fields. A HUD
//! definition other than the page's own (a biped's, or a weapon's it
//! holds) is opened without a tab and held for the page
//! (`Kit::held_documents`), so it is checked against its file and asked
//! about when the page closes; its unsaved edits draw in the preview.

use super::*;
use crate::app::model_preview::hud::{HudDetailsTarget, HudPlacementEdit};
use blam_tags::math::RealVector2d;
use crate::core::document::{apply::{DeferredOps, UndoStep}, ops::PendingFieldEdit};
use super::held_card::{self, HeldCard};

/// What the Details card asks the app for.
pub(in crate::app) enum HudDetailsCommand {
    /// Open the HUD definition at `path` for the page `preview`, holding its
    /// document there, and let go of the clean HUD definitions it held
    /// before.
    Hold { kit: KitId, preview: String, path: String },
    /// Nothing is picked, or the card is closed: let go of the clean HUD
    /// definitions held for the page `preview`.
    Release { kit: KitId, preview: String },
    /// Write a placement the preview's Edit mode moved into the document
    /// at `key`, as one step of its undo.
    Place { kit: KitId, key: String, edits: Vec<PendingFieldEdit>, said: String },
}

impl Baboon {
    pub(in crate::app) fn apply_hud_details_command(&mut self, command: HudDetailsCommand, ctx: &egui::Context) {
        match command {
            HudDetailsCommand::Hold { kit, preview, path } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                // The first of the HUD groups a tag at the path is in.
                let mut result = Err(format!("No HUD definition at {path}"));
                for group in HeldCard::hud_groups() {
                    result = self.reference_entry_key(index, group, &path);
                    if result.is_ok() {
                        break;
                    }
                }
                if let Ok(key) = &result
                    && *key != preview
                {
                    self.release_for_card(index, HeldCard::HudDetails, &preview, &[key.as_str()]);
                    self.hold_for_card(index, key, &preview, ctx);
                }
                // Its fields' help is its own definitions', not the page's.
                let docs = result.as_ref().ok().and_then(|key| self.docs_for_card(index, key));
                if let Some(state) = self.views[kit].caches.model_previews.get_mut(&preview) {
                    if let Some((key, docs)) = docs {
                        state.hud.details_docs.insert(key, docs);
                    }
                    state.hud.details_documents.insert(path, result);
                }
            }
            HudDetailsCommand::Release { kit, preview } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                self.release_for_card(index, HeldCard::HudDetails, &preview, &[]);
            }
            HudDetailsCommand::Place { kit, key, edits, said } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                let ops = DeferredOps { pending: edits, ..DeferredOps::default() };
                if self.apply_doc_ops(index, &key, &said, ops, UndoStep::Own).is_some() {
                    self.invalidate_tag_caches_in(index, &key);
                    self.model.info(said);
                }
            }
        }
    }
}

/// The scope the card draws its HUD definition under: the pane's own, apart
/// from that tag's tab.
fn details_scope(scope: &str) -> String {
    format!("{scope}\u{1f}hud_details")
}

/// Draw the HUD Preview's Details card for the page `pane` shows, in the room
/// its sidebar left, while a widget or group is picked; and hand the preview
/// the held HUD definitions with unsaved edits, to draw in place of their
/// files. Called once the pane's own body has drawn.
pub(in crate::app) fn draw_hud_details_section(
    cx: &Ctx,
    ui: &mut Ui,
    pane: PaneTag<'_>,
    inputs: &PaneInputs,
    view: &mut KitView,
    editor: &mut EditorFeature,
) {
    let PaneTag { kit_index, entry: page, scope } = pane;
    // The card's own drawing comes here too; it draws no card of its own.
    if inputs.hud_details.is_some() {
        return;
    }
    let kit = &cx.model.kits[kit_index];
    let kit_id = kit.id;
    let Some(state) = view.caches.model_previews.get_mut(&page.key) else {
        return;
    };
    let hud = &mut state.hud;
    // What the preview's Edit mode moved, written into the HUD definition
    // each comes from; one still opening waits a frame.
    let hold = |path: &str| {
        cx.send(EditorCommand::HudDetails(HudDetailsCommand::Hold {
            kit: kit_id,
            preview: page.key.clone(),
            path: path.to_owned(),
        }));
    };
    let section_id = egui::Id::unique(("hud_details", scope, &page.key));
    let mut waiting = Vec::new();
    for edit in hud.take_placement_edits() {
        let key = match &edit.target.hud {
            None => page.key.clone(),
            Some(path) => match hud.details_documents.get(path) {
                Some(Ok(key)) => key.clone(),
                Some(Err(_)) => continue,
                None => {
                    hold(path);
                    waiting.push(edit);
                    continue;
                }
            },
        };
        let Some(document) = kit.parsed_tags.get(&key) else {
            // Let go of since it was found (picked off, then dragged with
            // Details hidden): held again, so the edit lands rather than
            // waiting for Details to show.
            if let Some(path) = &edit.target.hud
                && held_card::hold_due(ui.ctx(), kit, &page.key, &key)
            {
                hold(path);
            }
            waiting.push(edit);
            continue;
        };
        let edits = placement_field_edits(document.tag(), &edit);
        if !edits.is_empty() {
            let said = match (&edit.anchor, edit.origin) {
                (_, Some(_)) => format!("Moved {}'s origin", edit.name),
                (Some(anchor), None) if anchor == "parent" => format!("Moved {} back onto its group", edit.name),
                (Some(anchor), None) => format!("Moved {} onto the {anchor} anchor", edit.name),
                (None, None) => format!("Moved {}", edit.name),
            };
            cx.send(EditorCommand::HudDetails(HudDetailsCommand::Place { kit: kit_id, key, edits, said }));
            // What it moved is the card's now, so Undo steps it: the press
            // that began the drag may have picked it.
            held_card::set_active(ui.ctx(), section_id);
        }
    }
    hud.keep_placement_edits(waiting);
    // The held HUD definitions with unsaved edits draw in place of their
    // files, so the preview shows what the card edits.
    let shown = hud.shown_huds();
    let live = shown
        .iter()
        .filter_map(|path| {
            let key = hud.details_documents.get(path)?.as_ref().ok()?;
            let document = kit.parsed_tags.get(key).filter(|document| document.dirty.is_set())?;
            let (tag, stamp) = document.share();
            Some((path.clone(), stamp, tag))
        })
        .collect();
    hud.set_live(live);
    let edit_screen = hud.edit_screen();
    let slot = hud.details_slot.take();
    let target = hud.details_target();
    let Some(target) = target else {
        // Nothing picked: what it held and left clean goes.
        if HeldCard::HudDetails.has_clean(kit, &page.key) {
            cx.send(EditorCommand::HudDetails(HudDetailsCommand::Release { kit: kit_id, preview: page.key.clone() }));
        }
        return;
    };
    // Another of the sidebar's tabs shows: what it holds stays held.
    let Some(slot) = slot else {
        return;
    };
    let mut child = slot.ui(ui, section_id);
    // The document the card edits: the page's own, or the HUD it names.
    let own = Ok(page.key.clone());
    let (what, found) = match &target.hud {
        None => ("", Some(&own)),
        Some(path) => (path.as_str(), hud.details_documents.get(path)),
    };
    let held = held_card::HeldTag { card: HeldCard::HudDetails, page: &page.key, what, found };
    let entry = held_card::open_document(cx, &mut child, kit_index, &held, || {
        if let Some(path) = &target.hud {
            hold(path);
        }
    });
    let docs = entry.as_ref().and_then(|entry| hud.details_docs.get(&entry.key).cloned());
    if let Some(entry) = &entry
        && let Some(document) = kit.parsed_tags.get(&entry.key)
    {
        let dirty = document.dirty.is_set();
        let unsaveable = unsaveable_reason(entry, document.tag());
        draw_details_header(cx, &mut child, kit_id, &entry.key, entry, dirty, unsaveable);
        let own = entry.key == page.key;
        if !own {
            // The page shows its own tag's.
            disk_banner::draw_disk_banner(cx, &mut child, kit_index, entry);
        }
        let inputs = PaneInputs {
            field_nav: None,
            live_preview: Some(page.key.clone()),
            // The page's own definitions are its own; another HUD's were
            // read when it was held.
            def_docs: if own { inputs.def_docs.clone() } else { docs },
            ce_sound: None,
            hud_details: Some(target),
            ..inputs.clone()
        };
        draw_tag_body(cx, &mut child, PaneTag { kit_index, entry, scope: &details_scope(scope) }, inputs, view, editor);
        // Pressing on the preview's screen in Edit mode counts as the card:
        // it moves what the card shows.
        let page_layer = ui.layer_id();
        held_card::claim_undo(cx, section_id, &slot, kit_id, Some(&entry.key), |pos, layer| {
            edit_screen.is_some_and(|screen| screen.contains(pos)) && layer == Some(page_layer)
        });
    }
    if let Some(state) = view.caches.model_previews.get_mut(&page.key) {
        slot.measure(&child, &mut state.hud.details_height, "the HUD Details card changed height");
    }
}

/// The card's first row: the HUD definition's icon and name (a dot before
/// it while it has unsaved edits), then Save, and a menu with Discard.
fn draw_details_header(
    cx: &Ctx,
    ui: &mut Ui,
    kit: KitId,
    key: &str,
    entry: &TagEntry,
    dirty: bool,
    unsaveable: Option<&str>,
) {
    let confirm_id = egui::Id::unique(("hud_details_confirm_discard", key));
    let game = cx.model.kit_index(kit).and_then(|index| cx.model.kits[index].source.as_ref()?.source.game());
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        crate::app::ui_kit::tag_icons::paint_tag_icon_at(ui, Some(entry.group_tag), game, icon);
        let name = crate::core::tag_path::name(&entry.display_path);
        let width = (ui.available_width() - 2.0 * (ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x)).max(40.0);
        let text = if dirty { format!("● {name}") } else { name.to_owned() };
        ui.add_sized([width, ICON_BUTTON_SIZE.y], egui::Label::new(RichText::new(text).color(text_dark())).truncate())
            .on_hover_text(&entry.display_path);
        let save = icon_button(ui, ButtonIcon::Save, "Save this HUD definition", dirty && unsaveable.is_none(), text_dark());
        let save = match unsaveable {
            Some(reason) => save.on_disabled_hover_text(format!("Cannot be saved: {reason}")),
            None => save,
        };
        if save.clicked() {
            cx.send(EditorCommand::HeldCard(HeldCardCommand::Save { kit, card: HeldCard::HudDetails, keys: vec![key.to_owned()] }));
        }
        crate::app::ui_kit::button_icons::icon_menu_button(ui, ButtonIcon::Other, "More", |ui| {
            if ui.add_enabled(dirty, egui::Button::new("Discard Unsaved Changes…")).clicked() {
                ui.ctx().data_mut(|data| data.insert_temp(confirm_id, true));
                ui.close();
            }
            if ui.button("Open in a Tab").clicked() {
                cx.send(ReferencesCommand::Open {
                    kit,
                    request: crate::app::editor::state::OpenTagRequest {
                        group_tag: entry.group_tag,
                        rel_path: crate::core::tag_path::split_extension(&entry.display_path).map_or(entry.display_path.as_str(), |(stem, _)| stem).to_owned(),
                        float: false,
                    },
                });
                ui.close();
            }
        });
    });
    // Discard asks first, in a window in the middle of the screen, so the
    // card itself never shifts.
    let confirming = ui.ctx().data(|data| data.get_temp::<bool>(confirm_id)).unwrap_or(false);
    if confirming && !dirty {
        ui.ctx().data_mut(|data| data.remove::<bool>(confirm_id));
    } else if confirming {
        let name = crate::core::tag_path::name(&entry.display_path);
        let (mut discard, mut keep) = (false, false);
        let open = crate::app::ui_kit::window_header::confirm_window(
            ui.ctx(),
            "Discard unsaved changes?",
            "hud_details_confirm_discard",
            420.0,
            ButtonIcon::Clear,
            |ui| {
                ui.label(RichText::new(format!("Discard the unsaved changes to {name}?")).color(text_dark()));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("This can't be undone, and discards the changes made in its tab too.")
                        .color(save_error_text()),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    discard = icon_text_button(ui, ButtonIcon::Clear, "Discard", true).clicked();
                    keep = ui.button("Keep").clicked();
                });
            },
        );
        if discard {
            cx.send(EditorCommand::HeldCard(HeldCardCommand::Reset { kit, card: HeldCard::HudDetails, keys: vec![key.to_owned()] }));
        }
        if discard || keep || !open || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            ui.ctx().data_mut(|data| data.remove::<bool>(confirm_id));
        }
    }
    ui.add_space(4.0);
}

/// The picked widget's (or group's) fields of `tag`, every one as on the
/// tag's own page: a group's without the widgets in it, which pick on
/// their own.
pub(in crate::app) fn draw_hud_details_fields(
    ui: &mut Ui,
    tag: &TagFile,
    target: &HudDetailsTarget,
    edit: &mut FieldEditContext<'_>,
) {
    if let Some(at) = &target.at {
        draw_element_details(ui, tag, at, edit);
        return;
    }
    let Some((holder, holder_path)) = holder_of(tag, target) else {
        ui.label(RichText::new("This widget is no longer in the HUD definition.").color(subtle_dark()));
        return;
    };
    let group = target.widget.is_none();
    let ordinals: Vec<usize> = holder
        .fields()
        .filter(|field| !(group && field.as_block().is_some() && field.name().ends_with(" widgets")))
        .map(|field| field.ordinal())
        .collect();
    draw_selected_fields(ui, &holder, FieldScope { depth: 1, path_prefix: &holder_path }, edit, &ordinals);
}

/// The field edits that write `edit` into its placement in `tag`: its
/// anchor first, when it changed, then its offset and origin.
fn placement_field_edits(tag: &TagFile, edit: &HudPlacementEdit) -> Vec<PendingFieldEdit> {
    if let (Some(write), Some(at)) = (&edit.write, &edit.target.at) {
        return element_field_edits(tag, at, write, edit);
    }
    let Some((element, path)) = holder_of(tag, &edit.target)
        .and_then(|(holder, path)| struct_field(holder, &path, "base"))
        .and_then(|(base, path)| placement_holder(base, &path))
        .and_then(|(data, path)| block_element(data, &path, "placement data", edit.index))
    else {
        return Vec::new();
    };
    let field = |name: &str, input: String| {
        let field = element.field(name)?;
        Some(PendingFieldEdit { path: crate::core::document::value::append_field_path_for(&path, &field), input })
    };
    let point = |at: RealVector2d| format!("{}, {}", at.i, at.j);
    [
        edit.anchor.clone().and_then(|anchor| field("anchor type", anchor)),
        field("origin offset", point(edit.offset)),
        edit.origin.and_then(|origin| field("widget origin", point(origin))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Halo 2's and CE's: the field edits that write `edit` into the widget's
/// own offset (and registration point) fields, found by `at`.
fn element_field_edits(
    tag: &TagFile,
    at: &crate::app::model_preview::hud::FieldsAt,
    write: &crate::app::model_preview::hud::PlacementWrite,
    edit: &HudPlacementEdit,
) -> Vec<PendingFieldEdit> {
    let Some((element, path)) = element_of(tag, at) else {
        return Vec::new();
    };
    let fields = element_fields(element, &path, at.run);
    let field = |name: &str, input: String| {
        let (_, holder_path, field) = fields.iter().find(|(_, _, field)| field.name() == name)?;
        Some(PendingFieldEdit { path: crate::core::document::value::append_field_path_for(holder_path, field), input })
    };
    let RealVector2d { i: x, j: y } = write.stored(edit.offset);
    // A registration point is a share of the sprite, where the preview's
    // origin runs -1 to 1.
    let origin = edit.origin.zip(write.origin.as_deref()).and_then(|(origin, name)| {
        field(name, format!("{}, {}", (origin.i + 1.0) * 0.5, (origin.j + 1.0) * 0.5))
    });
    [field(&write.offset, format!("{x}, {y}")), origin].into_iter().flatten().collect()
}

/// A Halo 2 or CE widget's fields: every one of its element (or of its
/// run of a CE HUD's fixed fields), each struct's together.
fn draw_element_details(
    ui: &mut Ui,
    tag: &TagFile,
    at: &crate::app::model_preview::hud::FieldsAt,
    edit: &mut FieldEditContext<'_>,
) {
    let Some((element, path)) = element_of(tag, at) else {
        ui.label(RichText::new("This widget is no longer in the HUD definition.").color(subtle_dark()));
        return;
    };
    let fields = element_fields(element, &path, at.run);
    let mut index = 0;
    while index < fields.len() {
        let (holder, holder_path, _) = &fields[index];
        let mut ordinals = Vec::new();
        while index < fields.len() && fields[index].1 == *holder_path {
            ordinals.push(fields[index].2.ordinal());
            index += 1;
        }
        draw_selected_fields(ui, holder, FieldScope { depth: 1, path_prefix: holder_path }, edit, &ordinals);
    }
}

/// The element `at` names in `tag`, and its editor path: its blocks
/// followed from the root, each found through unnamed structs too.
fn element_of<'a>(tag: &'a TagFile, at: &crate::app::model_preview::hud::FieldsAt) -> Option<(TagStruct<'a>, String)> {
    let mut holder = (tag.root(), String::new());
    for (name, index) in &at.steps {
        let (field, path) = find_field(holder.0, &holder.1, name)?;
        let element = field.as_block()?.element(*index)?;
        holder = (element, format!("{path}[{index}]"));
    }
    Some(holder)
}

/// The field `name` of `holder` (at `path`), looked for through its
/// unnamed structs too, and its path.
fn find_field<'a>(holder: TagStruct<'a>, path: &str, name: &str) -> Option<(blam_tags::TagField<'a>, String)> {
    for field in holder.fields() {
        let field_path = crate::core::document::value::append_field_path_for(path, &field);
        if field.name() == name {
            return Some((field, field_path));
        }
        if field.as_block().is_none()
            && let Some(inner) = field.as_struct()
            && let Some(found) = find_field(inner, &field_path, name)
        {
            return Some(found);
        }
    }
    None
}

/// A field of an element, with the struct it's in and that struct's path.
type ElementField<'a> = (TagStruct<'a>, String, blam_tags::TagField<'a>);

/// The fields of `holder` (at `path`), its structs' fields in their place,
/// or only those of its `run`th run: CE's fixed elements, each from one
/// `anchor offset` to the next.
fn element_fields<'a>(holder: TagStruct<'a>, path: &str, run: Option<usize>) -> Vec<ElementField<'a>> {
    fn gather<'a>(holder: TagStruct<'a>, path: &str, fields: &mut Vec<ElementField<'a>>) {
        for field in holder.fields() {
            match field.as_struct() {
                Some(inner) if field.as_block().is_none() => {
                    gather(inner, &crate::core::document::value::append_field_path_for(path, &field), fields)
                }
                _ => fields.push((holder, path.to_owned(), field)),
            }
        }
    }
    let mut fields = Vec::new();
    gather(holder, path, &mut fields);
    let Some(run) = run else {
        return fields;
    };
    let mut runs: Vec<Vec<ElementField<'a>>> = Vec::new();
    for field in fields {
        if field.2.name() == "anchor offset" {
            runs.push(Vec::new());
        }
        if let Some(current) = runs.last_mut() {
            current.push(field);
        }
    }
    runs.into_iter().nth(run).unwrap_or_default()
}

/// What holds a widget's `placement data` block: Reach's struct of that
/// name on `base` (with its template), or Halo 3's `base` itself.
fn placement_holder<'a>(base: TagStruct<'a>, path: &str) -> Option<(TagStruct<'a>, String)> {
    struct_field(base, path, "placement data").or_else(|| {
        base.field("placement data")?.as_block()?;
        Some((base, path.to_owned()))
    })
}

/// The struct the target names (a collection, or a widget in one) and its
/// editor path.
fn holder_of<'a>(tag: &'a TagFile, target: &HudDetailsTarget) -> Option<(TagStruct<'a>, String)> {
    let (collection, path) = block_element(tag.root(), "", "widget collections", target.collection)?;
    match target.widget {
        None => Some((collection, path)),
        Some((block, index)) => block_element(collection, &path, block, index),
    }
}

/// Element `index` of the block `name` in `holder` (at `path`), and its path.
fn block_element<'a>(holder: TagStruct<'a>, path: &str, name: &str, index: usize) -> Option<(TagStruct<'a>, String)> {
    let field = holder.field(name)?;
    let element = field.as_block()?.element(index)?;
    let field_path = crate::core::document::value::append_field_path_for(path, &field);
    Some((element, format!("{field_path}[{index}]")))
}

/// The struct field `name` of `holder` (at `path`), and its path.
fn struct_field<'a>(holder: TagStruct<'a>, path: &str, name: &str) -> Option<(TagStruct<'a>, String)> {
    let field = holder.field(name)?;
    let inner = field.as_struct()?;
    Some((inner, crate::core::document::value::append_field_path_for(path, &field)))
}
