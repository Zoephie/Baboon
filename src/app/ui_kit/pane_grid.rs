//! A preview page's panes: the picture in the middle, and a column of up to
//! [`MAX_PANES`] stacked panes at either side, each a set of tabs. A tab
//! drags to another place in its strip, to another pane, above or below a
//! pane to split it, or to an edge of the picture with no column, which
//! makes one. A pane or a column left with no tabs goes, and the picture
//! takes its room.
//!
//! Every pane has a tab strip, one tab or several: a tab is always dragged
//! by its icon, and the column always has its fold button.
//!
//! The page says which tabs it has ([`GridTab`]) and draws what is in them;
//! where they are is the user's ([`GridState`]).

use eframe::egui;
use eframe::egui::{Rect, Ui};

use super::button_icons::{ButtonIcon, menu_config};
use super::dock::{
    RailEdge, RailIcon, RailState, RailTab, SidebarLimits, SidebarSplit, TAB_RAIL_WIDTH, draw_pane_rail, draw_sidebar_resize_handle,
    paint_rail_icon, pane_rail_tab_rect, pane_rail_tabs_height, split_left_sidebar, split_sidebar,
};
use super::pane_layouts::{Arrangement, SavedColumn, SavedPane, SideShape};
use super::style::{foundation_group_edge, foundation_section_bar};

/// How many panes a column stacks.
pub(in crate::app) const MAX_PANES: usize = 3;
/// How far into the picture, from an edge with no column, or into a pane
/// from its top or bottom, a dragged tab is dropped to make a pane there.
pub(in crate::app) const NEW_PANE_ZONE: f32 = 96.0;
/// The shortest a stacked pane is dragged to, while the column has room.
const MIN_PANE_HEIGHT: f32 = 120.0;
/// The room between a tabbed pane's border and what is in it.
const PANE_PADDING: f32 = 8.0;

/// Which of the page's two columns a pane is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Side {
    Left = 0,
    Right = 1,
}

const SIDES: [Side; 2] = [Side::Left, Side::Right];

/// One of the page's tabs.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct GridTab {
    pub(in crate::app) id: &'static str,
    pub(in crate::app) title: &'static str,
    pub(in crate::app) icon: RailIcon,
    /// The column it starts in.
    pub(in crate::app) home: Side,
    /// It has something to show: one that doesn't keeps its place.
    pub(in crate::app) shown: bool,
    /// Its column is drawn at least this wide while the tab is the one
    /// picked in its pane. The width the user gave the column is kept.
    pub(in crate::app) least_width: f32,
}

/// How one column behaves.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct ColumnSpec {
    pub(in crate::app) limits: SidebarLimits,
    /// Folded to its strips on a page narrower than this, unless the user
    /// says otherwise.
    pub(in crate::app) fold_below: f32,
}

/// Each column's behaviour, `[left, right]`.
pub(in crate::app) type GridSpec = [ColumnSpec; 2];

/// Where a saved layout has a tab: its column (0 the left), the tabs of its
/// pane in their order, and those of the panes below it. The tabs around it
/// place it, not the pane's number: the page may lack other panes too.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SavedPlace {
    pub(in crate::app) tab: String,
    pub(in crate::app) column: usize,
    pub(in crate::app) share: f32,
    pane: Vec<String>,
    below: Vec<String>,
}

/// Where a tab goes in a column ([`SavedPlace::among`]).
pub(in crate::app) enum PaneSpot {
    /// Into a pane there is, before its `index`th tab.
    In { pane: usize, index: usize },
    /// In a pane of its own, before the `pane`th.
    New { pane: usize },
}

impl SavedPlace {
    /// Every tab `saved` names, with its place.
    pub(in crate::app) fn all_of(saved: &Arrangement) -> impl Iterator<Item = SavedPlace> + '_ {
        saved.columns.iter().enumerate().flat_map(|(column, held)| {
            held.panes.iter().enumerate().flat_map(move |(at, pane)| {
                pane.tabs.iter().map(move |tab| SavedPlace {
                    tab: tab.clone(),
                    column,
                    share: pane.share,
                    pane: pane.tabs.clone(),
                    below: held.panes[at + 1..].iter().flat_map(|pane| pane.tabs.iter().cloned()).collect(),
                })
            })
        })
    }

    /// The tab's spot among its column's `panes`: the pane holding a tab it
    /// shared one with, in the saved order, or one of its own above the
    /// first pane that was below it.
    pub(in crate::app) fn among<P, T: AsRef<str>>(&self, panes: &[P], tabs: impl Fn(&P) -> &Vec<T>) -> PaneSpot {
        let any_of = |pane: &P, names: &[String]| tabs(pane).iter().any(|tab| names.iter().any(|name| name == tab.as_ref()));
        if let Some(pane) = panes.iter().position(|pane| any_of(pane, &self.pane)) {
            let after = self.pane.iter().skip_while(|name| **name != self.tab).skip(1);
            let held = tabs(&panes[pane]);
            let index = after.filter_map(|name| held.iter().position(|tab| tab.as_ref() == name)).next().unwrap_or(held.len());
            return PaneSpot::In { pane, index };
        }
        PaneSpot::New { pane: panes.iter().position(|pane| any_of(pane, &self.below)).unwrap_or(panes.len()) }
    }
}

/// Tabs that share a pane.
#[derive(Clone, Debug, PartialEq)]
struct Pane {
    /// Every tab put here, those not shown now included.
    tabs: Vec<&'static str>,
    /// The tab picked, while it shows; else the first.
    current: Option<&'static str>,
    /// Its height against the column's other panes.
    share: f32,
}

impl Pane {
    /// The one of `shown`, its tabs that show, that is on top.
    fn on_top(&self, shown: &[GridTab]) -> GridTab {
        *shown.iter().find(|tab| Some(tab.id) == self.current).unwrap_or(&shown[0])
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Column {
    width: f32,
    /// Folded to its strips: `None` by the page's width
    /// ([`ColumnSpec::fold_below`]).
    folded: Option<bool>,
    panes: Vec<Pane>,
    /// How far open it is while it slides open or closed (0 folded, 1
    /// open); `None` once it has settled.
    sliding: Option<f32>,
    /// Whether it was last drawn folded: a fold asked for since starts it
    /// sliding in the same frame's layout, rather than one frame later from
    /// the far end, which drew it snapped shut (or open) for a frame and
    /// then sprung back to slide.
    drawn_folded: Option<bool>,
    /// Folded, the tab a strip click slid out over the picture.
    flyout: Option<&'static str>,
    /// The tab the slid-out panel last showed, drawn while it slides away.
    flyout_shown: Option<&'static str>,
    /// Opened from a slid-out tab: the next frame opens it at once.
    snap_open: bool,
}

/// Where the user put the page's tabs.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct GridState {
    columns: [Column; 2],
    /// The sides as last drawn, for the Layout menu's icon: folded as
    /// asked (a narrow page folds a side by itself), and only the panes
    /// with tabs that show.
    drawn: [SideShape; 2],
}

/// Where a dragged tab goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum TabDrop {
    /// Into a pane, before its `index`th tab shown.
    Into { side: Side, pane: usize, index: usize },
    /// A pane of its own above or `below` this one.
    Split { side: Side, pane: usize, below: bool },
    /// A column of its own, at an edge with none.
    Column(Side),
}

/// One pane as laid out.
#[derive(Clone, Debug)]
pub(in crate::app) struct PaneLayout {
    /// Its place in the column, panes with nothing shown included.
    pub(in crate::app) pane: usize,
    pub(in crate::app) rect: Rect,
    /// Its strip has the button that folds the column: the top pane's.
    fold_button: bool,
    /// The edge its strip runs down: the one toward the picture.
    edge: RailEdge,
    /// The tabs shown, in order.
    pub(in crate::app) tabs: Vec<GridTab>,
}

impl PaneLayout {
    /// Where its strip's `index`th tab is.
    pub(in crate::app) fn tab_rect(&self, index: usize) -> Rect {
        pane_rail_tab_rect(self.rect, index, self.fold_button, self.edge)
    }

    /// Across its strip.
    fn strip(&self) -> egui::Rangef {
        match self.edge {
            RailEdge::Left => egui::Rangef::new(self.rect.left(), self.rect.left() + TAB_RAIL_WIDTH),
            RailEdge::Right => egui::Rangef::new(self.rect.right() - TAB_RAIL_WIDTH, self.rect.right()),
        }
    }
}

/// The edge of a `side` column's panes that their strips run down: the
/// one toward the picture.
fn rail_edge(side: Side) -> RailEdge {
    match side {
        Side::Left => RailEdge::Right,
        Side::Right => RailEdge::Left,
    }
}

#[derive(Clone, Debug)]
pub(in crate::app) struct ColumnLayout {
    pub(in crate::app) rect: Rect,
    /// The gap beside the picture, which drags the column's width.
    pub(in crate::app) handle: Rect,
    pub(in crate::app) folded: bool,
    pub(in crate::app) panes: Vec<PaneLayout>,
    /// Sliding open or closed: its width when open, which its tabs are
    /// drawn at, cut to the room it has.
    sliding: Option<f32>,
    /// Its width when open: a slid-out tab's, while it is folded.
    open: f32,
}

/// Where the picture and the panes go.
#[derive(Clone, Debug)]
pub(in crate::app) struct GridLayout {
    pub(in crate::app) page_width: f32,
    pub(in crate::app) main: Rect,
    /// `[left, right]`, each while it has a tab to show.
    columns: [Option<ColumnLayout>; 2],
}

impl GridLayout {
    pub(in crate::app) fn column(&self, side: Side) -> Option<&ColumnLayout> {
        self.columns[side as usize].as_ref()
    }

    /// The picture's edge where a tab makes `side`'s column.
    fn edge_zone(&self, side: Side) -> Rect {
        let mut zone = self.main;
        match side {
            Side::Left => zone.max.x = zone.max.x.min(zone.min.x + NEW_PANE_ZONE),
            Side::Right => zone.min.x = zone.min.x.max(zone.max.x - NEW_PANE_ZONE),
        }
        zone
    }
}

impl GridState {
    /// Every tab at home, the columns `widths` (`[left, right]`) wide.
    pub(in crate::app) fn new(widths: [f32; 2]) -> Self {
        Self {
            columns: widths.map(|width| Column { width, folded: None, panes: Vec::new(), sliding: None, drawn_folded: None, flyout: None, flyout_shown: None, snap_open: false }),
            drawn: [SideShape::None; 2],
        }
    }

    /// Whether `side` is asked to fold on a page `page_width` wide.
    pub(in crate::app) fn folded(&self, spec: &GridSpec, side: Side, page_width: f32) -> bool {
        self.columns[side as usize].folded.unwrap_or(page_width < spec[side as usize].fold_below)
    }

    /// How wide the user left `side`'s column, its strip included.
    pub(in crate::app) fn width(&self, side: Side) -> f32 {
        self.columns[side as usize].width
    }

    pub(in crate::app) fn set_width(&mut self, side: Side, width: f32) {
        self.columns[side as usize].width = width;
    }

    pub(in crate::app) fn set_folded(&mut self, side: Side, folded: bool) {
        self.columns[side as usize].folded = Some(folded);
    }

    /// Its sides as the Layout menu's icon draws them: as last drawn.
    pub(in crate::app) fn side_shapes(&self) -> [SideShape; 2] {
        self.drawn
    }

    /// Where `tab` is: its column, its pane and its place there.
    pub(in crate::app) fn place(&self, tab: &str) -> Option<(Side, usize, usize)> {
        SIDES.into_iter().find_map(|side| {
            let panes = self.columns[side as usize].panes.iter().enumerate();
            panes.into_iter().find_map(|(pane, held)| Some((side, pane, held.tabs.iter().position(|id| *id == tab)?)))
        })
    }

    /// Puts `tab`, which no pane holds yet, where `place` had it: where a
    /// saved layout put a tab that arrived after the layout was applied.
    pub(in crate::app) fn put(&mut self, tab: &'static str, place: &SavedPlace) {
        if self.place(tab).is_some() {
            return;
        }
        let Some(column) = self.columns.get_mut(place.column) else { return };
        match place.among(&column.panes, |pane| &pane.tabs) {
            PaneSpot::In { pane, index } => column.panes[pane].tabs.insert(index, tab),
            PaneSpot::New { pane } => column.panes.insert(pane, Pane { tabs: vec![tab], current: Some(tab), share: place.share }),
        }
    }

    /// Gives each of `tabs` with no place yet one in its home column, before
    /// those that follow it in `tabs`.
    fn settle(&mut self, tabs: &[GridTab]) {
        for (at, tab) in tabs.iter().enumerate() {
            if self.place(tab.id).is_some() {
                continue;
            }
            let panes = &mut self.columns[tab.home as usize].panes;
            if panes.is_empty() {
                panes.push(Pane { tabs: Vec::new(), current: None, share: 1.0 });
            }
            let held = &mut panes[0].tabs;
            let before = held.iter().position(|id| tabs[at + 1..].iter().any(|later| later.id == *id)).unwrap_or(held.len());
            held.insert(before, tab.id);
        }
    }

    /// Shows `tab` in its pane, its column unfolded.
    pub(in crate::app) fn show(&mut self, tabs: &[GridTab], tab: &'static str, spec: &GridSpec, page_width: f32) {
        self.settle(tabs);
        let Some((side, pane, _)) = self.place(tab) else { return };
        self.columns[side as usize].panes[pane].current = Some(tab);
        if self.folded(spec, side, page_width) {
            self.set_folded(side, false);
        }
    }

    /// Moves `tab` to where it was dropped, and shows it there.
    pub(in crate::app) fn move_tab(&mut self, tabs: &[GridTab], tab: &'static str, to: TabDrop) {
        self.settle(tabs);
        let Some((from_side, from_pane, from_index)) = self.place(tab) else { return };
        let side = match to {
            TabDrop::Into { side, pane, index } => {
                let Some(target) = self.columns[side as usize].panes.get(pane) else { return };
                let mut shown = target.tabs.iter().copied().filter(|id| tabs.iter().any(|known| known.id == *id && known.shown));
                let before = shown.nth(index);
                if before != Some(tab) {
                    self.take(from_side, from_pane, from_index);
                    let held = &mut self.columns[side as usize].panes[pane].tabs;
                    let at = before.and_then(|before| held.iter().position(|id| *id == before)).unwrap_or(held.len());
                    held.insert(at, tab);
                }
                self.columns[side as usize].panes[pane].current = Some(tab);
                side
            }
            TabDrop::Split { side, pane, below } => {
                let Some(target) = self.columns[side as usize].panes.get(pane) else { return };
                if target.tabs == [tab] {
                    return;
                }
                let share = target.share * 0.5;
                self.take(from_side, from_pane, from_index);
                let panes = &mut self.columns[side as usize].panes;
                panes[pane].share = share;
                panes.insert(pane + usize::from(below), Pane { tabs: vec![tab], current: Some(tab), share });
                side
            }
            TabDrop::Column(side) => {
                self.take(from_side, from_pane, from_index);
                self.columns[side as usize].panes.push(Pane { tabs: vec![tab], current: Some(tab), share: 1.0 });
                side
            }
        };
        for column in &mut self.columns {
            column.panes.retain(|pane| !pane.tabs.is_empty());
        }
        if self.columns[side as usize].folded == Some(true) {
            self.set_folded(side, false);
        }
    }

    /// As a layout keeps it, with `hidden` cards.
    pub(in crate::app) fn save(&self, hidden: Vec<String>) -> Arrangement {
        Arrangement {
            columns: self.columns.each_ref().map(|column| SavedColumn {
                width: column.width,
                folded: column.folded,
                panes: column
                    .panes
                    .iter()
                    .map(|pane| SavedPane {
                        tabs: pane.tabs.iter().map(|tab| (*tab).to_owned()).collect(),
                        current: pane.current.map(str::to_owned),
                        share: pane.share,
                    })
                    .collect(),
            }),
            hidden,
        }
    }

    /// `saved`, among `tabs` (every tab the page can have): a tab it names
    /// that the page lacks is left out, and one it doesn't name finds its
    /// home when the page is laid out.
    pub(in crate::app) fn restore(saved: &Arrangement, tabs: &[GridTab]) -> Self {
        let known = |id: &str| tabs.iter().find(|tab| tab.id == id).map(|tab| tab.id);
        Self {
            columns: saved.columns.each_ref().map(|column| Column {
                width: column.width,
                folded: column.folded,
                panes: column
                    .panes
                    .iter()
                    .map(|pane| Pane {
                        tabs: pane.tabs.iter().filter_map(|id| known(id)).collect(),
                        current: pane.current.as_deref().and_then(known),
                        share: pane.share,
                    })
                    .filter(|pane| !pane.tabs.is_empty())
                    .collect(),
                sliding: None,
                drawn_folded: None,
                flyout: None,
                flyout_shown: None,
                snap_open: false,
            }),
            drawn: [SideShape::None; 2],
        }
    }

    /// Whether the panes are as `saved` has them, its hidden cards aside. A
    /// tab `saved` doesn't name (one the page gained since, such as a
    /// biped's Weapons once its HUD is read) doesn't count, nor does a pane
    /// holding only such tabs. Which tab a pane shows doesn't count either:
    /// picking one is using the layout, not changing it.
    pub(in crate::app) fn matches(&self, saved: &Arrangement) -> bool {
        let named = |id: &str| saved.columns.iter().flat_map(|column| &column.panes).any(|pane| pane.tabs.iter().any(|tab| tab == id));
        // Nor does a tab `saved` names that the page lacks (another game's,
        // in a level layout), nor a pane of only such tabs.
        let held = |id: &str| self.columns.iter().flat_map(|column| &column.panes).any(|pane| pane.tabs.contains(&id));
        self.columns.iter().zip(&saved.columns).all(|(column, saved)| {
            let mut panes = column.panes.iter().filter(|pane| pane.tabs.iter().any(|tab| named(tab)));
            column.width == saved.width
                && column.folded == saved.folded
                && saved.panes.iter().filter(|saved| saved.tabs.iter().any(|tab| held(tab))).all(|saved| {
                    panes.next().is_some_and(|pane| {
                        pane.share == saved.share
                            && pane.tabs.iter().copied().filter(|tab| named(tab)).eq(saved.tabs.iter().map(String::as_str).filter(|tab| held(tab)))
                    })
                })
                && panes.next().is_none()
        })
    }

    fn take(&mut self, side: Side, pane: usize, index: usize) {
        self.columns[side as usize].panes[pane].tabs.remove(index);
    }

    /// Splits `area` between the picture and the panes `tabs` are in.
    pub(in crate::app) fn layout(&mut self, spec: &GridSpec, area: Rect, tabs: &[GridTab]) -> GridLayout {
        self.settle(tabs);
        let page_width = area.width();
        let mut main = area;
        let mut columns = [None, None];
        for side in SIDES {
            let asked = self.folded(spec, side, page_width);
            let (column, behaviour) = (&self.columns[side as usize], &spec[side as usize]);
            // Asked to fold or open since it was drawn: it slides from where
            // it was, this frame.
            let sliding = column.sliding.or(match column.drawn_folded {
                Some(was) if was != asked => Some(if was { 0.0 } else { 1.0 }),
                _ => None,
            });
            let mut panes: Vec<PaneLayout> = column
                .panes
                .iter()
                .enumerate()
                .map(|(pane, held)| PaneLayout {
                    pane,
                    rect: Rect::NOTHING,
                    fold_button: false,
                    edge: rail_edge(side),
                    tabs: held.tabs.iter().filter_map(|id| tabs.iter().find(|tab| tab.id == *id && tab.shown).copied()).collect(),
                })
                .filter(|pane| !pane.tabs.is_empty())
                .collect();
            if panes.is_empty() {
                continue;
            }
            panes[0].fold_button = true;
            let least = panes.iter().map(|pane| column.panes[pane.pane].on_top(&pane.tabs).least_width);
            let open = least.fold(column.width, f32::max);
            // Sliding, it is drawn open, as wide as it has got to.
            let folded = sliding.is_none() && asked;
            let (width, limits) = match sliding {
                Some(openness) => {
                    // On whole pixels as it slides, as egui lays out.
                    let width = egui::emath::GuiRounding::round_ui(TAB_RAIL_WIDTH + (open - TAB_RAIL_WIDTH) * openness);
                    (width, SidebarLimits { min: TAB_RAIL_WIDTH, ..behaviour.limits })
                }
                None if folded => (TAB_RAIL_WIDTH, SidebarLimits { min: TAB_RAIL_WIDTH, max: TAB_RAIL_WIDTH, ..behaviour.limits }),
                None => (open, behaviour.limits),
            };
            let split = match side {
                Side::Left => split_left_sidebar(main, width, limits),
                Side::Right => split_sidebar(main, width, limits),
            };
            let gap = behaviour.limits.gap;
            let room = (split.sidebar.height() - gap * (panes.len() - 1) as f32).max(0.0);
            let sizes: Vec<(f32, f32)> = panes
                .iter()
                .map(|pane| (column.panes[pane.pane].share, pane_rail_tabs_height(pane.tabs.len(), pane.fold_button).max(MIN_PANE_HEIGHT)))
                .collect();
            let mut top = split.sidebar.top();
            for (pane, height) in panes.iter_mut().zip(pane_heights(room, &sizes)) {
                pane.rect = Rect::from_min_size(egui::pos2(split.sidebar.left(), top), egui::vec2(split.sidebar.width(), height));
                top += height + gap;
            }
            main = split.main;
            let sliding = sliding.map(|_| open);
            columns[side as usize] = Some(ColumnLayout { rect: split.sidebar, handle: split.handle, folded, panes, sliding, open });
        }
        GridLayout { page_width, main, columns }
    }

    /// Where `tab` let go at `at` goes; `None` leaves it where it is.
    pub(in crate::app) fn drop_target(&self, layout: &GridLayout, tab: &str, at: egui::Pos2) -> Option<TabDrop> {
        for side in SIDES {
            let Some(pane) = layout.column(side).and_then(|column| column.panes.iter().find(|pane| pane.rect.contains(at))) else {
                continue;
            };
            let into = |index| Some(TabDrop::Into { side, pane: pane.pane, index });
            // On the strip: before the first tab whose middle is below.
            if pane.strip().contains(at.x) {
                return into((0..pane.tabs.len()).find(|&i| pane.tab_rect(i).center().y > at.y).unwrap_or(pane.tabs.len()));
            }
            let held = &self.columns[side as usize].panes;
            let alone = |pane: &Pane| matches!(pane.tabs.as_slice(), [only] if *only == tab);
            // A tab alone in this column leaves its own pane's place.
            let room = held.len() < MAX_PANES || held.iter().any(alone);
            if room && !alone(&held[pane.pane]) {
                let zone = (pane.rect.height() * 0.25).min(NEW_PANE_ZONE);
                let below = at.y > pane.rect.bottom() - zone;
                if below || at.y < pane.rect.top() + zone {
                    return Some(TabDrop::Split { side, pane: pane.pane, below });
                }
            }
            return into(pane.tabs.len());
        }
        SIDES.into_iter().find(|&side| layout.column(side).is_none() && layout.edge_zone(side).contains(at)).map(TabDrop::Column)
    }

    /// Draws `layout`'s panes. `contents` draws a tab filling its `Ui`, and
    /// `menu` a tab's right-click menu. What the user moves, picks, folds
    /// and resizes is kept in `self`. `salt` tells one page's panes from
    /// another's.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn draw(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        spec: &GridSpec,
        layout: &GridLayout,
        tabs: &[GridTab],
        contents: &mut dyn FnMut(&mut Ui, &GridTab),
        menu: &mut dyn FnMut(&mut Ui, &'static str),
    ) {
        // Where each tab's drag starts: its button in the strip.
        let mut handles: Vec<(GridTab, Rect)> = Vec::new();
        for side in SIDES {
            let Some(column) = layout.column(side) else {
                self.drawn[side as usize] = SideShape::None;
                continue;
            };
            // The fold button slides the column open or closed.
            let asked = self.folded(spec, side, layout.page_width);
            self.drawn[side as usize] = SideShape::of(column.panes.len(), asked);
            let id = ui.scope_id().with(("pane_grid_openness", salt, side as usize));
            // Opened from its slid-out tab, already showing full width: it
            // opens at once, with no slide.
            let snap = std::mem::take(&mut self.columns[side as usize].snap_open);
            let openness = if snap { ui.ctx().animate_bool_with_time(id, !asked, 0.0) } else { ui.ctx().animate_bool_responsive(id, !asked) };
            let slid_out = self.columns[side as usize].flyout;
            self.columns[side as usize].sliding = (openness > 0.0 && openness < 1.0).then_some(openness);
            self.columns[side as usize].drawn_folded = Some(asked);
            if column.sliding.is_some() {
                // Once more, to draw where it settles.
                ui.ctx().request_repaint();
            }
            if !column.folded && column.sliding.is_none() {
                let split = SidebarSplit { main: layout.main, handle: column.handle, sidebar: column.rect };
                let width = &mut self.columns[side as usize].width;
                let id = ["pane_grid_resize_left", "pane_grid_resize_right"][side as usize];
                draw_sidebar_resize_handle(ui, &split, layout.page_width, width, spec[side as usize].limits, id);
                // Dragged to under half its least width, it folds.
                let limits = spec[side as usize].limits;
                if ui.ctx().is_being_dragged(ui.scope_id().with(id))
                    && let Some(at) = ui.ctx().pointer_interact_pos()
                {
                    let wanted = match side {
                        Side::Left => at.x - column.rect.left(),
                        Side::Right => column.rect.right() - at.x,
                    };
                    if wanted < TAB_RAIL_WIDTH + (limits.min - TAB_RAIL_WIDTH) * 0.5 {
                        self.set_folded(side, true);
                        ui.ctx().stop_dragging();
                    }
                }
            }
            for pane in &column.panes {
                let held = &mut self.columns[side as usize].panes[pane.pane];
                let was = held.on_top(&pane.tabs).id;
                let mut current = was;
                let shown_out = self.columns[side as usize].flyout.filter(|out| pane.tabs.iter().any(|tab| tab.id == *out));
                let mut flyout = shown_out;
                let held = &mut self.columns[side as usize].panes[pane.pane];
                let rail: Vec<_> = pane.tabs.iter().map(|tab| RailTab { tab: tab.id, icon: tab.icon, name: tab.title }).collect();
                let mut folded = column.folded;
                let id = format!("pane_grid_rail_{salt}_{}_{}", side as usize, pane.pane);
                let fold_icon = pane.fold_button.then_some(match side {
                    Side::Left => ButtonIcon::NavigationPane,
                    Side::Right => ButtonIcon::NavigationPaneRight,
                });
                let state = RailState { current: &mut current, folded: &mut folded, flyout: &mut flyout };
                let content = draw_pane_rail(ui, pane.rect, &id, &rail, state, fold_icon, pane.edge);
                if current != was {
                    held.current = Some(current);
                }
                if flyout != shown_out {
                    self.columns[side as usize].flyout = flyout;
                }
                // A click turns it the other way from where it is going.
                if folded != column.folded {
                    self.set_folded(side, !asked);
                    // Opened while a tab was slid out: that tab is the one
                    // shown, opening at once, as it already showed full width.
                    if let Some(out) = slid_out.filter(|_| asked) {
                        let held = &mut self.columns[side as usize];
                        if let Some(pane) = held.panes.iter_mut().find(|pane| pane.tabs.contains(&out)) {
                            pane.current = Some(out);
                        }
                        held.drawn_folded = Some(false);
                        held.snap_open = true;
                    }
                }
                handles.extend(pane.tabs.iter().enumerate().map(|(i, tab)| (*tab, pane.tab_rect(i))));
                let (Some(content), Some(tab)) = (content, pane.tabs.iter().find(|tab| tab.id == current)) else { continue };
                // Sliding, its tab is drawn as wide as when open, and cut.
                let full = column.sliding.map_or(content.shrink(PANE_PADDING), |open| at_open_width(content, open, pane.edge));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("pane_grid_pane", salt, side as usize, pane.pane))
                        .max_rect(full)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(child.clip_rect().intersect(content));
                contents(&mut child, tab);
            }
            // Over the panes, whose scroll areas reach into the gaps.
            if !column.folded && column.sliding.is_none() {
                self.draw_dividers(ui, side, column);
            }
            self.draw_flyout(ui, salt, side, column, tabs, contents);
        }
        let (dropped, clicked) = self.drag_tabs(ui, salt, layout, &handles, menu);
        if let Some((tab, to)) = dropped {
            self.move_tab(tabs, tab, to);
        }
        // A tab clicked: picked in its pane, and while its column is
        // folded, slid out over the picture (or put away).
        if let Some(tab) = clicked
            && let Some((side, pane, _)) = self.place(tab)
        {
            let column = &mut self.columns[side as usize];
            if layout.column(side).is_some_and(|laid| laid.folded) {
                column.flyout = (column.flyout != Some(tab)).then_some(tab);
            }
            column.panes[pane].current = Some(tab);
        }
    }

    /// A folded column's slid-out tab: over the picture beside the strips,
    /// which stay on the window's edge, as wide as the column when open,
    /// sliding out and back as the column itself does. A press outside it
    /// and the strips, Esc, or its tab again puts it away.
    fn draw_flyout(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        side: Side,
        column: &ColumnLayout,
        tabs: &[GridTab],
        contents: &mut dyn FnMut(&mut Ui, &GridTab),
    ) {
        let held = &mut self.columns[side as usize];
        if !column.folded {
            held.flyout = None;
        }
        if held.flyout.is_some() {
            held.flyout_shown = held.flyout;
        }
        let id = ui.scope_id().with(("pane_grid_flyout", salt, side as usize));
        let openness = ui.ctx().animate_bool_responsive(id, held.flyout.is_some());
        let tab = held.flyout_shown.and_then(|out| tabs.iter().find(|tab| tab.id == out && tab.shown));
        let Some(tab) = tab.filter(|_| openness > 0.0 && column.folded) else {
            held.flyout_shown = held.flyout;
            return;
        };
        use egui::emath::GuiRounding as _;
        // On whole pixels as it slides, as egui lays out.
        let width = (column.open - TAB_RAIL_WIDTH).max(1.0).round_ui();
        let reach = (width * openness).round_ui();
        let (top, bottom) = (column.rect.top(), column.rect.bottom());
        // Beside the strips, its edge sliding away from them.
        let (full, shown) = match side {
            Side::Left => {
                let left = (column.rect.right() + FLYOUT_GAP).round_ui();
                let full = Rect::from_min_max(egui::pos2(left, top), egui::pos2(left + width, bottom)).round_ui();
                (full, full.with_max_x(left + reach))
            }
            Side::Right => {
                let right = (column.rect.left() - FLYOUT_GAP).round_ui();
                let full = Rect::from_min_max(egui::pos2(right - width, top), egui::pos2(right, bottom)).round_ui();
                (full, full.with_min_x(right - reach))
            }
        };
        let visuals = ui.visuals().clone();
        let radius = crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS;
        let area = egui::Area::new(id.with("area"))
            .order(egui::Order::Foreground)
            .fixed_pos(full.min)
            .movable(false)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                ui.set_clip_rect(shown.expand(visuals.popup_shadow.spread.into()).expand(16.0));
                // Its shadow falls on the picture, not on the strip beside it.
                let room = ui.clip_rect();
                let room = match side {
                    Side::Left => room.with_min_x(column.rect.right()),
                    Side::Right => room.with_max_x(column.rect.left()),
                };
                ui.painter().with_clip_rect(room).add(visuals.popup_shadow.as_shape(shown, radius));
                ui.painter().rect(shown, radius, visuals.panel_fill, egui::Stroke::new(1.0, foundation_group_edge()), egui::StrokeKind::Inside);
                // Clicks on it stay on it, off the picture under it.
                ui.interact(shown, id.with("body"), egui::Sense::click());
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("pane_grid_flyout_pane", salt, side as usize))
                        .max_rect(full.shrink(PANE_PADDING))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(shown.shrink(1.0));
                contents(&mut child, tab);
                ui.expand_to_include_rect(full);
            });
        if openness < 1.0 {
            ui.ctx().request_repaint();
        }
        let held = &mut self.columns[side as usize];
        if held.flyout.is_none() {
            return;
        }
        let escape = ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let press = ui.input(|input| if input.pointer.any_pressed() { input.pointer.interact_pos() } else { None });
        // A popup it opened is on a layer of its own: a press there keeps it.
        let outside = press.is_some_and(|at| {
            !shown.contains(at)
                && !column.rect.contains(at)
                && ui.ctx().layer_id_at(at).is_none_or(|layer| layer.id == area.response.layer_id.id || matches!(layer.order, egui::Order::Background | egui::Order::Middle))
        });
        if escape || outside {
            held.flyout = None;
        }
    }

    /// The gaps between a column's panes: dragging one gives its room to
    /// the pane at either side, and a double-click evens the column.
    fn draw_dividers(&mut self, ui: &mut Ui, side: Side, column: &ColumnLayout) {
        for (i, pair) in column.panes.windows(2).enumerate() {
            let (upper, lower) = (&pair[0], &pair[1]);
            let gap = Rect::from_min_max(upper.rect.left_bottom(), lower.rect.right_top());
            let response = ui.interact(gap, ui.scope_id().with(("pane_grid_divider", side as usize, i)), egui::Sense::click_and_drag());
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                let stroke = egui::Stroke::new(2.0, foundation_group_edge());
                ui.painter().hline(gap.left() + 4.0..=gap.right() - 4.0, gap.center().y, stroke);
            }
            let held = &mut self.columns[side as usize].panes;
            if response.double_clicked() {
                held.iter_mut().for_each(|pane| pane.share = 1.0);
            } else if response.dragged() && response.drag_delta().y != 0.0 {
                let both = upper.rect.height() + lower.rect.height();
                let least = MIN_PANE_HEIGHT.min(both * 0.5);
                let height = (upper.rect.height() + response.drag_delta().y).clamp(least, both - least);
                for pane in &column.panes {
                    held[pane.pane].share = pane.rect.height();
                }
                held[upper.pane].share = height;
                held[lower.pane].share = both - height;
            }
        }
    }

    /// Lets each tab's `handles` drag it: while one drags, where it would
    /// go shows, and a drop there is returned, or the tab clicked.
    fn drag_tabs(
        &self,
        ui: &mut Ui,
        salt: &str,
        layout: &GridLayout,
        handles: &[(GridTab, Rect)],
        menu: &mut dyn FnMut(&mut Ui, &'static str),
    ) -> (Option<(&'static str, TabDrop)>, Option<&'static str>) {
        let memory = egui::Id::unique(("pane_grid_dragging", salt));
        let mut dropped = None;
        let mut clicked_tab = None;
        let before = ui.data(|data| data.get_temp::<&'static str>(memory));
        let mut dragging = before;
        for (tab, rect) in handles {
            // Drag only, by the primary button: a click drops the tab where
            // it is, which picks it. Being on top, the handle hides the
            // tab's own button from clicks, so it opens the tab's
            // right-click menu too.
            let response = ui.interact(*rect, ui.scope_id().with(("pane_grid_drag", salt, tab.id)), egui::Sense::drag());
            if response.drag_started_by(egui::PointerButton::Primary) {
                dragging = Some(tab.id);
            }
            let right_clicked = response.hovered() && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Secondary));
            egui::Popup::menu(&response)
                .open_memory(right_clicked.then_some(egui::SetOpenCommand::Bool(true)))
                .at_pointer_fixed()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .style(menu_config().style)
                .show(|ui| menu(ui, tab.id));
            if response.drag_stopped() && dragging == Some(tab.id) {
                // A press let go where it began is the tab's click, not a
                // drop: dropped on its own place, it opened a folded column
                // the click slides it out of.
                let clicked = ui.input(|input| input.pointer.could_any_button_be_click());
                if clicked {
                    clicked_tab = Some(tab.id);
                } else if let Some(at) = response.interact_pointer_pos().or_else(|| ui.ctx().pointer_latest_pos()) {
                    dropped = self.drop_target(layout, tab.id, at).map(|to| (tab.id, to));
                }
                dragging = None;
            }
        }
        if dragging.is_some() && !ui.input(|input| input.pointer.any_down()) {
            dragging = None;
        }
        if dragging != before {
            ui.data_mut(|data| match dragging {
                Some(tab) => {
                    data.insert_temp(memory, tab);
                }
                None => data.remove::<&'static str>(memory),
            });
        }
        // Shown once the press has moved off: a click on a tab only picks it.
        let moved = !ui.input(|input| input.pointer.could_any_button_be_click());
        if let (Some(tab), Some(at), true) = (dragging, ui.ctx().pointer_latest_pos(), moved) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let icon = handles.iter().find(|(held, _)| held.id == tab).map(|(held, _)| held.icon);
            paint_drop(ui, salt, layout, self.drop_target(layout, tab, at), icon, at);
            ui.ctx().request_repaint();
        }
        (dropped, clicked_tab)
    }
}

/// The space between a folded column's strips and the tab it slides out.
const FLYOUT_GAP: f32 = 4.0;

/// A pane's `content` as wide as when its column is `open`, from its strip
/// out, inside its padding: drawn so while it slides, and cut to `content`.
fn at_open_width(content: Rect, open: f32, edge: RailEdge) -> Rect {
    let inner = content.shrink(PANE_PADDING);
    let width = open - TAB_RAIL_WIDTH - 2.0 * PANE_PADDING;
    match edge {
        RailEdge::Left => Rect::from_min_size(inner.min, egui::vec2(width, inner.height())),
        RailEdge::Right => Rect::from_min_max(egui::pos2(inner.right() - width, inner.top()), inner.max),
    }
}

/// `room` shared between panes by their `(share, least)`: none below its
/// least while the rest can spare it.
fn pane_heights(room: f32, sizes: &[(f32, f32)]) -> Vec<f32> {
    let least: f32 = sizes.iter().map(|(_, least)| least).sum();
    if least >= room {
        return sizes.iter().map(|(_, pane)| room * pane / least.max(1.0)).collect();
    }
    let mut held: Vec<Option<f32>> = vec![None; sizes.len()];
    loop {
        // What the panes held at their least leave the others.
        let left = room - held.iter().flatten().sum::<f32>();
        let shares: f32 = sizes.iter().zip(&held).filter(|(_, held)| held.is_none()).map(|((share, _), _)| share).sum();
        let of = |share: f32| left * share / shares.max(f32::MIN_POSITIVE);
        match sizes.iter().zip(&held).position(|((share, least), held)| held.is_none() && of(*share) < *least) {
            Some(i) => held[i] = Some(sizes[i].1),
            None => return sizes.iter().zip(&held).map(|((share, _), held)| held.unwrap_or_else(|| of(*share))).collect(),
        }
    }
}

/// Where a dragged tab would go, over everything, and its icon under the
/// pointer.
fn paint_drop(ui: &mut Ui, salt: &str, layout: &GridLayout, target: Option<TabDrop>, icon: Option<RailIcon>, at: egui::Pos2) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with(("pane_grid_drop", salt))));
    let accent = ui.visuals().selection.stroke.color;
    let wash = ui.visuals().selection.bg_fill.gamma_multiply(0.35);
    let outline = |rect: Rect, width: f32| {
        painter.rect_stroke(rect.shrink(1.0), 5.0, egui::Stroke::new(width, accent), egui::StrokeKind::Inside);
    };
    let new_pane = |rect: Rect| {
        painter.rect_filled(rect, 5.0, wash);
        outline(rect, 2.0);
    };
    let pane_at = |side, pane| layout.column(side).and_then(|column| column.panes.iter().find(|laid| laid.pane == pane));
    match target {
        Some(TabDrop::Into { side, pane, index }) => {
            if let Some(pane) = pane_at(side, pane) {
                outline(pane.rect, 2.0);
                let slot = pane.tab_rect(index);
                painter.hline(slot.left()..=slot.right() - 2.0, slot.top() - 2.0, egui::Stroke::new(2.0, accent));
            }
        }
        Some(TabDrop::Split { side, pane, below }) => {
            if let Some(pane) = pane_at(side, pane) {
                let mut half = pane.rect;
                if below {
                    half.min.y = pane.rect.center().y;
                } else {
                    half.max.y = pane.rect.center().y;
                }
                new_pane(half);
            }
        }
        Some(TabDrop::Column(side)) => new_pane(layout.edge_zone(side)),
        // Dropping leaves it where it was: the picture's bare edges show
        // where a new column can go.
        None => {
            for side in SIDES.into_iter().filter(|&side| layout.column(side).is_none()) {
                outline(layout.edge_zone(side), 1.0);
            }
        }
    }
    if let Some(icon) = icon {
        let ghost = Rect::from_center_size(at + egui::vec2(14.0, 14.0), egui::vec2(28.0, 28.0));
        painter.rect_filled(ghost, 5.0, foundation_section_bar());
        painter.rect_stroke(ghost, 5.0, egui::Stroke::new(1.0, accent), egui::StrokeKind::Inside);
        let glyph = Rect::from_center_size(ghost.center(), egui::Vec2::splat(16.0));
        let child = ui.new_child(egui::UiBuilder::new().layer_id(painter.layer_id()).max_rect(glyph));
        paint_rail_icon(&child, icon, glyph);
    }
}

#[cfg(test)]
impl GridState {
    /// Each column's panes, `[left, right]`, as their tabs' ids.
    pub(in crate::app) fn ids(&self) -> [Vec<Vec<&'static str>>; 2] {
        SIDES.map(|side| self.columns[side as usize].panes.iter().map(|pane| pane.tabs.clone()).collect())
    }

    /// The tab picked in the pane `tab` is in.
    pub(in crate::app) fn picked_beside(&self, tab: &str) -> Option<&'static str> {
        let (side, pane, _) = self.place(tab)?;
        self.columns[side as usize].panes[pane].current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: SidebarLimits = SidebarLimits { min: 200.0, max: 640.0, min_main: 320.0, gap: 8.0 };
    const SPEC: GridSpec = [
        ColumnSpec { limits: LIMITS, fold_below: 0.0 },
        ColumnSpec { limits: LIMITS, fold_below: 900.0 },
    ];

    const fn tab(id: &'static str, home: Side) -> GridTab {
        GridTab { id, title: id, icon: RailIcon::Button(ButtonIcon::Home), home, shown: true, least_width: 0.0 }
    }

    const TABS: [GridTab; 4] = [tab("tree", Side::Left), tab("a", Side::Right), tab("b", Side::Right), tab("c", Side::Right)];

    fn state() -> GridState {
        GridState::new([280.0, 320.0])
    }

    fn area() -> Rect {
        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 800.0))
    }

    fn rects(layout: &GridLayout, side: Side) -> Vec<Rect> {
        layout.column(side).map_or_else(Vec::new, |column| column.panes.iter().map(|pane| pane.rect).collect())
    }

    const fn split(pane: usize, below: bool) -> TabDrop {
        TabDrop::Split { side: Side::Right, pane, below }
    }

    #[test]
    fn a_tab_dropped_low_on_a_pane_splits_it_and_one_dropped_in_its_middle_joins_it() {
        let mut state = state();
        let layout = state.layout(&SPEC, area(), &TABS);
        let right = rects(&layout, Side::Right)[0];
        let middle = right.center();
        let low = egui::pos2(middle.x, right.bottom() - 20.0);
        assert_eq!(state.drop_target(&layout, "a", middle), Some(TabDrop::Into { side: Side::Right, pane: 0, index: 3 }));
        assert_eq!(state.drop_target(&layout, "a", low), Some(split(0, true)));
        state.move_tab(&TABS, "a", split(0, true));
        assert_eq!(state.ids(), [vec![vec!["tree"]], vec![vec!["b", "c"], vec!["a"]]]);
        let layout = state.layout(&SPEC, area(), &TABS);
        let halves = rects(&layout, Side::Right);
        assert_eq!(halves[0].height(), halves[1].height(), "the pane split in half");
        assert_eq!(halves[0].bottom() + LIMITS.gap, halves[1].top());
        assert_eq!(halves[1].bottom(), area().bottom());
        // And back: its pane goes, and the rest fills the column.
        state.move_tab(&TABS, "a", TabDrop::Into { side: Side::Right, pane: 0, index: 0 });
        assert_eq!(state.ids()[1], [["a", "b", "c"]]);
        let whole = state.layout(&SPEC, area(), &TABS);
        assert_eq!(rects(&whole, Side::Right), [right]);
    }

    #[test]
    fn a_column_takes_three_panes_and_no_more() {
        let mut state = state();
        state.layout(&SPEC, area(), &TABS);
        state.move_tab(&TABS, "a", split(0, true));
        state.move_tab(&TABS, "b", split(0, true));
        assert_eq!(state.ids()[1], [["c"], ["b"], ["a"]]);
        let layout = state.layout(&SPEC, area(), &TABS);
        let top = rects(&layout, Side::Right)[0];
        let above = egui::pos2(top.center().x, top.top() + 5.0);
        assert_eq!(state.drop_target(&layout, "tree", above), Some(TabDrop::Into { side: Side::Right, pane: 0, index: 1 }), "full: it joins");
        // One of the three moves to another place in the stack.
        assert_eq!(state.drop_target(&layout, "a", above), Some(split(0, false)));
        state.move_tab(&TABS, "a", split(0, false));
        assert_eq!(state.ids()[1], [["a"], ["c"], ["b"]]);
        // Dropped on its own pane, a lone tab stays.
        let layout = state.layout(&SPEC, area(), &TABS);
        let own = state.drop_target(&layout, "a", above).expect("its own pane");
        let before = state.ids();
        state.move_tab(&TABS, "a", own);
        assert_eq!(state.ids(), before);
    }

    #[test]
    fn a_tab_with_nothing_to_show_keeps_its_place() {
        let mut state = state();
        state.layout(&SPEC, area(), &TABS);
        let mut tabs = TABS;
        tabs[1].shown = false;
        let layout = state.layout(&SPEC, area(), &tabs);
        let shown: Vec<_> = layout.column(Side::Right).expect("the column").panes[0].tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(shown, ["b", "c"]);
        // "c" moves before "b", the first shown: "a" is still where it was.
        state.move_tab(&tabs, "c", TabDrop::Into { side: Side::Right, pane: 0, index: 0 });
        assert_eq!(state.ids()[1], [["a", "c", "b"]]);
        // A pane whose only tab is not shown takes no room.
        state.move_tab(&TABS, "a", split(0, false));
        assert_eq!(rects(&state.layout(&SPEC, area(), &TABS), Side::Right).len(), 2);
        assert_eq!(rects(&state.layout(&SPEC, area(), &tabs), Side::Right).len(), 1);
        // A tab the page gains takes its place among the others.
        let mut late = self::state();
        late.layout(&SPEC, area(), &[TABS[0], TABS[1], TABS[3]]);
        late.layout(&SPEC, area(), &TABS);
        assert_eq!(late.ids()[1], [["a", "b", "c"]]);
    }

    /// Folded and opened again, a column slides the whole way each time:
    /// every frame's width between the last's and where it is headed, never
    /// snapped to the far end for a frame and then sprung back.
    #[test]
    fn a_column_slides_shut_and_open_without_springing_back() {
        let ctx = egui::Context::default();
        let mut state = state();
        let mut widths = Vec::new();
        for frame in 0..80 {
            if frame == 5 {
                state.set_folded(Side::Right, true);
            }
            if frame == 45 {
                state.set_folded(Side::Right, false);
            }
            let input = egui::RawInput {
                screen_rect: Some(area()),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                let layout = state.layout(&SPEC, area(), &TABS);
                widths.push(layout.column(Side::Right).expect("the column").rect.width());
                state.draw(ui, "slide", &SPEC, &layout, &TABS, &mut |_, _| {}, &mut |_, _| {});
            });
        }
        let (open, shut) = (widths[0], TAB_RAIL_WIDTH);
        assert!(open > shut + 100.0, "{widths:?}");
        let closing = &widths[5..45];
        assert!(closing.windows(2).all(|pair| pair[1] <= pair[0]), "closing never widens: {closing:?}");
        assert!(closing[0] > shut + 1.0, "the first frame of closing is not already shut: {closing:?}");
        assert_eq!(*closing.last().unwrap(), shut);
        let opening = &widths[45..];
        assert!(opening.windows(2).all(|pair| pair[1] >= pair[0]), "opening never narrows: {opening:?}");
        assert!(opening[0] < open - 1.0, "the first frame of opening is not already open: {opening:?}");
        assert_eq!(*opening.last().unwrap(), open);
    }

    /// A press on a tab that hasn't moved is a click: nothing shows it being
    /// dragged (the grabbing hand, the tab under the pointer, where it would
    /// go). Moved off, it drags.
    #[test]
    fn a_click_on_a_tab_shows_no_drag() {
        let ctx = egui::Context::default();
        let mut state = state();
        let mut frame = 0;
        let mut run = |state: &mut GridState, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(area()), time: Some(frame as f64 / 60.0), events, ..Default::default() };
            frame += 1;
            let mut layout = None;
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                let laid = state.layout(&SPEC, area(), &TABS);
                state.draw(ui, "click", &SPEC, &laid, &TABS, &mut |_, _| {}, &mut |_, _| {});
                layout = Some(laid);
            });
            (layout.expect("laid out"), output.platform_output.cursor_icon)
        };
        let (layout, _) = run(&mut state, Vec::new());
        let at = layout.column(Side::Right).expect("the column").panes[0].tab_rect(1).center();
        let button = |at, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        run(&mut state, vec![egui::Event::PointerMoved(at)]);
        let (_, pressed) = run(&mut state, vec![button(at, true)]);
        let (_, held) = run(&mut state, Vec::new());
        assert_ne!(pressed, egui::CursorIcon::Grabbing, "pressed, not yet dragging");
        assert_ne!(held, egui::CursorIcon::Grabbing, "held still, not dragging");
        run(&mut state, vec![button(at, false)]);
        assert_eq!(state.picked_beside("a"), Some("b"), "the click picked it");
        // Pressed and moved off, it drags.
        run(&mut state, vec![button(at, true)]);
        let away = at - egui::vec2(200.0, 0.0);
        let (_, dragging) = run(&mut state, vec![egui::Event::PointerMoved(away)]);
        assert_eq!(dragging, egui::CursorIcon::Grabbing, "moved off, it drags");
        run(&mut state, vec![button(away, false)]);
    }

    /// A frame of the grid: its events in, its layout and the tabs drawn
    /// (with their rects) out.
    /// The Layout menu's icon shows the sides as drawn: a side a narrow page
    /// folds by itself is folded, and a pane of tabs that don't show isn't
    /// counted.
    #[test]
    fn the_icon_shows_the_sides_as_drawn() {
        let ctx = egui::Context::default();
        let mut state = state();
        let draw = |state: &mut GridState, width: f32, tabs: &[GridTab]| {
            let area = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0));
            let input = egui::RawInput { screen_rect: Some(area), ..Default::default() };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                let laid = state.layout(&SPEC, area, tabs);
                state.draw(ui, "icon", &SPEC, &laid, tabs, &mut |_, _| {}, &mut |_, _| {});
            });
            state.side_shapes()
        };
        let open = |split| SideShape::Open { split };
        assert_eq!(draw(&mut state, 1400.0, &TABS), [open(false), open(false)]);
        // Two panes on the right, the second holding only "c".
        state.move_tab(&TABS, "c", split(0, true));
        assert_eq!(draw(&mut state, 1400.0, &TABS), [open(false), open(true)]);
        assert_eq!(draw(&mut state, 800.0, &TABS)[1], SideShape::Folded { split: true }, "folded by the narrow page");
        let mut hidden = TABS;
        hidden[3].shown = false;
        assert_eq!(draw(&mut state, 1400.0, &hidden)[1], open(false), "c's pane isn't shown");
    }

    type Frames<'a> = dyn FnMut(&mut GridState, Vec<egui::Event>) -> (GridLayout, Vec<(&'static str, Rect)>) + 'a;

    /// Folded, a tab clicked on its strip slides out over the picture,
    /// leaving the picture where it is; a press outside it, or Esc, puts it
    /// away, and a second click on its tab does too.
    #[test]
    fn a_folded_tab_clicked_slides_out_over_the_picture() {
        let ctx = egui::Context::default();
        let mut state = state();
        state.set_folded(Side::Right, true);
        let mut frame = 0;
        let mut run = |state: &mut GridState, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(area()), time: Some(frame as f64 / 60.0), events, ..Default::default() };
            frame += 1;
            let mut drawn = Vec::new();
            let mut layout = None;
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                let laid = state.layout(&SPEC, area(), &TABS);
                // The right column's tabs only: the tree's column stays open.
                let mut record = |ui: &mut Ui, tab: &GridTab| if tab.home == Side::Right { drawn.push((tab.id, ui.max_rect())) };
                state.draw(ui, "flyout", &SPEC, &laid, &TABS, &mut record, &mut |_, _| {});
                layout = Some(laid);
            });
            (layout.expect("laid out"), drawn)
        };
        // Over it a frame first, then pressed and let go.
        let click = |state: &mut GridState, run: &mut Frames<'_>, at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            run(state, vec![egui::Event::PointerMoved(at)]);
            run(state, vec![button(true)]);
            run(state, vec![button(false)]);
        };
        let settle = |state: &mut GridState, run: &mut Frames<'_>| {
            (0..30).map(|_| run(state, Vec::new())).last().expect("frames")
        };
        let (layout, drawn) = settle(&mut state, &mut run);
        assert!(drawn.is_empty(), "nothing shows while folded: {drawn:?}");
        let main = layout.main;
        let strip = layout.column(Side::Right).expect("the column").panes[0].clone();
        let b = strip.tab_rect(1).center();
        click(&mut state, &mut run, b);
        let (layout, drawn) = settle(&mut state, &mut run);
        assert_eq!(layout.main, main, "the picture stays where it is");
        let (tab, rect) = *drawn.last().expect("the tab slid out");
        assert_eq!(tab, "b");
        assert!(rect.right() < strip.rect.left() && rect.left() < main.right(), "over the picture, beside the strip: {rect:?}");
        // A press on the picture puts it away.
        click(&mut state, &mut run, main.center() - egui::vec2(200.0, 0.0));
        assert!(settle(&mut state, &mut run).1.is_empty(), "a press outside puts it away");
        // Out again, Esc puts it away.
        click(&mut state, &mut run, b);
        settle(&mut state, &mut run);
        run(&mut state, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(settle(&mut state, &mut run).1.is_empty(), "Esc puts it away");
        // And a second click on its tab.
        click(&mut state, &mut run, b);
        assert!(!settle(&mut state, &mut run).1.is_empty());
        click(&mut state, &mut run, b);
        assert!(settle(&mut state, &mut run).1.is_empty(), "its tab again puts it away");
        assert!(state.folded(&SPEC, Side::Right, area().width()), "still folded throughout");
        // Slid out, the fold button opens the side at once, showing that
        // tab: no slide, as the panel already shows at full width.
        click(&mut state, &mut run, b);
        settle(&mut state, &mut run);
        click(&mut state, &mut run, strip.rect.min + egui::vec2(TAB_RAIL_WIDTH * 0.5, 20.0));
        let (layout, drawn) = run(&mut state, Vec::new());
        assert!(!state.folded(&SPEC, Side::Right, area().width()), "opened");
        let column = layout.column(Side::Right).expect("the column");
        assert!(column.sliding.is_none() && !column.folded, "open at once, not sliding");
        assert_eq!(drawn.last().map(|(tab, _)| *tab), Some("b"), "showing the tab that was out");
    }

    #[test]
    fn a_stacked_column_folds_to_a_strip_for_each_pane_with_one_fold_button() {
        let mut state = state();
        state.layout(&SPEC, area(), &TABS);
        state.move_tab(&TABS, "a", split(0, true));
        state.set_folded(Side::Right, true);
        let layout = state.layout(&SPEC, area(), &TABS);
        let column = layout.column(Side::Right).expect("the column");
        assert!(column.folded && column.rect.width() == TAB_RAIL_WIDTH);
        assert_eq!(column.panes.iter().map(|pane| pane.fold_button).collect::<Vec<_>>(), [true, false]);
        // A column of one tab folds too.
        state.set_folded(Side::Left, true);
        assert!(state.layout(&SPEC, area(), &TABS).column(Side::Left).expect("the tree").folded);
    }

    #[test]
    fn a_column_widens_for_the_tab_picked_in_it_and_keeps_its_own_width() {
        let mut state = state();
        let mut tabs = TABS;
        tabs[2].least_width = 500.0;
        let width = |state: &mut GridState, side| state.layout(&SPEC, area(), &tabs).column(side).expect("the column").rect.width();
        assert_eq!(width(&mut state, Side::Right), 320.0, "another tab is picked");
        state.show(&tabs, "b", &SPEC, 1400.0);
        assert_eq!(width(&mut state, Side::Right), 500.0);
        assert_eq!(state.width(Side::Right), 320.0, "the user's own is kept");
        // Moved, it widens the column it is in.
        state.move_tab(&tabs, "b", TabDrop::Into { side: Side::Left, pane: 0, index: 0 });
        assert_eq!((width(&mut state, Side::Left), width(&mut state, Side::Right)), (500.0, 320.0));
    }

    #[test]
    fn a_saved_layout_comes_back_as_it_was() {
        let mut state = state();
        state.layout(&SPEC, area(), &TABS);
        state.move_tab(&TABS, "a", TabDrop::Column(Side::Left));
        state.move_tab(&TABS, "b", split(0, true));
        state.set_folded(Side::Right, true);
        state.set_width(Side::Left, 333.0);
        let saved = state.save(Vec::new());
        assert!(state.matches(&saved));
        let back = GridState::restore(&saved, &TABS);
        assert_eq!(back, state);
        // A tab the page no longer has is left out, and the rest stand.
        let fewer = GridState::restore(&saved, &TABS[..3]);
        assert_eq!(fewer.ids()[1], [vec!["b"]]);
        // A tab the layout didn't name doesn't count.
        let mut without_c = saved.clone();
        for column in &mut without_c.columns {
            for pane in &mut column.panes {
                pane.tabs.retain(|tab| tab != "c");
            }
            column.panes.retain(|pane| !pane.tabs.is_empty());
        }
        assert!(state.matches(&without_c), "{without_c:?}");
        // Moved after, it no longer matches.
        state.move_tab(&TABS, "c", TabDrop::Column(Side::Left));
        assert!(!state.matches(&saved));
    }

    #[test]
    fn panes_share_the_height_and_keep_their_least() {
        assert_eq!(pane_heights(600.0, &[(1.0, 120.0), (2.0, 120.0)]), [200.0, 400.0]);
        assert_eq!(pane_heights(600.0, &[(1.0, 120.0), (99.0, 120.0)]), [120.0, 480.0]);
        assert_eq!(pane_heights(600.0, &[(1.0, 120.0), (1.0, 120.0), (98.0, 120.0)]), [120.0, 120.0, 360.0]);
        // Too short for every least: shared out by it.
        assert_eq!(pane_heights(150.0, &[(1.0, 200.0), (9.0, 100.0)]), [100.0, 50.0]);
    }
}
