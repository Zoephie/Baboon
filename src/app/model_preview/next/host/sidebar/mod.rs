//! The preview pages' sidebar: a column of collapsible cards beside the
//! view, in the Model Setup sidebar's card style
//! (`editor::fields::draw_foundation_box_opened`), and the level page's
//! cards, one per Sapien window.
//!
//! - **A card** is a [`CardDef`] constant in its own file, listed in
//!   [`REGISTRY`] in Sapien's card order. A card the tab's game lacks
//!   ([`CardDef::games`]) or this tag has nothing for ([`CardDef::shown`]) is
//!   absent, not greyed.
//! - **One sidebar for both pages.** [`draw_sidebar`] knows a page only as a
//!   [`SidebarCx`]: [`CardCx`] for a level, the object page's own context for
//!   an object.
//! - **What a level card draws from** is a [`CardCx`]: the document, the tab
//!   ([`LevelTab`]: level, camera, selection, overlays), the page's clock and
//!   settings, and the field-edit context. What a card keeps between frames
//!   is a field of [`CardStates`].
//! - **Tabs and panes.** Cards that go together share a tab
//!   ([`SidebarSpec::groups`]), stacked in it; the rest have a tab each. The
//!   panes are the shared grid's (`ui_kit::pane_grid`): a column at either
//!   side of the view, each of up to three stacked panes of tabs, between
//!   which the tabs drag. A level's Hierarchy starts in the left column.
//! - **The layout is the tab's** ([`SidebarState`]): which cards the Windows
//!   menu hides, where the tabs are, which of them show, the panes' sizes,
//!   which columns are folded to their tab strips, and the saved layout
//!   shown (`ui_kit::pane_layouts`).
//! - **Narrow screens.** Below [`AUTO_RAIL_BELOW`] points of page the
//!   sidebar folds to its tab strip by default; a tab picked there slides
//!   out over the view. Nothing needs a wheel or a middle button: every
//!   list scrolls by its bar as well.

pub mod ai;
pub mod ai_objectives;
pub mod camera;
pub mod cinematics;
pub mod clusters;
pub mod comments;
pub mod hierarchy;
pub mod layers;
pub mod level;
pub mod lighting;
pub mod log;
pub mod measure;
pub mod netgame;
pub mod palettes;
pub mod properties;
pub mod sound;
pub mod tool_options;
pub mod volumes;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_debug_commands::MARKER_HALF;
use blam_render::render::render_visibility::VisibleLevel;
use blam_render::render::render_world::WorldRef;
use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::objects::object_definitions::ObjectDefinition;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectRef, row};
use blam_sim::scenario::scenario_zone_state::LoadedLevel;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::TagKit;
use blam_tags::{TagFile, TagKey};
use blam_tags::game::{GameId, GameSet};
use blam_tags_definitions::runtime::TagReference;
use eframe::egui;
use eframe::egui::{Rect, Ui};

use self::ai::AiCardState;
use self::ai_objectives::{AreaPicking, LayerObjective, ObjectiveFacts, ObjectiveInfo, ObjectivesWindow};
pub use self::camera::{camera_for, camera_points};
use self::clusters::PaletteRows;
use self::level::LevelCardState;
pub use self::log::LogLevel;
use self::properties::PropertiesCardState;
use self::sound::SoundCardState;
use super::clock::PreviewClock;
use super::level_tab::LevelTab;
use super::panel::PanelTag;
pub use super::toolbar::{ToolMode, ToolbarMenu};
use super::view::ViewHost;
use crate::app::editor::FieldEditContext;
use crate::app::editor::fields::{BoxPart, draw_foundation_box_opened, draw_foundation_card};
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::camera::Focus;
use crate::app::model_preview::next::editor::facts::SelectionFacts;
use crate::app::model_preview::next::editor::lists::{LevelList, ListRow, list_rows};
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::editor::subject_box;
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::next::overlay::element_list as element_rows;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::next::overlay as ov;
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, icon_menu_button};
use crate::app::ui_kit::dock::{RailIcon, SidebarLimits};
use crate::app::ui_kit::pane_grid::{ColumnSpec, GridSpec, GridState, GridTab};
pub(in crate::app) use crate::app::ui_kit::pane_grid::{GridLayout, Side};
use crate::app::ui_kit::pane_layouts::{Arrangement, LayoutChange, LayoutKind, LayoutPage, LayoutPick, SavedPane, draw_layout_menu};
use crate::app::ui_kit::style::{subtle_dark, text_dark};
use crate::core::document::ContentStamp;

/// The sidebar's width when the tab first shows.
pub const DEFAULT_WIDTH: f32 = 320.0;
/// How wide the sidebar is dragged, and what it leaves the view.
pub const LIMITS: SidebarLimits = SidebarLimits { min: 260.0, max: 640.0, min_main: 320.0, gap: 8.0 };
/// The left pane's card: Hierarchy, as layers sit beside a canvas.
pub const LEFT_CARD: CardId = CardId::HIERARCHY;
/// The left pane's width when the tab first shows.
pub const LEFT_DEFAULT_WIDTH: f32 = 314.0;
/// How wide the left pane is dragged, and what it leaves the view and the
/// sidebar.
pub const LEFT_LIMITS: SidebarLimits = SidebarLimits { min: 234.0, max: 514.0, min_main: 640.0, gap: 8.0 };
/// A tab of the sidebar: cards that go together, stacked in it. A card in
/// no group has a tab of its own.
pub struct TabGroup {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: RailIcon,
    pub cards: &'static [CardId],
}

/// The level's tabs, by theme. A tab sits where its first card is in the
/// cards' order.
pub const TAB_GROUPS: &[TabGroup] = &[
    TabGroup { id: "view", title: "View", icon: RailIcon::Button(ButtonIcon::View), cards: &[CardId::LEVEL, CardId::LAYERS, ov::CARD_CLUSTERS] },
    TabGroup {
        id: "tools",
        title: "Tools",
        icon: RailIcon::Button(ButtonIcon::Tools),
        cards: &[CardId::CAMERA, tool_options::CARD_TOOL_OPTIONS, ov::CARD_MEASURE],
    },
    TabGroup {
        id: "markers",
        title: "Markers",
        icon: RailIcon::Button(ButtonIcon::Markers),
        cards: &[ov::CARD_NETGAME, ov::CARD_VOLUMES, ov::CARD_CINEMATICS, ov::CARD_COMMENTS],
    },
    TabGroup { id: "environment", title: "Environment", icon: RailIcon::Button(ButtonIcon::Map), cards: &[ov::CARD_LIGHTING, ov::CARD_SOUND] },
    TabGroup { id: "ai", title: "AI", icon: RailIcon::Button(ButtonIcon::Ai), cards: &[ov::CARD_AI, ov::CARD_AI_OBJECTIVES] },
];

/// One of the sidebar's tabs, for a tab's cards: its group's, or a lone
/// card's own.
pub struct SidebarTab<'r, F = CardFn, M = CardMenuFn, C = CardCheck> {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: RailIcon,
    pub cards: Vec<&'r CardDef<F, M, C>>,
}

/// Below this page width the sidebar folds to its tabs unless the tab says
/// otherwise: a 13-inch laptop's pane beside the browser.
pub const AUTO_RAIL_BELOW: f32 = 900.0;
/// The room right of stacked cards, for their scroll bar.
const CARD_GUTTER: i8 = 8;
/// The level's two columns: the left folds only by its own button, the
/// right by the page's width too.
const GRID: GridSpec = [
    ColumnSpec { limits: LEFT_LIMITS, fold_below: 0.0 },
    ColumnSpec { limits: LIMITS, fold_below: AUTO_RAIL_BELOW },
];

/// A card's stable key: the layout keeps cards by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardId(pub &'static str);

impl CardId {
    pub const LEVEL: CardId = CardId("level");
    pub const LAYERS: CardId = CardId("layers");
    pub const HIERARCHY: CardId = CardId("hierarchy");
    pub const PROPERTIES: CardId = CardId("properties");
    pub const CAMERA: CardId = CardId("camera");
    pub const LOG: CardId = CardId("log");
}

/// A level card's header controls or body.
pub type CardFn = for<'a, 'e> fn(&mut Ui, &mut CardCx<'a, 'e>);
/// A level card's items in one of the toolbar's menus.
pub type CardMenuFn = for<'a, 'e> fn(&mut Ui, ToolbarMenu, &mut CardCx<'a, 'e>);
/// A question a level card asks of its page.
pub type CardCheck = for<'a, 'e> fn(&CardCx<'a, 'e>) -> bool;

/// One card of a sidebar; without parameters, one of the level's.
#[derive(Clone, Copy)]
pub struct CardDef<F = CardFn, M = CardMenuFn, C = CardCheck> {
    pub id: CardId,
    pub title: &'static str,
    /// Its icon on the sidebar's tab strip.
    pub icon: ButtonIcon,
    pub games: GameSet,
    /// Its header and body wait for the level to load.
    pub needs_level: bool,
    /// Small controls at the right of its header.
    pub header: Option<F>,
    pub body: F,
    /// Items it adds to the toolbar's menus.
    pub menu: Option<M>,
    /// The Reset button of the header: offered while `changed`, runs `reset`.
    pub reset: Option<CardReset<F, C>>,
    /// Beyond `games`: whether this tag has anything for the card.
    pub shown: Option<C>,
}

/// A card's Reset button.
#[derive(Clone, Copy)]
pub struct CardReset<F = CardFn, C = CardCheck> {
    pub changed: C,
    pub reset: F,
}

/// Every card of a level, in Sapien's card order.
pub const REGISTRY: &[CardDef] = &[
    level::CARD,
    layers::CARD,
    hierarchy::CARD,
    properties::CARD,
    camera::CARD,
    tool_options::CARD,
    palettes::CARD,
    netgame::CARD,
    volumes::CARD,
    cinematics::CARD,
    ai::CARD,
    ai_objectives::CARD,
    clusters::CARD,
    lighting::CARD,
    sound::CARD,
    comments::CARD,
    measure::CARD,
    log::CARD,
];

/// What [`draw_sidebar`] needs of a page's context.
pub trait SidebarCx {
    type Body: Copy + 'static;
    type Menu: Copy + 'static;
    type Check: Copy + 'static;
    fn sidebar(&mut self) -> &mut SidebarState;
    /// The page's tag key: what the sidebar's own ids hang on.
    fn key(&self) -> &str;
    /// False while a level loads: cards with `needs_level` say so in place of
    /// their body.
    fn ready(&self) -> bool;
    /// What such a card says then.
    fn waiting(&self) -> &'static str {
        "Loading…"
    }
    fn draw(&mut self, ui: &mut Ui, body: Self::Body);
    fn menu(&mut self, ui: &mut Ui, at: ToolbarMenu, menu: Self::Menu);
    fn check(&self, check: Self::Check) -> bool;
}

/// A card of `X`'s page.
type CardOf<X> = CardDef<<X as SidebarCx>::Body, <X as SidebarCx>::Menu, <X as SidebarCx>::Check>;

/// What the level's cards keep between frames.
#[derive(Default)]
pub struct CardStates {
    pub ai: AiCardState,
    pub objectives: ObjectivesWindow,
    layer_objective: Option<LayerObjective>,
    pub area_picking: AreaPicking,
    pub level: LevelCardState,
    /// Why the scenario cannot be saved, as last noted
    /// ([`properties::note_unsaveable`]).
    pub unsaveable: Option<&'static str>,
    pub lists: CardLists,
    /// Names and texts of the open scenario that no part of the level holds.
    designer_zones: FromDocument<Vec<String>>,
    starting_profiles: FromDocument<Vec<String>>,
    recordings: FromDocument<Vec<String>>,
    comments: FromDocument<Vec<Option<String>>>,
    encounters: FromDocument<Vec<String>>,
    objective_list: FromDocument<Vec<ObjectiveInfo>>,
    /// What the AI Objectives window's choice comes to in the document.
    objective_facts: ObjectiveFacts,
    properties: PropertiesCardState,
    sound: SoundCardState,
    /// The palette as the Clusters card lists it.
    palette: Option<PaletteRows>,
}

/// Something read from the open document, read again when its content
/// changed.
struct FromDocument<T>(Option<(ContentStamp, Arc<T>)>);

impl<T> Default for FromDocument<T> {
    fn default() -> Self {
        FromDocument(None)
    }
}

impl<T> FromDocument<T> {
    fn get(&mut self, page: &PanelTag<'_>, read: impl FnOnce(&TagFile) -> T) -> Arc<T> {
        if let Some((stamp, kept)) = &self.0
            && *stamp == page.stamp
        {
            return Arc::clone(kept);
        }
        let kept = Arc::new(read(page.tag));
        self.0 = Some((page.stamp, Arc::clone(&kept)));
        kept
    }
}

/// Lists read on a worker for a card: [`list_rows`] by list, the variant
/// names of an object by its tag. Kept while the shown level's generation is
/// the same; a card shows its old rows until the new ones land.
#[derive(Default)]
pub struct CardLists {
    /// The shown level's generation, as a card last said it.
    generation: u64,
    rows: HashMap<LevelList, Kept<Arc<[ListRow]>>>,
    variants: HashMap<TagKey, Kept<Arc<[Arc<str>]>>>,
    subjects: HashMap<SubjectBlockId, Arc<[SubjectRef]>>,
}

/// One list, and the job that reads it again.
struct Kept<T> {
    value: Option<T>,
    value_generation: Option<u64>,
    /// The generation that the running job, else `value`, was read from.
    generation: Option<u64>,
    job: Option<LoadJob<T>>,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self { value: None, value_generation: None, generation: None, job: None }
    }
}

impl<T: Clone + Default + Send + 'static> Kept<T> {
    /// The list, read again by `start` when `generation` is another one. One
    /// job at a time: while the level changes quickly the list follows a step
    /// behind instead of never landing.
    fn get(&mut self, generation: u64, start: impl FnOnce() -> LoadJob<T>) -> Option<T> {
        if let Some(answer) = self.job.as_mut().and_then(LoadJob::poll) {
            self.job = None;
            match answer {
                Ok(value) => {
                    self.value = Some(value);
                    self.value_generation = self.generation;
                }
                Err(LoadError::Failed(_)) => {
                    if self.value.is_none() {
                        self.value = Some(T::default());
                    }
                }
                Err(LoadError::Cancelled) => self.generation = None,
            }
        }
        if self.job.is_none() && self.generation != Some(generation) {
            self.generation = Some(generation);
            self.job = Some(start());
        }
        self.value.clone()
    }
}

impl CardLists {
    /// The rows of `list`, `None` until read. Starts the job when there is
    /// none.
    pub fn rows(&mut self, ctx: &egui::Context, shown: &ShownLevel, tags: &TagKit, list: LevelList) -> Option<Arc<[ListRow]>> {
        self.follow(shown);
        self.rows.entry(list).or_default().get(shown.generation, || list_rows(ctx, shown, list, tags))
    }

    fn rows_are_current(&self, list: LevelList) -> bool {
        self.rows.get(&list).is_some_and(|rows| rows.value_generation == Some(self.generation))
    }

    /// The names of `object`'s variants in tag order, `None` until read;
    /// empty when the object, or its model, has none.
    pub fn variants(&mut self, ctx: &egui::Context, tags: &TagKit, object: &TagReference) -> Option<Arc<[Arc<str>]>> {
        let Ok(key) = tags.tags().key(object) else { return Some(Arc::default()) };
        let generation = self.generation;
        self.variants.entry(key).or_default().get(generation, || {
            let (tags, object) = (tags.clone(), object.clone());
            LoadJob::start(ctx, JobKind::Small, true, move |_| {
                let definition = tags.tags().runtime::<ObjectDefinition>(&object, &())?;
                Ok(definition.variants.iter().filter(|variant| !variant.name.is_empty()).map(|variant| Arc::<str>::from(variant.name.as_str())).collect())
            })
        })
    }

    /// The lists are `shown`'s from here on.
    fn follow(&mut self, shown: &ShownLevel) {
        if self.generation != shown.generation {
            self.subjects.clear();
            self.generation = shown.generation;
        }
    }

    fn subjects(&mut self, shown: &ShownLevel, block: SubjectBlockId) -> Arc<[SubjectRef]> {
        self.follow(shown);
        self.subjects.entry(block).or_insert_with(|| {
            shown.level.scenario.subjects.block(block).map_or_else(Arc::default, |read| {
                read.elements.iter().map(|element| SubjectRef::element(element.source, block, element.index)).collect()
            })
        }).clone()
    }
}

/// What a level card draws from.
pub struct CardCx<'a, 'e> {
    pub ctx: egui::Context,
    /// The scenario as it is open: the editor's copy, unsaved edits and all.
    pub page: PanelTag<'a>,
    pub tab: &'a mut LevelTab,
    pub clock: &'a mut PreviewClock,
    pub prefs: &'a mut ViewportPrefs,
    pub views: &'a ViewHost,
    /// The tab's field-edit context; `None` when nothing can be written.
    pub edit: Option<&'a mut FieldEditContext<'e>>,
    /// The card was revealed this pass ([`CardCx::reveal`]): focus its
    /// search.
    pub revealed: bool,
    /// Drawn in a flyout rather than its pane.
    pub in_flyout: bool,
    /// The pane drawn last (`ViewHost::last_pane`): "the camera's cluster" of
    /// the cards is this pane's.
    pub pane: Option<ViewId>,
    /// The selection's names, places and owners, worked out once per
    /// selection and generation of the level.
    pub facts: Arc<SelectionFacts>,
}

impl CardCx<'_, '_> {
    /// The level on show; `None` while the first one loads or when it did
    /// not.
    pub fn level(&self) -> Option<&Arc<LoadedLevel>> {
        self.tab.live.shown().map(|shown| &shown.level).or_else(|| self.tab.level())
    }

    pub fn game(&self) -> Option<GameId> {
        self.page.game
    }

    /// A line in this tab's Log card.
    pub fn log(&mut self, level: LogLevel, text: impl Into<String>) {
        let time = self.ctx.input(|input| input.time);
        self.tab.log(time, level, text);
    }

    /// Show and scroll to `card` next pass, picking its tab.
    pub fn reveal(&mut self, card: CardId) {
        self.tab.reveal(card);
        self.ctx.request_repaint();
    }

    /// The toolbar's tool mode.
    pub fn tool_mode(&self) -> ToolMode {
        self.tab.tools.tool_mode()
    }

    /// The level as it is after the newest edit.
    fn shown(&self) -> Option<Arc<ShownLevel>> {
        self.tab.live.shown().cloned()
    }

    fn list_rows(&mut self, list: LevelList) -> Option<Arc<[ListRow]>> {
        let shown = self.shown()?;
        self.tab.cards.lists.rows(&self.ctx, &shown, self.page.tags, list)
    }

    /// Make `subject` the selection.
    fn select(&mut self, subject: SubjectRef) {
        self.tab.editor.select(Selection::single(subject));
        self.ctx.request_repaint();
    }

    /// What the pane drawn last shows of the level; `None` while it shows
    /// another one, or nothing yet.
    fn drawn(&self) -> Option<&Arc<VisibleLevel>> {
        let frame = self.views.frame(self.pane?)?;
        let shown = self.tab.shown.as_ref()?;
        (frame.world == shown.world.id).then_some(&frame.visible)
    }

    /// The cluster that pane's camera is in; `None` outside every BSP.
    fn camera_cluster(&self) -> Option<ClusterReference> {
        self.drawn()?.start
    }
}

impl SidebarCx for CardCx<'_, '_> {
    type Body = CardFn;
    type Menu = CardMenuFn;
    type Check = CardCheck;

    fn sidebar(&mut self) -> &mut SidebarState {
        &mut self.tab.sidebar
    }

    fn key(&self) -> &str {
        self.page.key
    }


    /// Not while a zone switch is on its way: what a card changes would be
    /// gone with the level it was changed in.
    fn ready(&self) -> bool {
        self.tab.level().is_some() && !self.tab.switching()
    }

    fn waiting(&self) -> &'static str {
        if self.tab.failed.is_some() && self.tab.job.is_none() { "The level did not load." } else { "Waiting for the level…" }
    }

    fn draw(&mut self, ui: &mut Ui, body: CardFn) {
        let drawing = self.tab.sidebar.drawing;
        (self.revealed, self.in_flyout) = (drawing.revealed, drawing.in_flyout);
        body(ui, self);
        (self.revealed, self.in_flyout) = (false, false);
    }

    fn menu(&mut self, ui: &mut Ui, at: ToolbarMenu, menu: CardMenuFn) {
        menu(ui, at, self);
    }

    fn check(&self, check: CardCheck) -> bool {
        check(self)
    }
}

/// `subjects` by name: a click selects one, "Go to" also puts the camera
/// before it. The response is of the whole list, and `changed` when a row was
/// picked.
pub fn subject_list(ui: &mut Ui, cx: &mut CardCx<'_, '_>, subjects: &[SubjectRef]) -> egui::Response {
    let shown = cx.shown();
    let name = |subject: &SubjectRef| shown.as_ref().map_or_else(|| subject.label(), |shown| element_name(shown, subject));
    subject_rows(ui, cx, ("subject-list", subjects.first()), subjects.len(), &|at| (subjects[at], name(&subjects[at])))
}

/// [`subject_list`] with the caller's own text for each of `count` rows. Only
/// the rows in sight are asked for; the list scrolls by its bar.
pub(in crate::app::model_preview::next) fn subject_rows(
    ui: &mut Ui,
    cx: &mut CardCx<'_, '_>,
    salt: impl std::hash::Hash + std::fmt::Debug,
    count: usize,
    row: &dyn Fn(usize) -> (SubjectRef, String),
) -> egui::Response {
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let mut picked: Option<(SubjectRef, bool)> = None;
    let selection = &cx.tab.editor.selection;
    let ready = cx.tab.rows_ready();
    let mut response = ui
        .scope(|ui| {
            if count == 0 {
                return;
            }
            crate::app::ScrollArea::vertical()
                .id_salt(("scenario-subject-rows", salt))
                .max_height(row_height * 8.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_height, count, |ui, range| {
                    for at in range {
                        let (subject, text) = row(at);
                        ui.add_enabled_ui(ready, |ui| {
                            ui.horizontal(|ui| {
                                if ui.small_button("Go to").on_hover_text("Select it and stand the camera off it").clicked() {
                                    picked = Some((subject, true));
                                }
                                if ui.selectable_label(selection.contains(&subject), text).clicked() {
                                    picked = Some((subject, false));
                                }
                            });
                        });
                    }
                });
        })
        .response;
    if let Some((subject, go)) = picked {
        cx.select(subject);
        if go && let Some(focus) = focus_of(cx, &subject) {
            go_to(cx, focus);
        }
        response.mark_changed();
    }
    response
}

/// Stand the camera off `focus`, so that its sphere fills the view.
pub fn go_to(cx: &mut CardCx<'_, '_>, focus: Focus) {
    let rules = blam_sim::game::game_rules::GameRules::of(cx.game()).camera;
    if let Some(camera) = &mut cx.tab.camera {
        camera.frame(focus, rules);
        cx.ctx.request_repaint();
    }
}

/// What the view shows of `subject`: the box of what is drawn of it, else a
/// marker's size at its place. `None`: it has no place (a cluster).
fn focus_of(cx: &CardCx<'_, '_>, subject: &SubjectRef) -> Option<Focus> {
    let shown = cx.tab.live.shown()?;
    if let Some(world) = cx.tab.shown.as_ref().map(|shown| &shown.world) {
        let world = WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects };
        if let Some(focus) = Focus::of_boxes(subject_box(shown, world, &[], subject)) {
            return Some(focus);
        }
    }
    let center = match cx.tab.live.pose_of(subject) {
        Some(pose) => pose.position,
        None => {
            let facts = SelectionFacts::of(shown, &Selection::single(*subject));
            if let Some(focus) = Focus::of_boxes(facts.bounds)
                && focus.radius > MARKER_HALF
            {
                return Some(focus);
            }
            let element = shown.level.scenario.subjects.element(subject.block_id()?, subject.source()?, &subject.element_index()?)?;
            [element.position.x, element.position.y, element.position.z]
        }
    };
    Some(Focus { center, radius: MARKER_HALF * 8.0 })
}

/// How the cards and the log call `subject`: its own name, else the tag it is
/// made of, else its kind, the last two with its index.
pub fn element_name(shown: &ShownLevel, subject: &SubjectRef) -> String {
    let scenario = &shown.level.scenario;
    let (Some(block), Some(source), Some(index)) = (subject.block_id(), subject.source(), subject.element_index()) else {
        return subject.label();
    };
    let element = scenario.subjects.element(block, source, &index);
    if let Some(name) = element.and_then(|element| element.name.as_deref()).filter(|name| !name.is_empty()) {
        return name.to_owned();
    }
    let own = index.own();
    match element.and_then(|element| element.definition.as_ref()) {
        Some(definition) if !definition.path.is_empty() => format!("{} {own}", leaf(&definition.path)),
        _ => match row(scenario.game, block) {
            Some(row) => format!("{} {own}", row.label),
            None => subject.label(),
        },
    }
}

/// The last part of a tag path.
fn leaf(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// A line in a card's weak, small text.
pub(in crate::app::model_preview::next) fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text).color(subtle_dark()).small());
}

/// A page's sidebar: how its cards go together in tabs, its two columns,
/// and the kind of preview its layouts are saved for.
pub struct SidebarSpec {
    pub groups: &'static [TabGroup],
    pub grid: GridSpec,
    pub kind: LayoutKind,
}

/// The level's sidebar.
pub const LEVEL_SIDEBAR: SidebarSpec = SidebarSpec { groups: TAB_GROUPS, grid: GRID, kind: LayoutKind::Level };

/// The cards a page has this pass: its registry, for its game, less those
/// this tag has nothing for.
pub struct Cards<'r, F = CardFn, M = CardMenuFn, C = CardCheck> {
    pub registry: &'r [CardDef<F, M, C>],
    pub spec: &'r SidebarSpec,
    pub game: Option<GameId>,
    /// Cards this tag has nothing for ([`CardDef::shown`]).
    pub absent: &'r [CardId],
    /// Cards that need their column this wide while shown.
    pub least_widths: &'r [(CardId, f32)],
}

impl<F, M, C> Clone for Cards<'_, F, M, C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F, M, C> Copy for Cards<'_, F, M, C> {}

impl Cards<'static> {
    /// The level's cards for `game`.
    pub fn level(game: Option<GameId>) -> Self {
        Cards { registry: REGISTRY, spec: &LEVEL_SIDEBAR, game, absent: &[], least_widths: &[] }
    }
}

impl<'r, F, M, C> Cards<'r, F, M, C> {
    /// The cards `game` has as tabs, in the registry's order: each group's
    /// together where its first card is, the rest a tab each.
    fn tabs(self) -> Vec<SidebarTab<'r, F, M, C>> {
        let mut tabs: Vec<SidebarTab<'r, F, M, C>> = Vec::new();
        for card in self.registry.iter().filter(|card| card.games.admits(self.game) && !self.absent.contains(&card.id)) {
            let group = self.spec.groups.iter().find(|group| group.cards.contains(&card.id));
            let (id, title, icon) = group.map_or((card.id.0, card.title, RailIcon::Button(card.icon)), |group| (group.id, group.title, group.icon));
            match tabs.iter_mut().find(|tab| tab.id == id) {
                Some(tab) => tab.cards.push(card),
                None => tabs.push(SidebarTab { id, title, icon, cards: vec![card] }),
            }
        }
        tabs
    }

    /// Every card the page could have, for any tag of `game`: what a saved
    /// layout's hidden cards are read against.
    fn knows(self, name: &str) -> bool {
        self.registry.iter().any(|card| card.id.0 == name)
    }
}

/// What the cards drawing in a sidebar call one of a page's [`Cards`].
type CardsOf<'r, X> = Cards<'r, <X as SidebarCx>::Body, <X as SidebarCx>::Menu, <X as SidebarCx>::Check>;

/// The cards `cx`'s tag has nothing for ([`CardDef::shown`]).
pub fn absent_cards<X: SidebarCx>(registry: &[CardOf<X>], cx: &X) -> Vec<CardId> {
    registry.iter().filter(|card| card.shown.is_some_and(|shown| !cx.check(shown))).map(|card| card.id).collect()
}

/// The tab's sidebar layout.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarState {
    /// Cards the View menu hides.
    pub hidden: HashSet<CardId>,
    /// Cards folded in a tab of several.
    pub collapsed: HashSet<CardId>,
    /// Where the tabs are, and the panes' sizes.
    pub(in crate::app) grid: GridState,
    /// The columns' widths as the page starts: Standard's.
    start: [f32; 2],
    /// The saved layout shown (`ui_kit::pane_layouts`), and one picked, laid
    /// out once the sidebar next draws.
    pub(in crate::app) layout_pick: LayoutPick,
    pub(in crate::app) pending_layout: Option<LayoutChange>,
    /// What the saved layout applied placed or hid that this page lacks,
    /// kept to write back when it is saved again.
    aside: Aside,
    /// A card to show and scroll to when the sidebar draws next, picking its
    /// tab and unfolding its column.
    pub reveal: Option<CardId>,
    /// `reveal` was asked for in an earlier pass, which had no room laid out
    /// for it.
    reveal_again: bool,
    /// How the card being drawn is drawn.
    drawing: Drawing,
}

/// How a card is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Drawing {
    revealed: bool,
    in_flyout: bool,
}

/// A saved layout's tabs and hidden cards another game has and this page
/// doesn't: layouts are shared across games.
#[derive(Clone, Debug, Default, PartialEq)]
struct Aside {
    /// Each tab's column, its pane there, the pane's share and its id.
    tabs: Vec<(usize, usize, f32, String)>,
    hidden: Vec<String>,
}

impl Default for SidebarState {
    fn default() -> Self {
        SidebarState::new([LEFT_DEFAULT_WIDTH, DEFAULT_WIDTH])
    }
}

impl SidebarState {
    /// A page's layout as it starts: its columns `widths` wide.
    pub fn new(widths: [f32; 2]) -> Self {
        SidebarState {
            hidden: HashSet::new(),
            collapsed: HashSet::new(),
            grid: GridState::new(widths),
            start: widths,
            layout_pick: LayoutPick::default(),
            pending_layout: None,
            aside: Aside::default(),
            reveal: None,
            reveal_again: false,
            drawing: Drawing::default(),
        }
    }

    pub fn is_hidden(&self, card: CardId) -> bool {
        self.hidden.contains(&card)
    }

    pub fn set_hidden(&mut self, card: CardId, hidden: bool) {
        set_hidden(&mut self.hidden, card, hidden);
    }

    /// Every card shown, and every tab back in its pane and its place.
    pub fn reset(&mut self) {
        *self = SidebarState::new(self.start);
        self.layout_pick = LayoutPick::standard();
    }

    /// The panes and the hidden cards, as a saved layout keeps them, with
    /// what the layout applied kept for other games put back.
    pub(in crate::app) fn saved_layout(&self) -> Arrangement {
        let mut hidden: Vec<String> = self.hidden.iter().map(|card| card.0.to_owned()).chain(self.aside.hidden.iter().cloned()).collect();
        hidden.sort_unstable();
        let mut saved = self.grid.save(hidden);
        for (column, pane, share, tab) in &self.aside.tabs {
            let panes = &mut saved.columns[*column].panes;
            match panes.get_mut(*pane) {
                Some(pane) => pane.tabs.push(tab.clone()),
                None => panes.push(SavedPane { tabs: vec![tab.clone()], current: None, share: *share }),
            }
        }
        saved
    }

    /// Whether the panes and hidden cards are as `saved` has them.
    pub(in crate::app) fn matches_layout(&self, saved: &Arrangement) -> bool {
        let hidden = || saved.hidden.iter().filter(|name| !self.aside.hidden.contains(name));
        self.grid.matches(saved)
            && self.hidden.len() == hidden().count()
            && hidden().all(|name| self.hidden.iter().any(|card| card.0 == name))
    }

    /// Lays out `change` among `cards`' tabs: Standard is the panes as they
    /// start, every card shown.
    fn apply_layout<F, M, C>(&mut self, change: LayoutChange, cards: Cards<'_, F, M, C>) {
        match change {
            LayoutChange::Standard => {
                (self.hidden, self.grid, self.aside) = (HashSet::new(), GridState::new(self.start), Aside::default());
            }
            LayoutChange::Apply(saved) => {
                let tabs = self.grid_tabs(cards);
                self.grid = GridState::restore(&saved, &tabs);
                self.hidden = cards.registry.iter().map(|card| card.id).filter(|card| saved.hidden.iter().any(|name| name == card.0)).collect();
                // Every tab this page can have, hidden ones too.
                let known = cards.tabs();
                let tabs = saved.columns.iter().enumerate().flat_map(|(column, held)| {
                    held.panes.iter().enumerate().flat_map(move |(pane, held)| held.tabs.iter().map(move |tab| (column, pane, held.share, tab)))
                });
                self.aside = Aside {
                    tabs: tabs
                        .filter(|(_, _, _, tab)| !known.iter().any(|known| known.id == tab.as_str()))
                        .map(|(column, pane, share, tab)| (column, pane, share, tab.clone()))
                        .collect(),
                    hidden: saved.hidden.iter().filter(|name| !cards.knows(name)).cloned().collect(),
                };
            }
        }
    }

    /// A tab the saved layout applied put aside, as the page lacked it then,
    /// that the page has now (an object's Effects and Notes come once its
    /// tags are read): it goes where the layout put it, and is aside no
    /// more, so the layout still matches and is saved with it once.
    fn place_arrivals(&mut self, tabs: &[GridTab]) {
        if self.aside.tabs.is_empty() {
            return;
        }
        let grid = &mut self.grid;
        self.aside.tabs.retain(|(column, pane, share, id)| {
            let Some(tab) = tabs.iter().find(|tab| tab.id == id.as_str()) else { return true };
            grid.put(tab.id, *column, *pane, *share);
            false
        });
    }

    /// Whether the sidebar is folded to its tabs on a page `page_width` wide.
    pub fn rail_on(&self, spec: &SidebarSpec, page_width: f32) -> bool {
        self.grid.folded(&spec.grid, Side::Right, page_width)
    }

    /// Every tab with every card the page has, hidden ones included, in the
    /// panes' order (the left column's, then the right's): what the Windows
    /// menu and a tab's right-click menu list.
    pub fn every_tab<'r, F, M, C>(&self, cards: Cards<'r, F, M, C>) -> Vec<SidebarTab<'r, F, M, C>> {
        let mut tabs = cards.tabs();
        tabs.sort_by_key(|tab| {
            let (side, pane, index) = self.grid.place(tab.id).unwrap_or((home(tab.id), 0, usize::MAX));
            (side as usize, pane, index)
        });
        tabs
    }

    /// The page's tabs as the panes hold them: one whose cards are all
    /// hidden isn't shown.
    fn grid_tabs<F, M, C>(&self, cards: Cards<'_, F, M, C>) -> Vec<GridTab> {
        cards
            .tabs()
            .iter()
            .map(|tab| {
                let shown = tab.cards.iter().any(|card| !self.is_hidden(card.id));
                let least_width = cards
                    .least_widths
                    .iter()
                    .filter(|(card, _)| tab.cards.iter().any(|held| held.id == *card && !self.is_hidden(*card)))
                    .map(|(_, width)| *width)
                    .fold(0.0, f32::max);
                GridTab { id: tab.id, title: tab.title, icon: tab.icon, home: home(tab.id), shown, least_width }
            })
            .collect()
    }

    /// Picks `tab` in its pane, its column unfolded on a page `page_width`
    /// wide.
    pub fn show_tab<F, M, C>(&mut self, cards: Cards<'_, F, M, C>, tab: &'static str, page_width: f32) {
        let tabs = self.grid_tabs(cards);
        self.grid.show(&tabs, tab, &cards.spec.grid, page_width);
    }

    /// Moves `tab` to where it was dropped.
    #[cfg(test)]
    pub(in crate::app) fn move_tab<F, M, C>(&mut self, cards: Cards<'_, F, M, C>, tab: &'static str, to: crate::app::ui_kit::pane_grid::TabDrop) {
        let tabs = self.grid_tabs(cards);
        self.grid.move_tab(&tabs, tab, to);
    }
}

/// The column a tab starts in: the left for the Hierarchy, as layers sit
/// beside a canvas.
fn home(tab: &str) -> Side {
    if tab == LEFT_CARD.0 { Side::Left } else { Side::Right }
}

fn set_hidden(hidden: &mut HashSet<CardId>, card: CardId, hide: bool) {
    if hide {
        hidden.insert(card);
    } else {
        hidden.remove(&card);
    }
}

/// A checkbox per card of `tab` that shows or hides it (`hidden` is
/// [`SidebarState::hidden`]): the Windows menu's rows, and a tab's
/// right-click menu.
pub fn card_checkboxes<F, M, C>(ui: &mut Ui, tab: &SidebarTab<'_, F, M, C>, hidden: &mut HashSet<CardId>) {
    for card in &tab.cards {
        let mut shown = !hidden.contains(&card.id);
        if ui.baboon_checkbox(&mut shown, card.title).changed() {
            set_hidden(hidden, card.id, !shown);
        }
    }
}

/// A Windows menu's rows: a checkbox per card `cards` has this pass, tabs
/// of one card first under no heading (their card is the tab), then each
/// tab of several under its name, in the panes' order.
pub fn windows_menu_rows<F, M, C>(ui: &mut Ui, state: &mut SidebarState, cards: Cards<'_, F, M, C>) {
    let tabs = state.every_tab(cards);
    // A group's tab keeps its heading with one of its cards present, as its
    // tab keeps the group's name on the strip.
    let (lone, grouped): (Vec<_>, Vec<_>) = tabs.iter().partition(|tab| tab.cards.iter().all(|card| card.id.0 == tab.id));
    for tab in lone {
        card_checkboxes(ui, tab, &mut state.hidden);
    }
    for tab in grouped {
        ui.separator();
        menu_heading(ui, tab.title);
        card_checkboxes(ui, tab, &mut state.hidden);
    }
}

/// A tab's right-click menu: its cards, ticked while shown, and Reset
/// layout. From [`SidebarState::every_tab`], so a card unticked here can be
/// ticked again.
fn tab_menu<F, M, C>(ui: &mut Ui, every_tab: &[SidebarTab<'_, F, M, C>], id: &'static str, hidden: &mut HashSet<CardId>, reset: &mut bool) {
    if let Some(tab) = every_tab.iter().find(|tab| tab.id == id)
        && tab.cards.iter().any(|card| card.id.0 != tab.id)
    {
        menu_heading(ui, tab.title);
        card_checkboxes(ui, tab, hidden);
        ui.separator();
    }
    if ui.button("Reset layout").on_hover_text("Every card shown, and every tab back in its pane and its place.").clicked() {
        *reset = true;
        close_menu(ui);
    }
}

/// A small muted heading over a run of menu rows.
pub fn menu_heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(subtle_dark()).small());
}

/// A new page's first pass: its kind's default layout, applied before the
/// page is laid out, so it never shows a frame of Standard first.
pub(in crate::app) fn start_layout<F, M, C>(state: &mut SidebarState, ctx: &egui::Context, cards: Cards<'_, F, M, C>) {
    if let Some(change) = state.layout_pick.start(ctx, cards.spec.kind) {
        state.apply_layout(change, cards);
    }
}

/// Splits `area` (the page) for `state`, its panes holding `cards`.
pub(in crate::app) fn layout<F, M, C>(state: &mut SidebarState, area: Rect, cards: Cards<'_, F, M, C>) -> GridLayout {
    let tabs = state.grid_tabs(cards);
    state.place_arrivals(&tabs);
    state.grid.layout(&cards.spec.grid, area, &tabs)
}

/// The Layout menu over a page: its saved layouts, its icon alone when
/// `compact`. One picked is laid out when the sidebar next draws.
pub(in crate::app) fn draw_layout_picker(ui: &mut Ui, state: &mut SidebarState, kind: LayoutKind, compact: bool) {
    let page = LayoutPage { kind, matches: &|saved| state.matches_layout(saved), now: &|| state.saved_layout(), sides: state.grid.side_shapes() };
    let mut pick = state.layout_pick.clone();
    let change = draw_layout_menu(ui, &page, &mut pick, compact);
    if pick != state.layout_pick || change.is_some() {
        state.layout_pick = pick;
        if change.is_some() {
            state.pending_layout = change;
        }
        ui.ctx().request_repaint();
    }
}

/// What the sidebar drew: each card's rect, for the tests and the reveal.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SidebarOutput {
    pub cards: Vec<(CardId, Rect)>,
}

/// What a card's own menu asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardAction {
    Hide,
}

/// The panes of `cards` (`ui_kit::pane_grid`), a tab per group of them, in
/// `layout`, for `cx`'s page, whose layout changes are kept.
pub fn draw_sidebar<X: SidebarCx>(ui: &mut Ui, layout: &GridLayout, cards: CardsOf<'_, X>, cx: &mut X) -> SidebarOutput {
    let ctx = ui.ctx().clone();
    let key = cx.key().to_owned();
    // A copy: the cards draw with `cx`, which holds the original.
    let mut state = cx.sidebar().clone();
    let before = state.clone();
    // A new tab opens on the kind's default layout; one laid out last pass
    // is the layout as picked.
    if let Some(change) = state.layout_pick.start(&ctx, cards.spec.kind) {
        state.pending_layout = Some(change);
    }
    if state.pending_layout.is_none() {
        let saved = state.saved_layout();
        state.layout_pick.settle(|| saved);
    }
    let (asked, again) = (state.reveal.take(), std::mem::take(&mut state.reveal_again));
    cx.sidebar().reveal = None;
    let every_tab = state.every_tab(cards);
    let revealed = asked.filter(|card| every_tab.iter().any(|tab| tab.cards.iter().any(|held| held.id == *card)));
    if let Some(card) = revealed
        && let Some(tab) = every_tab.iter().find(|tab| tab.cards.iter().any(|held| held.id == card))
    {
        state.set_hidden(card, false);
        state.collapsed.remove(&card);
        state.show_tab(cards, tab.id, layout.page_width);
    }
    let grid_tabs = state.grid_tabs(cards);
    let mut out = SidebarOutput::default();
    let mut action = None;
    let mut reset = false;
    let SidebarState { hidden, collapsed, grid, .. } = &mut state;
    let shown: Vec<SidebarTab<'_, X::Body, X::Menu, X::Check>> = every_tab
        .iter()
        .map(|tab| SidebarTab {
            id: tab.id,
            title: tab.title,
            icon: tab.icon,
            cards: tab.cards.iter().copied().filter(|card| !hidden.contains(&card.id)).collect(),
        })
        .collect();
    grid.draw(
        ui,
        &key,
        &cards.spec.grid,
        layout,
        &grid_tabs,
        &mut |ui, picked| {
            if let Some(tab) = shown.iter().find(|tab| tab.id == picked.id) {
                draw_tab_content(ui, tab, collapsed, revealed, &key, cx, &mut out, &mut action);
            }
        },
        &mut |ui, id| tab_menu(ui, &every_tab, id, hidden, &mut reset),
    );
    // A card just unhidden or unfolded has its place from the next pass; one
    // that waits for the level is shown once it has loaded.
    let mut pending = cx.sidebar().reveal.take();
    if let Some(card) = revealed
        && pending.is_none()
        && !out.cards.iter().any(|(drawn, _)| *drawn == card)
        && !again
    {
        pending = Some(card);
        state.reveal_again = true;
        ctx.request_repaint();
    }
    if pending.is_none()
        && let Some(card) = asked
        && cards.registry.iter().any(|def| def.id == card && def.needs_level)
        && !cx.ready()
    {
        pending = Some(card);
    }
    state.reveal = pending;
    if let Some((card, act)) = action {
        apply_action(&mut state, card, act);
    }
    if reset {
        state.pending_layout = Some(LayoutChange::Standard);
        state.layout_pick = LayoutPick::standard();
    }
    // Laid out from the next pass.
    if let Some(change) = state.pending_layout.take() {
        state.apply_layout(change, cards);
        ctx.request_repaint();
    }
    if state != before {
        *cx.sidebar() = state;
    }
    out
}

/// `tab` filling `ui`: a lone card filling it, or cards stacked.
#[allow(clippy::too_many_arguments)]
fn draw_tab_content<X: SidebarCx>(
    ui: &mut Ui,
    tab: &SidebarTab<'_, X::Body, X::Menu, X::Check>,
    collapsed: &mut HashSet<CardId>,
    revealed: Option<CardId>,
    key: &str,
    cx: &mut X,
    out: &mut SidebarOutput,
    action: &mut Option<(CardId, CardAction)>,
) {
    let &[card] = tab.cards.as_slice() else {
        draw_stacked_cards(ui, tab, collapsed, revealed, key, cx, out, action);
        return;
    };
    let rect = draw_filled_card(ui, card, revealed == Some(card.id), key, cx, action);
    out.cards.push((card.id, rect));
}

fn apply_action(state: &mut SidebarState, card: CardId, action: CardAction) {
    match action {
        CardAction::Hide => state.set_hidden(card, true),
    }
}

/// A tab of several cards: each a box that folds, one under another, the
/// whole scrolling.
#[allow(clippy::too_many_arguments)]
fn draw_stacked_cards<X: SidebarCx>(
    ui: &mut Ui,
    tab: &SidebarTab<'_, X::Body, X::Menu, X::Check>,
    collapsed: &mut HashSet<CardId>,
    revealed: Option<CardId>,
    key: &str,
    cx: &mut X,
    out: &mut SidebarOutput,
    action: &mut Option<(CardId, CardAction)>,
) {
    crate::app::ScrollArea::vertical()
        .id_salt(("scenario_tab_scroll", key, tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin { right: CARD_GUTTER, ..Default::default() }).show(ui, |ui| {
                // A card leaves 8 points above it for what came before;
                // the first has nothing before it.
                ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                for card in &tab.cards {
                    let reveal_now = revealed == Some(card.id);
                    let salt = ("scenario_sidebar_card", key, card.id.0);
                    let was_open = !collapsed.contains(&card.id);
                    let scope = ui.scope(|ui| {
                        draw_foundation_box_opened(ui, card.title, salt, Some(was_open), |ui, part| match part {
                            BoxPart::Trailing => draw_card_header(ui, card, reveal_now, cx, action),
                            BoxPart::Controls => {}
                            BoxPart::Body => draw_card_body(ui, card, reveal_now, cx),
                        })
                    });
                    if scope.inner {
                        collapsed.remove(&card.id);
                    } else {
                        collapsed.insert(card.id);
                    }
                    out.cards.push((card.id, scope.response.rect));
                    if reveal_now {
                        ui.scroll_to_rect(scope.response.rect, Some(egui::Align::TOP));
                    }
                }
            });
        });
}

/// One card, always open, filling the rest of `ui`'s height: its body
/// scrolls inside it. Where it was drawn.
fn draw_filled_card<X: SidebarCx>(
    ui: &mut Ui,
    card: &CardOf<X>,
    revealed: bool,
    key: &str,
    cx: &mut X,
    action: &mut Option<(CardId, CardAction)>,
) -> Rect {
    let bottom = ui.max_rect().bottom();
    // Flush with the pane's top: the card leaves a gap above itself for
    // the card before it.
    ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
    let salt = ("scenario_sidebar_card", key, card.id.0);
    let scope = ui.scope(|ui| {
        draw_foundation_card(ui, card.title, salt, |ui, part| match part {
            BoxPart::Trailing => draw_card_header(ui, card, revealed, cx, action),
            BoxPart::Controls => {}
            // The left pane's card lays out its own scrolling, to fill
            // the pane: it gets the height left.
            BoxPart::Body if card.id == LEFT_CARD => {
                let height = (bottom - ui.cursor().top() - 8.0).max(40.0);
                let width = ui.available_width();
                ui.allocate_ui(egui::vec2(width, height), |ui| {
                    ui.set_min_height(height);
                    draw_card_body(ui, card, revealed, cx);
                });
            }
            BoxPart::Body => {
                let height = (bottom - ui.cursor().top() - 8.0).max(40.0);
                crate::app::ScrollArea::vertical()
                    .id_salt(("scenario_card_body", key, card.id.0))
                    .auto_shrink([false, false])
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
                        if revealed {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                        }
                        draw_card_body(ui, card, revealed, cx);
                    });
            }
        });
    });
    scope.response.rect
}

/// Right to left at the right of a card's header: its own menu at the far
/// right, its Reset while something is changed, then its own controls.
fn draw_card_header<X: SidebarCx>(ui: &mut Ui, card: &CardOf<X>, revealed: bool, cx: &mut X, action: &mut Option<(CardId, CardAction)>) {
    card_menu(ui, card.id, action);
    if card.needs_level && !cx.ready() {
        return;
    }
    if let Some(reset) = card.reset
        && cx.check(reset.changed)
        && icon_button(ui, ButtonIcon::Reset, "Reset", true, text_dark()).clicked()
    {
        draw_with(ui, reset.reset, revealed, cx);
    }
    if let Some(header) = card.header {
        draw_with(ui, header, revealed, cx);
    }
}

fn draw_card_body<X: SidebarCx>(ui: &mut Ui, card: &CardOf<X>, revealed: bool, cx: &mut X) {
    if card.needs_level && !cx.ready() {
        ui.label(egui::RichText::new(cx.waiting()).color(subtle_dark()));
        return;
    }
    draw_with(ui, card.body, revealed, cx);
}

/// `body` drawn with `cx`, told whether its card was revealed this pass.
fn draw_with<X: SidebarCx>(ui: &mut Ui, body: X::Body, revealed: bool, cx: &mut X) {
    cx.sidebar().drawing = Drawing { revealed, in_flyout: false };
    cx.draw(ui, body);
    cx.sidebar().drawing = Drawing::default();
}

/// The menu at the right of every card's header: hide it.
fn card_menu(ui: &mut Ui, card: CardId, action: &mut Option<(CardId, CardAction)>) {
    icon_menu_button(ui, ButtonIcon::Other, "Card", |ui| {
        if ui.button("Hide card").on_hover_text("Windows shows it again.").clicked() {
            *action = Some((card, CardAction::Hide));
            close_menu(ui);
        }
    });
}

#[cfg(test)]
mod tests;
