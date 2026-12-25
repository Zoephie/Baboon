//! The scenario tab's toolbar: one row over the level view with Sapien's menu
//! bar, the tool-mode buttons, and the save badge.
//!
//! - **Menus** File, Edit, View, Scenario, Tools. The toolbar's own items
//!   come first; then every card the tab's game has adds its own
//!   ([`super::sidebar::CardDef::menu`]). These menus never stand in for the
//!   app's: Save, Undo and Redo stay the app's actions.
//! - **Modes.** Mutually exclusive buttons with keys `1`–`8`; a mode that is
//!   not built is absent, not greyed ([`ToolMode::offered`]). The mode is the
//!   tab's ([`ToolbarState`]); the number keys live in the input bindings.
//! - **Narrow.** Below [`FOLDED_BELOW`] points the menus fold into one menu
//!   button, so the mode buttons and the badge keep their room.
//! - **Editing.** The Edit menu (Cut, Copy, Paste, Duplicate, Delete,
//!   copy / apply transform, Reset object Z…, drop to ground, snap to normal)
//!   and the Scenario menu's edit commands (Drop objects at markers, Rename
//!   selected objects, Transform objects, Duplicate between BSPs) run
//!   through the edit session (`editor::edit`); their dialogs are drawn here
//!   ([`EditDialogs`]). Undo and Redo stay the app's (Cmd/Ctrl+Z, the app's
//!   Edit menu).

use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_tags::game::GameId;
use eframe::egui;
use eframe::egui::{Rect, Ui};

use super::gizmo;
use super::level_tab::{LevelPageCx, LevelTab};
use super::sidebar::{self, CardCx, CardDef, CardId, LogLevel, SidebarCx, level};
use crate::app::ui_kit::pane_layouts::LayoutKind;
use crate::app::model_preview::next::editor::clipboard;
use crate::app::model_preview::next::editor::lists::{LevelList, ListRow};
use crate::app::model_preview::next::editor::pvs;
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_edit::MassTransform;
use crate::app::model_preview::next::editor::edit::{
    self, AiPicks, DialogKind, EDIT_BINDINGS, EditAction, EditCommand, RenameScheme, ResetZDirection, ResetZParams, ToolRequest,
};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_subjects::object_type_key;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use crate::app::model_preview::panel::{LevelSnapshot, draw_level_snapshot_menu};
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{
    ButtonIcon, close_menu, icon_dropdown_button, selectable_icon_button, shortcut_menu_button,
    shortcut_text, text_dropdown_button,
};
use crate::app::ui_kit::style::{foundation_group_edge, foundation_section_bar};

/// The view card's header: the other previews' header row.
pub const TOOLBAR_HEIGHT: f32 = crate::app::model_preview::panel::HEADER_ROW_HEIGHT;
/// The menu strip over the panes.
pub const MENU_STRIP_HEIGHT: f32 = crate::app::ui_kit::pane_layouts::MENU_STRIP_HEIGHT;
/// The view card's corners, as the other previews' cards.
pub const CARD_RADIUS: u8 = 5;
/// Below this width the menus fold into one button.
pub const FOLDED_BELOW: f32 = 360.0;

/// One of the toolbar's menus, as a card's [`super::sidebar::CardMenuFn`]
/// is called with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarMenu {
    File,
    Edit,
    View,
    /// Which cards show, and the AI Objectives window.
    Windows,
    Scenario,
    Tools,
}

impl ToolbarMenu {
    pub const ALL: [ToolbarMenu; 6] = [
        ToolbarMenu::File,
        ToolbarMenu::Edit,
        ToolbarMenu::View,
        ToolbarMenu::Windows,
        ToolbarMenu::Scenario,
        ToolbarMenu::Tools,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ToolbarMenu::File => "File",
            ToolbarMenu::Edit => "Edit",
            ToolbarMenu::View => "View",
            ToolbarMenu::Windows => "Windows",
            ToolbarMenu::Scenario => "Scenario",
            ToolbarMenu::Tools => "Tools",
        }
    }
}

/// What the left mouse button does in the level view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToolMode {
    /// A drag looks. The view opens in this mode.
    #[default]
    Look,
    /// A click selects; a drag on empty space box-selects.
    Select,
    Move,
    Rotate,
    Scale,
    /// A click on geometry creates the current palette type.
    Place,
    /// Only while a paint card is open.
    Paint,
    /// Two clicks measure.
    Ruler,
}

impl ToolMode {
    pub const ALL: [ToolMode; 8] = [
        ToolMode::Look,
        ToolMode::Select,
        ToolMode::Move,
        ToolMode::Rotate,
        ToolMode::Scale,
        ToolMode::Place,
        ToolMode::Paint,
        ToolMode::Ruler,
    ];

    /// Its key: `1` to `8`, free in every Sapien's tables.
    pub fn key(self) -> egui::Key {
        match self {
            ToolMode::Look => egui::Key::Num1,
            ToolMode::Select => egui::Key::Num2,
            ToolMode::Move => egui::Key::Num3,
            ToolMode::Rotate => egui::Key::Num4,
            ToolMode::Scale => egui::Key::Num5,
            ToolMode::Place => egui::Key::Num6,
            ToolMode::Paint => egui::Key::Num7,
            ToolMode::Ruler => egui::Key::Num8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolMode::Look => "Look",
            ToolMode::Select => "Select",
            ToolMode::Move => "Move",
            ToolMode::Rotate => "Rotate",
            ToolMode::Scale => "Scale",
            ToolMode::Place => "Place",
            ToolMode::Paint => "Paint",
            ToolMode::Ruler => "Ruler",
        }
    }

    pub fn icon(self) -> ButtonIcon {
        match self {
            ToolMode::Look => ButtonIcon::Camera,
            ToolMode::Select => ButtonIcon::ToolSelect,
            ToolMode::Move => ButtonIcon::ToolMove,
            ToolMode::Rotate => ButtonIcon::ToolRotate,
            ToolMode::Scale => ButtonIcon::ToolScale,
            ToolMode::Place => ButtonIcon::Add,
            ToolMode::Paint => ButtonIcon::ColorPicker,
            ToolMode::Ruler => ButtonIcon::Markers,
        }
    }

    /// What the mode's LMB drag does, for its tooltip.
    pub fn hint(self) -> &'static str {
        match self {
            ToolMode::Look => "A drag looks around",
            ToolMode::Select => "A click selects (Shift adds); a drag on empty space selects a box, on a handle moves",
            ToolMode::Move => {
                "Drag a handle to move the selection (the centre follows the ground); X/Y/Z lock an axis, Shift+X/Y/Z a plane; Tab local axes; arrows nudge; End drops to the ground"
            }
            ToolMode::Rotate => "Drag a ring to rotate the selection; X/Y/Z pick the ring; Tab local axes; Cmd/Ctrl+arrows turn by the angular nudge",
            ToolMode::Scale => "Drag the handle away from the centre to grow the selection, towards it to shrink",
            ToolMode::Place => "A click on the level creates the current palette type (Halo CE: Space too)",
            ToolMode::Paint => "Paint with the open paint card's brush",
            ToolMode::Ruler => "Two clicks measure",
        }
    }

    /// Whether the mode does anything: Paint needs a paint card, and there is
    /// none.
    pub fn offered(self) -> bool {
        !matches!(self, ToolMode::Paint)
    }

    /// Whether a tab of `game` offers the mode: Scale is absent in Halo CE,
    /// whose placements hold no scale (the H2+ scale picker).
    pub fn offered_in(self, game: Option<GameId>) -> bool {
        self.offered() && !(self == ToolMode::Scale && game == Some(GameId::HaloCe))
    }
}

/// The toolbar's part of the tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolbarState {
    /// What the left button does: Look until another is chosen. Change it with
    /// [`ToolbarState::set_tool_mode`].
    pub mode: ToolMode,
    /// The tab's game as the toolbar last drew it, for the modes a key
    /// press may choose.
    game: Option<GameId>,
}

impl ToolbarState {
    pub fn tool_mode(self) -> ToolMode {
        self.mode
    }

    /// Choose the tool mode; a mode the tab does not offer
    /// ([`ToolMode::offered_in`] its game as the toolbar last drew it) is
    /// refused. Whether it was taken.
    pub fn set_tool_mode(&mut self, mode: ToolMode) -> bool {
        if !mode.offered_in(self.game) {
            return false;
        }
        self.mode = mode;
        true
    }

    /// Record the tab's game; a mode the game does not offer falls back to
    /// Look, the opening mode.
    fn note_game(&mut self, game: Option<GameId>) {
        self.game = game;
        if !self.mode.offered_in(game) {
            self.mode = ToolMode::Look;
        }
    }
}

/// The toolbar for `cx`'s tab, with `registry`'s cards' menu items: the
/// menus in `menus`, over the panes, and the view card's header in `rect`:
/// the mode buttons, centred, and the save badge.
pub fn draw_toolbar(ui: &mut Ui, menus: Rect, rect: Rect, page_width: f32, registry: &[CardDef], cx: &mut CardCx<'_, '_>) {
    if !cx.tab.switching() {
        draw_edit_dialogs(cx);
    }
    take_generated_pvs(cx);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("scenario_toolbar")
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    let corners = egui::CornerRadius { nw: CARD_RADIUS, ne: CARD_RADIUS, ..Default::default() };
    ui.painter().rect_filled(rect, corners, foundation_section_bar());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, foundation_group_edge()));
    let inner = rect.shrink2(egui::vec2(8.0, 4.0));
    let folded = menus.width() < FOLDED_BELOW;

    // Right: the save badge, laid out from the right.
    let mut right = ui.new_child(
        egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    draw_save_badge(&mut right, cx);
    let right_used = right.min_rect().width();

    // Middle: the mode buttons, centred in the row unless that would run
    // into the badge.
    let game = cx.game();
    cx.tab.tools.note_game(game);
    let modes: Vec<ToolMode> = ToolMode::ALL.into_iter().filter(|mode| mode.offered_in(game)).collect();
    let spacing = ui.spacing().item_spacing.x;
    // The modes, and the Local axes chip after them.
    let modes_width = modes.len() as f32 * (crate::app::ui_kit::style::ICON_BUTTON_SIZE.x + spacing) + LOCAL_CHIP_WIDTH;
    let centre_left = (inner.center().x - modes_width / 2.0).min(inner.right() - right_used - modes_width - 8.0);
    let mode_rect = Rect::from_min_max(
        egui::pos2(centre_left.max(inner.left()), inner.top()),
        egui::pos2((centre_left + modes_width).max(inner.left()), inner.bottom()),
    );

    // The menus, on their strip.
    let mut left = ui.new_child(
        egui::UiBuilder::new().max_rect(menus).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left.spacing_mut().item_spacing.x = 2.0;
    // The Layout menu first, as on every preview's menu row.
    sidebar::draw_layout_picker(&mut left, &mut cx.tab.sidebar, LayoutKind::Level, folded);
    if folded {
        icon_dropdown_button(&mut left, ButtonIcon::Other, "Menus", |ui| {
            for menu in ToolbarMenu::ALL {
                ui.menu_button(menu.label(), |ui| menu_contents(ui, menu, registry, page_width, cx));
            }
        });
    } else {
        for menu in ToolbarMenu::ALL {
            text_dropdown_button(&mut left, menu.label(), None, |ui| menu_contents(ui, menu, registry, page_width, cx));
        }
    }

    let mut middle = ui.new_child(
        egui::UiBuilder::new().max_rect(mode_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let current = cx.tab.tools.tool_mode();
    for mode in modes {
        let tooltip = format!("{} ({}): {}", mode.label(), shortcut_text(&cx.ctx, egui::Modifiers::NONE, mode.key()), mode.hint());
        if selectable_icon_button(&mut middle, mode.icon(), &tooltip, mode == current, true).clicked() {
            cx.tab.tools.set_tool_mode(mode);
        }
    }
    draw_local_chip(&mut middle, current, cx);
}

/// The room the Local axes chip takes after the mode buttons.
const LOCAL_CHIP_WIDTH: f32 = 52.0;

/// The Local axes chip (Tab held and the Tool options toggle do the same),
/// while the mode shows the gizmo.
fn draw_local_chip(ui: &mut Ui, mode: ToolMode, cx: &mut CardCx<'_, '_>) {
    if !matches!(mode, ToolMode::Select | ToolMode::Move | ToolMode::Rotate | ToolMode::Scale) {
        return;
    }
    let game = cx.game();
    let mut options = gizmo::options(&mut cx.tab.gizmo, game);
    let tab = ui.input(|input| input.key_down(egui::Key::Tab)) && !cx.ctx.egui_wants_keyboard_input();
    let response = ui
        .selectable_label(options.local_axes || tab, "Local")
        .on_hover_text("Local axes: the gizmo and the nudges follow the anchor's own axes (hold Tab for the same)");
    if response.clicked() {
        options.local_axes = !options.local_axes;
        gizmo::set_options(&mut cx.tab.gizmo, options);
    }
}

/// Why the scenario cannot be saved, when it cannot (the entry's location
/// too, through `core::document::value::unsaveable_reason`).
fn draw_save_badge(ui: &mut Ui, cx: &CardCx<'_, '_>) {
    let Some(reason) = super::sidebar::properties::unsaveable(cx.tab).or_else(|| cx.page.tag.unsaveable_reason()) else { return };
    ui.label(egui::RichText::new("Read only").color(ui.visuals().warn_fg_color).small())
        .on_hover_text(format!("Edits stay in memory: {reason}"));
}

/// `menu`'s items: the toolbar's own, then each card's.
fn menu_contents(ui: &mut Ui, menu: ToolbarMenu, registry: &[CardDef], page_width: f32, cx: &mut CardCx<'_, '_>) {
    match menu {
        ToolbarMenu::File => file_menu(ui, cx),
        ToolbarMenu::Edit => edit_menu(ui, cx),
        ToolbarMenu::View => view_menu(ui, page_width, cx),
        ToolbarMenu::Windows => windows_menu(ui, cx),
        ToolbarMenu::Scenario => scenario_menu(ui, cx),
        ToolbarMenu::Tools => tools_menu(ui, cx),
    }
    if !cx.tab.switching() {
        let game = cx.game();
        for card in registry.iter().filter(|card| card.games.admits(game)) {
            if let Some(items) = card.menu {
                cx.menu(ui, menu, items);
            }
        }
    }
}

fn file_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let enabled = cx.level().is_some() && !cx.tab.switching() && cx.tab.job.is_none();
    if ui
        .add_enabled(enabled, egui::Button::new("Reload level"))
        .on_hover_text("Load the level again from the open scenario, unsaved edits and all.")
        .clicked()
    {
        cx.tab.reload(&LevelPageCx { ctx: &cx.ctx, tag: &cx.page, owner: cx.views.owner() });
        cx.log(LogLevel::Info, "reloaded: asked from File > Reload level");
        close_menu(ui);
    }
}

/// One toggle per card the game has; the cards add their windows after it.
fn windows_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let state = &mut cx.tab.sidebar;
    let tabs = state.every_tab(sidebar::Cards::level(cx.page.game));
    // Tabs of one card first, under no heading (their card is the tab),
    // then each tab of several under its name, in the panes' order.
    let (lone, grouped): (Vec<_>, Vec<_>) = tabs.iter().partition(|tab| tab.cards.len() == 1);
    for tab in lone {
        sidebar::card_checkboxes(ui, tab, &mut state.hidden);
    }
    for tab in grouped {
        ui.separator();
        sidebar::menu_heading(ui, tab.title);
        sidebar::card_checkboxes(ui, tab, &mut state.hidden);
    }
}

/// The sidebar's fold, Reset layout, and a snapshot of the view; the cards
/// add their view toggles after it.
fn view_menu(ui: &mut Ui, page_width: f32, cx: &mut CardCx<'_, '_>) {
    let state = &mut cx.tab.sidebar;
    let mut rail = state.rail_on(&sidebar::LEVEL_SIDEBAR, page_width);
    if ui.baboon_checkbox(&mut rail, "Fold the sidebar").on_hover_text("For narrow screens: only its tabs show until one is picked.").changed() {
        state.grid.set_folded(sidebar::Side::Right, rail);
    }
    if ui.button("Reset layout").on_hover_text("Every card shown, and every tab back in its pane and its place.").clicked() {
        state.reset();
        close_menu(ui);
    }
    ui.separator();
    ui.menu_button("Snapshot", |ui| {
        let LevelTab { shown, page, .. } = &mut *cx.tab;
        let mut of = LevelSnapshot { phase: &mut page.snapshot, status: &mut page.status, views: cx.views, shown: shown.as_ref() };
        draw_level_snapshot_menu(ui, &mut of, cx.prefs);
    });
}

fn scenario_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let loaded = cx.level().is_some();
    if shortcut_menu_button(ui, "Switch zone set / BSP…", None, egui::Modifiers::COMMAND, egui::Key::B, loaded).clicked() {
        cx.reveal(CardId::LEVEL);
        level::open_picker(cx.tab);
        close_menu(ui);
    }
    let warnings = cx.tab.shown.as_ref().map_or(0, |shown| shown.notes.len());
    if ui.add_enabled(warnings > 0, egui::Button::new(format!("Load warnings ({warnings})…"))).clicked() {
        cx.reveal(CardId::LOG);
        close_menu(ui);
    }
    scenario_edit_items(ui, cx);
    generate_pvs_items(ui, cx);
}

/// Scenario > Generate PVS data (Sapien's Reach, Halo 4 and H2AMP item,
/// offered from Halo 3 on): the current zone set's, or every zone set's, PVS
/// rebuilt from its BSPs as one undoable edit. It is made on a worker;
/// [`take_generated_pvs`] writes it.
fn generate_pvs_items(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    ui.separator();
    let refused = pvs::why_not_offered(cx.game())
        .or_else(|| cx.level().is_none().then_some("the level has not loaded"))
        .or_else(|| (!cx.tab.rows_ready()).then_some("the level is updating"))
        .or_else(|| cx.tab.pvs.is_some().then_some("the last one is still being made"));
    let current = cx.level().and_then(|level| match level.selection {
        BspSelection::ZoneSet(i) => Some(usize::from(i)),
        BspSelection::SingleBsp(_) => None,
    });
    let mut chosen: Option<Vec<usize>> = None;
    let response = ui.add_enabled_ui(refused.is_none(), |ui| {
        ui.menu_button("Generate PVS data", |ui| {
            let current_button = ui.add_enabled(current.is_some(), egui::Button::new("Current Zone Set"));
            let current_button = if current.is_none() { current_button.on_disabled_hover_text("A single BSP is loaded: switch to a zone set first") } else { current_button };
            if current_button.clicked() {
                chosen = current.map(|i| vec![i]);
                close_menu(ui);
            }
            if ui.button("All Zone Sets").clicked() {
                chosen = cx.tab.live.shown().map(|shown| (0..pvs::zone_set_count(shown)).collect());
                close_menu(ui);
            }
        });
    });
    if let Some(why) = refused {
        response.response.on_disabled_hover_text(why);
    }
    if let (Some(zone_sets), Some(shown)) = (chosen, cx.tab.live.shown()) {
        cx.tab.page.pvs_zone_sets = Some((Arc::clone(&shown.level.scenario.zone_sets), cx.page.stamp));
        cx.tab.pvs = Some(pvs::generate_pvs(&cx.ctx, shown, cx.page.tags, zone_sets));
        cx.log(LogLevel::Info, "generating PVS data");
    }
}

/// Write the PVS a worker has made, once the document's rows are the shown
/// level's again. Its operations name zone sets by row, so it is dropped when
/// the zone sets are others by then.
fn take_generated_pvs(cx: &mut CardCx<'_, '_>) {
    if !cx.tab.rows_ready() || cx.tab.live.has_work() {
        return;
    }
    let Some(finished) = cx.tab.pvs.as_mut().and_then(|job| job.poll()) else { return };
    cx.tab.pvs = None;
    let made_for = cx.tab.page.pvs_zone_sets.take();
    let same_rows = cx.level().zip(made_for).is_some_and(|(level, (made_for, stamp))| {
        stamp == cx.page.stamp && Arc::ptr_eq(&level.scenario.zone_sets, &made_for)
    });
    match finished {
        Ok(generated) if !same_rows || cx.tab.shown.as_ref().is_none_or(|shown| !generated.matches_observed(&shown.reads)) => {
            cx.log(LogLevel::Warning, "Generate PVS data: the scenario or a BSP changed meanwhile; ask again");
        }
        Ok(generated) => {
            for note in generated.notes {
                cx.log(LogLevel::Info, note);
            }
            if let Err(why) = edit::submit_ops(cx, "Generate PVS data", PlacementSource::Scenario, generated.ops) {
                cx.log(LogLevel::Warning, format!("Generate PVS data: {why}"));
            }
        }
        Err(LoadError::Failed(why)) => cx.log(LogLevel::Warning, format!("Generate PVS data: {why}")),
        Err(LoadError::Cancelled) => {}
    }
}

fn tools_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let (game, current) = (cx.game(), cx.tab.tools.tool_mode());
    for mode in ToolMode::ALL.into_iter().filter(|mode| mode.offered_in(game)) {
        let shortcut = egui::RichText::new(shortcut_text(&cx.ctx, egui::Modifiers::NONE, mode.key()))
            .color(ui.visuals().text_color().gamma_multiply(0.5));
        let button = egui::Button::new(mode.label()).selected(mode == current).right_text(shortcut);
        if ui.add(button).on_hover_text(mode.hint()).clicked() {
            cx.tab.tools.set_tool_mode(mode);
            close_menu(ui);
        }
    }
}

/// The modifiers and key of `command`'s first shortcut, for its menu row.
fn command_shortcut(command: EditCommand) -> Option<(egui::Modifiers, egui::Key)> {
    let binding = EDIT_BINDINGS.iter().find(|b| b.command == command)?;
    let mut modifiers = egui::Modifiers::NONE;
    if binding.chord.command {
        modifiers = modifiers.plus(egui::Modifiers::COMMAND);
    }
    if binding.chord.alt {
        modifiers = modifiers.plus(egui::Modifiers::ALT);
    }
    if binding.chord.shift == Some(true) {
        modifiers = modifiers.plus(egui::Modifiers::SHIFT);
    }
    Some((modifiers, binding.chord.key))
}

/// The Edit menu's commands in `game`, in order (`None`: a separator).
fn edit_menu_commands(game: Option<GameId>) -> Vec<Option<EditCommand>> {
    let rows = [
        Some(EditCommand::Cut),
        Some(EditCommand::Copy),
        Some(EditCommand::Paste),
        Some(EditCommand::Duplicate),
        Some(EditCommand::Delete),
        None,
        Some(EditCommand::CopyTransform),
        Some(EditCommand::ApplyTransform),
        Some(EditCommand::ResetZ),
        Some(EditCommand::ResetZAgain),
        Some(EditCommand::SnapToNormal),
    ];
    rows.into_iter().filter(|row| row.is_none_or(|command| command.offered(game))).collect()
}

/// The Scenario menu's edit commands in `game`.
fn scenario_menu_commands(game: Option<GameId>) -> Vec<EditCommand> {
    [
        DialogKind::DropAtMarkers,
        DialogKind::Rename,
        DialogKind::Translate,
        DialogKind::Rotate,
        DialogKind::Mirror,
        DialogKind::DuplicateBetweenBsps,
    ]
    .into_iter()
    .map(EditCommand::Open)
    .filter(|command| command.offered(game))
    .collect()
}

/// Whether `command` can run now, and why not.
fn command_state(cx: &CardCx<'_, '_>, command: EditCommand, selected: usize) -> Result<(), String> {
    if cx.tab.switching() {
        return Err("wait for the zone switch to finish".to_owned());
    }
    if command.structural()
        && let Some(why) = edit::why_refused(cx, &[], true)
    {
        return Err(why);
    }
    let needs_selection = |n: usize| if selected >= n { Ok(()) } else { Err("select something first".to_owned()) };
    match command {
        EditCommand::Cut | EditCommand::Copy | EditCommand::Duplicate | EditCommand::Delete => needs_selection(1),
        EditCommand::ResetZ | EditCommand::ResetZAgain | EditCommand::SnapToNormal | EditCommand::Open(DialogKind::Rename) => needs_selection(1),
        EditCommand::CopyTransform => if selected == 1 { Ok(()) } else { Err("select exactly one object".to_owned()) },
        EditCommand::ApplyTransform => {
            needs_selection(1)?;
            cx.tab.edits.copied().map(|_| ()).ok_or_else(|| "copy a transform first".to_owned())
        }
        EditCommand::Paste => match clipboard::get(&cx.ctx) {
            Some(clip) if Some(clip.game) == cx.game() => Ok(()),
            Some(_) => Err("the clipboard holds another game's elements".to_owned()),
            None => Err("the clipboard is empty".to_owned()),
        },
        EditCommand::Open(DialogKind::DropAtMarkers | DialogKind::DuplicateBetweenBsps) => {
            if cx.level().is_some() { Ok(()) } else { Err("the level has not loaded".to_owned()) }
        }
        _ => Ok(()),
    }
}

/// One command's menu row; runs it when clicked.
fn command_row(ui: &mut Ui, cx: &mut CardCx<'_, '_>, command: EditCommand, selected: usize) {
    let state = command_state(cx, command, selected);
    let response = match command_shortcut(command) {
        Some((modifiers, key)) => shortcut_menu_button(ui, command.label(), None, modifiers, key, state.is_ok()),
        None => ui.add_enabled(state.is_ok(), egui::Button::new(command.label())),
    };
    let response = match &state {
        Err(why) => response.on_disabled_hover_text(why.as_str()),
        Ok(()) => response,
    };
    if response.clicked() {
        edit::run_command(cx, command);
        close_menu(ui);
    }
}

fn edit_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let selected = cx.tab.editor.selection.len();
    for row in edit_menu_commands(cx.game()) {
        match row {
            Some(command) => command_row(ui, cx, command, selected),
            None => {
                ui.separator();
            }
        }
    }
}

fn scenario_edit_items(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let commands = scenario_menu_commands(cx.game());
    if commands.is_empty() {
        return;
    }
    ui.separator();
    let selected = cx.tab.editor.selection.len();
    let (transforms, others): (Vec<EditCommand>, Vec<EditCommand>) = commands
        .into_iter()
        .partition(|c| matches!(c, EditCommand::Open(DialogKind::Translate | DialogKind::Rotate | DialogKind::Mirror)));
    for command in others {
        command_row(ui, cx, command, selected);
    }
    if !transforms.is_empty() {
        ui.menu_button("Transform objects", |ui| {
            for command in transforms {
                command_row(ui, cx, command, selected);
            }
        });
    }
}

/// The open Edit/Scenario dialog and what its fields say. The fields stay when
/// it closes, as Sapien's dialogs keep theirs.
#[derive(Clone, Debug, Default)]
pub struct EditDialogs {
    pub open: Option<DialogKind>,
    pub reset_z: ResetZParams,
    pub drop_kind: Option<ObjectType>,
    pub drop_palette: u16,
    pub drop_substring: String,
    pub rename: RenameScheme,
    pub offset: [f32; 3],
    pub axis: [f32; 3],
    pub degrees: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub bsp: Option<u8>,
    pub ai: AiPicks,
    pub from_bsp: u8,
    pub to_bsp: u8,
}

impl DialogKind {
    fn title(self) -> &'static str {
        match self {
            DialogKind::ResetZ => "Reset object z",
            DialogKind::DropAtMarkers => "Drop objects",
            DialogKind::Rename => "Rename Selected Objects",
            DialogKind::Translate => "Translate scenario objects",
            DialogKind::Rotate => "Rotate scenario objects",
            DialogKind::Mirror => "Reflect scenario objects",
            DialogKind::DuplicateBetweenBsps => "Duplicate scenario objects",
        }
    }
}

/// Three reals on one row.
fn xyz(ui: &mut Ui, label: &str, value: &mut [f32; 3]) {
    ui.horizontal(|ui| {
        ui.label(label);
        for v in value.iter_mut() {
            ui.add(egui::DragValue::new(v).speed(0.1));
        }
    });
}

/// A list of checkboxes over `rows`, choosing rows of each tag's own block
/// into `picked`; a scroll bar, not a wheel, reaches the rest. `None`: the
/// list is still being read.
fn pick_list(ui: &mut Ui, id: &str, title: &str, rows: Option<&[ListRow]>, picked: &mut Vec<(PlacementSource, u32)>) {
    let Some(rows) = rows else {
        ui.weak(format!("{title}: reading…"));
        return;
    };
    if rows.is_empty() {
        return;
    }
    ui.label(title);
    egui::ScrollArea::vertical().id_salt(id).max_height(96.0).show(ui, |ui| {
        for row in rows {
            let place = (row.source, row.index);
            let mut on = picked.contains(&place);
            if ui.baboon_checkbox(&mut on, &*row.name).changed() {
                if on {
                    picked.push(place);
                } else {
                    picked.retain(|&p| p != place);
                }
            }
        }
    });
}

/// The Edit/Scenario dialog that is open, if one is: Reset object Z (dialog
/// 20022/20024), Drop objects (20013), Rename Selected Objects (292), the
/// Transform objects dialogs (20026–20028 with the AI lists of 20029–20031)
/// and Duplicate scenario objects (20025).
fn draw_edit_dialogs(cx: &mut CardCx<'_, '_>) {
    if let Some(kind) = cx.tab.edits.take_dialog() {
        let dialogs = &mut cx.tab.dialogs;
        dialogs.open = Some(kind);
        dialogs.reset_z = cx.tab.edits.reset_z();
        if dialogs.axis == [0.0; 3] {
            dialogs.axis = [0.0, 0.0, 1.0];
        }
        if dialogs.normal == [0.0; 3] {
            dialogs.normal = [1.0, 0.0, 0.0];
        }
    }
    let Some(kind) = cx.tab.dialogs.open else { return };
    let Some(game) = cx.game() else { return };
    let ctx = cx.ctx.clone();
    // The fields leave the tab while the window draws, which also reads it.
    let mut state = std::mem::take(&mut cx.tab.dialogs);
    let shown = cx.tab.live.shown().cloned();
    let dropping = shown.as_deref().filter(|_| kind == DialogKind::DropAtMarkers);
    let palettes = dropping.map(|shown| edit::palettes(shown, cx.tab.editor.active_layer)).unwrap_or_default();
    let markers = dropping.map(edit::markers_of).unwrap_or_default();
    let mass = matches!(kind, DialogKind::Translate | DialogKind::Rotate | DialogKind::Mirror);
    let mut rows = |list: LevelList| {
        let shown = shown.as_deref().filter(|_| mass)?;
        cx.tab.cards.lists.rows(&cx.ctx, shown, cx.page.tags, list)
    };
    let (zones, point_sets, squads) = (rows(LevelList::Zones), rows(LevelList::PointSets), rows(LevelList::Squads));
    let selection = &cx.tab.editor.selection;
    let bsps = cx.tab.level().map_or(0, |level| level.scenario.bsps.len()).min(usize::from(u8::MAX));
    let mut open = true;
    let mut close = false;
    let mut action: Option<EditAction> = None;
    let mut tool: Option<ToolRequest> = None;
    egui::Window::new(kind.title())
        .id(egui::Id::unique(("scenario-edit-dialog", cx.page.kit, cx.page.key)))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(&ctx, |ui| {
            match kind {
                DialogKind::ResetZ => {
                    ui.horizontal(|ui| {
                        ui.label("Max distance");
                        ui.add(egui::DragValue::new(&mut state.reset_z.max_distance).speed(0.1).range(0.0..=f32::MAX));
                    });
                    let offered = ResetZDirection::offered(Some(game));
                    if !offered.contains(&state.reset_z.direction) {
                        state.reset_z.direction = ResetZDirection::Down;
                    }
                    egui::ComboBox::from_label("Direction").selected_text(state.reset_z.direction.label()).show_ui(ui, |ui| {
                        for &direction in offered {
                            ui.selectable_value(&mut state.reset_z.direction, direction, direction.label());
                        }
                    });
                    if ui.button("OK").clicked() {
                        tool = Some(ToolRequest::ResetZ(state.reset_z));
                        close = true;
                    }
                }
                DialogKind::DropAtMarkers => {
                    let usable: Vec<&(ObjectType, Vec<String>)> = palettes.iter().filter(|(_, entries)| !entries.is_empty()).collect();
                    if state.drop_kind.is_none_or(|k| !usable.iter().any(|(u, _)| *u == k)) {
                        state.drop_kind = usable.first().map(|(k, _)| *k);
                        state.drop_palette = 0;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Substring");
                        ui.text_edit_singleline(&mut state.drop_substring);
                    });
                    egui::ComboBox::from_label("Object type")
                        .selected_text(state.drop_kind.map_or("none", object_type_key))
                        .show_ui(ui, |ui| {
                            for (k, _) in &usable {
                                if ui.selectable_value(&mut state.drop_kind, Some(*k), object_type_key(*k)).changed() {
                                    state.drop_palette = 0;
                                }
                            }
                        });
                    let entries = state.drop_kind.and_then(|k| usable.iter().find(|(u, _)| *u == k)).map(|(_, e)| e.as_slice()).unwrap_or_default();
                    let shown = entries.get(usize::from(state.drop_palette)).map_or("none", String::as_str);
                    egui::ComboBox::from_label("Palette entry").selected_text(shown).show_ui(ui, |ui| {
                        for (i, entry) in entries.iter().enumerate() {
                            ui.selectable_value(&mut state.drop_palette, i as u16, entry.as_str());
                        }
                    });
                    let matching = edit::markers_matching(&markers, &state.drop_substring);
                    ui.label(format!("{matching} structure markers match"));
                    let ready = state.drop_kind.is_some() && !entries.is_empty() && matching > 0;
                    if ui.add_enabled(ready, egui::Button::new("OK")).clicked()
                        && let Some(kind) = state.drop_kind
                    {
                        action = Some(EditAction::DropAtMarkers { kind, palette_index: state.drop_palette, substring: state.drop_substring.clone() });
                        close = true;
                    }
                }
                DialogKind::Rename => {
                    let scheme = &mut state.rename;
                    egui::Grid::new("rename-grid").num_columns(2).show(ui, |ui| {
                        ui.label("Base name");
                        ui.text_edit_singleline(&mut scheme.base);
                        ui.end_row();
                        ui.label("Prefix");
                        ui.text_edit_singleline(&mut scheme.prefix);
                        ui.end_row();
                        ui.label("Suffix");
                        ui.text_edit_singleline(&mut scheme.suffix);
                        ui.end_row();
                        ui.label("Remove first N characters");
                        ui.add(egui::DragValue::new(&mut scheme.strip_first).range(0..=64));
                        ui.end_row();
                    });
                    ui.baboon_checkbox(&mut scheme.numbered, "Numbered");
                    ui.add_enabled_ui(scheme.numbered, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Base number");
                            ui.add(egui::DragValue::new(&mut scheme.base_number));
                            ui.label("Step");
                            ui.add(egui::DragValue::new(&mut scheme.step));
                        });
                    });
                    ui.label(format!("{} selected; the first becomes {:?}", selection.len(), scheme.apply("name", 0)));
                    if ui.add_enabled(!selection.is_empty(), egui::Button::new("OK")).clicked() {
                        action = Some(EditAction::Rename { targets: selection.subjects().to_vec(), scheme: scheme.clone() });
                        close = true;
                    }
                }
                DialogKind::Translate | DialogKind::Rotate | DialogKind::Mirror => {
                    let op = match kind {
                        DialogKind::Translate => {
                            let label = |b: Option<u8>| b.map_or_else(|| "every BSP".to_owned(), |b| format!("BSP {b}"));
                            egui::ComboBox::from_label("In BSP").selected_text(label(state.bsp)).show_ui(ui, |ui| {
                                ui.selectable_value(&mut state.bsp, None, label(None));
                                for b in 0..bsps as u8 {
                                    ui.selectable_value(&mut state.bsp, Some(b), label(Some(b)));
                                }
                            });
                            xyz(ui, "Offset", &mut state.offset);
                            MassTransform::Translate { offset: state.offset }
                        }
                        DialogKind::Rotate => {
                            xyz(ui, "Normal", &mut state.axis);
                            ui.horizontal(|ui| {
                                ui.label("Angle (degrees)");
                                ui.add(egui::DragValue::new(&mut state.degrees).speed(1.0));
                            });
                            MassTransform::Rotate { axis: state.axis, degrees: state.degrees }
                        }
                        _ => {
                            xyz(ui, "Offset", &mut state.point);
                            xyz(ui, "Normal", &mut state.normal);
                            MassTransform::Mirror { point: state.point, normal: state.normal }
                        }
                    };
                    pick_list(ui, "zones", "AI zones that move too", zones.as_deref(), &mut state.ai.zones);
                    pick_list(ui, "point sets", "AI point sets that move too", point_sets.as_deref(), &mut state.ai.point_sets);
                    pick_list(ui, "squads", "AI squads that move too", squads.as_deref(), &mut state.ai.squads);
                    if ui.button("OK").clicked() {
                        let bsp = if kind == DialogKind::Translate { state.bsp } else { None };
                        action = Some(EditAction::MassTransform { op, bsp, ai: state.ai.clone() });
                        close = true;
                    }
                }
                DialogKind::DuplicateBetweenBsps => {
                    for (label, value) in [("From BSP", &mut state.from_bsp), ("To BSP", &mut state.to_bsp)] {
                        egui::ComboBox::from_label(label).selected_text(value.to_string()).show_ui(ui, |ui| {
                            for b in 0..bsps as u8 {
                                ui.selectable_value(&mut *value, b, b.to_string());
                            }
                        });
                    }
                    let ready = bsps > 1 && state.from_bsp != state.to_bsp;
                    if ui.add_enabled(ready, egui::Button::new("OK")).clicked() {
                        action = Some(EditAction::DuplicateBetweenBsps { from: state.from_bsp, to: state.to_bsp });
                        close = true;
                    }
                }
            }
        });
    if close || !open {
        state.open = None;
    }
    cx.tab.dialogs = state;
    if let Some(request) = tool {
        cx.tab.edits.tool(request);
        cx.log(LogLevel::Info, "Reset object z: asked of the Move tool");
    }
    // `run` says in the log why it refused.
    if let Some(action) = action {
        let _ = edit::run(cx, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Edit menu follows each game's Sapien: no copy / apply transform
    /// or Reset Z in Halo CE; Drop objects only in CE and Halo 2; rename and
    /// the mass transforms from ODST on; duplicate between BSPs only in
    /// ODST. Control: Halo 3 has none of the Scenario dialogs.
    #[test]
    fn the_edit_items_follow_each_games_sapien() {
        let ce = edit_menu_commands(Some(GameId::HaloCe));
        assert!(!ce.contains(&Some(EditCommand::CopyTransform)) && ce.contains(&Some(EditCommand::Delete)));
        assert!(edit_menu_commands(Some(GameId::Halo3)).contains(&Some(EditCommand::ApplyTransform)));
        assert_eq!(scenario_menu_commands(Some(GameId::HaloCe)), [EditCommand::Open(DialogKind::DropAtMarkers)]);
        assert_eq!(scenario_menu_commands(Some(GameId::Halo3)), []);
        let odst = scenario_menu_commands(Some(GameId::Halo3Odst));
        assert!(odst.contains(&EditCommand::Open(DialogKind::DuplicateBetweenBsps)) && odst.contains(&EditCommand::Open(DialogKind::Rename)));
        let h4 = scenario_menu_commands(Some(GameId::Halo4));
        assert!(!h4.contains(&EditCommand::Open(DialogKind::DuplicateBetweenBsps)) && h4.contains(&EditCommand::Open(DialogKind::Mirror)));
        assert_eq!(command_shortcut(EditCommand::Duplicate), Some((egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::D)));
    }

    #[test]
    fn every_mode_but_paint_is_offered_and_halo_ce_has_no_scale() {
        let offered: Vec<ToolMode> = ToolMode::ALL.into_iter().filter(|mode| mode.offered()).collect();
        assert_eq!(
            offered,
            [ToolMode::Look, ToolMode::Select, ToolMode::Move, ToolMode::Rotate, ToolMode::Scale, ToolMode::Place, ToolMode::Ruler]
        );
        assert!(ToolMode::Scale.offered_in(Some(GameId::Halo2)));
        // Control: Halo CE's placements hold no scale.
        assert!(!ToolMode::Scale.offered_in(Some(GameId::HaloCe)));
        assert!(ToolMode::Move.offered_in(Some(GameId::HaloCe)));
    }

    #[test]
    fn each_mode_has_its_own_number_key() {
        let keys: Vec<egui::Key> = ToolMode::ALL.iter().map(|mode| mode.key()).collect();
        assert_eq!(
            keys,
            [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8
            ]
        );
    }

    #[test]
    fn a_mode_the_game_does_not_offer_is_refused() {
        let mut tools = ToolbarState::default();
        assert_eq!(tools.tool_mode(), ToolMode::Look, "Look (camera) by default");
        assert!(tools.set_tool_mode(ToolMode::Select));
        // Control: Paint has no card, so it is refused and Select stays.
        assert!(!tools.set_tool_mode(ToolMode::Paint));
        assert_eq!(tools.tool_mode(), ToolMode::Select);
        assert!(tools.set_tool_mode(ToolMode::Scale), "control: a game with a scale takes it");
        // A tab whose game turns out to lack its mode falls back to Look.
        tools.note_game(Some(GameId::HaloCe));
        assert_eq!(tools.tool_mode(), ToolMode::Look);
        assert!(!tools.set_tool_mode(ToolMode::Scale));
        assert!(tools.set_tool_mode(ToolMode::Move));
    }
}
