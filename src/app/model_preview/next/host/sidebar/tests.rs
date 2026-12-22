//! The card framework, headless: collapse state per card and per tab, cards
//! a game lacks are absent, the rail and its flyout, the order and hide
//! actions, and the game sets.

use super::*;

type TestBody = fn(&mut Ui, &mut TestPage);
type TestMenu = fn(&mut Ui, ToolbarMenu, &mut TestPage);
type TestCheck = fn(&TestPage) -> bool;
type TestCard = CardDef<TestBody, TestMenu, TestCheck>;

#[derive(Default)]
struct TestPage {
    sidebar: SidebarState,
    game: Option<GameId>,
    ready: bool,
}

impl SidebarCx for TestPage {
    type Body = TestBody;
    type Menu = TestMenu;
    type Check = TestCheck;

    fn sidebar(&mut self) -> &mut SidebarState {
        &mut self.sidebar
    }

    fn game(&self) -> Option<GameId> {
        self.game
    }

    fn ready(&self) -> bool {
        self.ready
    }

    fn draw(&mut self, ui: &mut Ui, body: Self::Body) {
        body(ui, self);
    }

    fn menu(&mut self, ui: &mut Ui, at: ToolbarMenu, menu: Self::Menu) {
        menu(ui, at, self);
    }

    fn check(&self, check: Self::Check) -> bool {
        check(self)
    }
}

fn alpha_body(ui: &mut Ui, _cx: &mut TestPage) {
    ui.label("alpha body");
}

fn beta_body(ui: &mut Ui, _cx: &mut TestPage) {
    ui.label("beta body");
}

fn halo4_body(ui: &mut Ui, _cx: &mut TestPage) {
    ui.label("halo 4 body");
}

const ALPHA: TestCard = CardDef {
    id: CardId("alpha"),
    title: "Alpha",
    icon: ButtonIcon::Home,
    games: GameSet::ALL,
    default_open: true,
    needs_level: false,
    header: None,
    body: alpha_body,
    menu: None,
    reset: None,
    shown: None,
};

const BETA: TestCard = CardDef {
    id: CardId("beta"),
    title: "Beta",
    icon: ButtonIcon::View,
    games: GameSet::ALL,
    default_open: true,
    needs_level: false,
    header: None,
    body: beta_body,
    menu: None,
    reset: None,
    shown: None,
};

/// A card only Halo 4's Sapien (and H2AMP's, which is Halo 4's) has.
const HALO4_ONLY: TestCard = CardDef {
    id: CardId("halo4-only"),
    title: "Halo 4 only",
    icon: ButtonIcon::Tag,
    games: GameSet::H4,
    default_open: true,
    needs_level: false,
    header: None,
    body: halo4_body,
    menu: None,
    reset: None,
    shown: None,
};

/// A card that waits for the level.
const WAITS: TestCard = CardDef {
    id: CardId("waits"),
    title: "Waits",
    icon: ButtonIcon::Recent,
    games: GameSet::ALL,
    default_open: true,
    needs_level: true,
    header: None,
    body: beta_body,
    menu: None,
    reset: None,
    shown: None,
};

const REGISTRY_UNDER_TEST: &[TestCard] = &[ALPHA, BETA, HALO4_ONLY];

/// A headless sidebar with page-owned state.
struct Harness {
    ctx: egui::Context,
    time: f64,
    pages: HashMap<String, TestPage>,
}

impl Harness {
    fn new() -> Self {
        Harness { ctx: egui::Context::default(), time: 0.0, pages: HashMap::new() }
    }

    /// One pass of `key`'s sidebar of `registry` for `game` on a page
    /// `width` wide, with `events`.
    fn frame(
        &mut self,
        key: &str,
        game: Option<GameId>,
        registry: &[TestCard],
        width: f32,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, SidebarOutput, SidebarLayout) {
        self.time += 1.0 / 60.0;
        let mut out = SidebarOutput::default();
        let mut layout_out = None;
        let page = self.pages.entry(key.to_owned()).or_default();
        page.game = game;
        let output = crate::app::run_ui_test(
            &self.ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.push_id(key, |ui| {
                        let layout = layout(&page.sidebar, ui.max_rect());
                        out = draw_sidebar(ui, &layout, registry, page);
                        layout_out = Some(layout);
                    });
                });
            },
        );
        (output, out, layout_out.expect("the sidebar drew"))
    }

    /// A left click at `at`: moved, pressed and released over three passes.
    fn click(&mut self, key: &str, game: Option<GameId>, registry: &[TestCard], width: f32, at: egui::Pos2) {
        self.frame(key, game, registry, width, vec![egui::Event::PointerMoved(at)]);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(key, game, registry, width, vec![press(true)]);
        self.frame(key, game, registry, width, vec![press(false)]);
    }

    /// Passes enough for a collapse's animation and an area's first sizing
    /// pass to finish.
    fn settle(&mut self, key: &str, game: Option<GameId>, registry: &[TestCard], width: f32) -> egui::FullOutput {
        for _ in 0..30 {
            self.frame(key, game, registry, width, Vec::new());
        }
        self.frame(key, game, registry, width, Vec::new()).0
    }

    fn state(&self, key: &str) -> &SidebarState {
        &self.pages[key].sidebar
    }

    fn state_mut(&mut self, key: &str) -> &mut SidebarState {
        &mut self.pages.entry(key.to_owned()).or_default().sidebar
    }
}

fn painted(output: &egui::FullOutput, text: &str) -> bool {
    crate::app::painted_texts(output).iter().any(|(painted, _)| painted == text)
}

const WIDE: f32 = 1400.0;
const NARROW: f32 = 800.0;
const H3: Option<GameId> = Some(GameId::Halo3);

#[test]
fn a_card_collapses_and_stays_collapsed_and_another_tab_keeps_its_own() {
    let mut h = Harness::new();
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(painted(&output, "alpha body") && painted(&output, "beta body"), "both open to start");
    // The chevron is left of the title: its 24-point cell, then 8 points.
    let title = crate::app::text_rect(&output, "Alpha").expect("Alpha's title");
    let chevron = egui::pos2(title.left() - 8.0 - 12.0, title.center().y);
    h.click("a", H3, REGISTRY_UNDER_TEST, WIDE, chevron);
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(!painted(&output, "alpha body"), "Alpha collapsed");
    assert!(painted(&output, "beta body"), "Beta untouched");
    assert!(!h.state("a").is_open(&ALPHA));
    // Control: another tab's Alpha is its own, still open.
    let output = h.settle("b", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(painted(&output, "alpha body"), "tab b keeps its own state");
    assert!(h.state("b").is_open(&ALPHA));
    // Back on tab a, across frames: still collapsed.
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(!painted(&output, "alpha body"), "tab a's Alpha stays collapsed");
    assert!(painted(&output, "Alpha"), "its header still shows");
}

#[test]
fn a_card_the_game_lacks_is_absent() {
    let mut h = Harness::new();
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(!painted(&output, "Halo 4 only") && !painted(&output, "halo 4 body"), "absent on Halo 3, not greyed");
    assert!(painted(&output, "Alpha"));
    // Control: Halo 4 and H2AMP have it.
    for game in [GameId::Halo4, GameId::Halo2Amp] {
        let key = format!("{game:?}");
        let output = h.settle(&key, Some(game), REGISTRY_UNDER_TEST, WIDE);
        assert!(painted(&output, "Halo 4 only") && painted(&output, "halo 4 body"), "{game:?} shows it");
    }
    // A tab whose game is unknown shows only the cards every game has.
    let output = h.settle("unknown", None, REGISTRY_UNDER_TEST, WIDE);
    assert!(painted(&output, "Alpha") && !painted(&output, "Halo 4 only"));
}

#[test]
fn a_card_that_needs_the_level_waits_for_it() {
    let mut h = Harness::new();
    let output = h.settle("a", H3, &[ALPHA, WAITS], WIDE);
    assert!(painted(&output, "Loading…"));
    assert!(!painted(&output, "beta body"), "its body waits");
    // Control: the card that does not need the level draws its body.
    assert!(painted(&output, "alpha body"));
}

#[test]
fn a_reveal_during_loading_reaches_the_body_when_ready() {
    fn on_reveal(ui: &mut Ui, page: &mut TestPage) {
        if page.sidebar.drawing.revealed {
            ui.label("revealed");
        }
    }
    let cards: [TestCard; 1] = [CardDef { body: on_reveal, ..WAITS }];
    let mut h = Harness::new();
    h.state_mut("a").reveal = Some(WAITS.id);
    let (output, _, _) = h.frame("a", H3, &cards, WIDE, Vec::new());
    assert!(!painted(&output, "revealed"));
    assert_eq!(h.state("a").reveal, Some(WAITS.id));
    h.pages.get_mut("a").unwrap().ready = true;
    let (output, _, _) = h.frame("a", H3, &cards, WIDE, Vec::new());
    assert!(painted(&output, "revealed"));
    assert_eq!(h.state("a").reveal, None);
}

#[test]
fn a_narrow_page_folds_to_the_rail_unless_the_tab_says_otherwise() {
    let area = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(NARROW, 600.0));
    let wide = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDE, 600.0));
    let mut state = SidebarState::default();
    let narrow = layout(&state, area);
    assert!(narrow.rail);
    assert_eq!(narrow.side.width(), RAIL_WIDTH);
    assert_eq!(narrow.main.right(), narrow.handle.left());
    assert_eq!(narrow.main.width(), NARROW - RAIL_WIDTH - LIMITS.gap, "the view takes the rest");
    // Control: a wide page has the sidebar at its width.
    let split = layout(&state, wide);
    assert!(!split.rail);
    assert_eq!(split.side.width(), DEFAULT_WIDTH);
    // The tab's choice overrides the width, both ways.
    state.rail = Some(false);
    assert!(!layout(&state, area).rail);
    state.rail = Some(true);
    assert!(layout(&state, wide).rail);
}

#[test]
fn on_the_rail_a_card_opens_in_a_flyout_that_a_click_outside_closes_unless_pinned() {
    let mut h = Harness::new();
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, NARROW);
    assert!(!painted(&output, "Alpha") && !painted(&output, "alpha body"), "the rail shows icons, not cards");
    h.state_mut("a").reveal = Some(ALPHA.id);
    h.frame("a", H3, REGISTRY_UNDER_TEST, NARROW, Vec::new());
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, NARROW);
    assert!(painted(&output, "alpha body"), "revealed in the flyout");
    assert!(!painted(&output, "beta body"), "one card at a time");
    let (_, out, layout) = h.frame("a", H3, REGISTRY_UNDER_TEST, NARROW, Vec::new());
    let flyout = out.flyout.expect("a flyout");
    assert!(flyout.right() <= layout.side.left() + 0.5, "beside the rail, over the view");
    // A press on the view outside it closes it.
    let outside = egui::pos2(layout.main.left() + 20.0, layout.main.center().y);
    assert!(!flyout.contains(outside));
    h.click("a", H3, REGISTRY_UNDER_TEST, NARROW, outside);
    assert_eq!(h.state("a").flyout, None, "closed by the click outside");
    // Control: pinned, the same click keeps it open.
    h.state_mut("a").reveal = Some(ALPHA.id);
    h.settle("a", H3, REGISTRY_UNDER_TEST, NARROW);
    h.state_mut("a").flyout_pinned = true;
    h.click("a", H3, REGISTRY_UNDER_TEST, NARROW, outside);
    assert_eq!(h.state("a").flyout, Some(ALPHA.id), "a pinned flyout stays");
    // Esc closes even a pinned one.
    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame("a", H3, REGISTRY_UNDER_TEST, NARROW, vec![esc]);
    assert_eq!(h.state("a").flyout, None);
}

#[test]
fn a_revealed_card_is_shown_and_opened() {
    let mut h = Harness::new();
    {
        let state = h.state_mut("a");
        state.set_hidden(BETA.id, true);
        state.set_open(&ALPHA, false);
    }
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(!painted(&output, "Beta") && !painted(&output, "alpha body"));
    h.state_mut("a").reveal = Some(BETA.id);
    h.state_mut("a").reveal = Some(ALPHA.id);
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    // The last reveal wins: Alpha is opened, Beta stays hidden.
    assert!(painted(&output, "alpha body"));
    assert!(!painted(&output, "Beta"));
    h.state_mut("a").reveal = Some(BETA.id);
    let output = h.settle("a", H3, REGISTRY_UNDER_TEST, WIDE);
    assert!(painted(&output, "beta body"), "a hidden card comes back when revealed");
}

#[test]
fn cards_move_and_hide_among_the_shown_and_reset_restores_sapiens_order() {
    let registry = &[ALPHA, BETA, HALO4_ONLY, WAITS];
    let ids = |cards: Vec<&TestCard>| cards.iter().map(|card| card.id.0).collect::<Vec<_>>();
    let mut state = SidebarState::default();
    assert_eq!(ids(state.shown(registry, H3)), ["alpha", "beta", "waits"], "Halo 4's card is not among Halo 3's");
    state.move_card(registry, H3, BETA.id, 1);
    assert_eq!(ids(state.shown(registry, H3)), ["alpha", "waits", "beta"]);
    state.move_card(registry, H3, ALPHA.id, -1);
    assert_eq!(ids(state.shown(registry, H3)), ["alpha", "waits", "beta"], "the first card cannot go up");
    state.set_hidden(CardId("waits"), true);
    assert_eq!(ids(state.shown(registry, H3)), ["alpha", "beta"]);
    assert_eq!(ids(state.arranged(registry, H3)), ["alpha", "waits", "beta"], "hidden, but kept in the View menu");
    // A move skips the hidden card.
    state.move_card(registry, H3, BETA.id, -1);
    assert_eq!(ids(state.shown(registry, H3)), ["beta", "alpha"]);
    // Halo 4's card keeps its registry place after the moved ones.
    assert_eq!(ids(state.shown(registry, Some(GameId::Halo4))), ["beta", "alpha", "halo4-only"]);
    state = SidebarState::default();
    assert_eq!(ids(state.shown(registry, H3)), ["alpha", "beta", "waits"]);
}

#[test]
fn open_state_stores_only_what_differs_from_the_card_default() {
    let mut state = SidebarState::default();
    assert!(state.is_open(&ALPHA));
    state.set_open(&ALPHA, false);
    assert_eq!(state.open.get(&ALPHA.id), Some(&false));
    state.set_open(&ALPHA, true);
    assert!(state.open.is_empty(), "back to the default leaves nothing stored");
    assert_eq!(state, SidebarState::default());
}

#[test]
fn game_sets_hold_the_plans_columns() {
    let mcc = [
        GameId::HaloCe,
        GameId::Halo2,
        GameId::Halo2Amp,
        GameId::Halo3,
        GameId::Halo3Odst,
        GameId::HaloReach,
        GameId::Halo4,
    ];
    assert!(mcc.iter().all(|&game| GameSet::ALL.contains(game)));
    assert!(!GameSet::ALL.contains(GameId::CampaignEvolved) && !GameSet::ALL.contains(GameId::Halo5));
    assert!(GameSet::H4.contains(GameId::Halo4) && GameSet::H4.contains(GameId::Halo2Amp));
    assert!(!GameSet::H4.contains(GameId::Halo3) && !GameSet::H4.contains(GameId::HaloReach));
    assert!(!GameSet::H2_ON.contains(GameId::HaloCe) && GameSet::H2_ON.contains(GameId::Halo2));
    assert!(!GameSet::H3_ON.contains(GameId::Halo2) && GameSet::H3_ON.contains(GameId::Halo3Odst));
    assert!(GameSet::ALL.admits(None) && !GameSet::H4.admits(None));
    assert!(!GameSet::NONE.admits(Some(GameId::Halo3)));
    assert_eq!(GameSet::NONE.with(GameId::Halo3), GameSet::from_games(&[GameId::Halo3]));
}

#[test]
fn the_registry_has_one_card_per_id_level_first_and_log_last() {
    let ids: Vec<&str> = REGISTRY.iter().map(|card| card.id.0).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    assert_eq!(ids.first(), Some(&CardId::LEVEL.0));
    assert_eq!(ids.last(), Some(&CardId::LOG.0));
    for id in [CardId::LEVEL, CardId::LAYERS, CardId::HIERARCHY, CardId::PROPERTIES, CardId::CAMERA, CardId::LOG] {
        assert!(ids.contains(&id.0), "{id:?} is registered");
    }
}
