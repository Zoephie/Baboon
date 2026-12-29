//! The page of a scenario's tab: the toolbar over the level view and its
//! status strip, the sidebar beside them ([`page_rects`]).
//!
//! [`draw_panel`] draws it once. What stays between two drawings is the
//! tab's ([`LevelTab`]); how a level gets in and out is in
//! [`super::level_load`]. The order of a drawing:
//!
//! 1. A level that finished loading comes in and the clock ticks. Then, once
//!    an app frame however many panes show the tab, the queued edits run and
//!    the level takes in what the open documents changed.
//! 2. The toolbar and the cards, before the view: what they change shows at
//!    once, and a flyout's Esc is taken before the view hears it.
//! 3. The view: pointer and keys, the gizmo, the overlays, the picture.
//! 4. The scene's sound, the texts over the picture, the strip.
//!
//! **Rows.** Selection, picking, the gizmo and the cards that write name
//! placements by their block index. While the level on show is older than the
//! open documents, or another one is on its way, those indices belong to
//! nothing, and all of it is off ([`LevelTab::rows_ready`]).
//!
//! **Pictures.** The level on show stays until the next one has a whole
//! picture. Only a tab that has shown nothing yet has a loading card; no text
//! of a level is drawn over the picture of another.
//!
//! **Scrolling.** The page takes exactly the rest of its tile and never
//! scrolls. It draws in a child that cannot grow the tag page past it, and
//! keeps any scroll left over (the card column at its end, the toolbar, the
//! strip) from the tag page's scroll area, which on a trackpad rubber-bands
//! even when nothing overflows. The view takes its own scroll; only the
//! sidebar's card column scrolls.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::Arc;

use blam_render::render::render_debug_commands::FrameOverlay;
use blam_render::render::render_debug_label_occlusion::LabelVisibility;
use blam_render::render::render_picking::{AnalyticSubject, PickHit, pick_frame};
use blam_render::render::render_structure::{InstanceOrigin, SceneOrigins};
use blam_render::render::render_world::{RenderWorld, WorldId, WorldRef};
use blam_render::render::views::render_view_frame::{ViewFrame, ViewId, ViewInput, ViewProblem};
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::game::game_rules::GameRules;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_ai_shapes::AreaKind;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::sound::sound_commands::ListenerState;
use blam_sim::tag_files::TagKit;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use blam_tags::math::real_math::{length, minus};
use eframe::egui;

use super::clock::{PreviewClock, WorldMoments};
use super::gizmo::{self, GizmoCx, GizmoOutput, SnapTargets, SubjectTransform};
use super::input::{Action, HistoryStep, InputTable, Intent, MenuTarget, Probe, ViewInputCx, ViewportState, view_input};
use super::level_tab::{Asked, FolderHidden, FolderOnly, LevelPageCx, LevelTab, Retry};
use super::sidebar::hierarchy::HierarchyState;
use super::present::{draw_failure, draw_loading_card, draw_reload_ring, problem_text};
use super::readouts::{StripValues, draw_status_strip};
use super::sidebar::log::ScenarioLog;
use super::sidebar::palettes::PaletteState;
use super::sidebar::{self, CardCx, CardId, LogLevel, SidebarState};
use super::state::{Host, host};
use super::toolbar::{CARD_RADIUS, MENU_STRIP_HEIGHT, TOOLBAR_HEIGHT, ToolMode, draw_toolbar};
use super::view::{Eye, Pane, PanePicture, ViewContent, ViewHost, WorldAdoption, WorldView};
use super::viewport::{draw_view_marks, view_rect};
use crate::app::audio::publisher::SoundView;
use crate::app::audio::scene::PlaybackKey;
use crate::app::editor::FieldEditContext;
use crate::app::editor::objectives::ObjectivesViewState;
use crate::app::kits::kit::KitId;
use crate::app::model_preview::next::camera::{Focus, ViewCamera};
use crate::app::model_preview::next::editor::edit::EditRequests;
use crate::app::model_preview::next::editor::facts::why_not_moved;
use crate::app::model_preview::next::editor::selection::{EditorTabState, ScreenRect, Selection, box_select};
use crate::app::model_preview::next::editor::sync::{LiveStep, LiveSync, ShownLevel};
use crate::app::model_preview::next::editor::{band_candidates, catalog, edit, subject_box};
use crate::app::model_preview::next::level::picking::{SubjectPick, pick_subject};
use crate::app::model_preview::next::overlay::ai::{AREAS, AREAS_AERIAL, AREAS_GROUND, AREAS_VEHICLE, area_at, toggle_encounter_labels};
use crate::app::model_preview::next::overlay::labels::{MAX_LABEL_DISTANCE, draw_labels};
use crate::app::model_preview::next::overlay::occlusion::label_request;
use crate::app::model_preview::next::overlay::sound::SCENE_SOUND_OWNERS;
use crate::app::model_preview::next::overlay::{OverlayCx, OverlayTab, analytic_subjects, frame_overlay, only_selected, overlay_input};
use crate::app::model_preview::panel::PreviewPage;
use crate::app::model_preview::panel::notes::{Note, NoteLevel, NoteSource, Notes, draw_note_line};
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::snapshot::SnapshotPhase;
use crate::app::model_preview::state::PreviewTab;
use crate::app::status::Status;
use crate::app::ui_kit::pace::{Pace, interval, pace, window_hidden};
use crate::app::ui_kit::style::{editor_bg, foundation_group_edge};
use crate::core::document::ContentStamp;

/// The status strip under the view.
pub const STATUS_STRIP_HEIGHT: f32 = crate::app::model_preview::panel::MODEL_PREVIEW_STATS_FOOTER_HEIGHT;

/// The page of a scenario that is open without a kit.
const LOOSE_ONLY_NOTE: &str = "The level view reads loose editing kits only.";

/// The strip while there is no level to read anything out of.
const BINDINGS_HINT: &str = "Right-drag, Option/Alt+drag or hold Space to look; W/A/S/D to move; ? lists every binding.";

const LOADING_TITLE: &str = "Loading the level…";
/// From the moment the level is loaded until its first whole picture.
const BUILDING_TITLE: &str = "Building the view…";
const LEVEL_PANE: &str = "level";

const NO_CLUSTER_NOTE: &str =
    "The camera has not been in a cluster: Halo CE and Halo 2 draw nothing until it is (or tick All clusters in the Level card).";

/// How much of the view, from its top, a failure takes while there is a
/// picture under it.
const FAILURE_BAND: f32 = 120.0;

/// The fastest a camera flies, against its speed: Ctrl's ten times and
/// Shift's four together.
const FASTEST_FLIGHT: f32 = 40.0;
/// The least seconds a picture counts for when the camera's flight is judged.
const LEAST_FLIGHT_SECONDS: f32 = 1.0 / 30.0;

/// The scenario a tab shows, and what reads its tags.
#[derive(Clone, Copy)]
pub(in crate::app) struct PanelTag<'a> {
    pub(in crate::app) kit: KitId,
    /// The tab's tag key.
    pub(in crate::app) key: &'a str,
    pub(in crate::app) display_path: &'a str,
    /// The open document, unsaved edits and all.
    pub(in crate::app) tag: &'a Arc<TagFile>,
    pub(in crate::app) stamp: ContentStamp,
    pub(in crate::app) tags: &'a TagKit,
    pub(in crate::app) game: Option<GameId>,
}

/// Whether this tag is a scenario: `scnr`, unless the tag's own group table
/// names the group differently.
pub(in crate::app) fn is_scenario(group_tag: u32, group_name: Option<&str>) -> bool {
    group_tag == u32::from_be_bytes(*b"scnr") && group_name.is_none_or(|name| name == "scenario")
}

/// The scenario's path as the level loader takes it: backslashes, no
/// extension.
pub(super) fn scenario_path(display_path: &str) -> String {
    let path = display_path.strip_suffix(".scenario").unwrap_or(display_path);
    path.replace('/', "\\")
}

/// Draw the level page of `page`'s tab in the rest of `ui`.
pub(in crate::app) fn draw_panel(ui: &mut egui::Ui, page: PreviewPage<'_, '_>) {
    let PreviewPage { kit, key, entry, tag, stamp, tags, tab, prefs, edit, objectives, .. } = page;
    in_page(ui, |ui, area| {
        let Some(tags) = tags else {
            centre_note(ui, area, LOOSE_ONLY_NOTE, ui.visuals().weak_text_color());
            return;
        };
        let PreviewTab { views, clock, level, notes, snapshot, asks, .. } = tab;
        let level = level.get_or_insert_default();
        sidebar::properties::note_unsaveable(level, crate::core::document::value::unsaveable_reason(entry, tag));
        let mut page = LevelPage {
            tag: PanelTag { kit, key, display_path: &entry.display_path, tag, stamp, tags, game: tags.game() },
            level,
            views,
            clock,
            notes,
            snapshot,
            status: &mut asks.status,
            prefs,
            edit: Some(edit),
            objectives,
        };
        page.draw(ui, area);
    });
}

/// Give `draw` the rest of `ui`, to the point and never more.
fn in_page(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui, egui::Rect)) {
    let size = egui::vec2(ui.available_width().max(1.0), ui.available_height().max(1.0));
    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut page_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("scenario_page")
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    draw(&mut page_ui, area);
    hold_page_still(ui);
}

/// Keep the tag page from scrolling with what the panel left of this
/// frame's scroll, while the pointer is over the page (its header too:
/// nothing there scrolls, and the header widgets that take the wheel drew
/// before this).
fn hold_page_still(ui: &egui::Ui) {
    if ui.rect_contains_pointer(ui.clip_rect()) {
        ui.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
    }
}

/// Where the scenario tab's parts go in the page.
#[derive(Clone, Debug)]
pub struct PanelRects {
    /// The menus' strip, over the panes.
    pub menus: egui::Rect,
    /// The view card's header, over the view.
    pub toolbar: egui::Rect,
    /// The level view.
    pub view: egui::Rect,
    /// The status strip under the view.
    pub strip: egui::Rect,
    /// The panes at either side of the toolbar, the view and its strip.
    pub(in crate::app) sidebar: sidebar::GridLayout,
}

/// Lays `page` out for a sidebar in `state`.
pub fn page_rects(state: &mut SidebarState, game: Option<GameId>, page: egui::Rect) -> PanelRects {
    let menus_bottom = (page.top() + MENU_STRIP_HEIGHT).min(page.bottom());
    let menus = egui::Rect::from_min_max(page.min, egui::pos2(page.right(), menus_bottom));
    // The panes under the menus. A pixel short of the page's bottom, so the
    // card's bottom border isn't cut in half there.
    let panes = egui::Rect::from_min_max(
        egui::pos2(page.left(), (menus_bottom + 4.0).min(page.bottom())),
        egui::pos2(page.right(), page.bottom() - 1.0),
    );
    let sidebar = sidebar::layout(state, panes, sidebar::Cards::level(game));
    let main = sidebar.main;
    let toolbar_bottom = (main.top() + TOOLBAR_HEIGHT).min(main.bottom());
    let toolbar = egui::Rect::from_min_max(main.min, egui::pos2(main.right(), toolbar_bottom));
    let strip_top = (main.bottom() - STATUS_STRIP_HEIGHT).max(toolbar_bottom);
    // The view, a pixel in from the card's border at either side.
    let view = egui::Rect::from_min_max(egui::pos2(main.left() + 1.0, toolbar_bottom), egui::pos2(main.right() - 1.0, strip_top));
    let strip = egui::Rect::from_min_max(egui::pos2(main.left(), strip_top), main.max);
    PanelRects { menus, toolbar, view, strip, sidebar }
}

impl PanelRects {
    /// The view's card: its header, the view and its footer.
    pub fn card(&self) -> egui::Rect {
        egui::Rect::from_min_max(self.toolbar.min, self.strip.max)
    }
}

/// One drawing of the page: the tab's parts, borrowed side by side.
struct LevelPage<'a, 'e> {
    tag: PanelTag<'a>,
    level: &'a mut LevelTab,
    views: &'a mut ViewHost,
    clock: &'a mut PreviewClock,
    notes: &'a mut Notes,
    snapshot: &'a mut SnapshotPhase,
    /// What the app's status bar is asked to say.
    status: &'a mut Option<Status>,
    prefs: &'a mut ViewportPrefs,
    /// `None` where no editor hosts the page (a test): nothing can be written.
    edit: Option<&'a mut FieldEditContext<'e>>,
    /// The scenario's AI Objectives page, which the floating AI Objectives
    /// window shares with the page's own tab.
    objectives: Option<&'a mut ObjectivesViewState>,
}

/// The app frame a page is drawn in.
#[derive(Clone, Copy)]
struct PageFrame {
    number: u64,
    moments: WorldMoments,
    /// No pane of the tab was drawn in it yet.
    first: bool,
}

impl<'e> LevelPage<'_, 'e> {
    fn draw(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let ctx = ui.ctx().clone();
        if window_hidden(&ctx) {
            return;
        }
        let host = host(&ctx);
        if let Some(why) = host.as_ref().and_then(|host| host.failure()) {
            centre_note(ui, area, &format!("The renderer could not start: {why}"), ui.visuals().error_fg_color);
            return;
        }
        // Without a renderer the page still lays itself out and says why it
        // has no picture.
        let number = host.as_ref().map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame());
        let now = ui.input(|input| input.time);
        let first = self.level.page.followed.replace(number) != Some(number);
        if first {
            self.take_load(&ctx, now, host.as_deref());
            self.follow_documents(&ctx, now);
        }
        sidebar::start_layout(&mut self.level.sidebar, ui.ctx(), sidebar::Cards::level(self.tag.game));
        let rects = page_rects(&mut self.level.sidebar, self.tag.game, area);
        self.draw_cards(ui, &rects);
        // A card that asked for this pass to be drawn again hides the rest of
        // it, yet only this pass has the frame's input.
        let seen = ui.is_rect_visible(rects.view) || (ctx.will_discard() && ui.clip_rect().intersects(rects.view));
        if rects.view.width() >= 1.0 && rects.view.height() >= 1.0 && seen {
            let moments = self.clock.tick(now, number, interval(&ctx, Pace::MovingLevel));
            let pane = self.draw_view(ui, rects.view, PageFrame { number, moments, first });
            self.draw_strip(ui, rects.strip, &pane);
        }
        self.take_actions(&ctx, now);
        self.ask_for_the_next_frame(&ctx);
    }

    /// Announce the level taken in at the frame boundary, let go of the
    /// one it replaced once it is seen, and start what has to be loaded.
    fn take_load(&mut self, ctx: &egui::Context, now: f64, host: Option<&Host>) {
        self.announce();
        if let (Some(host), Some(shown)) = (host, &self.level.shown) {
            let replacing_zone = self.level.switching();
            if replacing_zone && self.level.job.is_none() {
                match self.views.world_adoption(host.app_frame(), host.generation(), LEVEL_PANE, shown.world.id) {
                    WorldAdoption::Ready => self.level.finish_switch(),
                    WorldAdoption::Refused(why) => {
                        self.level.refuse_landed(&why, now);
                        self.announce();
                    }
                    WorldAdoption::Waiting => pace(ctx, Pace::Waiting),
                }
            } else if !self.level.switching() && self.views.world_shown() {
                self.level.finish_switch();
            }
        }
        let cx = LevelPageCx { ctx, tag: &self.tag, owner: self.views.owner() };
        self.level.ensure_level(&cx);
    }

    /// Tell the panes, the clock and the notes if another world came on show.
    fn announce(&mut self) {
        if self.level.announce_world(self.views, self.clock, self.tag.game)
            && let Some(shown) = &self.level.shown
        {
            self.notes.set(NoteSource::Load, shown.notes.iter().map(|text| Note { level: NoteLevel::Partial, text: Arc::clone(text) }));
        }
    }

    /// Run the queued edits, then take into the level what the open documents
    /// changed. Not while another level is on its way: that one reads the
    /// documents itself, and what changes meanwhile waits for it.
    fn follow_documents(&mut self, ctx: &egui::Context, now: f64) {
        if self.level.rows_ready() {
            self.with_cards(ctx, |cx| edit::flush(cx));
        } else if self.level.shown.is_some() && self.level.edits.discard_stale() {
            self.level.log(now, LogLevel::Warning, "The placement rows changed. The queued edit was cancelled.");
        }
        if self.level.job.is_some() || self.level.switching() {
            return;
        }
        let cx = LevelPageCx { ctx, tag: &self.tag, owner: self.views.owner() };
        let LevelTab { shown, live, editor, hierarchy, .. } = &mut *self.level;
        let Some(shown) = shown else { return };
        match live.step(shown, &cx, editor, hierarchy) {
            LiveStep::Idle | LiveStep::Working => {}
            LiveStep::Applied => {
                if self.level.page.retry == Retry::Follow {
                    self.level.page.retry = Retry::Load;
                    self.level.failed = None;
                }
            }
            LiveStep::Reload(why) => {
                self.level.log(now, LogLevel::Info, format!("reloaded: {why}"));
                self.level.reload(&cx);
            }
            LiveStep::Failed(why) => {
                let why = format!("the view could not follow the document: {why}");
                if self.level.failed.as_ref() != Some(&why) {
                    self.level.log(now, LogLevel::Warning, why.clone());
                }
                self.level.failed = Some(why);
                self.level.page.retry = Retry::Follow;
            }
        }
    }

    /// Run `draw` with what cards read and write. Nothing can be written
    /// while block indices belong to nothing.
    fn with_cards<R>(&mut self, ctx: &egui::Context, draw: impl FnOnce(&mut CardCx<'_, 'e>) -> R) -> R {
        let writable = self.level.shown.is_none() || self.level.rows_ready();
        let facts = self.level.selection_facts();
        draw(&mut CardCx {
            ctx: ctx.clone(),
            page: self.tag,
            tab: &mut *self.level,
            clock: &mut *self.clock,
            prefs: &mut *self.prefs,
            views: &*self.views,
            edit: if writable { self.edit.as_deref_mut() } else { None },
            revealed: false,
            in_flyout: false,
            pane: self.views.last_pane(),
            facts,
        })
    }

    /// The toolbar, the sidebar and the AI Objectives window.
    fn draw_cards(&mut self, ui: &mut egui::Ui, rects: &PanelRects) {
        let ctx = ui.ctx().clone();
        // The View menu works on the tab's snapshot, which is no part of the
        // level's.
        self.level.page.snapshot = std::mem::take(self.snapshot);
        self.with_cards(&ctx, |cx| {
            draw_toolbar(ui, rects.menus, rects.toolbar, rects.sidebar.page_width, sidebar::REGISTRY, cx);
            // The view card's border, as the other previews' cards: the view
            // sits a pixel inside it, so it never paints over it.
            ui.painter().rect_stroke(rects.card(), f32::from(CARD_RADIUS), egui::Stroke::new(1.0, foundation_group_edge()), egui::StrokeKind::Inside);
            sidebar::draw_sidebar(ui, &rects.sidebar, sidebar::Cards::level(cx.page.game), cx);
        });
        *self.snapshot = std::mem::take(&mut self.level.page.snapshot);
        if let Some(said) = self.level.page.status.take() {
            *self.status = Some(said);
        }
        if !self.level.switching() {
            let mut objectives = self.objectives.take();
            self.with_cards(&ctx, |cx| sidebar::ai_objectives::draw_window(cx, objectives.as_deref_mut()));
            self.objectives = objectives;
        }
    }

    /// The view in `rect`, and what stands over its picture whatever that is
    /// of: the card or ring of a load, a failure, the notes.
    fn draw_view(&mut self, ui: &mut egui::Ui, rect: egui::Rect, frame: PageFrame) -> Pane {
        // Cancel, in a card, puts the level back that a zone switch had left.
        self.announce();
        let pane = self.views.pane(ui, view_rect(self.prefs, rect), LEVEL_PANE);
        let picture = match self.draw_level(ui, &pane, frame) {
            Some(picture) => picture,
            None => self.views.hold(ui, &pane),
        };
        let problem = self.note_problem(ui.ctx(), pane.id);
        self.draw_state(ui, &pane, picture, problem);
        if picture != PanePicture::None && !self.notes.is_empty() {
            let top = (pane.rect.bottom() - STATUS_STRIP_HEIGHT).max(pane.rect.top());
            let line = egui::Rect::from_min_max(egui::pos2(pane.rect.left(), top), pane.rect.max);
            // Over the picture: a line of its own would resize the view with
            // every note that comes and goes.
            ui.painter().rect_filled(line, 0.0, editor_bg());
            if draw_note_line(ui, line.shrink2(egui::vec2(6.0, 0.0)), self.notes).clicked() {
                self.level.reveal(CardId::LOG);
            }
        }
        pane
    }

    /// The level on show: input, gizmo, overlays, picture, sound and texts.
    /// `None`: there is none.
    fn draw_level(&mut self, ui: &mut egui::Ui, pane: &Pane, frame: PageFrame) -> Option<PanePicture> {
        let ctx = ui.ctx().clone();
        let picking = self.level.rows_ready() && self.views.world_shown();
        let read_only = edit::why_not_editable(self.edit.as_deref());
        let page_has_unadopted_zone = self.level.switch.as_ref().is_some_and(|switch| switch.previous.is_some());
        if !picking && self.level.suspend_picking() {
            // The changes that waited for it are taken in now.
            ctx.request_repaint();
        }
        let LevelTab {
            shown, camera, picture, input, gizmo, tools, sidebar, log, cards, live, editor, edits, overlays, hierarchy, palettes, sound, page, ..
        } = &mut *self.level;
        let (shown, camera, level) = (shown.as_mut()?, camera.as_mut()?, live.shown().cloned()?);
        let game = level.level.scenario.game;
        let rules = GameRules::of(Some(game));
        let salt = ("next-host-level-viewport", self.tag.key);
        let response = ui.interact(pane.rect, ui.scope_id().with(salt), egui::Sense::click_and_drag());

        // The selection names rows of the open documents. Where the level on
        // show has other ones it would mark the wrong objects.
        let nothing = Selection::new();
        let named = live.rows_ready();
        let mut view = camera.view(pane.size, rules, self.prefs);
        let folder_hidden = hidden_folder_subjects(&mut page.folder_hidden, hierarchy, &level);
        let markers = analytic_subjects(overlays, &OverlayCx {
            ctx: &ctx,
            game,
            shown: &level,
            world: world_ref(&shown.world),
            live,
            tags: self.tag.tags,
            selection: if named { &editor.selection } else { &nothing },
            hover: editor.hover.filter(|_| named),
            hidden: hierarchy,
            folder_hidden: &folder_hidden,
            view_id: pane.id,
            view: &view,
            pointer: input.pointer_world,
            color: picture.color,
            sound: None,
        });

        // A ray hits what this pane drew last.
        let drawn = self.views.frame(pane.id).filter(|drawn| picking && drawn.world == shown.world.id).cloned();
        let world = world_ref(&shown.world);
        let aim = Aim { level: &level, world, live, markers: &markers, drawn: drawn.as_deref(), snap: OnceCell::new() };

        input.mode = tools.tool_mode();
        let space_claim = gizmo::space_claim(Some(game), input.mode);
        let intents = {
            let selection = if named { &editor.selection } else { &nothing };
            let mut probe = |origin: [f32; 3], direction: [f32; 3]| {
                let hit = aim.hit(origin, direction);
                let object = hit.subject().and_then(|subject| level.index.world_box(world, &subject)).map(|bounds| bounds.center());
                Some(Probe { point: hit.point()?, object })
            };
            let mut items = |ui: &mut egui::Ui, target: &MenuTarget| {
                edit::context_menu_items(ui, edits, selection, Some(game), target.hit.as_ref().map(|hit| hit.point));
            };
            let focus = Focus::of_boxes(selection.iter().filter_map(|subject| subject_box(&level, world, &markers, subject)));
            let mut input_cx = ViewInputCx {
                game: Some(game),
                space_claim,
                focus,
                probe: &mut probe,
                menu_items: if picking { Some(&mut items) } else { None },
            };
            view_input(ui, &response, &Eye { view: &view, pane: *pane }, InputTable::Level, camera, input, self.prefs, &mut input_cx)
        };
        view = camera.view(pane.size, rules, self.prefs);
        let eye = Eye { view: &view, pane: *pane };

        // What was not picked while the rows were others is dropped, never
        // kept for later.
        let mut outputs = Vec::new();
        if picking {
            edit::read_shortcuts(&ctx, &response, edits, Some(game));
            if !intents.is_empty() {
                // The cards, which show what is selected, are drawn already.
                ctx.request_repaint();
            }
            let keyboard = !ctx.egui_wants_keyboard_input() && (response.contains_pointer() || gizmo.drag.is_some());
            for intent in intents {
                // The gizmo and the placement tools take theirs first.
                let mut tab = GizmoTab { editor, edits, palettes, input, sidebar, log, read_only };
                let Some(intent) = with_gizmo(&ctx, &aim, eye, keyboard, &mut tab, |cx| gizmo::route(cx, gizmo, intent, &mut outputs)) else {
                    continue;
                };
                match intent {
                    Intent::Select { pos, op, .. } => {
                        let (origin, direction) = eye.ray(pos);
                        let mesh = aim.mesh(origin, direction);
                        page.picked = mesh.as_ref().map(|hit| describe_pick(&level.level, &world.assets.origins, hit).into());
                        let hit = aim.hit(origin, direction).subject();
                        // While the AI Objectives window picks areas for its
                        // task, a click on one goes to the task, not to the
                        // selection.
                        let areas = &mut cards.area_picking;
                        let area = if areas.armed {
                            let kinds = shown_area_kinds(overlays);
                            area_at(&level.level.scenario.ai, hit, origin, direction, mesh.map(|hit| hit.distance), &kinds, areas.zone)
                        } else {
                            None
                        };
                        match area {
                            Some(area) => areas.clicks.push(area),
                            None => {
                                editor.click(hit, op);
                            }
                        }
                    }
                    Intent::BoxSelect { rect: band, op, finished: true } => {
                        let band = ScreenRect::from_corners(pixel_of(pane, band.min), pixel_of(pane, band.max));
                        // What the hierarchy hides, by its node or its folder, isn't picked.
                        let shown = |subject: &SubjectRef| {
                            !folder_hidden.contains(subject)
                                && !catalog::row_of_subject(game, subject).is_some_and(|row| hierarchy.is_hidden(game, row.key))
                        };
                        let candidates = band_candidates(&level, world, &markers).filter(|(subject, _)| shown(subject));
                        let inside = box_select(&view, band, candidates);
                        editor.apply_box(&inside, op);
                    }
                    Intent::History(HistoryStep::Back) => {
                        editor.back();
                    }
                    Intent::History(HistoryStep::Forward) => {
                        editor.forward();
                    }
                    Intent::ClearSelection => {
                        editor.select(Selection::new());
                    }
                    Intent::ToolClick { mode: ToolMode::Ruler, pos, .. } => {
                        let (origin, direction) = eye.ray(pos);
                        overlays.ruler.click(aim.hit(origin, direction).point());
                    }
                    // A band in flight draws itself. What a tool did not take
                    // of its own clicks and drags has no other use.
                    Intent::BoxSelect { finished: false, .. }
                    | Intent::BoxCancelled
                    | Intent::ToolClick { .. }
                    | Intent::ToolDrag { .. }
                    | Intent::ToolCancelled { .. }
                    | Intent::CreateAt { .. } => {}
                }
            }
            let mut tab = GizmoTab { editor, edits, palettes, input, sidebar, log, read_only };
            with_gizmo(&ctx, &aim, eye, keyboard, &mut tab, |cx| gizmo::frame(cx, gizmo, &mut outputs));
        }
        for output in outputs {
            match output {
                GizmoOutput::Preview(moved) => {
                    let places: Vec<_> = moved.iter().filter_map(|moved| Some((moved.subject, gizmo::pose(&moved.after)?))).collect();
                    live.drag(shown, &places);
                    ctx.request_repaint();
                }
                GizmoOutput::Cancel => live.cancel_drag(shown),
                // The edit it asked for is in the queue. What was dragged
                // stays where it is until the documents say the same.
                GizmoOutput::Settled => {}
            }
        }

        let overlay_cx = OverlayCx {
            ctx: &ctx,
            game,
            shown: &level,
            world: world_ref(&shown.world),
            live,
            tags: self.tag.tags,
            selection: if named { &editor.selection } else { &nothing },
            hover: editor.hover.filter(|_| named),
            hidden: hierarchy,
            folder_hidden: &folder_hidden,
            view_id: pane.id,
            view: &view,
            pointer: input.pointer_world,
            color: picture.color,
            // The mixer works out the details as long as somebody asks.
            sound: if overlays.is_on(SCENE_SOUND_OWNERS) { sound.view(&ctx) } else { None },
        };
        let lines = frame_overlay(overlays, &overlay_cx);
        let overlay = overlay_input(overlays, &overlay_cx, &lines, None);
        let labels = self.views.feedback(pane.id).and_then(|feedback| label_request(overlays, &overlay_cx, &lines, feedback));
        let hidden = hierarchy.hidden_types(game);
        if *page.hidden != *hidden {
            page.hidden = hidden.into();
        }
        let only = without_hidden_folders(&mut page.folder_only, only_selected(overlays, &overlay_cx), (hierarchy, &folder_hidden), &level, &page.hidden);
        let asked = Asked {
            pane: pane.id,
            view,
            picture: picture.clone(),
            overlay: overlay.revision,
            labels: labels.as_ref().map(|labels| labels.key),
            hidden: Arc::clone(&page.hidden),
            only: only.clone(),
        };
        let changed = !page.asked.contains(&asked);
        let content = ViewContent::World(WorldView {
            world: &mut shown.world,
            moments: frame.moments,
            input: ViewInput {
                view,
                layers: picture.layers,
                color: picture.color,
                all_clusters: picture.all_clusters,
                app_frame: frame.number,
                overlay,
                labels,
                hidden: Arc::clone(&page.hidden),
                only,
                studio: None,
            },
            pace: Pace::MovingLevel,
            changed,
            sound: Some(&mut *sound),
        });
        let stands = self.views.show(ui, pane, content);
        page.asked.retain(|before| before.pane != asked.pane && self.views.frame(before.pane).is_some());
        page.asked.push(asked);

        if frame.first
            && !page_has_unadopted_zone
            && self.views.world_shown()
            && let ViewCamera::Fly(camera) = &*camera
        {
            let passed: f32 = frame.moments.iter().map(|moment| moment.dt).sum();
            sound.publish(&ctx, &SoundView {
                kit: self.tag.tags,
                key: PlaybackKey { kit: self.tag.kit, key: self.tag.key.to_owned() },
                title: self.tag.display_path,
                world: shown.world.id,
                level: shown.level.as_ref(),
                states: &shown.world.objects,
                effects: Some(&shown.world.sim.effects.started),
                moments: &frame.moments,
                paused: self.clock.is_paused(),
                listener: listener_at(camera),
                reach: flight_reach(camera.speed, passed.max(ctx.input(|input| input.stable_dt))),
                focused: self.edit.as_ref().is_some_and(|edit| edit.sound.has_focus),
                clips: &[],
            });
            self.notes.set(NoteSource::Sound, sound.notes());
        }

        // Everything from here on is painted over the picture, and what
        // belongs to this level only over a picture of it.
        draw_view_marks(ui, pane.rect, input, space_claim);
        if stands == PanePicture::Current {
            if picking {
                let aim = Aim { level: &level, world: world_ref(&shown.world), live, markers: &markers, drawn: None, snap: OnceCell::new() };
                let mut tab = GizmoTab { editor, edits, palettes, input, sidebar, log, read_only };
                with_gizmo(&ctx, &aim, eye, false, &mut tab, |cx| gizmo::draw(ui, cx, gizmo));
            }
            draw_labels(ui, &eye, pane.id, overlays, &lines);
            let start = self.views.frame(pane.id).and_then(|frame| frame.visible.start);
            if start.is_none() && !picture.all_clusters && matches!(game, GameId::HaloCe | GameId::Halo2) {
                centre_note(ui, pane.rect, NO_CLUSTER_NOTE, ui.visuals().weak_text_color());
            }
        }
        if self.snapshot.draws_pane(pane.id) {
            let see_through = overlays.state.see_through;
            let snapshot = &mut *self.snapshot;
            self.views.report(pane.id, |report| snapshot.write_texts(&ctx, snapshot_texts(&lines, see_through, &report.labels, view.position)));
        }
        Some(stands)
    }

    /// Put what the renderer says of the level on show on the note line, and
    /// once in the log.
    fn note_problem(&mut self, ctx: &egui::Context, pane: ViewId) -> Option<ViewProblem> {
        let world = self.level.shown.as_ref().map(|shown| shown.world.id);
        let problem = world.and_then(|world| problem_of(self.views, pane, world));
        self.notes.set(NoteSource::Frame, problem.as_ref().map(|problem| {
            let level = match problem {
                ViewProblem::Partial(_) => NoteLevel::Partial,
                ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_) => NoteLevel::NotDrawn,
            };
            Note { level, text: problem_text(problem).into() }
        }));
        if let Some(ViewProblem::Partial(why) | ViewProblem::Fatal(why) | ViewProblem::OutOfMemory(why)) = &problem
            && !self.level.page.problems.contains(why)
        {
            self.level.page.problems.push(why.clone());
            let now = ctx.input(|input| input.time);
            self.level.log(now, LogLevel::Error, format!("the level is not fully drawn: {why}"));
        }
        problem
    }

    /// Why there is no picture, or an old one: a failure with Retry, the card
    /// of a load, the ring over a picture that is being replaced.
    fn draw_state(&mut self, ui: &mut egui::Ui, pane: &Pane, picture: PanePicture, problem: Option<ViewProblem>) {
        let rect = pane.rect;
        // A load on its way is the answer to it.
        let problem = problem.filter(|_| self.level.job.is_none());
        let failed = self.level.failed.clone().or_else(|| failure_of(problem, picture));
        if let Some(why) = failed {
            let mut at = rect;
            if picture != PanePicture::None {
                at.max.y = at.max.y.min(at.min.y + FAILURE_BAND);
            }
            if draw_failure(ui, at, &why) {
                let cx = LevelPageCx { ctx: ui.ctx(), tag: &self.tag, owner: self.views.owner() };
                self.level.retry(&cx);
                ui.ctx().request_repaint();
            }
        } else if picture == PanePicture::None {
            let (progress, since) = match (&self.level.job, &self.level.page.loading) {
                (Some(job), _) => (Arc::clone(job.progress()), job.since()),
                (None, Some((progress, since))) => (Arc::clone(progress), *since),
                (None, None) => (Arc::default(), ui.input(|input| input.time)),
            };
            if self.level.job.is_none() && let Some(shown) = &self.level.shown {
                let gate = self.views.report(pane.id, |report| (report.world == Some(shown.world.id)).then_some(report.gate)).flatten().unwrap_or_default();
                super::present::draw_building_card(ui, rect, BUILDING_TITLE, gate, since);
            } else {
                draw_loading_card(ui, rect, LOADING_TITLE, &progress, since);
            }
        } else if picture == PanePicture::Held || self.level.job.is_some() || self.level.switching() {
            draw_reload_ring(ui, rect);
        }
    }

    /// The status strip: Sapien's readouts and what the last click hit, or
    /// how to move while there is no level.
    fn draw_strip(&mut self, ui: &mut egui::Ui, rect: egui::Rect, pane: &Pane) {
        if rect.height() < 1.0 || rect.width() < 1.0 {
            return;
        }
        // The card's footer, as the other previews' footers.
        let painter = ui.painter_at(rect);
        let corners = egui::CornerRadius { sw: CARD_RADIUS, se: CARD_RADIUS, ..Default::default() };
        painter.rect_filled(rect, corners, crate::app::ui_kit::style::foundation_section_bar());
        painter.hline(rect.x_range(), rect.top() + 0.5, egui::Stroke::new(1.0, foundation_group_edge()));
        let switching = self.level.switching();
        let LevelTab { shown, camera, input, editor, page, .. } = &mut *self.level;
        let (Some(shown), Some(ViewCamera::Fly(camera))) = (shown, camera) else {
            let hint = if switching { LOADING_TITLE } else { BINDINGS_HINT };
            let at = rect.left_center() + egui::vec2(10.0, 0.0);
            painter.text(at, egui::Align2::LEFT_CENTER, hint, egui::FontId::proportional(12.0), ui.visuals().weak_text_color());
            return;
        };
        let shown = &*shown;
        let camera_bsp = self
            .views
            .frame(pane.id)
            .filter(|frame| frame.world == shown.world.id)
            .and_then(|frame| frame.visible.start)
            .and_then(|start| shown.level.as_ref()?.scenario.bsps.get(usize::from(start.bsp))?.structure.as_ref())
            .map(|structure| structure.path.rsplit('\\').next().unwrap_or(&structure.path));
        let values = StripValues {
            game: self.tag.game,
            camera,
            size: pane.size,
            camera_bsp,
            selected: Some(editor.selection.len()),
            note: if switching { Some(LOADING_TITLE) } else { page.picked.as_deref() },
        };
        draw_status_strip(ui, rect.shrink2(egui::vec2(4.0, 1.0)), input, self.prefs, &values);
    }

    /// Do what the keys pressed in the view asked of the page.
    fn take_actions(&mut self, ctx: &egui::Context, now: f64) {
        for said in std::mem::take(&mut self.level.input.said) {
            self.level.log(now, LogLevel::Info, said);
        }
        let actions = std::mem::take(&mut self.level.input.actions);
        if actions.is_empty() {
            return;
        }
        // The toolbar and the cards of this frame are drawn.
        ctx.request_repaint();
        for action in actions {
            match action {
                Action::Mode(mode) => {
                    self.level.tools.set_tool_mode(mode);
                }
                Action::SwitchZoneSet => {
                    self.level.reveal(CardId::LEVEL);
                    sidebar::level::open_picker(self.level);
                }
                Action::EditTypes => self.level.reveal(sidebar::palettes::PALETTES),
                Action::EncounterLabels => {
                    if self.tag.game == Some(GameId::HaloCe) {
                        toggle_encounter_labels(&mut self.level.overlays.state);
                    }
                }
                // Done by the view itself.
                Action::SpeedDown
                | Action::SpeedUp
                | Action::SnapCamera
                | Action::FrameSelection
                | Action::History(_)
                | Action::Help
                | Action::Escape => {}
            }
        }
    }

    /// A card that was asked for, and an edit that was queued, wait for the
    /// next drawing; an edit that waits for a tag to be read, for a few more.
    fn ask_for_the_next_frame(&mut self, ctx: &egui::Context) {
        let queued = self.level.edits.has_pending();
        let waited = std::mem::replace(&mut self.level.page.queued, queued);
        if self.level.sidebar.reveal.is_some() || (queued && !waited) {
            ctx.request_repaint();
        } else if queued {
            pace(ctx, Pace::Waiting);
        }
    }
}

/// The problem that needs the failure card. After a fatal one the picture
/// never changes again, whatever the camera does, so its Retry is there over
/// the world's own last picture too.
fn failure_of(problem: Option<ViewProblem>, picture: PanePicture) -> Option<String> {
    match problem? {
        ViewProblem::Fatal(why) => Some(why),
        // It is tried again by itself, and an old picture stands meanwhile.
        ViewProblem::OutOfMemory(why) => (picture == PanePicture::None).then_some(why),
        ViewProblem::Partial(_) => None,
    }
}

/// What a ray through the pane meets, and where the things stand that the
/// gizmo moves.
struct Aim<'a> {
    level: &'a ShownLevel,
    world: WorldRef<'a>,
    live: &'a LiveSync,
    /// The elements without a mesh that can be picked.
    markers: &'a [AnalyticSubject],
    /// The frame a ray is cast into. `None`: it hits nothing.
    drawn: Option<&'a ViewFrame>,
    /// Filled when a drag first snaps to a marker.
    snap: OnceCell<SnapTargets>,
}

impl Aim<'_> {
    fn hit(&self, origin: [f32; 3], direction: [f32; 3]) -> SubjectPick {
        match self.drawn {
            Some(drawn) => pick_subject(self.level, self.world, drawn, self.markers, origin, direction),
            None => SubjectPick::Nothing,
        }
    }

    /// The triangle hit, whatever it belongs to.
    fn mesh(&self, origin: [f32; 3], direction: [f32; 3]) -> Option<PickHit> {
        let drawn = self.drawn?;
        pick_frame(self.world, drawn, origin, direction)
    }

    /// Where `subject` stands: a placement as the document has it, unsaved
    /// edits and all, a marker as it is drawn.
    fn transform(&self, subject: &SubjectRef) -> Option<SubjectTransform> {
        match self.live.pose_of(subject) {
            Some(pose) => Some(gizmo::pose_transform(self.level.level.scenario.family, pose)),
            None => gizmo::level_transform(&self.level.level, &self.level.index, self.markers, subject),
        }
    }
}

/// The parts of the tab the gizmo and the placement tools write.
struct GizmoTab<'a> {
    editor: &'a mut EditorTabState,
    edits: &'a mut EditRequests,
    palettes: &'a PaletteState,
    input: &'a mut ViewportState,
    sidebar: &'a mut SidebarState,
    log: &'a mut ScenarioLog,
    /// Why nothing can be written, if so.
    read_only: Option<&'static str>,
}

/// Run `run` with the gizmo's view of the pane. `keyboard`: the view has it.
fn with_gizmo<R>(ctx: &egui::Context, aim: &Aim<'_>, eye: Eye<'_>, keyboard: bool, tab: &mut GizmoTab<'_>, run: impl FnOnce(&mut GizmoCx<'_>) -> R) -> R {
    let scenario = &aim.level.level.scenario;
    let mode = tab.input.mode;
    let transform_of = |subject: &SubjectRef| aim.transform(subject);
    let read_only = tab.read_only;
    let why_fixed = |subjects: &[SubjectRef]| match read_only {
        Some(why) => vec![Some(why.to_owned()); subjects.len()],
        None => why_not_moved(scenario, subjects),
    };
    let collision = gizmo::level_collision(&aim.level.level);
    let mut hit = |origin: [f32; 3], direction: [f32; 3]| {
        let hit = aim.hit(origin, direction);
        Some((hit.subject(), hit.point()?))
    };
    let snap = || aim.snap.get_or_init(|| gizmo::snap_targets(aim.level, aim.world, aim.markers));
    run(&mut GizmoCx {
        ctx,
        game: Some(scenario.game),
        family: scenario.family,
        eye,
        mode,
        editor: tab.editor,
        edits: tab.edits,
        palettes: tab.palettes,
        input: tab.input,
        sidebar: tab.sidebar,
        log: tab.log,
        transform_of: &transform_of,
        why_fixed: &why_fixed,
        collision: &collision,
        pick: &mut hit,
        snap: &snap,
        keyboard,
    })
}

/// What the renderer says of `world` in `pane`: not of the one before it.
/// The slots the view draws, with the Hierarchy's hidden folders taken out:
/// from what Only Selected leaves, or else from every placement the hidden
/// types leave. Kept in `kept` while what it is made from stays the same.
/// The placements in `hierarchy`'s hidden folders (or folders under them),
/// worked out once while the level and the hidden folders stay the same.
fn hidden_folder_subjects(kept: &mut Option<FolderHidden>, hierarchy: &HierarchyState, level: &ShownLevel) -> Arc<HashSet<SubjectRef>> {
    if hierarchy.hidden_folders.is_empty() {
        *kept = None;
        static NONE: std::sync::OnceLock<Arc<HashSet<SubjectRef>>> = std::sync::OnceLock::new();
        return Arc::clone(NONE.get_or_init(Default::default));
    }
    if let Some(kept) = kept.as_ref().filter(|kept| kept.generation == level.generation && kept.folders == hierarchy.hidden_folders) {
        return Arc::clone(&kept.subjects);
    }
    let subjects: Arc<HashSet<SubjectRef>> = Arc::new(hierarchy.hidden_subjects(&level.level.scenario).into_iter().collect());
    *kept = Some(FolderHidden { generation: level.generation, folders: hierarchy.hidden_folders.clone(), subjects: Arc::clone(&subjects) });
    subjects
}

fn without_hidden_folders(
    kept: &mut Option<FolderOnly>,
    only: Option<Arc<[u32]>>,
    (hierarchy, folder_hidden): (&HierarchyState, &HashSet<SubjectRef>),
    level: &ShownLevel,
    types: &Arc<[ObjectType]>,
) -> Option<Arc<[u32]>> {
    if hierarchy.hidden_folders.is_empty() {
        *kept = None;
        return only;
    }
    let same = |a: &Option<Arc<[u32]>>, b: &Option<Arc<[u32]>>| match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    };
    if let Some(kept) = kept.as_ref().filter(|kept| {
        kept.generation == level.generation && kept.folders == hierarchy.hidden_folders && Arc::ptr_eq(&kept.types, types) && same(&kept.from, &only)
    }) {
        return Some(Arc::clone(&kept.slots));
    }
    let model = &level.level.scenario;
    let out: HashSet<u32> = folder_hidden.iter().flat_map(|subject| level.index.instances_of(subject)).copied().collect();
    let mut slots: Vec<u32> = match &only {
        Some(only) => only.iter().copied().filter(|slot| !out.contains(slot)).collect(),
        None => model
            .placements
            .living()
            .filter(|(_, placement)| !types.contains(&placement.kind))
            .flat_map(|(_, placement)| level.index.instances_of(&SubjectRef::of_placement(placement)))
            .copied()
            .filter(|slot| !out.contains(slot))
            .collect(),
    };
    slots.sort_unstable();
    slots.dedup();
    let slots: Arc<[u32]> = slots.into();
    *kept = Some(FolderOnly { generation: level.generation, folders: hierarchy.hidden_folders.clone(), types: Arc::clone(types), from: only, slots: Arc::clone(&slots) });
    Some(slots)
}

fn problem_of(views: &ViewHost, pane: ViewId, world: WorldId) -> Option<ViewProblem> {
    views.report(pane, |report| report.problem.clone().filter(|_| report.world == Some(world))).flatten()
}

fn world_ref(world: &RenderWorld) -> WorldRef<'_> {
    WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects }
}

/// `at`, a place in egui's points, in the pixels the pane is drawn with.
fn pixel_of(pane: &Pane, at: egui::Pos2) -> [f32; 2] {
    let from = (at - pane.rect.min) / pane.rect.size();
    [from.x * pane.size[0] as f32, from.y * pane.size[1] as f32]
}

fn listener_at(camera: &FlyingCamera) -> ListenerState {
    let at = camera.position;
    ListenerState { position: [at.x, at.y, at.z], forward: camera.forward(), up: camera.up(), velocity: [0.0; 3], scale: 1.0 }
}

/// How far the camera may get in `seconds` without having jumped: twice the
/// way it flies at its fastest.
fn flight_reach(speed: f32, seconds: f32) -> f32 {
    speed.max(1.0) * FASTEST_FLIGHT * seconds.max(LEAST_FLIGHT_SECONDS) * 2.0 + 1.0
}

/// The labels over the picture, for a snapshot of it: those near enough, and
/// without see-through overlays those the renderer has seen.
fn snapshot_texts<'a>(
    frame: &'a FrameOverlay,
    see_through: bool,
    answers: &'a [LabelVisibility],
    eye: [f32; 3],
) -> impl Iterator<Item = ([f32; 3], &'a str, egui::Color32)> + 'a {
    let seen = move |at: [f32; 3]| answers.iter().any(|answer| answer.anchors.iter().zip(&answer.visible).any(|(anchor, visible)| *visible && *anchor == at));
    let kept: &[_] = if frame.labels { &frame.kept } else { &[] };
    kept.iter()
        .flat_map(|kept| kept.labels.iter())
        .filter(move |label| length(minus(label.at, eye)) <= MAX_LABEL_DISTANCE && (see_through || seen(label.at)))
        .map(|label| {
            let [r, g, b, a] = label.color;
            (label.at, label.text.as_str(), egui::Color32::from_rgba_unmultiplied(r, g, b, a))
        })
}

fn centre_note(ui: &egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) {
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), color);
}

/// The name of a zone-set or BSP choice.
pub(in crate::app) fn selection_label(level: &Level, selection: BspSelection) -> String {
    selection_text(selection, selection.name(&level.scenario).unwrap_or_default())
}

fn selection_text(selection: BspSelection, name: &str) -> String {
    let mut label = match selection {
        BspSelection::ZoneSet(i) => format!("Zone set {i}"),
        BspSelection::SingleBsp(i) => format!("BSP {i}"),
    };
    if !name.is_empty() {
        label.push_str(": ");
        label.push_str(name);
    }
    label
}

/// What a pick names, for the strip.
fn describe_pick(level: &Level, origins: &SceneOrigins, picked: &PickHit) -> String {
    let cluster = picked.cluster.map_or("no cluster".to_owned(), |c| format!("cluster {} of BSP {}", c.cluster, c.bsp));
    let what = match picked.origin {
        InstanceOrigin::Cluster { .. } => "the cluster's own mesh".to_owned(),
        InstanceOrigin::Instance { bsp, index } => {
            let name = level.bsp(bsp).and_then(|bsp| bsp.structure.instances.get(usize::from(index))).map_or("", |instance| &instance.name);
            if name.is_empty() { format!("instance {index}") } else { format!("instance {index} '{name}'") }
        }
        // A layer drawable (object, decal, decorator, water): its material
        // is not a BSP's, so it is named by its layer and pick id.
        InstanceOrigin::Layer { layer, pick } => {
            let name = origins.layers.get(usize::from(layer)).copied().unwrap_or("layer");
            return format!("{cluster} · {name} · {:?}", pick.decode());
        }
    };
    let number = picked.material.0;
    let material = origins
        .materials
        .get(number as usize)
        .copied()
        .flatten()
        .and_then(|(bsp, local)| level.bsp(bsp)?.structure.materials.get(usize::from(local)))
        .map_or_else(|| format!("material {number}"), |material| material.path.clone());
    format!("{cluster} · {what} · mesh {} part {} · {material}", picked.mesh.mesh, picked.part)
}

/// The area kinds the view draws: what a click can pick for the AI
/// Objectives window.
fn shown_area_kinds(overlays: &OverlayTab) -> Vec<AreaKind> {
    let state = overlays.area_zone.applied(&overlays.state);
    if state.is_on(&AREAS) {
        return vec![AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial];
    }
    [(&AREAS_GROUND, AreaKind::Ground), (&AREAS_VEHICLE, AreaKind::Vehicle), (&AREAS_AERIAL, AreaKind::Aerial)]
        .into_iter()
        .filter(|(overlay, _)| state.is_on(overlay))
        .map(|(_, kind)| kind)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_debug::OverlayPiece;
    use blam_render::render::render_debug_commands::{KeptOverlay, LabelRole, WorldLabel};
    use blam_sim::tag_files::test_kits;

    #[test]
    fn the_page_is_the_toolbar_over_the_view_and_its_strip_beside_the_sidebar() {
        let page = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(1400.0, 800.0));
        let rects = page_rects(&mut SidebarState::default(), Some(GameId::Halo3), page);
        assert_eq!((rects.menus.min, rects.menus.width()), (page.min, page.width()), "the menus span the page's top");
        assert_eq!(rects.menus.height(), MENU_STRIP_HEIGHT);
        assert_eq!(rects.toolbar.height(), TOOLBAR_HEIGHT);
        assert_eq!(rects.view.top(), rects.toolbar.bottom());
        assert_eq!(rects.view.bottom(), rects.strip.top());
        assert_eq!(rects.strip.height(), STATUS_STRIP_HEIGHT);
        assert_eq!(rects.strip.bottom(), page.bottom() - 1.0, "a pixel short, so its border shows");
        assert_eq!((rects.view.left(), rects.view.right()), (rects.strip.left() + 1.0, rects.strip.right() - 1.0), "inside the card's border");
        let side = rects.sidebar.column(sidebar::Side::Right).expect("the sidebar");
        assert!(!side.folded);
        assert_eq!(side.rect.width(), sidebar::DEFAULT_WIDTH);
        assert_eq!(side.rect.top(), rects.toolbar.top(), "the sidebar starts level with the view's card, under the menus");
        assert_eq!(rects.view.right() + 1.0, side.handle.left());
        let left = rects.sidebar.column(sidebar::Side::Left).expect("the Hierarchy's pane");
        let (pane, handle) = (left.rect, left.handle);
        assert_eq!((pane.left(), pane.top()), (page.left(), rects.toolbar.top()));
        assert_eq!(rects.toolbar.left(), handle.right(), "the card spans the view, between the panes");
        // Control: a laptop-narrow page folds the sidebar to the rail and
        // gives the view the room.
        let narrow = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 800.0));
        let rects = page_rects(&mut SidebarState::default(), Some(GameId::Halo3), narrow);
        assert!(rects.sidebar.column(sidebar::Side::Right).is_some_and(|side| side.folded));
        let pane = rects.sidebar.column(sidebar::Side::Left).expect("the Hierarchy's pane").rect;
        assert_eq!(
            rects.view.width() + 2.0,
            800.0 - pane.width() - sidebar::LEFT_LIMITS.gap - crate::app::ui_kit::dock::TAB_RAIL_WIDTH - sidebar::LIMITS.gap
        );
    }

    /// A scenario's tab as the editor hosts it: a header over the panel,
    /// both in the tag page's vertical scroll area (`shell::tag_tiles`),
    /// on a laptop-short screen. No renderer, so the level never loads: the
    /// view, toolbar, sidebar and strip all draw.
    struct PageRig {
        ctx: egui::Context,
        time: f64,
        tag: Arc<TagFile>,
        tags: TagKit,
        level: LevelTab,
        views: ViewHost,
        clock: PreviewClock,
        notes: Notes,
        snapshot: SnapshotPhase,
        status: Option<Status>,
        prefs: ViewportPrefs,
    }

    /// What one pass of [`PageRig`] saw.
    struct PagePass {
        output: egui::FullOutput,
        /// The tag page's scroll offset.
        offset: f32,
        /// The header's top.
        header_top: f32,
        /// The space the panel was given, and the page's bottom once drawn.
        given: egui::Rect,
        drawn_bottom: f32,
    }

    const PAGE_SCREEN: egui::Vec2 = egui::vec2(1400.0, 330.0);

    impl PageRig {
        fn new() -> PageRig {
            let scenario = || TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc").join("scenario.json")).unwrap();
            PageRig {
                ctx: egui::Context::default(),
                time: 0.0,
                tag: Arc::new(scenario()),
                tags: test_kits::documents(GameId::Halo3, vec![(b"scnr", "levels\\test\\page", scenario())]),
                level: LevelTab::default(),
                views: ViewHost::default(),
                clock: PreviewClock::default(),
                notes: Notes::default(),
                snapshot: SnapshotPhase::default(),
                status: None,
                prefs: ViewportPrefs::default(),
            }
        }

        fn pass(&mut self, events: Vec<egui::Event>) -> PagePass {
            self.time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, PAGE_SCREEN)),
                time: Some(self.time),
                events,
                ..egui::RawInput::default()
            };
            let PageRig { ctx, tag, tags, level, views, clock, notes, snapshot, status, prefs, .. } = self;
            let (mut offset, mut header_top) = (0.0, 0.0);
            let (mut given, mut drawn_bottom) = (egui::Rect::NOTHING, 0.0);
            let output = crate::app::run_ui_test(ctx, raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let scrolled = crate::app::ScrollArea::vertical()
                        .id_salt("page_rig_tag_tile")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            header_top = ui.label("Scenario header").rect.top();
                            given = egui::Rect::from_min_size(ui.cursor().min, ui.available_size());
                            let mut page = LevelPage {
                                tag: PanelTag {
                                    kit: KitId(0),
                                    key: "levels\\test\\page.scenario",
                                    display_path: "levels/test/page.scenario",
                                    tag,
                                    stamp: ContentStamp { document: 1, revision: 0 },
                                    tags,
                                    game: Some(GameId::Halo3),
                                },
                                level,
                                views,
                                clock,
                                notes,
                                snapshot,
                                status,
                                prefs,
                                edit: None,
                                objectives: None,
                            };
                            in_page(ui, |ui, area| page.draw(ui, area));
                            drawn_bottom = ui.min_rect().bottom();
                        });
                    offset = scrolled.state.unclamped_offset().y;
                });
            });
            PagePass { output, offset, header_top, given, drawn_bottom }
        }

        /// The pointer rests at `pos`, a trackpad scrolls there, and the
        /// smoothed tail and any bounce play out. Every pass after the rest.
        fn scroll_at(&mut self, pos: egui::Pos2, delta: egui::Vec2) -> Vec<PagePass> {
            self.pass(vec![egui::Event::PointerMoved(pos)]);
            self.pass(vec![egui::Event::PointerMoved(pos)]);
            let mut passes = Vec::new();
            for _ in 0..4 {
                passes.push(self.pass(vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Trackpad,
                    modifiers: egui::Modifiers::NONE,
                }]));
            }
            for _ in 0..40 {
                passes.push(self.pass(Vec::new()));
            }
            passes
        }
    }

    /// The first text the pass painted inside `rect`.
    fn first_text_in(output: &egui::FullOutput, rect: egui::Rect) -> Option<(String, egui::Rect)> {
        crate::app::painted_texts(output).into_iter().find(|(_, at)| rect.contains(at.center()))
    }

    #[test]
    fn the_panel_takes_exactly_the_rest_of_the_page() {
        let mut rig = PageRig::new();
        rig.pass(Vec::new());
        let pass = rig.pass(Vec::new());
        assert!(pass.given.height() < 360.0, "the rig's page is laptop-short: {:?}", pass.given);
        assert!((pass.drawn_bottom - pass.given.bottom()).abs() < 0.5, "the panel ends where the page does: {} against {}", pass.drawn_bottom, pass.given.bottom());
        assert_eq!(pass.offset, 0.0);
    }

    #[test]
    fn a_trackpad_scroll_over_the_view_leaves_the_page_still_and_one_over_the_cards_scrolls_them() {
        let mut rig = PageRig::new();
        rig.pass(Vec::new());
        let first = rig.pass(Vec::new());
        let rects = page_rects(&mut SidebarState::default(), Some(GameId::Halo3), egui::Rect::from_min_max(first.given.min, egui::pos2(first.given.max.x, first.drawn_bottom)));
        let side = rects.sidebar.column(sidebar::Side::Right).expect("the sidebar");
        assert!(!side.folded, "the rig's page is wide enough for the card column");
        let header_top = first.header_top;

        // Over the view: the page neither scrolls nor rubber-bands, and the
        // header stays where it was.
        for (i, pass) in rig.scroll_at(rects.view.center(), egui::vec2(0.0, -120.0)).iter().enumerate() {
            assert_eq!(pass.offset, 0.0, "pass {i}: the tag page scrolled under the view");
            assert_eq!(pass.header_top, header_top, "pass {i}: the header moved");
        }

        // Control: a scroll over a card scrolls its body, and still not the
        // page: the Log's, filled, as no level loads here to fill the other
        // tabs. It sits at its newest line, so the scroll goes back up and
        // its first text drops.
        for line in 0..80 {
            rig.level.log.push(sidebar::log::LogLine { time: 0.0, level: LogLevel::Info, text: format!("line {line}") });
        }
        rig.level.sidebar.show_tab(sidebar::Cards::level(Some(GameId::Halo3)), sidebar::CardId::LOG.0, f32::INFINITY);
        rig.pass(Vec::new());
        let content = crate::app::ui_kit::dock::tab_content_rect_at(side.rect, crate::app::ui_kit::dock::RailEdge::Left);
        let side = egui::Rect::from_min_max(content.min + egui::vec2(0.0, 56.0), content.max);
        let before = rig.pass(Vec::new());
        let (text, _) = first_text_in(&before.output, side).expect("the card paints text");
        let at = crate::app::text_rect(&before.output, &text).expect("the card's text is painted");
        let passes = rig.scroll_at(side.center(), egui::vec2(0.0, 120.0));
        for (i, pass) in passes.iter().enumerate() {
            assert_eq!(pass.offset, 0.0, "pass {i}: the tag page scrolled under the cards");
            assert_eq!(pass.header_top, header_top, "pass {i}: the header moved");
        }
        // Its rows are drawn only while in view: the first in view now is an
        // older line.
        let (after, _) = first_text_in(&passes.last().unwrap().output, side).expect("the card still paints text");
        assert_ne!(after, text, "the card scrolled: {text:?} at {} is still first", at.top());
    }

    /// Without a level there is nothing to look at: the page says why, and
    /// offers to try again.
    #[test]
    fn a_page_without_a_renderer_says_why_there_is_no_level() {
        let mut rig = PageRig::new();
        rig.pass(Vec::new());
        let pass = rig.pass(Vec::new());
        let texts = crate::app::painted_texts(&pass.output);
        assert!(texts.iter().any(|(text, _)| text.starts_with("Could not load this")), "{texts:?}");
        assert!(texts.iter().any(|(text, _)| text == "Retry"), "{texts:?}");
        assert!(rig.level.job.is_none() && rig.level.shown.is_none());
    }

    /// A snapshot has the labels that are on screen: near ones the renderer
    /// has seen, and with see-through overlays the covered ones too.
    #[test]
    fn a_snapshot_has_the_labels_of_the_picture() {
        let label = |x: f32, text: &str| WorldLabel { at: [x, 0.0, 0.0], text: text.to_owned(), color: [255; 4], role: LabelRole::Name, subject: None };
        let kept = KeptOverlay {
            piece: OverlayPiece { lines: Arc::default(), see_through: false },
            labels: [label(1.0, "seen"), label(2.0, "covered"), label(MAX_LABEL_DISTANCE + 1.0, "far")].into(),
            markers: Arc::from([]),
        };
        let frame = FrameOverlay { kept: vec![Arc::new(kept)], labels: true };
        let answers = [LabelVisibility { key: 1, anchors: [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]].into(), visible: vec![true, false] }];
        let names = |frame: &FrameOverlay, see_through: bool| -> Vec<String> {
            snapshot_texts(frame, see_through, &answers, [0.0; 3]).map(|(_, text, _)| text.to_owned()).collect()
        };
        assert_eq!(names(&frame, false), ["seen"]);
        assert_eq!(names(&frame, true), ["seen", "covered"]);
        assert!(names(&FrameOverlay { labels: false, ..frame }, true).is_empty(), "labels are off");
    }

    /// A world that broke while it was on show leaves its last picture for
    /// good, so the card with Retry has to come over that one too.
    #[test]
    fn a_broken_world_offers_retry_over_its_own_picture() {
        let why = || "it broke".to_owned();
        for picture in [PanePicture::None, PanePicture::Held, PanePicture::Current] {
            assert_eq!(failure_of(Some(ViewProblem::Fatal(why())), picture), Some(why()), "{picture:?}");
            assert_eq!(failure_of(Some(ViewProblem::Partial(why())), picture), None, "{picture:?}");
        }
        assert_eq!(failure_of(Some(ViewProblem::OutOfMemory(why())), PanePicture::None), Some(why()));
        assert_eq!(failure_of(Some(ViewProblem::OutOfMemory(why())), PanePicture::Current), None);
        assert_eq!(failure_of(None, PanePicture::Current), None);
    }

    #[test]
    fn a_choice_is_named_by_kind_index_and_name() {
        assert_eq!(selection_text(BspSelection::ZoneSet(2), "opening"), "Zone set 2: opening");
        assert_eq!(selection_text(BspSelection::SingleBsp(0), ""), "BSP 0");
    }

    #[test]
    fn only_a_scenario_is_drawn() {
        let scnr = u32::from_be_bytes(*b"scnr");
        assert!(is_scenario(scnr, Some("scenario")));
        assert!(is_scenario(scnr, None));
        assert!(!is_scenario(u32::from_be_bytes(*b"sbsp"), Some("scenario_structure_bsp")));
        assert!(!is_scenario(u32::from_be_bytes(*b"hlmt"), Some("model")));
        assert!(!is_scenario(scnr, Some("something_else")));
    }

    #[test]
    fn a_scenario_path_loses_its_extension_and_takes_backslashes() {
        assert_eq!(scenario_path("levels/multi/guardian/guardian.scenario"), "levels\\multi\\guardian\\guardian");
        assert_eq!(scenario_path("levels\\a\\b.scenario"), "levels\\a\\b");
        // Only the scenario extension goes: a dotted name keeps its dot.
        assert_eq!(scenario_path("levels/a/b.v2"), "levels\\a\\b.v2");
    }
}
