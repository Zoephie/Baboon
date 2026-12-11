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

use eframe::egui;
use eframe::egui::{Rect, Ui};

use super::sidebar::{self, CardCx, CardDef, CardId, SidebarState, level};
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
    /// A drag looks.
    Look,
    /// A click selects; a drag on empty space box-selects.
    #[default]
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
            ToolMode::Select => "A click selects (Shift adds); a drag on empty space selects a box",
            ToolMode::Move => "Drag a handle to move the selection",
            ToolMode::Rotate => "Drag a ring to rotate the selection",
            ToolMode::Scale => "Drag the handle to scale the selection",
            ToolMode::Place => "A click on the level creates the current palette type",
            ToolMode::Paint => "Paint with the open paint card's brush",
            ToolMode::Ruler => "Two clicks measure",
        }
    }

    /// Whether the phases built so far offer the mode: P1 has Look and
    /// Select (the plan's §2.1: the others' buttons are absent until then).
    pub fn offered(self) -> bool {
        matches!(self, ToolMode::Look | ToolMode::Select | ToolMode::Ruler)
    }
}

/// The toolbar's per-tab state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ToolbarState {
    mode: ToolMode,
}

/// The tab's tool mode (Select until another is chosen).
pub fn tool_mode(ctx: &egui::Context, tab_key: &str) -> ToolMode {
    with_tab_state::<ToolbarState, _>(ctx, tab_key, |state| state.mode)
}

/// Chooses the tab's tool mode; a mode not [`ToolMode::offered`] is refused.
/// Whether it was taken.
pub fn set_tool_mode(ctx: &egui::Context, tab_key: &str, mode: ToolMode) -> bool {
    if !mode.offered() {
        return false;
    }
    with_tab_state::<ToolbarState, _>(ctx, tab_key, |state| state.mode = mode);
    true
}

/// The toolbar in `rect` for `cx`'s tab, with `registry`'s cards' menu items.
pub fn draw_toolbar(ui: &mut Ui, rect: Rect, registry: &[CardDef], cx: &mut CardCx<'_, '_>) {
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
    let modes: Vec<ToolMode> = ToolMode::ALL.into_iter().filter(|mode| mode.offered()).collect();
    let spacing = ui.spacing().item_spacing.x;
    let modes_width = modes.len() as f32 * (crate::app::ui_kit::style::ICON_BUTTON_SIZE.x + spacing);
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
    let Some(reason) = cx.tag.unsaveable_reason() else { return };
    ui.label(egui::RichText::new("Read only").color(ui.visuals().warn_fg_color).small())
        .on_hover_text(format!("Edits stay in memory: {reason}"));
}

/// `menu`'s items: the toolbar's own, then each card's.
fn menu_contents(ui: &mut Ui, menu: ToolbarMenu, registry: &[CardDef], page_width: f32, cx: &mut CardCx<'_, '_>) {
    match menu {
        ToolbarMenu::File => file_menu(ui, cx),
        ToolbarMenu::Edit => {}
        ToolbarMenu::View => view_menu(ui, registry, page_width, cx),
        ToolbarMenu::Scenario => scenario_menu(ui, cx),
        ToolbarMenu::Tools => tools_menu(ui, cx),
    }
    let game = cx.game;
    for card in registry.iter().filter(|card| card.games.admits(game)) {
        if let Some(items) = card.menu {
            items(ui, menu, cx);
        }
    }
}

fn file_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let enabled = cx.loaded.is_some() && cx.view.job.is_none();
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
    let loaded = cx.loaded.is_some();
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
}

fn tools_menu(ui: &mut Ui, cx: &mut CardCx<'_, '_>) {
    let current = tool_mode(&cx.ctx, cx.tab_key);
    for mode in ToolMode::ALL.into_iter().filter(|mode| mode.offered()) {
        let shortcut = egui::RichText::new(shortcut_text(&cx.ctx, egui::Modifiers::NONE, mode.key()))
            .color(ui.visuals().text_color().gamma_multiply(0.5));
        let button = egui::Button::new(mode.label()).selected(mode == current).right_text(shortcut);
        if ui.add(button).on_hover_text(mode.hint()).clicked() {
            set_tool_mode(&cx.ctx, cx.tab_key, mode);
            close_menu(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p2_offers_look_select_and_ruler() {
        let offered: Vec<ToolMode> = ToolMode::ALL.into_iter().filter(|mode| mode.offered()).collect();
        assert_eq!(offered, [ToolMode::Look, ToolMode::Select, ToolMode::Ruler]);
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
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Select, "Select by default");
        assert!(set_tool_mode(&ctx, "a", ToolMode::Look));
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Look);
        assert_eq!(tool_mode(&ctx, "b"), ToolMode::Select, "another tab keeps its own");
        // Control: Move is not built in P1, so it is refused and Look stays.
        assert!(!set_tool_mode(&ctx, "a", ToolMode::Move));
        assert_eq!(tool_mode(&ctx, "a"), ToolMode::Look);
    }
}
