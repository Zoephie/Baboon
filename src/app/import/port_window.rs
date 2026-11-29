//! The Port Tags window: tags from another kit or a download. The kit's own
//! game's are copied in as they are; another game's are converted first.
//! Source and Destination side by side, a banner saying which, what the
//! port brings, and one box with a tab per list: the tags already here, the
//! references the port leaves missing, and for a conversion, the tags that
//! can't be ported and the ones that lose fields. The first two tabs end in
//! a dropdown; Decide for Each asks about the conflicts one at a time after
//! Port is clicked.
//!
//! It is [`TagImportDialog`] with `port` set: the review, the worker and
//! Undo are the copy half's (`copy_import`), and a conversion is staged
//! first (`port_convert`).

use super::*;
use super::tags_window::{ImportDialogAction, describe_file, dispatch_import_action};
use crate::app::browser::bulk_rename::{RenameIcon, draw_item_row};
use crate::app::editor::{TagPathCompletion, add_completing};
use crate::app::import::copy_import::{ConflictPolicy, IncludePlace, PortTab};
use crate::app::import::into_kit::{KitTarget, OtherKit, kit_holding, kits_of_game, port_source_kits};
use crate::core::folder_merge::Choice;
use crate::core::game::GameFacts;
use crate::core::kit_import::Clash;
use crate::core::tag_path_completion::Wanted;
use crate::core::tag_key::key_identity;

const ROW_HEIGHT: f32 = 28.0;
/// The space between the window's sections, across and down.
const GAP: f32 = 12.0;
/// The space inside a bordered box.
const PANEL_MARGIN: f32 = 12.0;
/// The space between a path box and its buttons.
const PATH_ROW_SPACING: f32 = 4.0;
/// The space between two options in a dropdown, on top of egui's own.
const OPTION_GAP: f32 = 2.0;
/// The header's Help and Close buttons, which a header drag leaves alone.
const HEADER_BUTTONS_WIDTH: f32 = 64.0;
/// The space above and below a box's footer, inside its band.
const FOOTER_PADDING: f32 = 8.0;
/// Between the window's contents and its footer band.
const FOOTER_GAP: f32 = 10.0;
/// Added to the window's own margin, so the sections sit about 10 points in
/// from its edges.
const BODY_INSET: i8 = 4;
/// The review box is never shorter than this; a taller window gives it the
/// rest of its height.
const MIN_BOXES_HEIGHT: f32 = 200.0;

/// [`GAP`] down the window, counting the spacing egui adds anyway.
fn gap(ui: &mut Ui) {
    ui.add_space((GAP - ui.spacing().item_spacing.y).max(0.0));
}

pub(super) fn show_port(dialog: &mut TagImportDialog, cx: &Ctx) -> bool {
    // While the tags are written, the app-wide lock shows the progress and
    // Cancel; the window comes back if the port is cancelled or fails.
    if dialog.copy.applying {
        return true;
    }
    // Once it has run, a window of its own says what it did.
    if dialog.copy.summary.is_some() {
        return show_ported(dialog, cx);
    }
    let ctx = cx.egui;
    let mut open = true;
    let mut action = None;
    let mut help = false;
    let mut destination_focused = false;
    let running = dialog.running || dialog.copy.applying;
    let busy = running || dialog.copy.fixing || dialog.copy.deciding;
    let game = GameId::from_id(&dialog.target_game);
    // The window moves only by its header, so a drag that misses a control
    // in the body doesn't carry it off. Where a header drag took it last
    // frame, if anywhere.
    let window_id = egui::Id::unique("port_tags");
    let moved_id = window_id.with("moved_to");
    let moved = ctx.data_mut(|data| data.remove_temp::<egui::Pos2>(moved_id));
    let mut header_drag = Vec2::ZERO;
    let mut window = egui::Window::new("Port Tags")
        .constrain_to(window_work_area(ctx))
        .id(window_id)
        .title_bar(false)
        .movable(false)
        .frame(egui::Frame::window(&ctx.global_style()))
        .default_width(window_width(ctx, 860.0))
        .default_height(window_work_area(ctx).height().min(640.0))
        .resizable([true, true]);
    if let Some(pos) = moved {
        window = window.current_pos(pos);
    }
    let shown = window.show(ctx, |ui| {
        let header_top = ui.cursor().top();
        help = crate::app::search::draw_icon_window_header_with_help(
            ui,
            "Port Tags",
            ButtonIcon::Port,
            &mut open,
            ("About Porting Tags", egui::Id::unique("port_tags_about")),
        );
        // The header, short of its Help and Close buttons, moves the window.
        let header = egui::Rect::from_min_max(
            egui::pos2(ui.max_rect().left(), header_top),
            egui::pos2(ui.max_rect().right() - HEADER_BUTTONS_WIDTH, ui.cursor().top()),
        );
        let drag = ui.interact(header, window_id.with("header_drag"), Sense::drag());
        if drag.dragged() {
            header_drag = drag.drag_delta();
        }
        // The footer's height last time.
        let footer_id = egui::Id::unique("port_tags_footer_room");
        let footer_room = ui.data(|data| data.get_temp::<f32>(footer_id)).unwrap_or(52.0);
        let current = egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(BODY_INSET, 0))
            .show(ui, |ui| {
        gap(ui);
        let column = ((ui.available_width() - GAP) / 2.0).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let source = ui.allocate_ui_with_layout(
                Vec2::new(column, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| panel(ui, |ui| source_panel(ui, cx, dialog, busy, &mut action)),
            );
            // As tall as Source, so the two panes line up.
            let inside = source.response.rect.height() - 2.0 * (PANEL_MARGIN + 1.0);
            ui.allocate_ui_with_layout(
                Vec2::new(column, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    panel(ui, |ui| {
                        ui.set_min_height(inside);
                        destination_focused =
                            destination_panel(ui, cx, dialog, busy, &mut action);
                    })
                },
            );
        });

        if let Some(error) = dialog.error.as_ref() {
            gap(ui);
            ui.label(RichText::new(error).color(error_text()));
        }
        let current = dialog.facts_are_current()
            && dialog.facts.as_ref().is_some_and(|facts| facts.tag_files > 0);
        if current {
            gap(ui);
            let (look, title, text) = compatibility(dialog);
            banner(ui, look, title, &text, None);
        }
        // The window's own kit, which needn't be the one focused. It closes
        // with its kit, so the kit is always there.
        if current && let Some(names) = cx.model.names_of(dialog.kit) {
            draw_review(ui, dialog, names, game, busy, footer_room);
        }
        current
            })
            .inner;
        // The footer sits at the bottom, however tall the window is. The
        // contents fill the window exactly: any shortfall is what egui
        // resizes from when a side edge is dragged, shrinking the window.
        // When the contents are taller than the window allows, the footer
        // still keeps its gap from them.
        let spare = ui.available_height() - footer_room;
        let spacing = ui.spacing().item_spacing.y;
        ui.add_space(spare.max(FOOTER_GAP - spacing));
        let top = ui.cursor().top();
        popup_footer(ui, |ui| footer(ui, dialog, current, busy, &mut action));
        let room = ui.min_rect().bottom() - top;
        ui.data_mut(|data| data.insert_temp(footer_id, room));
    });
    if header_drag != Vec2::ZERO
        && let Some(shown) = shown.as_ref()
    {
        let to = shown.response.rect.min + header_drag;
        ctx.data_mut(|data| data.insert_temp(moved_id, to));
        ctx.request_repaint();
    }
    if dialog.copy.deciding {
        decide_for_each(ctx, dialog, game, &mut action);
    }
    if help {
        cx.send(HelpCommand::ShowDocSection(crate::app::help::PORTING_HELP_SECTION));
    }
    if matches!(action, Some(ImportDialogAction::Close)) {
        open = false;
        action = None;
    }
    if let Some(action) = action {
        dispatch_import_action(dialog, action, cx);
    }
    if std::mem::take(&mut dialog.copy.undo_requested) {
        cx.send(ImportCommand::UndoImport);
    }
    if std::mem::take(&mut dialog.copy.fix_requested) {
        cx.send(ImportCommand::FixPortedDependencies);
    }
    if dialog.stage_wanted() {
        cx.send(ImportCommand::StageConversion);
    }
    if dialog.include_wanted() {
        cx.send(ImportCommand::IncludeConversion);
    }
    if dialog.copy_check_wanted() && !destination_focused {
        cx.send(ImportCommand::CheckCopy);
    }
    open || running || dialog.copy.fixing
}

/// "Halo 2" for `halo2_mcc`; the id itself for a game Baboon doesn't know.
fn game_name(id: &str) -> String {
    GameId::from_id(id).map_or_else(|| id.to_owned(), |game| game.display_name().to_owned())
}

/// A game's tiny engine icon, where it has one.
fn game_icon(ui: &Ui, id: &str) -> Option<egui::Image<'static>> {
    let size = ui.text_style_height(&egui::TextStyle::Body).max(14.0);
    GameId::from_id(id)
        .and_then(|game| crate::app::ui_kit::game_assets::tiny_game_icon(ui.ctx(), game, size))
}

/// A game's name, led by a placeholder badge (a short label on one colour)
/// when it has no engine icon yet.
fn game_label(ui: &Ui, id: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let style = ui.style().clone();
    if game_icon(ui, id).is_some() {
        RichText::new(game_name(id)).append_to(
            &mut job,
            &style,
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        return job;
    }
    let badge = match GameId::from_id(id) {
        Some(GameId::CampaignEvolved) => "EV",
        _ => "?",
    };
    RichText::new(format!(" {badge} "))
        .small()
        .strong()
        .color(game_badge_text())
        .background_color(game_badge_fill())
        .append_to(&mut job, &style, egui::FontSelection::Default, egui::Align::Center);
    RichText::new(format!("  {}", game_name(id))).append_to(
        &mut job,
        &style,
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    job
}

/// A bordered box filling the width it is given.
fn panel<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, foundation_block_edge()))
        .corner_radius(crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS)
        .inner_margin(egui::Margin::same(PANEL_MARGIN as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui)
        })
        .inner
}

/// Where Port Tags' Source pane picks the tags from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum PortFrom {
    /// A folder of tags, a download, or a whole kit, by its path.
    #[default]
    Folder,
    /// One tag file, by its path.
    Tag,
    /// A folder or tag in one of the game's editing kits, open or not.
    Kit,
}

impl PortFrom {
    const ALL: [PortFrom; 3] = [PortFrom::Folder, PortFrom::Tag, PortFrom::Kit];

    fn label(self) -> &'static str {
        match self {
            PortFrom::Folder => "Choose Folder",
            PortFrom::Tag => "Choose Tag",
            PortFrom::Kit => "Editing Kit",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            PortFrom::Folder => "A folder of tags, a download, or a whole kit",
            PortFrom::Tag => "One tag file",
            PortFrom::Kit => "A folder or tag in one of your editing kits",
        }
    }

    pub(in crate::app) fn is_kit(self) -> bool {
        self == PortFrom::Kit
    }
}

/// A full-width dropdown of a pane's modes: each option its name over a
/// muted line saying what it does.
fn mode_box(ui: &mut Ui, id: &str, chosen: &str, enabled: bool, options: impl FnOnce(&mut Ui)) {
    ui.add_enabled_ui(enabled, |ui| {
        crate::app::ui_kit::ValueComboBox::from_id_salt(id)
            .selected_text(chosen)
            .width(ui.available_width())
            .show_ui(ui, |ui| options(ui));
    });
}

/// A game, greyed out where Baboon knows it, with where it knows it from
/// muted at its right.
fn game_box(ui: &mut Ui, id: &str, game: &str, note: &str, enabled: bool, choices: &[String], chosen: &mut String) {
    ui.add_enabled_ui(enabled, |ui| {
        crate::app::ui_kit::ValueComboBox::from_id_salt(id)
            .selected_image(game_icon(ui, game))
            .selected_text(game_label(ui, game))
            .selected_note(note)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for choice in choices {
                    let (icon, label) = (game_icon(ui, choice), game_label(ui, choice));
                    ui.selectable_value_with_image(chosen, choice.clone(), icon, label);
                }
            });
    });
}

/// A kit of `game`, with the game muted at its right; `None` until one is
/// chosen. Its list is every editing kit of the game, the open ones first
/// and marked "open". Returns the kit picked this frame. `this` is the kit
/// Port Tags is in, which the Source can't pick.
fn kit_box(
    ui: &mut Ui,
    id: &str,
    game: &str,
    kits: &[OtherKit],
    chosen: Option<(&str, &Path)>,
    this: Option<&Path>,
    enabled: bool,
) -> Option<OtherKit> {
    let mut picked = None;
    let same = |a: &Path, b: &Path| {
        key_identity(&a.to_string_lossy()) == key_identity(&b.to_string_lossy())
    };
    let response = ui.add_enabled_ui(enabled, |ui| {
        let icon = chosen.and_then(|_| game_icon(ui, game));
        crate::app::ui_kit::ValueComboBox::from_id_salt(id)
            .selected_image(icon)
            .selected_text(chosen.map_or("Choose a kit".to_owned(), |(name, _)| name.to_owned()))
            .selected_note(&game_name(game))
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                if kits.is_empty() {
                    ui.label(
                        RichText::new("No editing kits of this game are open or set up")
                            .small()
                            .color(subtle_dark()),
                    );
                }
                for kit in kits {
                    let is_this = this.is_some_and(|this| same(this, &kit.tags));
                    let refusal = if is_this {
                        Some("The tags are already in this kit")
                    } else {
                        kit.refusal.as_deref()
                    };
                    let selected = chosen.is_some_and(|(_, tags)| same(tags, &kit.tags));
                    let hover = match refusal {
                        Some(why) => format!("{}\n{why}", kit.tags.display()),
                        None => kit.tags.display().to_string(),
                    };
                    ui.add_enabled_ui(refusal.is_none(), |ui| {
                        let icon = game_icon(ui, kit.game.as_str());
                        let mut label = egui::text::LayoutJob::default();
                        let style = ui.style().clone();
                        RichText::new(&kit.name).append_to(
                            &mut label,
                            &style,
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                        if kit.game.as_str() != game {
                            RichText::new(format!("   {}", kit.game.display_name()))
                                .small()
                                .color(subtle_dark())
                                .append_to(
                                    &mut label,
                                    &style,
                                    egui::FontSelection::Default,
                                    egui::Align::Center,
                                );
                        }
                        if matches!(kit.target, KitTarget::Open(_)) {
                            RichText::new("   open").small().color(subtle_dark()).append_to(
                                &mut label,
                                &style,
                                egui::FontSelection::Default,
                                egui::Align::Center,
                            );
                        }
                        let mut current = selected;
                        if ui
                            .selectable_value_with_image(&mut current, true, icon, label)
                            .on_hover_text(&hover)
                            .on_disabled_hover_text(&hover)
                            .clicked()
                            && !selected
                        {
                            picked = Some(kit.clone());
                        }
                    });
                }
            })
    });
    if let Some((_, tags)) = chosen {
        response.inner.response.on_hover_text(tags.display().to_string());
    }
    picked
}

/// A path row: a box filling the width, a browse button and a clear button.
/// The box's response, and whether each button was clicked.
fn path_row(
    ui: &mut Ui,
    busy: bool,
    edit: impl FnOnce(&mut Ui, f32) -> egui::Response,
    browse_hint: &str,
    clear_hint: &str,
    can_clear: bool,
) -> (egui::Response, bool, bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PATH_ROW_SPACING;
        let width = ui.available_width() - 2.0 * (ICON_BUTTON_SIZE.x + PATH_ROW_SPACING);
        let response = ui.add_enabled_ui(!busy, |ui| edit(ui, width)).inner;
        let browse = icon_button(ui, ButtonIcon::Browse, browse_hint, !busy, text_dark()).clicked();
        let clear = icon_button(ui, ButtonIcon::Clear, clear_hint, !busy && can_clear, text_dark()).clicked();
        (response, browse, clear)
    })
    .inner
}

/// `path` inside the tags folder `kit`, as a tag path; `None` outside it.
fn rel_in_kit(kit: &Path, path: &str) -> Option<String> {
    let root = kit.to_string_lossy();
    let (root_key, key) = (key_identity(&root), key_identity(path));
    if key == root_key {
        return Some(String::new());
    }
    key.starts_with(&format!("{root_key}\\"))
        .then(|| path.get(root.len()..).unwrap_or_default().trim_start_matches(['\\', '/']).replace('/', "\\"))
}

/// Change where the Source picks from. A path the new mode can show is
/// kept; otherwise the source is cleared.
fn switch_source(dialog: &mut TagImportDialog, cx: &Ctx, to: PortFrom, action: &mut Option<ImportDialogAction>) {
    let input = normalize_import_input(&dialog.source_input);
    dialog.port_from = to;
    if !to.is_kit() {
        dialog.source_kit = None;
        dialog.source_rel.clear();
        return;
    }
    let kits = GameId::from_id(&dialog.target_game)
        .map(|game| port_source_kits(cx.model, game))
        .unwrap_or_default();
    let holding = (!input.is_empty())
        .then(|| kit_holding(&kits, Path::new(&input)))
        .flatten()
        .filter(|(kit, _)| !dialog.target_tags_root.starts_with(&kit.tags));
    match holding {
        Some((kit, rel)) => {
            dialog.source_kit = Some(kit.tags.clone());
            dialog.source_rel = rel;
        }
        None => {
            let kit = dialog.source_kit.clone().filter(|tags| kits.iter().any(|kit| &kit.tags == tags));
            *action = Some(ImportDialogAction::ClearSource);
            dialog.source_kit = kit;
            dialog.source_rel.clear();
        }
    }
}

fn source_panel(
    ui: &mut Ui,
    cx: &Ctx,
    dialog: &mut TagImportDialog,
    busy: bool,
    action: &mut Option<ImportDialogAction>,
) {
    ui.label(RichText::new("Source").strong());
    ui.add_space(4.0);
    let mut from = dialog.port_from;
    mode_box(ui, "port_tags_from", from.label(), !busy, |ui| {
        for option in PortFrom::ALL {
            if option_button(ui, option.label(), option.hint(), from == option, true) {
                from = option;
            }
        }
    });
    if from != dialog.port_from {
        switch_source(dialog, cx, from, action);
    }
    ui.add_space(6.0);
    let game = GameId::from_id(&dialog.target_game);
    let kit_mode = dialog.port_from.is_kit();
    if kit_mode {
        let kits = game.map(|game| port_source_kits(cx.model, game)).unwrap_or_default();
        let chosen_kit = dialog.source_kit.as_deref().and_then(|tags| {
            kits.iter()
                .find(|kit| key_identity(&kit.tags.to_string_lossy()) == key_identity(&tags.to_string_lossy()))
        });
        let chosen = dialog.source_kit.as_deref().map(|tags| {
            let name = chosen_kit.map_or_else(|| tags.display().to_string(), |kit| kit.name.clone());
            (name, tags)
        });
        // The chosen kit's game; the kit's own before one is chosen.
        let shown_game = chosen_kit
            .map(|kit| kit.game.as_str().to_owned())
            .unwrap_or_else(|| dialog.target_game.clone());
        let picked = kit_box(
            ui,
            "port_tags_source_kit",
            &shown_game,
            &kits,
            chosen.as_ref().map(|(name, tags)| (name.as_str(), *tags)),
            Some(&dialog.target_tags_root),
            !busy,
        );
        if let Some(kit) = picked {
            *action = Some(ImportDialogAction::ClearSource);
            dialog.source_kit = Some(kit.tags);
            dialog.source_rel.clear();
        }
        // The tags are the kit's game: copied as they are, or converted.
        if let Some(kit) = chosen_kit
            && dialog.source_game != kit.game.as_str()
        {
            dialog.source_game = kit.game.as_str().to_owned();
            dialog.source_game_note = format!("From {}", kit.name);
            dialog.copy = CopyImport::default();
        }
    } else {
        // Known from a kit or the tags themselves, the game is shown, not asked.
        let known = dialog.copied_from.is_some()
            || dialog.facts.as_ref().is_some_and(|facts| facts.detected_game.is_some());
        let mut choices = vec![dialog.target_game.clone()];
        choices.extend(import_sources_for(&dialog.target_game).iter().map(|game| (*game).to_owned()));
        let mut chosen = dialog.source_game.clone();
        let game = dialog.source_game.clone();
        let note = if dialog.facts_are_current() { dialog.source_game_note.clone() } else { String::new() };
        game_box(ui, "port_tags_source_game", &game, &short_note(&note), !known && !busy, &choices, &mut chosen);
        if chosen != dialog.source_game {
            dialog.source_game = chosen;
            dialog.source_game_note = "Chosen by hand".to_owned();
            dialog.copy = CopyImport::default();
        }
    }
    ui.add_space(6.0);
    if let Some(kit) = dialog.source_kit.clone().filter(|_| kit_mode) {
        let edit_id = egui::Id::unique("port_tags_source_rel");
        // A source picked some other way shows its path inside the kit, or
        // the pane goes back to Choose Folder when it is outside it.
        let input = normalize_import_input(&dialog.source_input);
        let typing = ui.ctx().memory(|memory| memory.has_focus(edit_id));
        if !typing && !input.is_empty() {
            match rel_in_kit(&kit, &input) {
                Some(rel) => dialog.source_rel = rel,
                None => {
                    dialog.port_from = PortFrom::Folder;
                    dialog.source_kit = None;
                }
            }
        }
        let open_kit = cx.model.kits.iter().position(|open| {
            open.source.as_ref().is_some_and(|source| match &source.source {
                TagSource::LooseFolder { root, .. } => {
                    key_identity(&root.to_string_lossy()) == key_identity(&kit.to_string_lossy())
                }
                _ => false,
            })
        });
        let completion = open_kit
            .and_then(|index| TagPathCompletion::for_model_kit(cx.model, index, Wanted::Tags(None)));
        let before = dialog.source_rel.clone();
        let can_clear = !dialog.source_rel.is_empty();
        let (response, browse, clear) = path_row(
            ui,
            busy,
            |ui, width| {
                add_completing(
                    ui,
                    crate::app::ui_kit::singleline_text_edit(&mut dialog.source_rel)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(placeholder_text("A folder or tag in this kit"))
                        .desired_width(width),
                    edit_id,
                    completion.as_ref(),
                    &before,
                )
                .0
            },
            "Choose a folder in this kit",
            "Clear the source",
            can_clear,
        );
        if lost_focus_once(&response) {
            let rel = normalize_import_rel(&dialog.source_rel);
            dialog.source_input = if rel.is_empty() {
                String::new()
            } else {
                kit.join(tag_path::to_relative(&rel)).display().to_string()
            };
            *action = Some(if rel.is_empty() { ImportDialogAction::ClearSource } else { ImportDialogAction::Resolve });
        }
        if browse {
            // The picker opens at the source, so at the kit when it is empty.
            if dialog.source_input.is_empty() {
                dialog.source_input = kit.display().to_string();
            }
            *action = Some(ImportDialogAction::BrowseFolder);
        }
        if clear {
            dialog.source_rel.clear();
            *action = Some(ImportDialogAction::ClearSource);
        }
    } else if !kit_mode {
        let tag = dialog.port_from == PortFrom::Tag;
        let can_clear = !dialog.source_input.is_empty();
        let (response, browse, clear) = path_row(
            ui,
            busy,
            |ui, width| {
                ui.add(
                    crate::app::ui_kit::singleline_text_edit(&mut dialog.source_input)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(placeholder_text(if tag { "A tag file" } else { "A folder of tags, or a kit" }))
                        .desired_width(width),
                )
            },
            if tag { "Choose a tag" } else { "Choose a folder of tags" },
            "Clear the source",
            can_clear,
        );
        if lost_focus_once(&response) {
            *action = Some(ImportDialogAction::Resolve);
        }
        if browse {
            *action = Some(if tag { ImportDialogAction::BrowseFile } else { ImportDialogAction::BrowseFolder });
        }
        if clear {
            *action = Some(ImportDialogAction::ClearSource);
        }
    }
    ui.add_space(4.0);
    let typed = normalize_import_input(&dialog.source_input);
    if dialog.resolving {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Checking what's in there...").color(subtle_dark()).small());
        });
        ui.ctx().request_repaint();
    } else if typed.is_empty() {
        let text = match dialog.port_from {
            PortFrom::Folder => "Pick a folder of tags, a download, or a whole kit.",
            PortFrom::Tag => "Pick a tag file.",
            _ if dialog.source_kit.is_none() => "Pick a kit, then a folder or tag in it.",
            _ => "Pick a folder or tag in this kit.",
        };
        ui.label(RichText::new(text).color(subtle_dark()).small());
    } else if !dialog.facts_are_current() {
        ui.horizontal(|ui| {
            ui.label(RichText::new("This path hasn't been checked yet.").color(import_warning_text()).small());
            if ui.small_button("Check").clicked() {
                *action = Some(ImportDialogAction::Resolve);
            }
        });
    } else if let Some(facts) = dialog.facts.as_ref() {
        // How many tags is the summary's to say; this only notes what it
        // wouldn't: an empty folder, or files that aren't tags.
        if facts.tag_files == 0 {
            ui.label(RichText::new("No tags found").color(error_text()).small());
        } else if facts.is_folder && facts.skipped_files > 0 {
            let text = match facts.skipped_files {
                1 => "1 file that isn't a tag is left out".to_owned(),
                count => format!("{count} files that aren't tags are left out"),
            };
            ui.label(RichText::new(text).color(subtle_dark()).small());
        }
    }
}

/// The note beside a known game: "from its kit", not the whole sentence.
fn short_note(note: &str) -> String {
    if note.starts_with("From ") || note.contains("kit") {
        "from its kit".to_owned()
    } else if note == "Chosen by hand" || note.is_empty() {
        String::new()
    } else if note.starts_with("Couldn't tell") {
        "couldn't tell, so assumed".to_owned()
    } else {
        "from its tags".to_owned()
    }
}

/// The destination: the kit Port Tags is in, shown not asked, and where in
/// it the tags land.
/// True while its path is being typed in, so the check waits for the user
/// to finish.
fn destination_panel(
    ui: &mut Ui,
    cx: &Ctx,
    dialog: &mut TagImportDialog,
    busy: bool,
    action: &mut Option<ImportDialogAction>,
) -> bool {
    ui.label(RichText::new("Destination").strong());
    ui.add_space(4.0);
    // Tags only ever land in an editing kit, so this is shown, not asked:
    // it keeps the two sides' rows level.
    mode_box(ui, "port_tags_to", PortFrom::Kit.label(), false, |_| {});
    ui.add_space(6.0);
    let kits = GameId::from_id(&dialog.target_game)
        .map(|game| kits_of_game(cx.model, game))
        .unwrap_or_default();
    let this_name = kits
        .iter()
        .find(|kit| {
            key_identity(&kit.tags.to_string_lossy())
                == key_identity(&dialog.target_tags_root.to_string_lossy())
        })
        .map(|kit| kit.name.clone())
        .or_else(|| {
            cx.model
                .kit_index(dialog.kit)
                .map(|index| crate::app::kits::kit_strip_label(&cx.model.kits[index]))
        })
        .unwrap_or_default();
    let target_game = dialog.target_game.clone();
    let root = dialog.target_tags_root.clone();
    // The kit Port Tags was opened in: tags are ported into it, and to
    // port into another, Port Tags is opened there.
    kit_box(
        ui,
        "port_tags_destination_kit",
        &target_game,
        &kits,
        Some((&this_name, &root)),
        None,
        false,
    );
    ui.add_space(6.0);
    let completion = cx
        .model
        .kit_index(dialog.kit)
        .and_then(|kit| TagPathCompletion::for_model_kit(cx.model, kit, Wanted::Folders));
    let before = dialog.destination_rel.clone();
    let mut changed = false;
    let can_clear = !dialog.destination_rel.is_empty();
    let (response, browse, clear) = path_row(
        ui,
        busy,
        |ui, width| {
            let (response, edited) = add_completing(
                ui,
                crate::app::ui_kit::singleline_text_edit(&mut dialog.destination_rel)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(placeholder_text("The top of the tags folder"))
                    .desired_width(width),
                egui::Id::unique("port_tags_destination"),
                completion.as_ref(),
                &before,
            );
            changed = edited;
            response
        },
        "Choose a folder in this kit",
        "Port to the top of the tags folder",
        can_clear,
    );
    if changed {
        dialog.destination_touched = true;
    }
    let response = response.on_hover_text(
        dialog
            .target_tags_root
            .join(tag_path::to_relative(&dialog.copy_destination()))
            .display()
            .to_string(),
    );
    if browse {
        *action = Some(ImportDialogAction::BrowseDestination);
    }
    if clear {
        dialog.destination_rel.clear();
        dialog.destination_touched = true;
    }
    response.has_focus()
}

#[derive(Clone, Copy)]
enum Look {
    Good,
    Warning,
    Error,
}

/// The Tag Compatibility banner: how near the two games' engines are, and
/// once the tags are converted, how many went through the games between.
fn compatibility(dialog: &TagImportDialog) -> (Look, &'static str, String) {
    let source = game_name(&dialog.source_game);
    let target = game_name(&dialog.target_game);
    let (look, title, mut text) = match engine_gap(&dialog.source_game, &dialog.target_game) {
        EngineGap::Same => (
            Look::Good,
            "Full Tag Compatibility",
            format!("Both are {target} tags, so they're copied as they are, with nothing to convert."),
        ),
        EngineGap::Close => (
            Look::Good,
            "Good Tag Compatibility",
            format!(
                "{source} and {target} are close engines, so most tags convert in full. Anything \
                 left behind is listed below."
            ),
        ),
        EngineGap::Major => (
            Look::Warning,
            "Major Engine Differences",
            format!(
                "You're porting {source} tags into {target}. These engines have major \
                 differences, but Baboon converts what it can, and lists anything lost below."
            ),
        ),
        EngineGap::Far => (
            Look::Error,
            "Engines Far Apart",
            format!(
                "{source} and {target} are far apart, and Baboon can convert little between \
                 them. Expect many tags to be left out or lose fields; they're all listed below."
            ),
        ),
        EngineGap::Unsupported => (
            Look::Error,
            "No Tag Conversion",
            format!("These are {source} tags, and Baboon can't convert those to {target} yet."),
        ),
    };
    if let Some(line) = routed_line(dialog) {
        text.push(' ');
        text.push_str(&line);
    }
    (look, title, text)
}

/// How many of the tags being ported went through other games on the
/// way, and which: None when every one converted directly.
fn routed_line(dialog: &TagImportDialog) -> Option<String> {
    let staged = dialog.staged()?;
    let review = dialog.copy.review.as_ref()?;
    let ported: HashSet<String> =
        review.items.iter().map(|item| key_identity(&item.source.to_string_lossy())).collect();
    let routed: Vec<_> = staged
        .routed_rows(dialog.copy.include_missing)
        .into_iter()
        .filter(|row| {
            row.output
                .as_ref()
                .is_none_or(|output| ported.contains(&key_identity(&output.to_string_lossy())))
        })
        .collect();
    if routed.is_empty() {
        return None;
    }
    // The games between, once each, in travel order.
    let mut via: Vec<&str> = Vec::new();
    for game in routed.iter().flat_map(|row| row.via.iter()) {
        if !via.contains(&game.as_str()) {
            via.push(game);
        }
    }
    let order = |game: &&str| {
        blam_tags::convert::CONVERSION_CHAIN.iter().position(|entry| entry == game).unwrap_or(usize::MAX)
    };
    via.sort_by_key(order);
    if order(&dialog.source_game.as_str()) > order(&dialog.target_game.as_str()) {
        via.reverse();
    }
    let names: Vec<String> = via.iter().map(|game| game_name(game)).collect();
    let games = match names.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some(match routed.len() {
        1 => format!("1 tag went through {games} on the way, so it was converted more than once."),
        count => format!(
            "{count} tags went through {games} on the way, so they were converted more than once."
        ),
    })
}

/// A banner: a title, a sentence, and a button at its right when given
/// (label, enabled). True when the button was clicked.
fn banner(ui: &mut Ui, look: Look, title: &str, text: &str, button: Option<(&str, bool)>) -> bool {
    let (fill, edge) = match look {
        Look::Good => (port_good_fill(), port_good_edge()),
        Look::Warning => (disk_banner_fill(), disk_banner_edge()),
        Look::Error => (disk_missing_fill(), disk_missing_edge()),
    };
    let mut clicked = false;
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // All Good for a good report, Warning for one to look at,
                // at twice a button icon's size.
                let icon = match look {
                    Look::Good => ButtonIcon::AllGood,
                    Look::Warning => ButtonIcon::Warning,
                    Look::Error => ButtonIcon::Errors,
                };
                ui.add(button_icon_image(ui, icon, text_dark(), 2.0 * BUTTON_ICON_SIZE));
                ui.add_space(4.0);
                let width = ui.available_width() - if button.is_some() { 180.0 } else { 0.0 };
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.label(RichText::new(title).strong().color(text_dark()));
                    ui.add(egui::Label::new(RichText::new(text).color(text_dark())).wrap());
                });
                if let Some((label, enabled)) = button {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clicked = ui.add_enabled(enabled, egui::Button::new(label)).clicked();
                    });
                }
            });
        });
    clicked
}


/// Everything under the banner: the review box, with a tab for every tag
/// picked and one for each list that has rows, and under it what the port
/// brings, which the ticks and choices above it change.
fn draw_review(
    ui: &mut Ui,
    dialog: &mut TagImportDialog,
    names: &TagNameIndex,
    game: Option<GameId>,
    busy: bool,
    footer_room: f32,
) {
    // A tick or a choice rechecks the same tags: the last review stays on
    // show meanwhile.
    if dialog.copy.staging.is_some()
        || dialog.is_including()
        || (dialog.copy.checking && dialog.copy.review.is_none())
    {
        draw_review_placeholder(ui, dialog, footer_room);
        return;
    }
    let include = dialog.copy.include_missing;
    let target_name = game_name(&dialog.target_game);
    let nothing_converted = dialog.staged().is_some_and(|staged| staged.picked.is_none());
    if dialog.copy.review.is_none() && !nothing_converted {
        return;
    }
    // The converted copies the port takes: a tag unticked leaves Field
    // Losses too.
    let ported: HashSet<String> = dialog.copy.review.as_ref().map_or_else(HashSet::new, |review| {
        review.items.iter().map(|item| key_identity(&item.source.to_string_lossy())).collect()
    });
    let (cant_port, losses, complete) = dialog.staged().map_or((0, 0, 0), |staged| {
        let losses = ported_losses(staged, include, &ported).len();
        let ported_count = dialog.copy.review.as_ref().map_or(0, |review| review.items.len());
        (staged.cant_port_rows(include).len(), losses, ported_count.saturating_sub(losses))
    });
    let (all_ticks, missing_ticks): (Vec<bool>, Vec<bool>) = match dialog.copy.review.as_ref() {
        Some(review) => (
            review.all.iter().map(|tag| dialog.port_tag_ticked(&tag.rel)).collect(),
            review.chain.iter().map(|row| dialog.missing_ticked(&row.path)).collect(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let review = dialog.copy.review.as_ref();

    // One box, with a tab for every tag picked and one for each list that
    // has rows. Can't Port and Field Losses have nothing to choose, so they
    // never wait on an answer.
    let all = review.map_or(0, |review| review.all.len());
    let missing = review.map_or(0, |review| review.chain.len());
    let conflicts = review.map_or(0, |review| review.clashes());
    // Answers are kept while the source or destination changes, so a list
    // that goes away and comes back keeps its choice.
    let mut tabs = Vec::new();
    if all > 0 {
        tabs.push((PortTab::AllTags, "All Tags", all, false));
    }
    if conflicts > 0 {
        tabs.push((PortTab::Conflicts, "Conflicts", conflicts, !dialog.copy.conflicts_chosen));
    }
    if missing > 0 {
        let waiting = !dialog.copy.missing_chosen && review.is_some_and(CopyReview::includable);
        tabs.push((PortTab::MissingReferences, "Missing References", missing, waiting));
    }
    if cant_port > 0 {
        tabs.push((PortTab::CantPort, "Can't Port", cant_port, false));
    }
    if losses > 0 {
        tabs.push((PortTab::FieldLosses, "Field Losses", losses, false));
    }
    // The summary's room, from its last measure and how many bullets it had
    // then: a bullet added or taken away this frame is allowed for now, so
    // the box gives up the room rather than the window growing.
    let left_out = all_ticks.iter().filter(|ticked| !**ticked).count();
    let bullets = summary_bullets(
        dialog.copy.review.as_ref(),
        left_out,
        complete,
        losses,
        cant_port,
        &target_name,
    );
    // The bullets are laid out at the panel's width to know their height,
    // as a long one wraps in a narrow window; the rest of the panel is
    // measured as last drawn.
    let summary_id = egui::Id::unique("port_tags_summary_room");
    let bullet_width = ui.available_width() - 2.0 * (PANEL_MARGIN + 1.0);
    let bullets_height = bullets_height(ui, &bullets, bullet_width);
    let summary_frame = ui.data(|data| data.get_temp::<f32>(summary_id)).unwrap_or(60.0);
    let summary_room = summary_frame + bullets_height;
    let mut toggles: Vec<(String, bool)> = Vec::new();
    let mut missing_toggles: Vec<(String, bool)> = Vec::new();
    let mut tick_all = None;
    let mut picked = None;
    let tab = tabs.first().map(|(first, ..)| {
        // A tab with nothing left to show hands over to the first.
        if tabs.iter().any(|(tab, ..)| *tab == dialog.copy.tab) { dialog.copy.tab } else { *first }
    });
    if let Some(tab) = tab {
        gap(ui);
        // The box takes the window's height, less the summary under it.
        // Below the summary: the gap above the footer, which takes in the
        // spacing egui adds after it and after the window's body.
        let below = FOOTER_GAP.max(2.0 * ui.spacing().item_spacing.y);
        let height =
            (ui.available_height() - footer_room - below - summary_room - GAP).max(MIN_BOXES_HEIGHT);
        let width = ui.available_width();
        let source_game = game_name(&dialog.source_game);
        let target_game = game_name(&dialog.target_game);
        // Their rows are the source's tags, so they take its game's icons.
        let source_id = GameId::from_id(&dialog.source_game);
        ui.allocate_ui_with_layout(Vec2::new(width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
            let mut header = |ui: &mut Ui| {
                let (clicked, bar) = tab_strip(ui, &tabs, tab);
                picked = clicked;
                bar
            };
            let copy = &mut dialog.copy;
            match (tab, copy.review.as_ref()) {
                (PortTab::AllTags, Some(review)) => all_tags_box(
                    ui,
                    &mut header,
                    review,
                    &all_ticks,
                    names,
                    game,
                    busy,
                    &mut toggles,
                    &mut tick_all,
                ),
                (PortTab::MissingReferences, Some(review)) => missing_box(
                    ui,
                    &mut header,
                    &mut copy.include_missing,
                    &mut copy.include_place,
                    &mut copy.missing_chosen,
                    review,
                    copy.staged.as_ref(),
                    names,
                    game,
                    busy,
                    &missing_ticks,
                    &mut missing_toggles,
                ),
                (PortTab::Conflicts, Some(review)) => conflicts_box(
                    ui,
                    &mut header,
                    &mut copy.conflicts,
                    &mut copy.conflicts_chosen,
                    review,
                    game,
                    busy,
                ),
                (PortTab::CantPort, _) => {
                    if let Some(staged) = copy.staged.as_ref() {
                        cant_port_box(ui, &mut header, staged, copy.include_missing, &source_game, source_id);
                    }
                }
                (PortTab::FieldLosses, _) => {
                    if let Some(staged) = copy.staged.as_ref() {
                        let rows = ported_losses(staged, copy.include_missing, &ported);
                        losses_box(ui, &mut header, rows, &target_game, source_id);
                    }
                }
                _ => {}
            }
        });
        dialog.copy.tab = picked.unwrap_or(tab);
    }
    if let Some(ticked) = tick_all {
        let rels: Vec<String> = dialog
            .copy
            .review
            .as_ref()
            .map(|review| review.all.iter().map(|tag| tag.rel.clone()).collect())
            .unwrap_or_default();
        dialog.tick_port_tags(rels.iter().map(String::as_str), ticked);
    }
    for (rel, ticked) in toggles {
        dialog.tick_port_tags([rel.as_str()], ticked);
    }
    for (rel, ticked) in missing_toggles {
        dialog.tick_missing(&rel, ticked);
    }

    // What the port brings, under the choices that change it.
    gap(ui);
    let top = ui.cursor().top();
    let review = dialog.copy.review.as_ref();
    let updating = dialog.copy.checking;
    let mut drawn = 0.0;
    panel(ui, |ui| {
        let porting = review.map_or(0, |review| review.items.len());
        ui.horizontal(|ui| {
            // As tall with the spinner as without it.
            ui.set_min_height(ui.spacing().interact_size.y);
            ui.label(RichText::new(match porting {
                1 => "Porting 1 Tag".to_owned(),
                count => format!("Porting {count} Tags"),
            }).strong());
            if updating {
                ui.spinner();
                ui.label(RichText::new("Updating\u{2026}").small().color(subtle_dark()));
                ui.ctx().request_repaint();
            }
        });
        ui.add_space(4.0);
        for bullet in bullets {
            let line = ui.label(format!("\u{2022}  {bullet}"));
            drawn += line.rect.height() + ui.spacing().item_spacing.y;
        }
    });
    let frame = ui.min_rect().bottom() - top - drawn;
    if (frame - summary_frame).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(summary_id, frame));
        ui.ctx().request_repaint();
    }
}

/// How tall the summary's bullets are at `width`, each with the spacing
/// after it.
fn bullets_height(ui: &Ui, bullets: &[String], width: f32) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let spacing = ui.spacing().item_spacing.y;
    bullets
        .iter()
        .map(|bullet| {
            let text = format!("\u{2022}  {bullet}");
            let galley = ui.fonts_mut(|fonts| fonts.layout(text, font.clone(), Color32::PLACEHOLDER, width));
            galley.size().y + spacing
        })
        .sum()
}

/// The summary's bullets: what the port brings, under the choices above.
fn summary_bullets(
    review: Option<&CopyReview>,
    left_out: usize,
    complete: usize,
    losses: usize,
    cant_port: usize,
    target_name: &str,
) -> Vec<String> {
    let mut bullets = Vec::new();
    let Some(review) = review else {
        bullets.push("None of these tags can be ported - see Can't Port above".to_owned());
        return bullets;
    };
    match review.new_tags() {
        0 => {}
        1 => bullets.push("1 new tag".to_owned()),
        count => bullets.push(format!("{count} new tags")),
    }
    if !review.included.is_empty() {
        bullets.push(format!(
            "{} of them referenced by the others, from the source",
            review.included.len()
        ));
    }
    match left_out {
        0 => {}
        1 => bullets.push("1 tag unticked, and left out".to_owned()),
        count => bullets.push(format!("{count} tags unticked, and left out")),
    }
    match review.identical() {
        0 => {}
        1 => bullets.push("1 tag is already here, but is identical - it will be ignored".to_owned()),
        count => bullets.push(format!(
            "{count} tags are already here, but are identical - these will be ignored"
        )),
    }
    match review.clashes() {
        0 => {}
        1 => bullets.push("1 tag is already here, but has changes - see Conflicts above".to_owned()),
        count => bullets.push(format!(
            "{count} tags are already here, but have changes - see Conflicts above"
        )),
    }
    // Only a conversion counts these; a same-game copy has nothing to
    // bring across.
    match complete {
        0 => {}
        1 => bullets.push(format!("1 tag converts to {target_name} in full")),
        count => bullets.push(format!("{count} tags convert to {target_name} in full")),
    }
    match losses {
        0 => {}
        1 => bullets.push(
            "1 tag leaves some fields behind - see Field Losses above".to_owned(),
        ),
        count => bullets.push(format!(
            "{count} tags leave some fields behind - see Field Losses above"
        )),
    }
    match cant_port {
        0 => {}
        1 => bullets.push("1 tag can't be ported, and is left out - see Can't Port above".to_owned()),
        count => bullets.push(format!(
            "{count} tags can't be ported, and are left out - see Can't Port above"
        )),
    }
    bullets
}

/// The Field Losses rows of the tags the port takes: one whose converted
/// copy isn't among them was unticked.
fn ported_losses<'a>(staged: &'a Staged, include: bool, ported: &HashSet<String>) -> Vec<&'a FieldLoss> {
    staged
        .loss_rows(include)
        .into_iter()
        .filter(|row| {
            row.output
                .as_ref()
                .is_none_or(|output| ported.contains(&key_identity(&output.to_string_lossy())))
        })
        .collect()
}

/// Room for a row's checkbox, before its icon.
const TICK_WIDTH: f32 = 26.0;

/// A row with a checkbox before it. True when the checkbox was clicked.
fn tick_row(ui: &mut Ui, ticked: &mut bool, enabled: bool, rest: impl FnOnce(&mut Ui)) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.set_min_height(ROW_HEIGHT);
        ui.allocate_ui_with_layout(
            Vec2::new(TICK_WIDTH, ROW_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                changed = ui.add_enabled(enabled, ThemedCheckbox::without_text(ticked)).changed();
            },
        );
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), ROW_HEIGHT),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                // An unticked tag is drawn faint, as it won't come.
                if !*ticked {
                    ui.set_opacity(0.5);
                }
                rest(ui);
            },
        );
    });
    changed
}

/// All Tags: every tag picked, each with a checkbox. Unticking one leaves
/// it out of the port and every list; one the ticked tags still need then
/// shows under Missing References, and its row here says so.
#[allow(clippy::too_many_arguments)]
fn all_tags_box(
    ui: &mut Ui,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    review: &CopyReview,
    ticks: &[bool],
    names: &TagNameIndex,
    game: Option<GameId>,
    busy: bool,
    toggles: &mut Vec<(String, bool)>,
    tick_all: &mut Option<bool>,
) {
    let total = review.all.len();
    let ticked = ticks.iter().filter(|ticked| **ticked).count();
    let clashes: HashMap<String, &Clash> =
        review.items.iter().map(|item| (key_identity(&item.rel), &item.clash)).collect();
    let needed: HashMap<String, usize> =
        review.chain.iter().map(|row| (key_identity(&row.path), row.needed_by.len())).collect();
    let group = |path: &str| {
        tag_path::split_extension(path).and_then(|(_, extension)| names.group_tag_for(extension))
    };
    list_box(
        ui,
        "port_tags_all",
        header,
        "Untick any tags you don't want to bring after all.",
        total,
        |ui, index| {
            let tag = &review.all[index];
            let id = key_identity(&tag.rel);
            let mut on = ticks.get(index).copied().unwrap_or(true);
            let (note, color, hover) = if on {
                match clashes.get(&id) {
                    Some(Clash::None) => ("new".to_owned(), subtle_dark(), "New to this kit".to_owned()),
                    Some(Clash::Identical) => (
                        "already here".to_owned(),
                        subtle_dark(),
                        "Already here and identical, so it's left as it is".to_owned(),
                    ),
                    Some(_) => (
                        "already here, with changes".to_owned(),
                        import_warning_text(),
                        "Already here, but different - see Conflicts".to_owned(),
                    ),
                    None => (String::new(), subtle_dark(), String::new()),
                }
            } else {
                match needed.get(&id).copied().unwrap_or(0) {
                    0 => ("left out".to_owned(), subtle_dark(), "Unticked, so it isn't ported".to_owned()),
                    count => (
                        format!("left out \u{b7} needed by {count}"),
                        import_warning_text(),
                        format!(
                            "Unticked, so it isn't ported, but {} the ported tags reference it - \
                             see Missing References",
                            if count == 1 { "one of".to_owned() } else { format!("{count} of") }
                        ),
                    ),
                }
            };
            let hover = if hover.is_empty() { tag.rel.clone() } else { format!("{}\n{hover}", tag.rel) };
            let icon = RenameIcon::Tag(Some(tag.group_tag).filter(|group| *group != 0).or_else(|| group(&tag.rel)));
            if tick_row(ui, &mut on, !busy, |ui| box_row(ui, icon, game, &tag.rel, &note, color, &hover)) {
                toggles.push((tag.rel.clone(), on));
            }
        },
        |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_height(ui.spacing().interact_size.y);
                let mut all_on = ticked == total;
                let mixed = ticked > 0 && ticked < total;
                if ui
                    .add_enabled(!busy, ThemedCheckbox::new(&mut all_on, "All Tags").indeterminate(mixed))
                    .changed()
                {
                    *tick_all = Some(all_on);
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("{ticked} of {total} ticked"))
                        .small()
                        .color(subtle_dark()),
                );
            });
        },
    );
}

/// While the review is being worked out: its summary panel and its box, in
/// their places but empty, so the window keeps its shape and the lists
/// arrive into it. The panel says what is happening and how far it has got.
fn draw_review_placeholder(ui: &mut Ui, dialog: &TagImportDialog, footer_room: f32) {
    let target = game_name(&dialog.target_game);
    let converting = dialog.copy.staging.is_some() || dialog.is_including();
    let progress = dialog
        .progress
        .as_ref()
        .filter(|progress| converting && progress.total > 0);
    let (doing, why) = if dialog.is_including() {
        (
            format!("Converting the tags they reference to {target}"),
            "The same way: a copy of each, to see what comes across. Nothing is written to \
             your kit until you Port."
                .to_owned(),
        )
    } else if converting {
        (
            format!("Converting the tags to {target}"),
            "Baboon converts a copy of each tag to see exactly what comes across, and what \
             can't. Nothing is written to your kit until you Port."
                .to_owned(),
        )
    } else {
        (
            "Checking the tags against this kit".to_owned(),
            "What's already here, and what the tags reference. Nothing is written to your \
             kit until you Port."
                .to_owned(),
        )
    };
    gap(ui);
    panel(ui, |ui| {
        ui.label(RichText::new("Porting Tags").strong().color(subtle_dark()));
        ui.add_space(4.0);
        match progress {
            Some(progress) => {
                let text = format!("{doing}: {} of {}", progress.processed, progress.total);
                let fraction = progress.processed as f32 / progress.total as f32;
                ui.add(
                    egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
                        .text(RichText::new(text).color(text_dark())),
                );
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(format!("{doing}\u{2026}")).color(text_dark()));
                });
            }
        }
        ui.add_space(4.0);
        ui.label(RichText::new(why).small().color(subtle_dark()));
    });
    ui.ctx().request_repaint();
    gap(ui);
    // The box, as tall as it will be, with its tab band and footer empty.
    let below = FOOTER_GAP.max(2.0 * ui.spacing().item_spacing.y);
    let height = (ui.available_height() - footer_room - below).max(MIN_BOXES_HEIGHT);
    let width = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
        let mut header = |ui: &mut Ui| {
            // As tall as a tab, so the band doesn't jump when they arrive.
            let tab = 20.0 + BUTTON_ICON_SIZE.max(ui.text_style_height(&egui::TextStyle::Button));
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), tab), Sense::hover());
            ui.add_space(TAB_RULE_GAP);
            bar.with_max_y(bar.bottom() + TAB_RULE_GAP)
        };
        list_box(ui, "port_tags_placeholder", &mut header, "", 0, |_, _| {}, |ui| note_footer(ui, ""));
    });
}

/// The box's header: a band with one tab per list, drawn like the switch
/// between a tag's fields and its preview. A tab still waiting for its
/// dropdown to be answered has an amber dot. The tab clicked, if any, and
/// the band.
fn tab_strip(ui: &mut Ui, tabs: &[(PortTab, &str, usize, bool)], chosen: PortTab) -> (Option<PortTab>, egui::Rect) {
    let mut picked = None;
    let bar = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (tab, title, count, pending) in tabs {
                let mut response = crate::app::editor::view_counted_tab_button(ui, title, *count, *tab == chosen);
                if *pending {
                    let rect = response.rect;
                    ui.painter().circle_filled(
                        egui::pos2(rect.right() - 10.0, rect.center().y),
                        3.0,
                        import_warning_text(),
                    );
                    response = response.on_hover_text("Choose what happens to these before porting");
                }
                if response.clicked() {
                    picked = Some(*tab);
                }
            }
        })
        .response
        .rect;
    // A pixel under the tabs, so the selected tab's underline sits above
    // the rule the box draws under the band rather than behind it.
    ui.add_space(TAB_RULE_GAP);
    (picked, bar.with_max_y(bar.bottom() + TAB_RULE_GAP))
}

const TAB_RULE_GAP: f32 = 1.0;

/// One row of a box: the tag's icon, its path with the folder muted, and a
/// note at the right in `color`. `hover` is its tooltip.
#[allow(clippy::too_many_arguments)]
fn box_row(
    ui: &mut Ui,
    icon: RenameIcon,
    game: Option<GameId>,
    path: &str,
    note: &str,
    color: Color32,
    hover: &str,
) {
    let (row, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(note.to_owned(), font, color);
    let note_width = if note.is_empty() { 0.0 } else { galley.size().x + 12.0 };
    let path_rect =
        egui::Rect::from_min_max(row.min, egui::pos2(row.right() - note_width, row.bottom()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(path_rect));
    draw_item_row(&mut child, icon, game, path, ROW_HEIGHT);
    if !note.is_empty() {
        ui.painter().galley(
            egui::pos2(row.right() - galley.size().x, row.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        ui.painter().hline(
            egui::Rangef::new(path_rect.right(), row.right()),
            row.bottom() - 0.5,
            Stroke::new(1.0, foundation_block_edge()),
        );
    }
    response.on_hover_text(hover);
}

/// A box with a title, a line under it, scrolling rows, and a footer band
/// like the window's own: a hint at the left and a dropdown at the right.
/// It fills the height it is given, so the rows get the room. `header`
/// draws its tab band, and returns the band.
fn list_box(
    ui: &mut Ui,
    id: &str,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    subtitle: &str,
    rows: usize,
    mut draw_row: impl FnMut(&mut Ui, usize),
    footer: impl FnOnce(&mut Ui),
) {
    // Painted first, so it sits under the box's border and the footer.
    let band = ui.painter().add(egui::Shape::Noop);
    let header_band = ui.painter().add(egui::Shape::Noop);
    let stroke = Stroke::new(1.0, foundation_block_edge());
    let mut footer_top = 0.0;
    let mut bar = egui::Rect::NOTHING;
    let frame = egui::Frame::NONE
        .stroke(stroke)
        .corner_radius(crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS)
        .inner_margin(egui::Margin {
            left: PANEL_MARGIN as i8,
            right: PANEL_MARGIN as i8,
            top: 0,
            bottom: FOOTER_PADDING as i8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(ui.available_height());
            bar = header(ui);
            ui.add_space(4.0);
            ui.label(RichText::new(subtitle).italics().small().color(subtle_dark()));
            ui.add_space(6.0);
            // The footer from the bottom up; the rows fill what is left.
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                footer_top = ui.horizontal(footer).response.rect.top();
                ui.add_space(2.0 * FOOTER_PADDING);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    let height = ui.available_height().max(ROW_HEIGHT);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    crate::app::ScrollArea::vertical()
                        .id_salt(id)
                        .auto_shrink([false, false])
                        .min_scrolled_height(height)
                        .max_height(height)
                        .show_rows(ui, ROW_HEIGHT, rows, |ui, visible| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for row in visible {
                                draw_row(ui, row);
                            }
                        });
                });
            });
        });
    let outer = frame.response.rect.shrink(stroke.width);
    // The tab band, ruled off from the rows below it.
    crate::app::ui_kit::paint_frame_band(
        ui,
        header_band,
        egui::Rect::from_min_max(outer.min, egui::pos2(outer.right(), bar.bottom())),
        crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS.into(),
        stroke,
        foundation_block_bar(),
        true,
    );
    ui.painter().hline(outer.x_range(), bar.bottom() - 0.5, stroke);
    let inner = egui::Rect::from_min_max(egui::pos2(outer.left(), footer_top - FOOTER_PADDING), outer.max);
    crate::app::ui_kit::paint_frame_band(
        ui,
        band,
        inner,
        crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS.into(),
        stroke,
        foundation_block_bar(),
        false,
    );
}

/// A dropdown option: its name, and a muted line under it saying what it
/// does. True when clicked.
fn option_button(ui: &mut Ui, label: &str, hint: &str, selected: bool, enabled: bool) -> bool {
    let mut job = egui::text::LayoutJob::default();
    let style = ui.style().clone();
    RichText::new(label).color(text_dark()).append_to(
        &mut job,
        &style,
        egui::FontSelection::Default,
        egui::Align::Min,
    );
    // A little air between the name and its line.
    RichText::new(format!("\n{hint}")).small().color(subtle_dark()).line_height(Some(18.0)).append_to(
        &mut job,
        &style,
        egui::FontSelection::Default,
        egui::Align::Min,
    );
    // Roomier than a plain menu row, with a gap between options.
    let clicked = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(10.0, 7.0);
            let clicked = ui
                .add_enabled(
                    enabled,
                    egui::Button::selectable(selected, job).min_size(Vec2::new(300.0, 0.0)),
                )
                .clicked();
            ui.add_space(OPTION_GAP);
            clicked
        })
        .inner;
    if clicked {
        close_menu(ui);
    }
    clicked
}

/// The footer's hint at the left and its dropdown at the right.
fn box_footer(ui: &mut Ui, hint: &str, chosen: &str, busy: bool, options: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_enabled_ui(!busy, |ui| {
            text_dropdown_button(ui, chosen, None, options);
        });
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(hint).small().color(subtle_dark())).wrap());
        });
    });
}

const FIX_LATER: &str = "Fix Later";
/// A dropdown nobody has answered yet.
const CHOOSE: &str = "Choose\u{2026}";
const INCLUDE_MATCHING: &str = "Include at Matching Paths";
const INCLUDE_ALONGSIDE: &str = "Include Alongside";

/// The Missing References box. Its rows are the same under every option:
/// the tags the port needs that the kit hasn't got, followed down through
/// the ones the source has. Under Fix Later, the rows only an included tag
/// needs are greyed, as they don't matter then. Under an Include option,
/// an included row shows where it lands.
#[allow(clippy::too_many_arguments)]
fn missing_box(
    ui: &mut Ui,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    include: &mut bool,
    place: &mut IncludePlace,
    answered: &mut bool,
    review: &CopyReview,
    staged: Option<&Staged>,
    names: &TagNameIndex,
    game: Option<GameId>,
    busy: bool,
    ticks: &[bool],
    toggles: &mut Vec<(String, bool)>,
) {
    let chain = &review.chain;
    // With nothing the source has, there is nothing to choose: Fix Later.
    let in_source = chain.iter().filter(|row| row.in_source).count();
    let fixed_later = in_source == 0;
    let including = *include && !fixed_later;
    let alongside = *place == IncludePlace::Alongside;
    let shown_answered = *answered || fixed_later;
    // A conversion's referenced tags aren't converted until Include These
    // is chosen, and converting them takes a while.
    let to_convert = staged.is_some_and(|staged| staged.included.is_none());
    let greyed = chain.iter().filter(|row| !row.direct).count();
    let group = |path: &str| {
        tag_path::split_extension(path).and_then(|(_, extension)| names.group_tag_for(extension))
    };
    let target_name = game.map_or("this kit's game", GameId::display_name);
    let hint = if fixed_later {
        "None of these are in the source. Baboon will offer Fix Dependencies after porting.".to_owned()
    } else if !*answered {
        "Choose whether to port the ones the source has, or fix them later".to_owned()
    } else if including {
        match review.included.len() {
            0 => "None of them are in the source".to_owned(),
            1 => "1 comes from the source and is ported too".to_owned(),
            count => format!("{count} come from the source and are ported too"),
        }
    } else if greyed > 0 {
        "Greyed tags are only needed by ones an Include option would port".to_owned()
    } else {
        "Baboon will offer Fix Dependencies after porting.".to_owned()
    };
    list_box(
        ui,
        "port_tags_missing",
        header,
        "These tags are referenced by the source tags, but are not included in the port.",
        chain.len(),
        |ui, index| {
            let row = &chain[index];
            // Under an Include option, each tag the source has can be
            // unticked to leave it missing.
            let tickable = including && row.in_source;
            let mut ticked = !tickable || ticks.get(index).copied().unwrap_or(true);
            let needed_by = row.needed_by.join("\n");
            // Where an included row lands, which Include Alongside moves.
            let lands = review
                .included
                .iter()
                .find(|tag| key_identity(&tag.from) == key_identity(&row.path))
                .filter(|_| including && row.in_source);
            let shown_path = lands.map_or(row.path.as_str(), |tag| tag.to.as_str());
            let (note, color, hover) = match (row.in_source, including) {
                (true, true) if !ticked => (
                    "left out",
                    subtle_dark(),
                    format!("{}\nUnticked, so it stays missing. Needed by:\n{needed_by}", row.path),
                ),
                (true, true) => (
                    "included",
                    match_tick(),
                    match lands {
                        Some(tag) if tag.to != tag.from => format!(
                            "{}\nPorted too, from {} in the source. Needed by:\n{needed_by}",
                            tag.to, tag.from
                        ),
                        Some(_) if alongside => format!(
                            "{}\nPorted too, at its matching path: the game looks for it \
                             there. Needed by:\n{needed_by}",
                            row.path
                        ),
                        _ => format!(
                            "{}\nPorted too, from the same path in the source. Needed by:\n{needed_by}",
                            row.path
                        ),
                    },
                ),
                (true, false) => (
                    "in the source",
                    subtle_dark(),
                    format!("{}\nNeeded by:\n{needed_by}", row.path),
                ),
                // Include These tried it, but it doesn't convert.
                (false, _) if staged.is_some_and(|staged| staged.refused(&row.path, names)) => (
                    "can't be ported",
                    import_warning_text(),
                    format!(
                        "{}\nThe source has it, but it can't be converted for this kit - see \
                         Can't Port.\nNeeded by:\n{needed_by}",
                        row.path
                    ),
                ),
                (false, _) => (
                    "not in the source",
                    import_warning_text(),
                    format!("{}\nNeeded by:\n{needed_by}", row.path),
                ),
            };
            let hover = if !including && !row.direct {
                format!("{hover}\n\nOnly needed if the tags above are included.")
            } else {
                hover
            };
            if tickable {
                let shown = |ui: &mut Ui| {
                    box_row(ui, RenameIcon::Tag(group(&row.path)), game, shown_path, note, color, &hover);
                };
                if tick_row(ui, &mut ticked, !busy, shown) {
                    toggles.push((row.path.clone(), ticked));
                }
                return;
            }
            // In line with the ticked rows, where there are any.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if including && in_source > 0 {
                    ui.add_space(TICK_WIDTH);
                }
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), ROW_HEIGHT),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        if !including && !row.direct {
                            ui.set_opacity(0.4);
                        }
                        box_row(ui, RenameIcon::Tag(group(&row.path)), game, shown_path, note, color, &hover);
                    },
                );
            });
        },
        |ui| {
            let chosen = match (shown_answered, including, *place) {
                (false, _, _) => CHOOSE,
                (true, true, IncludePlace::Matching) => INCLUDE_MATCHING,
                (true, true, IncludePlace::Alongside) => INCLUDE_ALONGSIDE,
                (true, false, _) => FIX_LATER,
            };
            // What either Include option does first, for a conversion.
            let converts = match (to_convert, in_source) {
                (false, _) => String::new(),
                (true, 1) => format!(" Converts the 1 the source has to {target_name} first."),
                (true, count) => format!(
                    " Converts the {count} the source has to {target_name} first, which can take a while."
                ),
            };
            let matching_hint =
                format!("Port the ones the source has too, at the same paths as in the source.{converts}");
            let alongside_hint = format!(
                "Port the ones the source has too, in their own folders beside the ported \
                 tags, with references fixed to match.{converts}"
            );
            box_footer(ui, &hint, chosen, busy, |ui| {
                if option_button(
                    ui,
                    FIX_LATER,
                    "Port without them, and fix their references afterwards",
                    shown_answered && !including,
                    true,
                ) {
                    *include = false;
                    *answered = true;
                }
                for (label, hint, option) in [
                    (INCLUDE_MATCHING, &matching_hint, IncludePlace::Matching),
                    (INCLUDE_ALONGSIDE, &alongside_hint, IncludePlace::Alongside),
                ] {
                    if option_button(
                        ui,
                        label,
                        hint,
                        shown_answered && including && *place == option,
                        in_source > 0,
                    ) {
                        *include = true;
                        *place = option;
                        *answered = true;
                    }
                }
            });
        },
    );
}

fn conflicts_box(
    ui: &mut Ui,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    policy: &mut ConflictPolicy,
    answered: &mut bool,
    review: &CopyReview,
    game: Option<GameId>,
    busy: bool,
) {
    let tags: Vec<usize> = (0..review.items.len())
        .filter(|&index| review.items[index].clash.needs_choice())
        .collect();
    let rows = tags.len();
    list_box(
        ui,
        "port_tags_conflicts",
        header,
        "These tags already exist in the location you are porting tags to.",
        rows,
        |ui, row| {
            let index = tags[row];
            {
                let item = &review.items[index];
                let (note, color) = if review.unsaved[index] {
                    ("unsaved changes", import_warning_text())
                } else if matches!(item.clash, Clash::Folder) {
                    ("a folder here", subtle_dark())
                } else {
                    ("", subtle_dark())
                };
                let hover = match &item.clash {
                    Clash::Differs { incoming_info, existing_info, .. } => format!(
                        "{}\nHere: {}\nIncoming: {}",
                        item.target_rel,
                        describe_file(existing_info),
                        describe_file(incoming_info)
                    ),
                    _ => format!("{}\nA folder here has this name", item.target_rel),
                };
                let icon = RenameIcon::Tag(Some(item.group_tag));
                box_row(ui, icon, game, &item.target_rel, note, color, &hover);
            }
        },
        |ui| {
            let (hint, chosen) = if *answered {
                (policy.hint(), policy.label())
            } else {
                ("Choose what happens to the tags already here", CHOOSE)
            };
            box_footer(ui, hint, chosen, busy, |ui| {
                for option in ConflictPolicy::ALL {
                    if option_button(ui, option.label(), option.hint(), *answered && *policy == option, true) {
                        *policy = option;
                        *answered = true;
                    }
                }
            });
        },
    );
}

/// The footer of a list with nothing to choose: its hint alone.
fn note_footer(ui: &mut Ui, hint: &str) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        // As tall as a footer with a dropdown, so the box doesn't jump
        // between tabs.
        ui.set_min_height(ui.spacing().interact_size.y);
        ui.add(egui::Label::new(RichText::new(hint).small().color(subtle_dark())).wrap());
    });
}

/// The icon for one of `game`'s tag paths, by what that game calls its
/// extension: the source's, which can differ from the kit's (Halo CE's
/// `model` is `mode`, Halo 3's is `hlmt`).
fn path_icon(game: Option<GameId>, path: &str) -> RenameIcon {
    let groups = crate::app::help::bundled_group_hierarchy(game);
    RenameIcon::Tag(tag_path::split_extension(path).and_then(|(_, extension)| groups.group_named(extension)))
}

/// The tags a conversion leaves out: the source's tags that don't convert,
/// with why on hover.
fn cant_port_box(
    ui: &mut Ui,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    staged: &Staged,
    include: bool,
    source_game: &str,
    game: Option<GameId>,
) {
    let rows = staged.cant_port_rows(include);
    list_box(
        ui,
        "port_tags_cant_port",
        header,
        "These tags can't be converted, so they're left out of the port.",
        rows.len(),
        |ui, row| {
            let row = &rows[row];
            let hover = format!("{}\n{}", row.path, row.why);
            box_row(ui, path_icon(game, &row.path), game, &row.path, "left out", import_warning_text(), &hover);
        },
        |ui| note_footer(ui, &format!("Nothing to choose: these {source_game} tags stay where they are.")),
    );
}

/// Where a field sits in its tag, in the Field Losses list: "variants ›
/// voice".
fn field_path_text(path: &str) -> String {
    path.replace('/', " \u{203a} ")
}

/// One line of the Field Losses list: a tag, or one of the fields it loses
/// (its index in the tag's list) while the tag is open.
#[derive(Clone, Copy)]
enum LossLine {
    Tag(usize),
    Field(usize, usize),
}

/// The tags a conversion ports without some of their fields: whatever the
/// kit's game has no place for, audited or not. Each tag opens with its
/// chevron to list its fields, each with the converter's reason, as Compare
/// lists a tag's differing fields.
/// Where a Field Losses row's second column starts: the lost fields'
/// reasons, and the tag rows' counts above them.
fn loss_split(rect: egui::Rect) -> f32 {
    let left = rect.left() + LOSS_CHEVRON_WIDTH + LOSS_FIELD_INSET;
    left + ((rect.right() - left) * 0.42).max(120.0)
}

fn losses_box(
    ui: &mut Ui,
    header: &mut dyn FnMut(&mut Ui) -> egui::Rect,
    rows: Vec<&FieldLoss>,
    target_game: &str,
    game: Option<GameId>,
) {
    // Which tags are open, by path, kept while the window is.
    let open_id = egui::Id::unique("port_tags_field_losses_open");
    let mut open: HashSet<String> = ui.data(|data| data.get_temp(open_id)).unwrap_or_default();
    let mut lines = Vec::new();
    for (tag, row) in rows.iter().enumerate() {
        lines.push(LossLine::Tag(tag));
        if open.contains(&row.path) {
            lines.extend((0..row.fields.len()).map(|field| LossLine::Field(tag, field)));
        }
    }
    let mut toggled = None;
    let mut all = None;
    list_box(
        ui,
        "port_tags_field_losses",
        header,
        &format!("These tags are ported without the fields {target_game} has no place for."),
        lines.len(),
        |ui, line| match lines[line] {
            LossLine::Tag(tag) => {
                let row = &rows[tag];
                let note = match row.fields.len() {
                    1 => "1 field left behind".to_owned(),
                    count => format!("{count} fields left behind"),
                };
                let is_open = open.contains(&row.path);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
                let chevron = egui::Rect::from_min_size(rect.min, Vec2::new(LOSS_CHEVRON_WIDTH, ROW_HEIGHT));
                crate::app::ui_kit::paint_disclosure_chevron(ui, chevron.center(), if is_open { 1.0 } else { 0.0 });
                // The count sits in the reasons' column, lined up with them.
                let split = loss_split(rect);
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.with_min_x(chevron.right()).with_max_x(split - 8.0)),
                );
                let hover = format!(
                    "{}\n{}",
                    row.path,
                    if is_open { "Click to hide its fields" } else { "Click to list its fields" }
                );
                box_row(&mut child, path_icon(game, &row.path), game, &row.path, "", subtle_dark(), &hover);
                let galley = ui.painter().layout_no_wrap(
                    note,
                    egui::TextStyle::Small.resolve(ui.style()),
                    subtle_dark(),
                );
                ui.painter().galley(
                    egui::pos2(split, rect.center().y - galley.size().y / 2.0),
                    galley,
                    subtle_dark(),
                );
                // The row's line runs on under the count, as box_row's does.
                ui.painter().hline(
                    egui::Rangef::new(split - 8.0, rect.right()),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0, foundation_block_edge()),
                );
                if ui.interact(rect, ui.scope_id().with(("loss_tag", tag)), Sense::click()).clicked() {
                    toggled = Some(row.path.clone());
                }
            }
            LossLine::Field(tag, field) => {
                let lost = &rows[tag].fields[field];
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), LOSS_FIELD_HEIGHT), Sense::hover());
                // Striped, as Compare's rows are, and set in under the tag.
                if field % 2 == 0 {
                    ui.painter().rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
                }
                let left = rect.left() + LOSS_CHEVRON_WIDTH + LOSS_FIELD_INSET;
                let split = loss_split(rect);
                let font = egui::TextStyle::Small.resolve(ui.style());
                let mono = egui::FontId::monospace(font.size);
                let path_rect = egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(split - 8.0, rect.bottom()));
                let why_rect = egui::Rect::from_min_max(egui::pos2(split, rect.top()), egui::pos2(rect.right() - 4.0, rect.bottom()));
                let path = field_path_text(&lost.path);
                for (text, font, color, within) in [
                    (path.as_str(), mono, text_dark(), path_rect),
                    (lost.why.as_str(), font, subtle_dark(), why_rect),
                ] {
                    // One line, ending in an ellipsis where it runs out.
                    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(within.width());
                    let galley = ui.painter().layout_job(job);
                    ui.painter().with_clip_rect(within).galley(
                        egui::pos2(within.left(), within.center().y - galley.size().y / 2.0),
                        galley,
                        color,
                    );
                }
                response.on_hover_text(format!("{}\n{}", path, lost.why));
            }
        },
        |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any_open = rows.iter().any(|row| open.contains(&row.path));
                let (icon, label) = if any_open {
                    (ButtonIcon::Closed, "Collapse All")
                } else {
                    (ButtonIcon::Opened, "Expand All")
                };
                if icon_text_button(ui, icon, label, true).clicked() {
                    all = Some(!any_open);
                }
                if icon_text_button(ui, ButtonIcon::Copy, "Copy", true)
                    .on_hover_text("Copy every tag's lost fields as tab-separated rows")
                    .clicked()
                {
                    let text = std::iter::once("tag\tfield\twhy".to_owned())
                        .chain(rows.iter().flat_map(|row| {
                            row.fields
                                .iter()
                                .map(|lost| format!("{}\t{}\t{}", row.path, lost.path, lost.why))
                        }))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.copy_text(text);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new("Nothing to choose: these are ported without those fields.")
                                .small()
                                .color(subtle_dark()),
                        )
                        .wrap(),
                    );
                });
            });
        },
    );
    match (toggled, all) {
        (Some(path), _) => {
            if !open.remove(&path) {
                open.insert(path);
            }
        }
        (None, Some(true)) => open = rows.iter().map(|row| row.path.clone()).collect(),
        (None, Some(false)) => open.clear(),
        (None, None) => return,
    }
    ui.data_mut(|data| data.insert_temp(open_id, open));
}

/// The room for a Field Losses tag's chevron.
const LOSS_CHEVRON_WIDTH: f32 = 18.0;
/// How far a lost field sits in from its tag's icon.
const LOSS_FIELD_INSET: f32 = 26.0;
/// A lost field's row: [`ROW_HEIGHT`], as the list scrolls by whole rows.
const LOSS_FIELD_HEIGHT: f32 = ROW_HEIGHT;

/// After the port, in place of Port Tags: what it did, Undo Port, and Fix
/// Dependencies of Ported Tags while references are left missing. It
/// doesn't block the app, so the ported tags can be looked at before
/// deciding to undo.
fn show_ported(dialog: &mut TagImportDialog, cx: &Ctx) -> bool {
    let ctx = cx.egui;
    let summary = dialog.copy.summary.clone().unwrap_or_default();
    let undone = summary == PORT_UNDONE;
    let busy = dialog.copy.fixing;
    let mut open = true;
    let mut close = false;
    egui::Window::new("Tags Ported")
        .id(egui::Id::unique("port_tags_done"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .frame(egui::Frame::window(&ctx.global_style()))
        .default_width(window_width(ctx, 480.0))
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            crate::app::search::draw_icon_window_header(
                ui,
                if undone { "Port Undone" } else { "Tags Ported" },
                ButtonIcon::Port,
                &mut open,
            );
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(BODY_INSET, 0))
                .show(ui, |ui| {
                    gap(ui);
                    if undone {
                        ui.label(
                            "The tags it added were taken out, and any it replaced were put back.",
                        );
                    } else {
                        ui.label(RichText::new("\u{2714} Ported").strong().color(match_tick()));
                        ui.label(&summary);
                    }
                    // Undo doesn't last: say so while it is offered.
                    if dialog.copy.can_undo {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "You can undo this port (here or in the Edit menu) until your \
                                 next file change, or until Baboon closes.",
                            )
                            .small()
                            .color(subtle_dark()),
                        );
                    }
                    if let Some(fixed) = dialog.copy.fixed.as_ref() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(fixed).small().color(subtle_dark()));
                    }
                    if let Some(error) = dialog.error.as_ref() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(error).color(error_text()));
                    }
                });
            ui.add_space(FOOTER_GAP);
            popup_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_text_button(ui, ButtonIcon::Clear, "Close", !busy).clicked() {
                        close = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if dialog.copy.can_undo
                            && icon_text_button(ui, ButtonIcon::Undo, "Undo Port", !busy)
                                .on_hover_text(
                                    "Take this port back: the tags it added are removed and any \
                                     it replaced are put back. Also in the Edit menu, until \
                                     another file operation starts.",
                                )
                                .clicked()
                        {
                            dialog.copy.undo_requested = true;
                        }
                        let wanted = dialog.copy.missing_after > 0 && !dialog.copy.landed.is_empty();
                        if wanted
                            && !undone
                            && dialog.copy.fixed.is_none()
                            && icon_text_button(
                                ui,
                                ButtonIcon::FixDependencies,
                                "Fix Dependencies of Ported Tags",
                                !busy,
                            )
                            .on_hover_text(
                                "Point each missing reference at a tag of the same name and \
                                 type elsewhere in this kit, where there is exactly one. Undo \
                                 Port takes this back too.",
                            )
                            .clicked()
                        {
                            dialog.copy.fix_requested = true;
                        }
                        if busy {
                            ui.spinner();
                            ui.label(
                                RichText::new("Fixing dependencies...").small().color(subtle_dark()),
                            );
                            ui.ctx().request_repaint();
                        }
                    });
                });
            });
        });
    if std::mem::take(&mut dialog.copy.undo_requested) {
        cx.send(ImportCommand::UndoImport);
    }
    if std::mem::take(&mut dialog.copy.fix_requested) {
        cx.send(ImportCommand::FixPortedDependencies);
    }
    (open && !close) || busy
}

/// Why Port can't run yet, if it can't.
fn port_blocked(dialog: &TagImportDialog, current: bool) -> Option<String> {
    if !current {
        return Some("Choose the tags to port first".to_owned());
    }
    if dialog.is_conversion() {
        if !dialog.conversion_supported() {
            return Some(format!(
                "{} tags can't be converted to {} yet",
                game_name(&dialog.source_game),
                game_name(&dialog.target_game)
            ));
        }
        match dialog.staged() {
            None => {
                return Some(format!(
                    "Converting the tags to {} first",
                    game_name(&dialog.target_game)
                ));
            }
            Some(staged) if staged.picked.is_none() => {
                return Some("None of these tags can be ported".to_owned());
            }
            Some(_) => {}
        }
    }
    if !dialog.copy_review_is_current() {
        return Some("Checking the tags against this kit first".to_owned());
    }
    let review = dialog.copy.review.as_ref()?;
    if review.items.is_empty() {
        return Some("Tick the tags to port first".to_owned());
    }
    if review.nothing_new() {
        return Some("Every one of these tags is already here".to_owned());
    }
    // Every tab still waiting for a choice, as their amber dots show.
    let waiting: Vec<&str> = [
        (review.clashes() > 0 && !dialog.copy.conflicts_chosen, "Conflicts"),
        (review.includable() && !dialog.copy.missing_chosen, "Missing References"),
    ]
    .into_iter()
    .filter_map(|(waits, tab)| waits.then_some(tab))
    .collect();
    match waiting.as_slice() {
        [] => None,
        [only] => Some(format!("Action required on {only}")),
        [rest @ .., last] => Some(format!("Action required on {} and {last}", rest.join(", "))),
    }
}

fn footer(
    ui: &mut Ui,
    dialog: &mut TagImportDialog,
    current: bool,
    busy: bool,
    action: &mut Option<ImportDialogAction>,
) {
    let blocked = port_blocked(dialog, current);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if icon_text_button(ui, ButtonIcon::Clear, "Cancel", !busy).clicked() {
            *action = Some(ImportDialogAction::Close);
        }
        if icon_text_button(ui, ButtonIcon::Port, "Port", blocked.is_none() && !busy)
            .on_disabled_hover_text(blocked.clone().unwrap_or_default())
            .clicked()
        {
            *action = Some(ImportDialogAction::Port);
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            // Why Port is greyed out; the box says what it will do.
            let hint = blocked.filter(|_| current).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(hint).small().color(subtle_dark())).truncate());
        });
    });
}

/// Decide for Each: one conflict at a time, Incoming beside Existing, as
/// Merge Folders asks. Once every one is answered, the port runs.
fn decide_for_each(
    ctx: &egui::Context,
    dialog: &mut TagImportDialog,
    game: Option<GameId>,
    action: &mut Option<ImportDialogAction>,
) {
    let Some(review) = dialog.copy.review.as_mut() else {
        dialog.copy.deciding = false;
        return;
    };
    let Some(index) = review.next_unanswered() else {
        dialog.copy.deciding = false;
        *action = Some(ImportDialogAction::Import);
        return;
    };
    let total = review.clashes();
    let left = review.unanswered();
    let item = &review.items[index];
    let (path, icon, clash, unsaved) = (
        item.target_rel.clone(),
        RenameIcon::Tag(Some(item.group_tag)),
        item.clash.clone(),
        review.unsaved[index],
    );
    let mut answer = None;
    let mut cancel = false;
    let modal = egui::Modal::new(egui::Id::unique("port_tags_decide"))
        .frame(egui::Frame::window(&ctx.global_style()))
        .show(ctx, |ui| {
            ui.set_width(window_width(ctx, 560.0));
            crate::app::search::draw_icon_window_header_without_close(
                ui,
                &format!("Conflict {} of {total}", total + 1 - left),
                ButtonIcon::Port,
            );
            ui.add_space(12.0);
            ui.label("This is already in the place you're porting to.");
            ui.add_space(4.0);
            draw_item_row(ui, icon, game, &path, ROW_HEIGHT);
            ui.add_space(8.0);
            match &clash {
                Clash::Differs { incoming_info, existing_info, .. } => {
                    ui.columns(2, |columns| {
                        columns[0].strong("Incoming");
                        columns[0].label(describe_file(incoming_info));
                        columns[1].strong("Existing");
                        columns[1].label(describe_file(existing_info));
                    });
                }
                _ => {
                    ui.label("A folder here has this name, so it can't be replaced.");
                }
            }
            if unsaved {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("It's open with unsaved changes: Replace discards them.")
                        .color(import_warning_text()),
                );
            }
            if left > 1 {
                ui.add_space(8.0);
                ui.baboon_checkbox(
                    &mut review.apply_to_rest,
                    "Apply this choice to all remaining conflicts",
                );
            }
            ui.add_space(12.0);
            popup_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_text_button(ui, ButtonIcon::Clear, "Cancel", true)
                        .on_hover_text("Back to Port Tags; nothing is ported")
                        .clicked()
                    {
                        cancel = true;
                    }
                    for (choice, label, icon) in [
                        (Choice::KeepBoth, "Keep Both", ButtonIcon::Duplicate),
                        (Choice::Skip, "Skip", ButtonIcon::Closed),
                        (Choice::Replace, "Replace", ButtonIcon::Replace),
                    ] {
                        let allowed = choice != Choice::Replace || clash.replace_allowed();
                        if icon_text_button(ui, icon, label, allowed).clicked() {
                            answer = Some(choice);
                        }
                    }
                });
            });
        });
    if modal.should_close() {
        cancel = true;
    }
    if let Some(choice) = answer {
        review.choose(index, choice);
    }
    if cancel {
        review.apply_policy(ConflictPolicy::DecideForEach);
        dialog.copy.deciding = false;
    }
}
