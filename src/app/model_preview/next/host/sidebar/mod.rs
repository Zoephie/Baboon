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
//! - **The layout is the tab's** ([`SidebarState`]): which cards are open,
//!   which the View menu hides, their order, the sidebar's width, and whether
//!   it is folded to the icon rail.
//! - **Narrow screens.** Below [`AUTO_RAIL_BELOW`] points of page the
//!   sidebar folds to a rail of card icons by default (the toolbar's toggle
//!   overrides it, per tab). A rail icon opens its card in a flyout over the
//!   view's right edge; a click outside it, Esc, or the icon again closes
//!   it, unless it is pinned. Nothing needs a wheel or a middle button: every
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
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectRef, row};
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
pub use self::camera::{CameraPoint, camera_for, camera_points};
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
use crate::app::editor::fields::{BoxPart, draw_foundation_box_opened};
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::camera::Focus;
use crate::app::model_preview::next::editor::facts::SelectionFacts;
use crate::app::model_preview::next::editor::lists::{LevelList, ListRow, list_rows};
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::editor::subject_box;
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, icon_menu_button, selectable_icon_button};
use crate::app::ui_kit::dock::{SidebarLimits, SidebarSplit, draw_sidebar_resize_handle, split_sidebar};
use crate::app::ui_kit::style::{foundation_group_edge, subtle_dark, text_dark};
use crate::core::document::ContentStamp;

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
    /// Its icon on the rail.
    pub icon: ButtonIcon,
    pub games: GameSet,
    /// Open until the user closes it.
    pub default_open: bool,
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
    fn game(&self) -> Option<GameId>;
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
    /// Drawn in the rail's flyout rather than the sidebar.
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

    /// Open, show and scroll to `card` next pass (in the flyout on the rail).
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

    fn game(&self) -> Option<GameId> {
        self.page.game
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

fn element_rows(ui: &mut Ui, cx: &mut CardCx<'_, '_>, id: SubjectBlockId, text: &dyn Fn(&SubjectElement) -> String) {
    let Some(shown) = cx.shown() else { return };
    let Some(block) = shown.level.scenario.subjects.block(id) else { return };
    subject_rows(ui, cx, id, block.elements.len(), &|at| {
        let element = &block.elements[at];
        (SubjectRef::element(element.source, id, element.index), text(element))
    });
}

/// [`subject_list`] with the caller's own text for each of `count` rows. Only
/// the rows in sight are asked for; the list scrolls by its bar.
fn subject_rows(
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
    if let Some(camera) = &mut cx.tab.camera {
        camera.frame(focus);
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
    /// A card to open, show and scroll to when the sidebar draws next (in
    /// the flyout on the rail).
    pub reveal: Option<CardId>,
    /// How the card being drawn is drawn.
    drawing: Drawing,
}

/// How a card is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Drawing {
    revealed: bool,
    in_flyout: bool,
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
            reveal: None,
            drawing: Drawing::default(),
        }
    }
}

impl SidebarState {
    pub fn is_open<F, M, C>(&self, card: &CardDef<F, M, C>) -> bool {
        self.open.get(&card.id).copied().unwrap_or(card.default_open)
    }

    pub fn set_open<F, M, C>(&mut self, card: &CardDef<F, M, C>, open: bool) {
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
    pub fn arranged<'r, F, M, C>(&self, registry: &'r [CardDef<F, M, C>], game: Option<GameId>) -> Vec<&'r CardDef<F, M, C>> {
        let available = |card: &&CardDef<F, M, C>| card.games.admits(game);
        let mut cards: Vec<&CardDef<F, M, C>> =
            self.order.iter().filter_map(|id| registry.iter().find(|card| card.id == *id)).filter(available).collect();
        for card in registry.iter().filter(available) {
            if !cards.iter().any(|shown| shown.id == card.id) {
                cards.push(card);
            }
        }
        cards
    }

    /// The cards the sidebar shows for `game`, in the tab's order.
    pub fn shown<'r, F, M, C>(&self, registry: &'r [CardDef<F, M, C>], game: Option<GameId>) -> Vec<&'r CardDef<F, M, C>> {
        let mut cards = self.arranged(registry, game);
        cards.retain(|card| !self.is_hidden(card.id));
        cards
    }

    /// Moves `card` one place up (`-1`) or down (`1`) among the shown cards.
    pub fn move_card<F, M, C>(&mut self, registry: &[CardDef<F, M, C>], game: Option<GameId>, card: CardId, step: isize) {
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

/// The sidebar (or the rail, and its flyout) of `cards` in `layout`, for
/// `cx`'s page. Its ids hang on `ui`'s, which is another one for each tab.
pub fn draw_sidebar<X: SidebarCx>(
    ui: &mut Ui,
    layout: &SidebarLayout,
    cards: &[CardDef<X::Body, X::Menu, X::Check>],
    cx: &mut X,
) -> SidebarOutput {
    let registry = cards;
    let game = cx.game();
    let asked = cx.sidebar().reveal.take();
    // A copy: the cards draw with `cx`, which holds the original.
    let mut state = cx.sidebar().clone();
    if let Some(card) = asked {
        state.set_hidden(card, false);
        if let Some(def) = registry.iter().find(|def| def.id == card) {
            state.set_open(def, true);
        }
        if layout.rail {
            state.flyout = Some(card);
        }
    }
    let mut cards = state.shown(registry, game);
    cards.retain(|card| card.shown.is_none_or(|shown| cx.check(shown)));
    let mut out = SidebarOutput::default();
    let mut action = None;
    if layout.rail {
        draw_rail(ui, layout.side, &cards, &mut state);
        let flyout = state.flyout.and_then(|id| cards.iter().copied().find(|card| card.id == id));
        match flyout {
            Some(card) => {
                let rect = draw_flyout(ui, layout, card, &state, asked == Some(card.id), cx, &mut action);
                out.flyout = Some(rect);
                out.cards.push((card.id, rect));
                if closes_flyout(ui.ctx(), rect, layout.side, state.flyout_pinned) {
                    state.flyout = None;
                }
            }
            None => state.flyout = None,
        }
    } else {
        state.flyout = None;
        let split = SidebarSplit { main: layout.main, handle: layout.handle, sidebar: layout.side };
        draw_sidebar_resize_handle(ui, &split, layout.page_width, &mut state.width, LIMITS, "preview_sidebar_resize");
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("preview_sidebar")
                .max_rect(layout.side)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        draw_card_list(&mut child, &cards, &mut state, asked, cx, &mut out, &mut action);
    }
    if let Some((card, act)) = action {
        apply_action(&mut state, registry, game, card, act);
    }
    // A card may have asked for another one while it was drawn.
    if asked.is_some_and(|id| cards.iter().any(|card| card.id == id && card.needs_level))
        && !cx.ready()
        && cx.sidebar().reveal.is_none()
    {
        cx.sidebar().reveal = asked;
    }
    state.reveal = cx.sidebar().reveal;
    *cx.sidebar() = state;
    out
}

fn apply_action<F, M, C>(state: &mut SidebarState, registry: &[CardDef<F, M, C>], game: Option<GameId>, card: CardId, action: CardAction) {
    match action {
        CardAction::MoveUp => state.move_card(registry, game, card, -1),
        CardAction::MoveDown => state.move_card(registry, game, card, 1),
        CardAction::Hide => state.set_hidden(card, true),
        CardAction::Pin(pinned) => state.flyout_pinned = pinned,
    }
}

/// The cards in one bordered, scrolling column, as the Model Setup sidebar
/// draws its own.
fn draw_card_list<X: SidebarCx>(
    ui: &mut Ui,
    cards: &[&CardOf<X>],
    state: &mut SidebarState,
    revealed: Option<CardId>,
    cx: &mut X,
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
                .id_salt("preview_sidebar_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin { right: PANEL_PADDING, ..Default::default() })
                        .show(ui, |ui| {
                            // A card leaves 8 points above it for what came
                            // before; the first has nothing before it.
                            ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                            for card in cards {
                                let drawing = Drawing { revealed: revealed == Some(card.id), in_flyout: false };
                                let (open, rect) = draw_card(ui, card, state.is_open(card), drawing, state.flyout_pinned, cx, action);
                                state.set_open(card, open);
                                out.cards.push((card.id, rect));
                                if drawing.revealed {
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
fn draw_card<X: SidebarCx>(
    ui: &mut Ui,
    card: &CardOf<X>,
    open: bool,
    drawing: Drawing,
    pinned: bool,
    cx: &mut X,
    action: &mut Option<(CardId, CardAction)>,
) -> (bool, Rect) {
    cx.sidebar().drawing = drawing;
    let in_flyout = drawing.in_flyout;
    let waits = card.needs_level && !cx.ready();
    let salt = ("preview_sidebar_card", card.id.0, in_flyout);
    let scope = ui.scope(|ui| {
        draw_foundation_box_opened(ui, card.title, salt, Some(open || in_flyout), |ui, part| match part {
            BoxPart::Trailing => {
                // Right to left: the card's own menu at the far right.
                card_menu(ui, card.id, in_flyout, pinned, action);
                if waits {
                    return;
                }
                if let Some(reset) = card.reset
                    && cx.check(reset.changed)
                    && icon_button(ui, ButtonIcon::Reset, "Reset", true, text_dark()).clicked()
                {
                    cx.draw(ui, reset.reset);
                }
                if let Some(header) = card.header {
                    cx.draw(ui, header);
                }
            }
            BoxPart::Controls => {}
            BoxPart::Body if waits => {
                ui.label(egui::RichText::new(cx.waiting()).color(subtle_dark()));
            }
            BoxPart::Body => cx.draw(ui, card.body),
        })
    });
    // The flyout's card stays open: it is the only thing there.
    let open = if in_flyout { open } else { scope.inner };
    cx.sidebar().drawing = Drawing::default();
    (open, scope.response.rect)
}

/// The menu at the right of every card's header: move it, hide it, and in
/// the flyout, pin it.
fn card_menu(ui: &mut Ui, card: CardId, in_flyout: bool, pinned: bool, action: &mut Option<(CardId, CardAction)>) {
    if in_flyout {
        let tooltip = if pinned { "Unpin: close on a click outside" } else { "Pin: keep this card open" };
        if selectable_icon_button(ui, ButtonIcon::Pin, tooltip, pinned, true).clicked() {
            *action = Some((card, CardAction::Pin(!pinned)));
        }
        return;
    }
    icon_menu_button(ui, ButtonIcon::Other, "Card", |ui| {
        if ui.button("Move up").clicked() {
            *action = Some((card, CardAction::MoveUp));
            close_menu(ui);
        }
        if ui.button("Move down").clicked() {
            *action = Some((card, CardAction::MoveDown));
            close_menu(ui);
        }
        ui.separator();
        if ui.button("Hide card").on_hover_text("View shows it again.").clicked() {
            *action = Some((card, CardAction::Hide));
            close_menu(ui);
        }
    });
}

/// The rail: a button to unfold the sidebar, then an icon per card, which
/// opens it in the flyout.
fn draw_rail<F, M, C>(ui: &mut Ui, rect: Rect, cards: &[&CardDef<F, M, C>], state: &mut SidebarState) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("preview_sidebar_rail")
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
                .id_salt("preview_sidebar_rail_scroll")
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
fn draw_flyout<X: SidebarCx>(
    ui: &Ui,
    layout: &SidebarLayout,
    card: &CardOf<X>,
    state: &SidebarState,
    revealed: bool,
    cx: &mut X,
    action: &mut Option<(CardId, CardAction)>,
) -> Rect {
    let width = flyout_width(state, layout.main);
    let rect = Rect::from_min_size(
        egui::pos2(layout.handle.left() - width, layout.side.top()),
        egui::vec2(width, layout.side.height()),
    );
    let pinned = state.flyout_pinned;
    let area = egui::Area::new(ui.scope_id().with("preview_sidebar_flyout"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .movable(false)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // The frame's margin and its border come off the rect.
                let inner = (rect.size() - ui.spacing().menu_margin.sum() - egui::vec2(2.0, 2.0)).max(egui::vec2(1.0, 1.0));
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                crate::app::ScrollArea::vertical()
                    .id_salt("preview_sidebar_flyout_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        draw_card(ui, card, true, Drawing { revealed, in_flyout: true }, pinned, cx, action);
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
