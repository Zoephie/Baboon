//! The scenario tab's sidebar: a column of collapsible cards beside the
//! level view, in the object preview's card style (the Model Setup
//! sidebar's boxes, `editor::fields::draw_foundation_box_opened`), one card
//! per Sapien window (plan §1.1). Owned by P1-A.
//!
//! - **A card** is a [`CardDef`] constant in its own file (`level.rs`,
//!   `layers.rs`, `log.rs`, and the other packages' `camera.rs`,
//!   `hierarchy.rs`, `properties.rs`, …), listed in [`REGISTRY`] in Sapien's
//!   card order. A card the tab's game lacks ([`CardDef::games`]) is absent,
//!   not greyed.
//! - **What a card draws from** is a [`CardCx`]: the tab's key, game,
//!   document, loaded level, level view, field-edit context, and per-tab
//!   state of the card's own type ([`CardCx::tab_state`]).
//! - **The layout is the tab's** ([`SidebarState`], in egui memory by the
//!   tab's key): which cards are open, which the View menu hides, their
//!   order, the sidebar's width, and whether it is folded to the icon rail.
//! - **Narrow screens.** Below [`AUTO_RAIL_BELOW`] points of page the
//!   sidebar folds to a rail of card icons by default (the toolbar's toggle
//!   overrides it, per tab). A rail icon opens its card in a flyout over the
//!   view's right edge; a click outside it, Esc, or the icon again closes
//!   it, unless it is pinned. Nothing needs a wheel or a middle button: every
//!   list scrolls by its bar as well.

pub mod layers;
pub mod level;
pub mod log;
// The other P1 packages' cards (plan §4 P1): each file exposes `pub const
// CARD: CardDef`.
pub mod camera;
pub mod hierarchy;
pub mod properties;
// P3-E's card: C7.
pub mod palettes;
// P2-A's cards: C8, C9, C10, C17.
pub mod cinematics;
pub mod comments;
pub mod netgame;
pub mod volumes;
// P2-B's cards: C11, C12.
pub mod ai;
pub mod ai_objectives;
// P2-C's card: C14.
pub mod clusters;
// P2-D's cards: C15, C16.
pub mod lighting;
pub mod sound;
// P2-E's card: C18.
pub mod measure;
// P3-D's card: C6.
pub mod tool_options;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use eframe::egui;
use eframe::egui::{Rect, Ui};

use super::panel::LevelViewInner;
use super::state::with_tab_state;
pub use super::toolbar::{ToolMode, ToolbarMenu};
pub use self::log::LogLevel;
use crate::app::editor::FieldEditContext;
use crate::app::editor::fields::{BoxPart, draw_foundation_box_opened};
use blam_render::main::main_game::LoadedLevel;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, icon_menu_button, selectable_icon_button};
use crate::app::ui_kit::dock::{SidebarLimits, SidebarSplit, draw_sidebar_resize_handle, split_sidebar};
use crate::app::ui_kit::style::{foundation_group_edge, subtle_dark, text_dark};

/// The sidebar's width when the tab first shows.
pub const DEFAULT_WIDTH: f32 = 320.0;
/// How wide the sidebar is dragged, and what it leaves the view.
pub const LIMITS: SidebarLimits = SidebarLimits { min: 260.0, max: 640.0, min_main: 320.0, gap: 8.0 };
/// The icon rail's width: an icon button and its padding.
pub const RAIL_WIDTH: f32 = 40.0;
/// Below this page width the sidebar folds to the rail unless the tab says
/// otherwise: a 13-inch laptop's pane beside the browser.
pub const AUTO_RAIL_BELOW: f32 = 900.0;
/// The room between the sidebar's border and its cards, as the Model Setup
/// sidebar's.
const PANEL_PADDING: i8 = 8;

/// A card's stable key: the layout keeps cards by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardId(pub &'static str);

impl CardId {
    /// C1 Level (P1-A).
    pub const LEVEL: CardId = CardId("level");
    /// C2 Layers & render (P1-A).
    pub const LAYERS: CardId = CardId("layers");
    /// C3 Hierarchy (P1-D).
    pub const HIERARCHY: CardId = CardId("hierarchy");
    /// C4 Properties (P1-F).
    pub const PROPERTIES: CardId = CardId("properties");
    /// C5 Camera (P1-B).
    pub const CAMERA: CardId = CardId("camera");
    /// C24 Log (P1-A).
    pub const LOG: CardId = CardId("log");
}

/// The games a card is for: a bit per [`GameId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameSet(u32);

impl GameSet {
    const fn bit(game: GameId) -> u32 {
        1 << (game as u32)
    }

    #[cfg(test)]
    pub const NONE: GameSet = GameSet(0);
    /// The seven MCC games.
    pub const ALL: GameSet = GameSet::from_games(&[
        GameId::HaloCe,
        GameId::Halo2,
        GameId::Halo2Amp,
        GameId::Halo3,
        GameId::Halo3Odst,
        GameId::HaloReach,
        GameId::Halo4,
    ]);
    /// The plan's "H4" column: Halo 4 and H2AMP, whose Sapien is Halo 4's.
    pub const H4: GameSet = GameSet::from_games(&[GameId::Halo4, GameId::Halo2Amp]);
    /// Every MCC game but Halo CE.
    pub const H2_ON: GameSet = GameSet::ALL.without(GameId::HaloCe);
    /// Halo 3 and its descendants (ODST, Reach, Halo 4, H2AMP).
    pub const H3_ON: GameSet = GameSet::H2_ON.without(GameId::Halo2);

    pub const fn from_games(games: &[GameId]) -> GameSet {
        let mut mask = 0;
        let mut i = 0;
        while i < games.len() {
            mask |= GameSet::bit(games[i]);
            i += 1;
        }
        GameSet(mask)
    }

    pub const fn with(self, game: GameId) -> GameSet {
        GameSet(self.0 | GameSet::bit(game))
    }

    pub const fn without(self, game: GameId) -> GameSet {
        GameSet(self.0 & !GameSet::bit(game))
    }

    pub const fn contains(self, game: GameId) -> bool {
        self.0 & GameSet::bit(game) != 0
    }

    /// Whether a tab of `game` shows the card: a tab whose game is not known
    /// shows only the cards every game has.
    pub fn admits(self, game: Option<GameId>) -> bool {
        match game {
            Some(game) => self.contains(game),
            None => self.0 & GameSet::ALL.0 == GameSet::ALL.0,
        }
    }
}

/// A card's header controls or body.
pub type CardFn = fn(&mut Ui, &mut CardCx<'_, '_>);
/// A card's items in one of the toolbar's menus.
pub type CardMenuFn = fn(&mut Ui, ToolbarMenu, &mut CardCx<'_, '_>);

/// One card of the sidebar.
#[derive(Clone, Copy)]
pub struct CardDef {
    pub id: CardId,
    pub title: &'static str,
    /// Its icon on the rail.
    pub icon: ButtonIcon,
    pub games: GameSet,
    /// Open until the user closes it.
    pub default_open: bool,
    /// Its body waits for the level to load.
    pub needs_level: bool,
    /// Small controls at the right of its header.
    pub header: Option<CardFn>,
    pub body: CardFn,
    /// Items it adds to the toolbar's menus.
    pub menu: Option<CardMenuFn>,
}

/// Every card, in Sapien's card order (plan §1.1). Later phases add theirs
/// here.
pub const REGISTRY: &[CardDef] = &[
    level::CARD,
    layers::CARD,
    hierarchy::CARD,
    properties::CARD,
    camera::CARD,
    tool_options::CARD, // C6
    palettes::CARD,     // C7
    netgame::CARD,       // C8
    volumes::CARD,       // C9
    cinematics::CARD,    // C10
    ai::CARD,            // C11
    ai_objectives::CARD, // C12
    clusters::CARD,      // C14
    lighting::CARD,      // C15
    sound::CARD,         // C16
    comments::CARD,      // C17
    measure::CARD,       // C18
    log::CARD,
];

/// What the panel is asked for by its cards and toolbar this pass.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PanelRequests {
    /// Reload (e.g. changed object creation options) keeping the current picture.
    pub selection: Option<Option<BspSelection>>,
    /// Explicitly switch to this zone set or BSP.
    pub zone_switch: Option<BspSelection>,
}

/// What a card draws from.
pub struct CardCx<'a, 'e> {
    pub ctx: egui::Context,
    /// The scenario tab's tag key.
    pub tab_key: &'a str,
    pub game: Option<GameId>,
    /// The document: the editor's copy, unsaved edits and all.
    pub tag: &'a TagFile,
    /// The level shown; `None` while it loads or when it did not.
    pub loaded: Option<Arc<LoadedLevel>>,
    /// The tab's level view: camera, colouring, layers, the walk.
    pub view: &'a mut LevelViewInner,
    /// The tab's field-edit context; `None` in a headless test.
    pub edit: Option<&'a mut FieldEditContext<'e>>,
    /// The card was revealed this pass ([`reveal`]): scroll to it, focus
    /// its search.
    pub revealed: bool,
    /// Drawn in the rail's flyout rather than the sidebar.
    pub in_flyout: bool,
    pub requests: &'a mut PanelRequests,
}

impl CardCx<'_, '_> {
    /// Per-tab state of the caller's own type, in egui memory by this tab's
    /// key. `f` runs inside egui's memory lock: it must not call into the
    /// context.
    pub fn tab_state<T, R>(&self, f: impl FnOnce(&mut T) -> R) -> R
    where
        T: Clone + Default + Send + Sync + 'static,
    {
        with_tab_state::<T, R>(&self.ctx, self.tab_key, f)
    }

    /// A line in this tab's Log card.
    pub fn log(&self, level: LogLevel, text: impl Into<String>) {
        log::push(&self.ctx, self.tab_key, level, text);
    }

    /// Open, show and scroll to `card` next pass (in the flyout on the rail).
    pub fn reveal(&self, card: CardId) {
        reveal(&self.ctx, self.tab_key, card);
    }

    /// The toolbar's tool mode.
    pub fn tool_mode(&self) -> ToolMode {
        super::toolbar::tool_mode(&self.ctx, self.tab_key)
    }
}

/// A card [`reveal`] asked for, until the sidebar draws next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PendingReveal(Option<CardId>);

/// Open, show and scroll to `card` in `tab_key`'s sidebar next pass (in the
/// flyout on the rail): for keyboard bindings and menu items outside a card.
pub fn reveal(ctx: &egui::Context, tab_key: &str, card: CardId) {
    with_tab_state::<PendingReveal, _>(ctx, tab_key, |pending| pending.0 = Some(card));
    ctx.request_repaint();
}

/// The tab's sidebar layout.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarState {
    /// Cards opened or closed by the user; the rest are as they start.
    pub open: HashMap<CardId, bool>,
    /// Cards the View menu hides.
    pub hidden: HashSet<CardId>,
    /// Cards moved by the user, first to last; cards not named follow in
    /// the registry's order.
    pub order: Vec<CardId>,
    pub width: f32,
    /// Folded to the rail: `None` by the page's width ([`AUTO_RAIL_BELOW`]).
    pub rail: Option<bool>,
    /// The card open in the rail's flyout.
    pub flyout: Option<CardId>,
    /// The flyout stays open on a click outside it.
    pub flyout_pinned: bool,
}

impl Default for SidebarState {
    fn default() -> Self {
        SidebarState {
            open: HashMap::new(),
            hidden: HashSet::new(),
            order: Vec::new(),
            width: DEFAULT_WIDTH,
            rail: None,
            flyout: None,
            flyout_pinned: false,
        }
    }
}

impl SidebarState {
    pub fn is_open(&self, card: &CardDef) -> bool {
        self.open.get(&card.id).copied().unwrap_or(card.default_open)
    }

    pub fn set_open(&mut self, card: &CardDef, open: bool) {
        if open == card.default_open {
            self.open.remove(&card.id);
        } else {
            self.open.insert(card.id, open);
        }
    }

    pub fn is_hidden(&self, card: CardId) -> bool {
        self.hidden.contains(&card)
    }

    pub fn set_hidden(&mut self, card: CardId, hidden: bool) {
        if hidden {
            self.hidden.insert(card);
            if self.flyout == Some(card) {
                self.flyout = None;
            }
        } else {
            self.hidden.remove(&card);
        }
    }

    /// Whether the sidebar is folded to the rail on a page `page_width` wide.
    pub fn rail_on(&self, page_width: f32) -> bool {
        self.rail.unwrap_or(page_width < AUTO_RAIL_BELOW)
    }

    /// The cards `game` has, in the tab's order, hidden ones included.
    pub fn arranged<'r>(&self, registry: &'r [CardDef], game: Option<GameId>) -> Vec<&'r CardDef> {
        let available = |card: &&CardDef| card.games.admits(game);
        let mut cards: Vec<&CardDef> =
            self.order.iter().filter_map(|id| registry.iter().find(|card| card.id == *id)).filter(available).collect();
        for card in registry.iter().filter(available) {
            if !cards.iter().any(|shown| shown.id == card.id) {
                cards.push(card);
            }
        }
        cards
    }

    /// The cards the sidebar shows for `game`, in the tab's order.
    pub fn shown<'r>(&self, registry: &'r [CardDef], game: Option<GameId>) -> Vec<&'r CardDef> {
        let mut cards = self.arranged(registry, game);
        cards.retain(|card| !self.is_hidden(card.id));
        cards
    }

    /// Moves `card` one place up (`-1`) or down (`1`) among the shown cards.
    pub fn move_card(&mut self, registry: &[CardDef], game: Option<GameId>, card: CardId, step: isize) {
        let mut ids: Vec<CardId> = self.arranged(registry, game).iter().map(|card| card.id).collect();
        let shown: Vec<usize> = (0..ids.len()).filter(|&i| !self.is_hidden(ids[i])).collect();
        let Some(at) = shown.iter().position(|&i| ids[i] == card) else { return };
        let Some(&other) = at.checked_add_signed(step).and_then(|to| shown.get(to)) else { return };
        ids.swap(shown[at], other);
        self.order = ids;
    }
}

/// Where the view, the handle and the sidebar or rail go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarLayout {
    /// The level view and its status strip.
    pub main: Rect,
    pub handle: Rect,
    /// The sidebar, or the rail.
    pub side: Rect,
    pub rail: bool,
    pub page_width: f32,
}

/// Splits `area` (the page under the toolbar) for the tab's `state`.
pub fn layout(state: &SidebarState, area: Rect) -> SidebarLayout {
    let page_width = area.width();
    if state.rail_on(page_width) {
        let side = Rect::from_min_max(egui::pos2((area.right() - RAIL_WIDTH).max(area.left()), area.top()), area.max);
        let handle = Rect::from_min_max(
            egui::pos2((side.left() - LIMITS.gap).max(area.left()), area.top()),
            egui::pos2(side.left(), area.bottom()),
        );
        let main = Rect::from_min_max(area.min, egui::pos2(handle.left(), area.bottom()));
        return SidebarLayout { main, handle, side, rail: true, page_width };
    }
    let split = split_sidebar(area, state.width, LIMITS);
    SidebarLayout { main: split.main, handle: split.handle, side: split.sidebar, rail: false, page_width }
}

/// What the sidebar drew: each card's rect, for the tests and the reveal.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SidebarOutput {
    pub cards: Vec<(CardId, Rect)>,
    /// The flyout's rect, when one is open.
    pub flyout: Option<Rect>,
}

/// What a card's own menu asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardAction {
    MoveUp,
    MoveDown,
    Hide,
    Pin(bool),
}

/// The sidebar (or the rail, and its flyout) of `registry`'s cards in
/// `layout`, for `cx`'s tab. The tab's layout changes are kept.
pub fn draw_sidebar(ui: &mut Ui, layout: &SidebarLayout, registry: &[CardDef], cx: &mut CardCx<'_, '_>) -> SidebarOutput {
    let ctx = cx.ctx.clone();
    let mut state = with_tab_state::<SidebarState, _>(&ctx, cx.tab_key, |state| state.clone());
    let before = state.clone();
    let revealed = with_tab_state::<PendingReveal, _>(&ctx, cx.tab_key, |pending| pending.0.take());
    if let Some(card) = revealed {
        state.set_hidden(card, false);
        if let Some(def) = registry.iter().find(|def| def.id == card) {
            state.set_open(def, true);
        }
        if layout.rail {
            state.flyout = Some(card);
        }
    }
    let cards = state.shown(registry, cx.game);
    let mut out = SidebarOutput::default();
    let mut action = None;
    if layout.rail {
        draw_rail(ui, layout.side, &cards, &mut state, cx.tab_key);
        let flyout = state.flyout.and_then(|id| cards.iter().copied().find(|card| card.id == id));
        match flyout {
            Some(card) => {
                let rect = draw_flyout(layout, card, &state, revealed == Some(card.id), cx, &mut action);
                out.flyout = Some(rect);
                out.cards.push((card.id, rect));
                if closes_flyout(&ctx, rect, layout.side, state.flyout_pinned) {
                    state.flyout = None;
                }
            }
            None => state.flyout = None,
        }
        if let Some((card, act)) = action {
            apply_action(&mut state, registry, cx.game, card, act);
        }
    } else {
        state.flyout = None;
        let split = SidebarSplit { main: layout.main, handle: layout.handle, sidebar: layout.side };
        draw_sidebar_resize_handle(ui, &split, layout.page_width, &mut state.width, LIMITS, "scenario_sidebar_resize");
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("scenario_sidebar", cx.tab_key))
                .max_rect(layout.side)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        draw_card_list(&mut child, &cards, &mut state, revealed, cx, &mut out, &mut action);
        if let Some((card, act)) = action {
            apply_action(&mut state, registry, cx.game, card, act);
        }
    }
    if state != before {
        with_tab_state::<SidebarState, _>(&ctx, cx.tab_key, |kept| *kept = state);
    }
    out
}

fn apply_action(state: &mut SidebarState, registry: &[CardDef], game: Option<GameId>, card: CardId, action: CardAction) {
    match action {
        CardAction::MoveUp => state.move_card(registry, game, card, -1),
        CardAction::MoveDown => state.move_card(registry, game, card, 1),
        CardAction::Hide => state.set_hidden(card, true),
        CardAction::Pin(pinned) => state.flyout_pinned = pinned,
    }
}

/// The cards in one bordered, scrolling column, as the Model Setup sidebar
/// draws its own.
fn draw_card_list(
    ui: &mut Ui,
    cards: &[&CardDef],
    state: &mut SidebarState,
    revealed: Option<CardId>,
    cx: &mut CardCx<'_, '_>,
    out: &mut SidebarOutput,
    action: &mut Option<(CardId, CardAction)>,
) {
    let height = ui.available_height();
    egui::Frame::NONE
        .stroke(egui::Stroke::new(1.0, foundation_group_edge()))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin { left: PANEL_PADDING, right: 0, top: PANEL_PADDING, bottom: PANEL_PADDING })
        .show(ui, |ui| {
            ui.set_min_height((height - 2.0 * f32::from(PANEL_PADDING)).max(1.0));
            crate::app::ScrollArea::vertical()
                .id_salt(("scenario_sidebar_scroll", cx.tab_key))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin { right: PANEL_PADDING, ..Default::default() })
                        .show(ui, |ui| {
                            // A card leaves 8 points above it for what came
                            // before; the first has nothing before it.
                            ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                            for card in cards {
                                let reveal_now = revealed == Some(card.id);
                                let (open, rect) =
                                    draw_card(ui, card, state.is_open(card), reveal_now, false, state.flyout_pinned, cx, action);
                                state.set_open(card, open);
                                out.cards.push((card.id, rect));
                                if reveal_now {
                                    ui.scroll_to_rect(rect, Some(egui::Align::TOP));
                                }
                            }
                            if cards.is_empty() {
                                ui.label(
                                    egui::RichText::new("Every card is hidden: View > Reset layout shows them again.")
                                        .color(subtle_dark()),
                                );
                            }
                        });
                });
        });
}

/// One card, open as `open` says; whether it is open after this pass's
/// clicks, and where it was drawn.
#[allow(clippy::too_many_arguments)]
fn draw_card(
    ui: &mut Ui,
    card: &CardDef,
    open: bool,
    revealed: bool,
    in_flyout: bool,
    pinned: bool,
    cx: &mut CardCx<'_, '_>,
    action: &mut Option<(CardId, CardAction)>,
) -> (bool, Rect) {
    cx.revealed = revealed;
    cx.in_flyout = in_flyout;
    let salt = ("scenario_sidebar_card", cx.tab_key.to_owned(), card.id.0, in_flyout);
    let scope = ui.scope(|ui| {
        draw_foundation_box_opened(ui, card.title, salt, Some(open || in_flyout), |ui, part| match part {
            BoxPart::Trailing => {
                // Right to left: the card's own menu at the far right.
                card_menu(ui, card, in_flyout, pinned, action);
                if !cx.view.switching_zone() && cx.requests.zone_switch.is_none() && let Some(header) = card.header {
                    header(ui, cx);
                }
            }
            BoxPart::Controls => {}
            BoxPart::Body => draw_card_body(ui, card, cx),
        })
    });
    cx.revealed = false;
    cx.in_flyout = false;
    // The flyout's card stays open: it is the only thing there.
    let open = if in_flyout { open } else { scope.inner };
    (open, scope.response.rect)
}

fn draw_card_body(ui: &mut Ui, card: &CardDef, cx: &mut CardCx<'_, '_>) {
    if (cx.view.switching_zone() || cx.requests.zone_switch.is_some()) && !matches!(card.id, CardId::LEVEL | CardId::LOG) {
        ui.label(egui::RichText::new("Waiting for the level…").color(subtle_dark()));
        return;
    }
    if card.needs_level && cx.loaded.is_none() {
        let text = match &cx.view.error {
            Some(_) => "The level did not load.",
            None => "Waiting for the level…",
        };
        ui.label(egui::RichText::new(text).color(subtle_dark()));
        return;
    }
    (card.body)(ui, cx);
}

/// The menu at the right of every card's header: move it, hide it, and in
/// the flyout, pin it.
fn card_menu(ui: &mut Ui, card: &CardDef, in_flyout: bool, pinned: bool, action: &mut Option<(CardId, CardAction)>) {
    if in_flyout {
        let tooltip = if pinned { "Unpin: close on a click outside" } else { "Pin: keep this card open" };
        if selectable_icon_button(ui, ButtonIcon::Pin, tooltip, pinned, true).clicked() {
            *action = Some((card.id, CardAction::Pin(!pinned)));
        }
        return;
    }
    icon_menu_button(ui, ButtonIcon::Other, "Card", |ui| {
        if ui.button("Move up").clicked() {
            *action = Some((card.id, CardAction::MoveUp));
            close_menu(ui);
        }
        if ui.button("Move down").clicked() {
            *action = Some((card.id, CardAction::MoveDown));
            close_menu(ui);
        }
        ui.separator();
        if ui.button("Hide card").on_hover_text("View shows it again.").clicked() {
            *action = Some((card.id, CardAction::Hide));
            close_menu(ui);
        }
    });
}

/// The rail: a button to unfold the sidebar, then an icon per card, which
/// opens it in the flyout.
fn draw_rail(ui: &mut Ui, rect: Rect, cards: &[&CardDef], state: &mut SidebarState, tab_key: &str) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("scenario_sidebar_rail", tab_key))
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    egui::Frame::NONE
        .stroke(egui::Stroke::new(1.0, foundation_group_edge()))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(0, 6))
        .show(&mut child, |ui| {
            ui.set_min_size(egui::vec2(rect.width() - 2.0, (rect.height() - 14.0).max(1.0)));
            ui.spacing_mut().item_spacing.y = 4.0;
            crate::app::ScrollArea::vertical()
                .id_salt(("scenario_sidebar_rail_scroll", tab_key))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                        if icon_button(ui, ButtonIcon::ListDropdownLeft, "Show the sidebar", true, text_dark()).clicked() {
                            state.rail = Some(false);
                        }
                        ui.separator();
                        for card in cards {
                            let selected = state.flyout == Some(card.id);
                            if selectable_icon_button(ui, card.icon, card.title, selected, true).clicked() {
                                state.flyout = if selected { None } else { Some(card.id) };
                            }
                        }
                    });
                });
        });
}

/// The flyout's width: the sidebar's, as the view leaves room.
fn flyout_width(state: &SidebarState, main: Rect) -> f32 {
    state.width.clamp(LIMITS.min, LIMITS.max).min(main.width()).max(1.0)
}

/// `card` in a flyout over the view's right edge, beside the rail. Its rect.
fn draw_flyout(
    layout: &SidebarLayout,
    card: &CardDef,
    state: &SidebarState,
    revealed: bool,
    cx: &mut CardCx<'_, '_>,
    action: &mut Option<(CardId, CardAction)>,
) -> Rect {
    let width = flyout_width(state, layout.main);
    let rect = Rect::from_min_size(
        egui::pos2(layout.handle.left() - width, layout.side.top()),
        egui::vec2(width, layout.side.height()),
    );
    let ctx = cx.ctx.clone();
    let pinned = state.flyout_pinned;
    let area = egui::Area::new(egui::Id::unique(("scenario_sidebar_flyout", cx.tab_key)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .movable(false)
        .constrain(false)
        .show(&ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // The frame's margin and its border come off the rect.
                let inner = (rect.size() - ui.spacing().menu_margin.sum() - egui::vec2(2.0, 2.0)).max(egui::vec2(1.0, 1.0));
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                crate::app::ScrollArea::vertical()
                    .id_salt(("scenario_sidebar_flyout_scroll", cx.tab_key))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        draw_card(ui, card, true, revealed, true, pinned, cx, action);
                    });
            });
        });
    area.response.rect
}

/// Whether this pass closes the flyout at `flyout`: Esc, or, unless it is
/// `pinned`, a press on the page outside it and the rail (a popup the flyout
/// opened is on a layer of its own, so a press in it keeps the flyout).
fn closes_flyout(ctx: &egui::Context, flyout: Rect, rail: Rect, pinned: bool) -> bool {
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return true;
    }
    if pinned {
        return false;
    }
    let press = ctx.input(|input| if input.pointer.any_pressed() { input.pointer.interact_pos() } else { None });
    let Some(press) = press else {
        return false;
    };
    if flyout.contains(press) || rail.contains(press) {
        return false;
    }
    ctx.layer_id_at(press).is_none_or(|layer| layer.order == egui::Order::Background || layer.order == egui::Order::Middle)
}

#[cfg(test)]
mod tests;
