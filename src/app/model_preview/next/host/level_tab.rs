//! What a scenario's preview keeps ([`LevelTab`]): the level on show, the one on its way, the camera, what the user chose of the picture, and the state
//! of the toolbar, the sidebar, the editor and the sound.
//!
//! One value per tab. It is made when the level page is first drawn and goes with the tab, so nothing here has to be found by the tab's name, locked, or
//! cleared when a tab closes. The page borrows single fields of it side by side; how a level gets in and out is in [`super::level_load`].

use std::sync::Arc;

use blam_render::main::preview_load::{LoadProgress, LoadedPreview};
use blam_render::render::render_debug_structure::DebugColor;
use blam_render::render::render_layer_filter::{AvailableLayers, LevelLayers};
use blam_render::render::views::render_view_frame::{OwnerId, ViewId};
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::render::render_view::View;
use blam_sim::scenario::scenario::ZoneSet;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::LoadedLevel;
use eframe::egui;

use super::gizmo::GizmoState;
use super::input::ViewportState;
use super::panel::PanelTag;
use super::sidebar::hierarchy::HierarchyState;
use super::sidebar::log::{LogLine, ScenarioLog};
use super::sidebar::palettes::PaletteState;
use super::sidebar::{CardId, CardStates, LogLevel, SidebarState};
use super::toolbar::{EditDialogs, ToolbarState};
use crate::app::audio::publisher::SceneSound;
use crate::app::model_preview::load::job::LoadJob;
use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::editor::edit::EditRequests;
use crate::app::model_preview::next::editor::facts::SelectionFacts;
use crate::app::model_preview::next::editor::pvs::GeneratedPvs;
use crate::app::model_preview::next::editor::selection::{EditorTabState, Selection};
use crate::app::model_preview::next::editor::sync::LiveSync;
use crate::app::model_preview::next::overlay::OverlayTab;
use crate::app::model_preview::snapshot::SnapshotPhase;
use crate::app::status::Status;

/// A level's part of a tab.
#[derive(Default)]
pub(in crate::app) struct LevelTab {
    /// The level on show, drawn until the next one lands.
    pub(in crate::app) shown: Option<LoadedPreview>,
    pub(in crate::app) job: Option<LoadJob<LoadedPreview>>,
    /// The zone set or BSP asked for; the job, then the held level, belong to it.
    pub(in crate::app) switch: Option<ZoneSwitch>,
    /// Why there is no level, or why the one on show is not what was asked for. The page says it with a Retry button.
    pub(in crate::app) failed: Option<String>,
    pub(in crate::app) camera: Option<ViewCamera>,
    pub(in crate::app) picture: LevelPicture,
    pub(in crate::app) input: ViewportState,
    pub(in crate::app) gizmo: GizmoState,
    pub(in crate::app) tools: ToolbarState,
    pub(in crate::app) sidebar: SidebarState,
    pub(in crate::app) log: ScenarioLog,
    pub(in crate::app) cards: CardStates,
    /// The toolbar's edit dialogs: which one is open and what its fields say.
    pub(in crate::app) dialogs: EditDialogs,
    /// The zone sets' PVS being made for the toolbar's Generate PVS.
    pub(in crate::app) pvs: Option<LoadJob<GeneratedPvs>>,
    /// From the open document to the drawn world, and a drag's poses.
    pub(in crate::app) live: LiveSync,
    /// The selection and its history.
    pub(in crate::app) editor: EditorTabState,
    pub(in crate::app) edits: EditRequests,
    pub(in crate::app) overlays: OverlayTab,
    pub(in crate::app) hierarchy: HierarchyState,
    pub(in crate::app) palettes: PaletteState,
    pub(in crate::app) sound: SceneSound,
    pub(super) page: PageState,
}

/// What the user chose of the picture. The default shows every layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct LevelPicture {
    pub(in crate::app) color: Option<DebugColor>,
    /// Draw every cluster, not only those the portal walk reaches.
    pub(in crate::app) all_clusters: bool,
    pub(in crate::app) layers: LevelLayers,
    /// The layers the shown level's game has.
    pub(in crate::app) available: AvailableLayers,
}

/// A zone set or BSP the user picked, until its level has shown a whole picture in each visible pane.
pub(in crate::app) struct ZoneSwitch {
    pub(in crate::app) selection: BspSelection,
    /// The level left behind, from the moment the new one lands until adoption: Cancel puts it back.
    pub(in crate::app) previous: Option<Box<LoadedPreview>>,
}

/// What the page itself keeps between frames.
#[derive(Default)]
pub(super) struct PageState {
    /// What the last click hit, for the strip.
    pub(super) picked: Option<Arc<str>>,
    /// The drawing problems of the level on show that the log has: each is logged once, whichever pane met it.
    pub(super) problems: Vec<String>,
    /// `LevelTab::shown` is another world than the panes were last told of.
    pub(super) replaced: bool,
    /// [`super::clock::PreviewClock::for_game`] was called for this scenario: from then on its time goes on over loads and switches.
    pub(super) clock_runs: bool,
    /// What the last load counted and when it began, for the loading card, until the first whole picture.
    pub(super) loading: Option<(Arc<LoadProgress>, f64)>,
    /// The level on show was made from older tags than one that had landed after it: load it again.
    pub(super) outdated: bool,
    /// The zone sets [`LevelTab::pvs`] is made for.
    pub(super) pvs_zone_sets: Option<(Arc<Vec<ZoneSet>>, crate::core::document::ContentStamp)>,
    /// The app frame in which the queued edits and the document were last taken in (a second pane, or a second pass, must not do it again).
    pub(super) followed: Option<u64>,
    pub(super) retry: Retry,
    /// What each pane was last asked to draw: the same again needs no new frame.
    pub(super) asked: Vec<Asked>,
    /// The placement types the hierarchy hides, one list for as long as they stay the same.
    pub(super) hidden: Arc<[ObjectType]>,
    /// The slots the view keeps with the hierarchy's hidden folders taken out, and what they were made from.
    pub(super) folder_only: Option<FolderOnly>,
    /// The placements in the hierarchy's hidden folders, and the level and folders they came from.
    pub(super) folder_hidden: Option<FolderHidden>,
    /// What the cards say of the selection, and the generation of the level and the selection it was made of.
    pub(super) facts: Option<(u64, Selection, Arc<SelectionFacts>)>,
    /// The tab's snapshot (`PreviewTab::snapshot`), here only while the toolbar draws, for its View menu, and what that menu has to say in the app's
    /// status bar.
    pub(super) snapshot: SnapshotPhase,
    pub(super) status: Option<Status>,
    /// Edits were waiting in the queue when the page was last drawn.
    pub(super) queued: bool,
}

/// [`PageState::folder_hidden`]: the placements, and the level and folders they came from.
pub(super) struct FolderHidden {
    pub(super) generation: u64,
    pub(super) folders: std::collections::BTreeSet<String>,
    pub(super) subjects: Arc<std::collections::HashSet<SubjectRef>>,
}

/// [`PageState::folder_only`]: the slots, and the level, folders, hidden types and Only Selected slots they came from.
pub(super) struct FolderOnly {
    pub(super) generation: u64,
    pub(super) folders: std::collections::BTreeSet<String>,
    pub(super) types: Arc<[ObjectType]>,
    pub(super) from: Option<Arc<[u32]>>,
    pub(super) slots: Arc<[u32]>,
}

/// What a pane was asked to draw, apart from the world and its time: the renderer sees those itself.
#[derive(Clone, PartialEq)]
pub(super) struct Asked {
    pub(super) pane: ViewId,
    pub(super) view: View,
    pub(super) picture: LevelPicture,
    /// `OverlayInput::revision` and `ProbeRequest::key`, which go up when what they stand for changed.
    pub(super) overlay: u64,
    pub(super) labels: Option<u64>,
    pub(super) hidden: Arc<[ObjectType]>,
    pub(super) only: Option<Arc<[u32]>>,
}

/// What Retry does about [`LevelTab::failed`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Retry {
    /// Load the shown selection, or the level's first one.
    #[default]
    Load,
    /// Pick this zone set or BSP again.
    Switch(BspSelection),
    /// Take the document in again.
    Follow,
}

/// What a level load needs beside the tab.
pub(in crate::app) struct LevelPageCx<'a> {
    pub(in crate::app) ctx: &'a egui::Context,
    pub(in crate::app) tag: &'a PanelTag<'a>,
    pub(in crate::app) owner: OwnerId,
}

impl LevelTab {
    pub(in crate::app) fn level(&self) -> Option<&Arc<LoadedLevel>> {
        self.shown.as_ref()?.level.as_ref()
    }

    /// Whether the shown level has the open document's rows, so that picking, the gizmo and the cards that write may use block indices. False with nothing
    /// shown, and while another level is on its way: what it changes would be gone a moment later.
    pub(in crate::app) fn rows_ready(&self) -> bool {
        self.shown.is_some() && self.job.is_none() && !self.switching() && self.live.rows_ready()
    }

    /// Whether a zone set or BSP was picked that has not shown a whole picture yet.
    pub(in crate::app) fn switching(&self) -> bool {
        self.switch.is_some()
    }

    /// The zone set or BSP picked last: the one on its way, else the one on show.
    pub(in crate::app) fn selection(&self) -> Option<BspSelection> {
        match &self.switch {
            Some(switch) => Some(switch.selection),
            None => self.level().map(|level| level.selection),
        }
    }

    pub(in crate::app) fn log(&mut self, time: f64, level: LogLevel, text: impl Into<String>) {
        self.log.push(LogLine { time, level, text: text.into() });
    }

    /// Open, show and scroll to `card` at the next pass (in the flyout on the rail).
    pub(in crate::app) fn reveal(&mut self, card: CardId) {
        self.sidebar.reveal = Some(card);
    }

    /// What the cards say of the selection, worked out again when it or the level changed.
    pub(super) fn selection_facts(&mut self) -> Arc<SelectionFacts> {
        let Some(shown) = self.live.shown() else { return Arc::default() };
        let selection = &self.editor.selection;
        if let Some((generation, of, facts)) = &self.page.facts
            && *generation == shown.generation
            && of == selection
        {
            return facts.clone();
        }
        let facts = SelectionFacts::of(shown, selection);
        self.page.facts = Some((shown.generation, selection.clone(), facts.clone()));
        facts
    }

    /// The level camera; a level is never looked at by an orbiting one.
    pub(super) fn flying(&self) -> Option<&FlyingCamera> {
        match self.camera.as_ref()? {
            ViewCamera::Fly(camera) => Some(camera),
            ViewCamera::Orbit(_) => None,
        }
    }

    /// Forget what the pointer was doing over the shown level: its hits, menu and unfinished drag name rows that another level, or the document after an
    /// edit, does not have. Dragged objects go back to where they stand in the document, also those of a drag that is over and whose edit has not arrived: the
    /// gizmo does not run meanwhile, and no change is taken in while something is held. True: something was held.
    pub(super) fn suspend_picking(&mut self) -> bool {
        super::input::cancel_picking(&mut self.input);
        self.gizmo.forget();
        let held = self.live.is_dragging();
        if held && let Some(shown) = &mut self.shown {
            self.live.cancel_drag(shown);
        }
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cards write by block index: with no level on show there is nothing the indices could belong to.
    #[test]
    fn an_empty_tab_has_no_rows_no_level_and_no_selection() {
        let tab = LevelTab::default();
        assert!(!tab.rows_ready());
        assert!(tab.level().is_none());
        assert!(!tab.switching());
        assert_eq!(tab.selection(), None);
    }

    #[test]
    fn a_zone_set_on_its_way_is_the_selection() {
        let tab = LevelTab { switch: Some(ZoneSwitch { selection: BspSelection::ZoneSet(3), previous: None }), ..LevelTab::default() };
        assert!(tab.switching());
        assert_eq!(tab.selection(), Some(BspSelection::ZoneSet(3)));
        assert!(!tab.rows_ready());
    }
}
