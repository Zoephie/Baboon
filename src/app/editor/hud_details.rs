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
use crate::core::document::{apply::{DeferredOps, UndoStep}, ops::PendingFieldEdit};
use crate::app::shell::AppAction;

/// The HUD groups the card edits: Reach's and Halo 3's `chud_definition`,
/// Halo 2's `new_hud_definition`, and CE's unit, weapon and grenade HUDs.
pub(in crate::app) const HUD_GROUPS: [u32; 5] = [
    u32::from_be_bytes(*b"chdt"),
    u32::from_be_bytes(*b"nhdt"),
    u32::from_be_bytes(*b"unhi"),
    u32::from_be_bytes(*b"wphi"),
    u32::from_be_bytes(*b"grhi"),
];

/// What the Details card asks the app for.
pub(in crate::app) enum HudDetailsCommand {
    /// Open the HUD definition at `path` for the page `preview`, holding its
    /// document there, and let go of the clean HUD definitions it held
    /// before.
    Hold { kit: KitId, preview: String, path: String },
    /// Nothing is picked, or the card is closed: let go of the clean HUD
    /// definitions held for the page `preview`.
    Release { kit: KitId, preview: String },
    /// Save the document at `key`, where its tag saves.
    Save { kit: KitId, key: String },
    /// Throw away the unsaved edits of the document at `key`.
    Reset { kit: KitId, key: String },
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
                for group in HUD_GROUPS {
                    result = self.reference_entry_key(index, group, &path);
                    if result.is_ok() {
                        break;
                    }
                }
                if let Ok(key) = &result
                    && *key != preview
                {
                    self.release_held_huds(index, &preview, Some(key));
                    self.model.kits[index].hold_document(key, &preview);
                    if !self.model.kits[index].parsed_tags.contains_key(key) {
                        self.load_tag_in(index, key.clone(), &ctx.clone(), false);
                    }
                }
                // Its fields' help is its own definitions', not the page's.
                let docs = result.as_ref().ok().and_then(|key| {
                    let entry = self.model.entry_for_key_in(index, key)?.clone();
                    Some((key.clone(), self.def_docs_for_entry(index, &entry)?))
                });
                if let Some(state) = self.views[kit].caches.model_previews.get_mut(&preview) {
                    if let Some((key, docs)) = docs {
                        state.hud.details_docs.insert(key, docs);
                    }
                    state.hud.details_documents.insert(path, result);
                }
            }
            HudDetailsCommand::Release { kit, preview } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                self.release_held_huds(index, &preview, None);
            }
            HudDetailsCommand::Save { kit, key } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                // The save paths act on the active kit.
                self.focus_kit(index);
                let name = crate::core::tag_path::name(&key).to_owned();
                match self.save_tag_routed(&key) {
                    Ok(_) => self.model.info(format!("Saved {name}")),
                    Err(error) => self.model.set_status(Status::error(format!("Could not save {name}: {error}"))),
                }
            }
            HudDetailsCommand::Reset { kit, key } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                // Discarding forgets what the page held for the tag, its
                // preview among it: a HUD definition's own page keeps its
                // HUD Preview open, with what was picked, and reads the tag
                // again as its file has it.
                let preview = self.views[kit].caches.model_previews.remove(&key);
                self.discard_tag_changes_keeping_selection(index, &key, ctx);
                if let Some(preview) = preview {
                    self.views[kit].caches.model_previews.insert(key, preview);
                }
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

impl Baboon {
    /// Let go of the clean HUD definitions held for the page `preview`, but
    /// `keep`. Only those: a biped's Materials card holds its shaders for
    /// the same page.
    fn release_held_huds(&mut self, index: usize, preview: &str, keep: Option<&str>) {
        let kit = &self.model.kits[index];
        let kept: Vec<String> = kit
            .held_documents
            .iter()
            .filter(|(held, holders)| {
                holders.contains(preview)
                    && (Some(held.as_str()) == keep || kit.entry_for_key(held).is_none_or(|entry| !HUD_GROUPS.contains(&entry.group_tag)))
            })
            .map(|(held, _)| held.clone())
            .collect();
        let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
        self.kit_and_view(index).release_clean_documents_held_by(preview, &kept);
    }
}

/// The scope the card draws its HUD definition under: the pane's own, apart
/// from that tag's tab.
fn details_scope(scope: &str) -> String {
    format!("{scope}\u{1f}hud_details")
}

/// The height the card lays out in: more than its fields take, finite so
/// nothing sized to what is left grows forever.
const UNBOUNDED_HEIGHT: f32 = 100_000.0;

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
    let mut waiting = Vec::new();
    for edit in hud.take_placement_edits() {
        let key = match &edit.target.hud {
            None => page.key.clone(),
            Some(path) => match hud.details_documents.get(path) {
                Some(Ok(key)) => key.clone(),
                Some(Err(_)) => continue,
                None => {
                    cx.send(EditorCommand::HudDetails(HudDetailsCommand::Hold {
                        kit: kit_id,
                        preview: page.key.clone(),
                        path: path.clone(),
                    }));
                    waiting.push(edit);
                    continue;
                }
            },
        };
        let Some(document) = kit.parsed_tags.get(&key) else {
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
            let active_id = egui::Id::unique(("hud_details", scope, &page.key)).with("active");
            ui.ctx().data_mut(|data| data.insert_temp(active_id, true));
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
    let (Some(slot), Some(target)) = (slot, target) else {
        // Nothing picked: what it held and left clean goes.
        if target_released(kit, &page.key) {
            cx.send(EditorCommand::HudDetails(HudDetailsCommand::Release { kit: kit_id, preview: page.key.clone() }));
        }
        return;
    };
    let hold = |path: &str| {
        cx.send(EditorCommand::HudDetails(HudDetailsCommand::Hold {
            kit: kit_id,
            preview: page.key.clone(),
            path: path.to_owned(),
        }));
    };
    let section_id = egui::Id::unique(("hud_details", scope, &page.key));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(section_id)
            .layer_id(slot.layer)
            .max_rect(egui::Rect::from_min_size(slot.rect.min, egui::vec2(slot.rect.width(), UNBOUNDED_HEIGHT)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(slot.clip.intersect(slot.rect));
    if !slot.enabled {
        child.visuals_mut().disabled_alpha = 1.0;
        child.disable();
    }
    // The document the card edits: the page's own, or the HUD it names.
    let key = match &target.hud {
        None => Ok(page.key.clone()),
        Some(path) => match hud.details_documents.get(path) {
            None => {
                hold(path);
                Err("Opening the HUD definition…".to_owned())
            }
            Some(Err(error)) => Err(error.clone()),
            Some(Ok(key)) => Ok(key.clone()),
        },
    };
    let docs = key.as_ref().ok().and_then(|key| hud.details_docs.get(key).cloned());
    let drew = (|| {
        let key = match key {
            Ok(key) => key,
            Err(message) => {
                child.label(RichText::new(message).color(subtle_dark()));
                return None;
            }
        };
        let Some(entry) = cx.model.entry_for_key_in(kit_index, &key).cloned() else {
            child.colored_label(crate::app::ui_kit::panel_error_text(), "The HUD definition is no longer in this kit.");
            return None;
        };
        let Some(document) = kit.parsed_tags.get(&key) else {
            if let Some(path) = &target.hud
                && !kit.loading_tags.contains(&key)
                && !kit.held_documents.contains_key(&key)
            {
                hold(path);
            }
            child.label(RichText::new("Loading the HUD definition…").color(subtle_dark()));
            return None;
        };
        let dirty = document.dirty.is_set();
        let unsaveable = unsaveable_reason(&entry, document.tag());
        draw_details_header(cx, &mut child, kit_id, &key, &entry, dirty, unsaveable);
        Some((key, entry))
    })();
    if let Some((key, entry)) = drew {
        let inputs = PaneInputs {
            field_nav: None,
            live_preview: Some(page.key.clone()),
            // The page's own definitions are its own; another HUD's were
            // read when it was held.
            def_docs: if key == page.key { inputs.def_docs.clone() } else { docs },
            ce_sound: None,
            hud_details: Some(target),
            ..inputs.clone()
        };
        draw_tag_body(cx, &mut child, PaneTag { kit_index, entry: &entry, scope: &details_scope(scope) }, inputs, view, editor);
        // Pressing in the card makes its HUD definition the one Undo steps.
        let ctx = ui.ctx();
        let active_id = section_id.with("active");
        if ctx.input(|input| input.pointer.any_pressed()) {
            let pos = ctx.input(|input| input.pointer.interact_pos());
            // In the card, or on the preview's screen in Edit mode, which
            // moves what the card shows.
            let layer = ui.layer_id();
            let inside = pos.is_some_and(|pos| {
                let at = ctx.layer_id_at(pos);
                (slot.clip.intersect(slot.rect).contains(pos) && at == Some(slot.layer))
                    || (edit_screen.is_some_and(|screen| screen.contains(pos)) && at == Some(layer))
            });
            ctx.data_mut(|data| data.insert_temp(active_id, inside));
            if inside {
                cx.send(AppAction::FocusKit(kit_id));
            }
        }
        if ctx.data(|data| data.get_temp::<bool>(active_id)).unwrap_or(false) {
            crate::app::documents::claim_history_target(ctx, kit_id, &key);
        }
    }
    let drawn = child.min_rect().height().ceil();
    if let Some(state) = view.caches.model_previews.get_mut(&page.key)
        && slot.enabled
        && state.hud.details_height != Some(drawn)
    {
        // Drawn again at once in the right room, never cut short for a frame.
        state.hud.details_height = Some(drawn);
        ui.ctx().request_discard("the HUD Details card changed height");
    }
}

/// Whether the page holds a clean HUD definition it no longer needs: the
/// card closed, or nothing is picked.
fn target_released(kit: &crate::app::kits::Kit, page: &str) -> bool {
    kit.held_documents.iter().any(|(key, holders)| {
        holders.iter().any(|holder| holder == page)
            && kit.entry_for_key(key).is_some_and(|entry| HUD_GROUPS.contains(&entry.group_tag))
            && !kit.parsed_tags.get(key).is_some_and(|document| document.dirty.is_set())
    })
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
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        crate::app::ui_kit::tag_icons::paint_tag_icon_at(ui, Some(entry.group_tag), Some(GameId::HaloReach), icon);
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
            cx.send(EditorCommand::HudDetails(HudDetailsCommand::Save { kit, key: key.to_owned() }));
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
            cx.send(EditorCommand::HudDetails(HudDetailsCommand::Reset { kit, key: key.to_owned() }));
        }
        if discard || keep || !open || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            ui.ctx().data_mut(|data| data.remove::<bool>(confirm_id));
        }
    }
    ui.add_space(4.0);
}

/// The picked widget's (or group's) fields of `tag`: its name, then a
/// Position group with its placements (and, for a bitmap widget, its
/// flags, mirroring among them), drawn as on the tag's own page.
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
    let Some((base, base_path)) = struct_field(holder, &holder_path, "base") else {
        return;
    };
    let ordinal = |holder: TagStruct<'_>, name: &str| holder.field(name).map(|field| field.ordinal());
    if let Some(name) = ordinal(base, "artist name") {
        draw_selected_fields(ui, &base, FieldScope { depth: 1, path_prefix: &base_path }, edit, &[name]);
    }
    let placement = placement_holder(base, &base_path);
    draw_foundation_group(ui, "Position", ("hud_details_position", &holder_path), 1, true, None, |ui| {
        let Some((placement, placement_path)) = placement else {
            return;
        };
        // A template named here places it in place of its own block: shown
        // only when one is.
        if let Some(template) = placement.field("placement data template")
            && template.value().is_some_and(|value| !matches!(value, blam_tags::TagFieldData::TagReference(reference) if reference.group_tag_and_name.is_none()))
        {
            draw_selected_fields(ui, &placement, FieldScope { depth: 2, path_prefix: &placement_path }, edit, &[template.ordinal()]);
        }
        // Its first placement's fields, as they are: the others (one per
        // window state) are on Tag Fields.
        let count = placement.field("placement data").and_then(|field| field.as_block()).map_or(0, |block| block.len());
        if let Some((first, first_path)) = block_element(placement, &placement_path, "placement data", 0) {
            draw_fields_with_docs(ui, &first, FieldScope { depth: 2, path_prefix: &first_path }, edit, None);
        }
        if count > 1 {
            ui.label(
                RichText::new(format!("The first of {count} placements: the others are on Tag Fields."))
                    .small()
                    .color(subtle_dark()),
            );
        }
    });
    // A bitmap widget's flags, mirroring among them: a long list, closed at
    // first.
    if target.widget.is_some_and(|(block, _)| block == "bitmap widgets")
        && let Some(flags) = ordinal(holder, "flags")
    {
        draw_foundation_group(ui, "Flags", ("hud_details_flags", &holder_path), 1, false, None, |ui| {
            draw_selected_fields(ui, &holder, FieldScope { depth: 2, path_prefix: &holder_path }, edit, &[flags]);
        });
    }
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
    let point = |[x, y]: [f32; 2]| format!("{x}, {y}");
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
    let [x, y] = write.stored(edit.offset);
    // A registration point is a share of the sprite, where the preview's
    // origin runs -1 to 1.
    let origin = edit.origin.zip(write.origin.as_deref()).and_then(|([u, v], name)| {
        field(name, format!("{}, {}", (u + 1.0) * 0.5, (v + 1.0) * 0.5))
    });
    [field(&write.offset, format!("{x}, {y}")), origin].into_iter().flatten().collect()
}

/// The fields the Details card shows first for a Halo 2 or CE widget, in
/// a Position group: where it hangs and how it's sized.
const ELEMENT_POSITION: [&str; 11] = [
    "anchor",
    "anchor offset",
    "width scale",
    "height scale",
    "scaling flags",
    "fullscreen offset",
    "fullscreen registration point",
    "halfscreen offset",
    "halfscreen registration point",
    "quarterscreen offset",
    "quarterscreen registration point",
];

/// A Halo 2 or CE widget's fields: its name, a Position group, then the
/// rest of its element (or of its run of a CE HUD's fixed fields), its
/// effects and flags among them, in a group closed at first.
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
    // Consecutive fields of one struct draw together.
    let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>, depth: usize, keep: &dyn Fn(&str) -> bool| {
        let mut index = 0;
        while index < fields.len() {
            let (holder, holder_path, _) = &fields[index];
            let mut ordinals = Vec::new();
            while index < fields.len() && fields[index].1 == *holder_path {
                if keep(fields[index].2.name()) {
                    ordinals.push(fields[index].2.ordinal());
                }
                index += 1;
            }
            if !ordinals.is_empty() {
                draw_selected_fields(ui, holder, FieldScope { depth, path_prefix: holder_path }, edit, &ordinals);
            }
        }
    };
    draw(ui, edit, 1, &|name| name == "name");
    let id = format!("{path}/{:?}", at.run);
    draw_foundation_group(ui, "Position", ("hud_details_position", &id), 1, true, None, |ui| {
        draw(ui, edit, 2, &|name| ELEMENT_POSITION.contains(&name));
    });
    draw_foundation_group(ui, "All Fields", ("hud_details_all", &id), 1, false, None, |ui| {
        draw(ui, edit, 2, &|name| name != "name" && !ELEMENT_POSITION.contains(&name));
    });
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
