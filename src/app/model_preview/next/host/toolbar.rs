//! The scenario tab's toolbar: one row over the level view, Sapien's menu
//! bar inside the tab (plan §1.2), the tool-mode buttons (§2.1), and the
//! save badge. Owned by P1-A (P3-B takes the Edit and Scenario edit items,
//! P3-D the Move/Rotate/Scale/Place modes).
//!
//! - **Menus** File, Edit, View, Scenario, Tools. The toolbar's own items
//!   come first; then every card the tab's game has adds its own
//!   ([`super::sidebar::CardDef::menu`]). These menus never stand in for the
//!   app's: Save, Undo and Redo stay the app's actions.
//! - **Modes.** Mutually exclusive buttons with keys `1`–`8`; a mode a phase
//!   has not built is absent, not greyed ([`ToolMode::offered`]). The mode is
//!   the tab's ([`tool_mode`]); the number keys live in the input bindings
//!   (P1-B), which call [`set_tool_mode`].
//! - **Narrow.** Below [`FOLDED_BELOW`] points the menus fold into one menu
//!   button, so the mode buttons and the badge keep their room.
//! - **Editing (P3-B).** The Edit menu (Cut, Copy, Paste, Duplicate, Delete,
//!   copy / apply transform, Reset object Z…, drop to ground, snap to normal)
//!   and the Scenario menu's edit commands (Drop objects at markers, Rename
//!   selected objects, Transform objects, Duplicate between BSPs) run
//!   through the edit session (`editor::edit`), which also runs the tab's
//!   queued edit requests first thing each draw ([`draw_toolbar`]); their
//!   dialogs are drawn here. Undo and Redo stay the app's (Cmd/Ctrl+Z, the
//!   app's Edit menu).

use blam_tags::game::GameId;
use eframe::egui;
use eframe::egui::{Rect, Ui};

use super::sidebar::{self, CardCx, CardDef, CardId, LogLevel, SidebarState, level};
use crate::app::model_preview::next::editor::clipboard;
use blam_sim::scenario::scenario_edit::MassTransform;
use crate::app::model_preview::next::editor::edit::{
    self, AiPicks, DialogKind, EDIT_BINDINGS, EditAction, EditCommand, RenameScheme, ResetZDirection, ResetZParams, ToolRequest,
};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_subjects::object_type_key;
use super::state::with_tab_state;
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{
    ButtonIcon, close_menu, icon_button, icon_dropdown_button, selectable_icon_button, shortcut_menu_button,
    shortcut_text, text_dropdown_button,
};
use crate::app::ui_kit::style::{foundation_group_edge, text_dark};

/// The toolbar row's height: a button and its margins.
pub const TOOLBAR_HEIGHT: f32 = 36.0;
/// Below this width the menus fold into one button.
pub const FOLDED_BELOW: f32 = 640.0;

/// One of the toolbar's menus, as a card's [`super::sidebar::CardMenuFn`]
/// is called with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarMenu {
    File,
    Edit,
    View,
    Scenario,
    Tools,
}

impl ToolbarMenu {
    pub const ALL: [ToolbarMenu; 5] =
        [ToolbarMenu::File, ToolbarMenu::Edit, ToolbarMenu::View, ToolbarMenu::Scenario, ToolbarMenu::Tools];

    pub fn label(self) -> &'static str {
        match self {
            ToolbarMenu::File => "File",
            ToolbarMenu::Edit => "Edit",
            ToolbarMenu::View => "View",
            ToolbarMenu::Scenario => "Scenario",
            ToolbarMenu::Tools => "Tools",
        }
    }
}

/// What the left mouse button does in the level view (plan §2.1).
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
            ToolMode::Select => ButtonIcon::ToolInspect,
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

    /// Whether the phases built so far offer the mode: P1 Look and
    /// Select, P2 Ruler, P3 Move, Rotate, Scale and Place (the plan's §2.1:
    /// Paint's button is absent until P4).
    pub fn offered(self) -> bool {
        !matches!(self, ToolMode::Paint)
    }

    /// Whether a tab of `game` offers the mode: Scale is absent in Halo CE,
    /// whose placements hold no scale (the H2+ scale picker).
    pub fn offered_in(self, game: Option<GameId>) -> bool {
        self.offered() && !(self == ToolMode::Scale && game == Some(GameId::HaloCe))
    }
}

/// The toolbar's per-tab state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ToolbarState {
    mode: ToolMode,
    /// The tab's game as the toolbar last drew it, for the modes a key
    /// press may choose.
    game: Option<GameId>,
}

/// The tab's tool mode (Select until another is chosen).
pub fn tool_mode(ctx: &egui::Context, tab_key: &str) -> ToolMode {
    with_tab_state::<ToolbarState, _>(ctx, tab_key, |state| state.mode)
}

/// Chooses the tab's tool mode; a mode the tab does not offer
/// ([`ToolMode::offered_in`] its game as the toolbar last drew it) is
/// refused. Whether it was taken.
pub fn set_tool_mode(ctx: &egui::Context, tab_key: &str, mode: ToolMode) -> bool {
    with_tab_state::<ToolbarState, _>(ctx, tab_key, |state| {
        if !mode.offered_in(state.game) {
            return false;
        }
        state.mode = mode;
        true
    })
}

/// Record the tab's game for [`set_tool_mode`]; a mode the game does not
/// offer falls back to Look, the opening mode.
fn note_game(ctx: &egui::Context, tab_key: &str, game: Option<GameId>) {
    with_tab_state::<ToolbarState, _>(ctx, tab_key, |state| {
        state.game = game;
        if !state.mode.offered_in(game) {
            state.mode = ToolMode::Look;
        }
    });
}

/// The toolbar in `rect` for `cx`'s tab, with `registry`'s cards' menu items.
pub fn draw_toolbar(ui: &mut Ui, rect: Rect, registry: &[CardDef], cx: &mut CardCx<'_, '_>) {
    // The tab's queued edit (P3-B): one a frame, inside the card scope.
    if !cx.view.switching_zone() {
        edit::flush(cx);
        draw_edit_dialogs(cx);
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("scenario_toolbar", cx.tab_key))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, foundation_group_edge()));
    let inner = rect.shrink2(egui::vec2(4.0, 4.0));
    let folded = rect.width() < FOLDED_BELOW;

    // Right: the sidebar fold and the save badge, laid out from the right.
    let mut right = ui.new_child(
        egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    draw_rail_toggle(&mut right, rect.width(), cx);
    draw_save_badge(&mut right, cx);
    let right_used = right.min_rect().width();

    // Middle: the mode buttons, centred in the row unless that would run
    // into the badge.
    note_game(&cx.ctx, cx.tab_key, cx.game);
    let modes: Vec<ToolMode> = ToolMode::ALL.into_iter().filter(|mode| mode.offered_in(cx.game)).collect();
    let spacing = ui.spacing().item_spacing.x;
    // The modes, and the Local axes chip after them (P3-D).
    let modes_width = modes.len() as f32 * (crate::app::ui_kit::style::ICON_BUTTON_SIZE.x + spacing) + LOCAL_CHIP_WIDTH;
    let centre_left = (inner.center().x - modes_width / 2.0).min(inner.right() - right_used - modes_width - 8.0);
    let mode_rect = Rect::from_min_max(
        egui::pos2(centre_left.max(inner.left()), inner.top()),
        egui::pos2((centre_left + modes_width).max(inner.left()), inner.bottom()),
    );

    // Left: the menus, up to the mode buttons.
    let menus_rect = Rect::from_min_max(inner.min, egui::pos2(mode_rect.left().max(inner.left()), inner.bottom()));
    let mut left = ui.new_child(
        egui::UiBuilder::new().max_rect(menus_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left.spacing_mut().item_spacing.x = 2.0;
    if folded {
        icon_dropdown_button(&mut left, ButtonIcon::Other, "Menus", |ui| {
            for menu in ToolbarMenu::ALL {
                ui.menu_button(menu.label(), |ui| menu_contents(ui, menu, registry, rect.width(), cx));
            }
        });
    } else {
        for menu in ToolbarMenu::ALL {
            text_dropdown_button(&mut left, menu.label(), None, |ui| menu_contents(ui, menu, registry, rect.width(), cx));
        }
    }

    let mut middle = ui.new_child(
        egui::UiBuilder::new().max_rect(mode_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let current = tool_mode(&cx.ctx, cx.tab_key);
    for mode in modes {
        let tooltip = format!("{} ({}): {}", mode.label(), shortcut_text(&cx.ctx, egui::Modifiers::NONE, mode.key()), mode.hint());
        if selectable_icon_button(&mut middle, mode.icon(), &tooltip, mode == current, true).clicked() {
            set_tool_mode(&cx.ctx, cx.tab_key, mode);
        }
    }
    draw_local_chip(&mut middle, current, cx);
}

/// The room the Local axes chip takes after the mode buttons.
const LOCAL_CHIP_WIDTH: f32 = 52.0;

/// The Local axes chip (plan §2.5: Tab held, the Tool options toggle, and
/// this chip), while the mode shows the gizmo.
fn draw_local_chip(ui: &mut Ui, mode: ToolMode, cx: &CardCx<'_, '_>) {
    use super::gizmo;
    if !matches!(mode, ToolMode::Select | ToolMode::Move | ToolMode::Rotate | ToolMode::Scale) {
        return;
    }
    let mut options = gizmo::options(&cx.ctx, cx.tab_key, cx.game);
    let tab = ui.input(|input| input.key_down(egui::Key::Tab)) && !cx.ctx.egui_wants_keyboard_input();
    let response = ui
        .selectable_label(options.local_axes || tab, "Local")
        .on_hover_text("Local axes: the gizmo and the nudges follow the anchor's own axes (hold Tab for the same)");
    if response.clicked() {
        options.local_axes = !options.local_axes;
        gizmo::set_options(&cx.ctx, cx.tab_key, options);
    }
}

/// The button that folds the sidebar to its rail, or unfolds it.
fn draw_rail_toggle(ui: &mut Ui, page_width: f32, cx: &CardCx<'_, '_>) {
    let rail = with_tab_state::<SidebarState, _>(&cx.ctx, cx.tab_key, |state| state.rail_on(page_width));
    let (icon, tooltip) = if rail {
        (ButtonIcon::ListDropdownLeft, "Show the sidebar")
    } else {
        (ButtonIcon::ListDropdownRight, "Fold the sidebar to icons")
    };
    if icon_button(ui, icon, tooltip, true, text_dark()).clicked() {
        with_tab_state::<SidebarState, _>(&cx.ctx, cx.tab_key, |state| state.rail = Some(!rail));
    }
}

/// Why the scenario cannot be saved, when it cannot (P3-E: the entry's
/// location too, through `core::document::value::unsaveable_reason`).
fn draw_save_badge(ui: &mut Ui, cx: &CardCx<'_, '_>) {
    let Some(reason) = super::sidebar::properties::unsaveable(&cx.ctx, cx.tab_key, cx.tag) else { return };
    ui.label(egui::RichText::new("Read only").color(ui.visuals().warn_fg_color).small())
        .on_hover_text(format!("Edits stay in memory: {reason}"));
}

/// `menu`'s items: the toolbar's own, then each card's.
fn menu_contents(ui: &mut Ui, menu: ToolbarMenu, registry: &[CardDef], page_width: f32, cx: &mut CardCx<'_, '_>) {
    match menu {
        ToolbarMenu::File => file_menu(ui, cx),
        ToolbarMenu::Edit => edit_menu(ui, cx),
        ToolbarMenu::View => view_menu(ui, registry, page_width, cx),
        ToolbarMenu::Scenario => scenario_menu(ui, cx),
        ToolbarMenu::Tools => tools_menu(ui, cx),
    }
    if !cx.view.switching_zone() {
        let game = cx.game;
        for card in registry.iter().filter(|card| card.games.admits(game)) {
            if let Some(items) = card.menu {
                items(ui, menu, cx);
            }
        }
    }
}

fn file_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let enabled = cx.loaded.is_some() && !cx.view.switching_zone() && cx.view.job.is_none();
    if ui
        .add_enabled(enabled, egui::Button::new("Reload level"))
        .on_hover_text("Load the level again from the open scenario, unsaved edits and all.")
        .clicked()
    {
        cx.requests.selection = Some(cx.loaded.as_ref().and_then(|loaded| loaded.selection));
        cx.log(sidebar::LogLevel::Info, "reloaded: asked from File > Reload level");
        close_menu(ui);
    }
}

/// One toggle per card the game has, the rail, and Reset layout.
fn view_menu(ui: &mut Ui, registry: &[CardDef], page_width: f32, cx: &mut CardCx<'_, '_>) {
    let mut state = with_tab_state::<SidebarState, _>(&cx.ctx, cx.tab_key, |state| state.clone());
    let before = state.clone();
    for card in state.arranged(registry, cx.game) {
        let mut shown = !state.is_hidden(card.id);
        if ui.baboon_checkbox(&mut shown, card.title).changed() {
            state.set_hidden(card.id, !shown);
        }
    }
    ui.separator();
    let mut rail = state.rail_on(page_width);
    if ui.baboon_checkbox(&mut rail, "Sidebar as icons").on_hover_text("For narrow screens: each card opens over the view.").changed() {
        state.rail = Some(rail);
    }
    if ui.button("Reset layout").on_hover_text("Every card shown, open as it starts, in Sapien's order.").clicked() {
        state = SidebarState::default();
        close_menu(ui);
    }
    if state != before {
        with_tab_state::<SidebarState, _>(&cx.ctx, cx.tab_key, |kept| *kept = state);
    }
}

fn scenario_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let loaded = cx.loaded.is_some() || cx.view.switching_zone();
    if shortcut_menu_button(ui, "Switch zone set / BSP…", None, egui::Modifiers::COMMAND, egui::Key::B, loaded).clicked() {
        cx.reveal(CardId::LEVEL);
        level::open_picker(&cx.ctx, cx.tab_key);
        close_menu(ui);
    }
    let warnings = cx.loaded.as_ref().map_or(0, |loaded| loaded.level.warnings.len());
    if ui.add_enabled(warnings > 0, egui::Button::new(format!("Load warnings ({warnings})…"))).clicked() {
        cx.reveal(CardId::LOG);
        close_menu(ui);
    }
    scenario_edit_items(ui, cx);
    generate_pvs_items(ui, cx);
}

/// Scenario > Generate PVS data (P3-G; Sapien's Reach, Halo 4 and H2AMP
/// item, offered from Halo 3 on): the current zone set's, or every zone
/// set's, PVS rebuilt from its BSPs as one undoable edit.
fn generate_pvs_items(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    use crate::app::model_preview::next::editor::pvs;
    use blam_sim::scenario::scenario_zone_sets::BspSelection;
    ui.separator();
    let refused = pvs::why_not_offered(cx.game).map(str::to_owned).or_else(|| cx.loaded.is_none().then(|| "the level has not loaded".to_owned()));
    let current = cx.loaded.as_ref().and_then(|loaded| match loaded.level.selection {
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
                chosen = Some((0..pvs::zone_set_count(cx.tag)).collect());
                close_menu(ui);
            }
        });
    });
    if let Some(why) = &refused {
        response.response.on_disabled_hover_text(why.as_str());
    }
    let (Some(zone_sets), Some(game), Some(loaded)) = (chosen, cx.game, cx.loaded.clone()) else { return };
    let source = &loaded.source;
    let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
    match pvs::generate_pvs_ops(cx.tag, game, &provider, &zone_sets) {
        Ok(generated) => {
            for note in generated.notes {
                cx.log(LogLevel::Info, note);
            }
            let _ = edit::submit_ops(cx, "Generate PVS data", generated.ops);
        }
        Err(why) => cx.log(LogLevel::Warning, format!("Generate PVS data: {why}")),
    }
}

fn tools_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let current = tool_mode(&cx.ctx, cx.tab_key);
    for mode in ToolMode::ALL.into_iter().filter(|mode| mode.offered_in(cx.game)) {
        let shortcut = egui::RichText::new(shortcut_text(&cx.ctx, egui::Modifiers::NONE, mode.key()))
            .color(ui.visuals().text_color().gamma_multiply(0.5));
        let button = egui::Button::new(mode.label()).selected(mode == current).right_text(shortcut);
        if ui.add(button).on_hover_text(mode.hint()).clicked() {
            set_tool_mode(&cx.ctx, cx.tab_key, mode);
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
    if cx.view.switching_zone() {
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
            edit::copied_transform(&cx.ctx, cx.tab_key).map(|_| ()).ok_or_else(|| "copy a transform first".to_owned())
        }
        EditCommand::Paste => match clipboard::get(&cx.ctx) {
            Some(clip) if Some(clip.game) == cx.game => Ok(()),
            Some(_) => Err("the clipboard holds another game's elements".to_owned()),
            None => Err("the clipboard is empty".to_owned()),
        },
        EditCommand::Open(DialogKind::DropAtMarkers | DialogKind::DuplicateBetweenBsps) => {
            if cx.loaded.is_some() { Ok(()) } else { Err("the level has not loaded".to_owned()) }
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
    let selected = edit::selection(&cx.ctx, cx.tab_key).len();
    for row in edit_menu_commands(cx.game) {
        match row {
            Some(command) => command_row(ui, cx, command, selected),
            None => {
                ui.separator();
            }
        }
    }
}

fn scenario_edit_items(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let commands = scenario_menu_commands(cx.game);
    if commands.is_empty() {
        return;
    }
    ui.separator();
    let selected = edit::selection(&cx.ctx, cx.tab_key).len();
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

/// The open Edit/Scenario dialog's fields, per tab.
#[derive(Clone, Debug, Default)]
struct EditDialogs {
    open: Option<DialogKind>,
    reset_z: ResetZParams,
    drop_kind: Option<ObjectType>,
    drop_palette: u16,
    drop_substring: String,
    rename: RenameScheme,
    offset: [f32; 3],
    axis: [f32; 3],
    degrees: f32,
    point: [f32; 3],
    normal: [f32; 3],
    bsp: Option<u8>,
    ai: AiPicks,
    from_bsp: u8,
    to_bsp: u8,
}

pub(super) fn cancel_edit_dialog(ctx: &egui::Context, key: &str) {
    with_tab_state::<EditDialogs, _>(ctx, key, |state| state.open = None);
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

/// A list of checkboxes over `names`, choosing indices into `picked`; a
/// scroll bar, not a wheel, reaches the rest.
fn pick_list(ui: &mut Ui, id: (&str, &str), title: &str, names: &[String], picked: &mut Vec<u32>) {
    if names.is_empty() {
        return;
    }
    ui.label(title);
    egui::ScrollArea::vertical().id_salt(id).max_height(96.0).show(ui, |ui| {
        for (i, name) in names.iter().enumerate() {
            let i = i as u32;
            let mut on = picked.contains(&i);
            if ui.baboon_checkbox(&mut on, name.as_str()).changed() {
                if on {
                    picked.push(i);
                } else {
                    picked.retain(|&p| p != i);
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
    let ctx = cx.ctx.clone();
    let key = cx.tab_key.to_owned();
    if let Some(kind) = edit::take_dialog_request(&ctx, &key) {
        let reset_z = edit::reset_z_params(&ctx, &key);
        cx.tab_state::<EditDialogs, _>(|d| {
            d.open = Some(kind);
            d.reset_z = reset_z;
            if d.axis == [0.0; 3] {
                d.axis = [0.0, 0.0, 1.0];
            }
            if d.normal == [0.0; 3] {
                d.normal = [1.0, 0.0, 0.0];
            }
        });
    }
    let mut state = cx.tab_state::<EditDialogs, _>(|d| d.clone());
    let Some(kind) = state.open else { return };
    let Some(game) = cx.game else { return };
    let selection = edit::selection(&ctx, &key);
    let palettes = if kind == DialogKind::DropAtMarkers { edit::palettes(cx.tag, game) } else { Vec::new() };
    let markers = if kind == DialogKind::DropAtMarkers { edit::markers_of(cx.loaded.as_deref()) } else { Vec::new() };
    let mass = matches!(kind, DialogKind::Translate | DialogKind::Rotate | DialogKind::Mirror);
    let (zones, point_sets, squads) = if mass { edit::ai_lists(cx.tag, game) } else { Default::default() };
    let bsps = cx.loaded.as_ref().map_or(0, |loaded| loaded.level.scenario.bsps.len()).min(usize::from(u8::MAX));
    let mut open = true;
    let mut close = false;
    let mut action: Option<EditAction> = None;
    let mut tool: Option<ToolRequest> = None;
    egui::Window::new(kind.title())
        .id(egui::Id::unique(("scenario-edit-dialog", key.as_str())))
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
                    egui::Grid::new(("rename-grid", key.as_str())).num_columns(2).show(ui, |ui| {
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
                        action = Some(EditAction::Rename { targets: selection.clone(), scheme: scheme.clone() });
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
                    pick_list(ui, ("zones", key.as_str()), "AI zones that move too", &zones, &mut state.ai.zones);
                    pick_list(ui, ("point sets", key.as_str()), "AI point sets that move too", &point_sets, &mut state.ai.point_sets);
                    pick_list(ui, ("squads", key.as_str()), "AI squads that move too", &squads, &mut state.ai.squads);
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
    cx.tab_state::<EditDialogs, _>(|d| *d = state);
    if let Some(request) = tool {
        edit::set_tool_request(&ctx, &key, request);
        cx.log(LogLevel::Info, "Reset object z: asked of the Move tool");
    }
    if let Some(action) = action {
        let _ = edit::run(cx, &action);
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
    fn p3_offers_every_mode_but_paint_and_halo_ce_no_scale() {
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
    fn the_mode_is_the_tabs_and_an_unbuilt_mode_is_refused() {
        let ctx = egui::Context::default();
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Look, "Look (camera) by default");
        assert!(set_tool_mode(&ctx, "a", ToolMode::Select));
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Select);
        assert_eq!(tool_mode(&ctx, "b"), ToolMode::Look, "another tab keeps its own");
        // Control: Paint is not built until P4, so it is refused and Select stays.
        assert!(!set_tool_mode(&ctx, "a", ToolMode::Paint));
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Select);
        // A Halo CE tab refuses Scale; its key does nothing there.
        note_game(&ctx, "ce", Some(GameId::HaloCe));
        assert!(!set_tool_mode(&ctx, "ce", ToolMode::Scale));
        assert!(set_tool_mode(&ctx, "ce", ToolMode::Move));
        assert!(set_tool_mode(&ctx, "a", ToolMode::Scale), "control: a tab of another game takes it");
        // A tab whose game turns out to lack its mode falls back to Look.
        note_game(&ctx, "a", Some(GameId::HaloCe));
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Look);
    }
}
