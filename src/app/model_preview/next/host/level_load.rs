//! How a level gets into its tab ([`LevelTab`]) and out of it: the first load, a load again, a zone switch, and the way back from one.
//!
//! The level on show stays until the next one lands. A zone switch keeps it one step longer: until every visible pane shows the new level, the one left
//! behind is held ([`ZoneSwitch::previous`]), so that Cancel, or a level that cannot be drawn, puts it back with its camera and its time. Then it is
//! let go, and only one level is in memory.
//!
//! A job answers by being the one in [`LevelTab::job`]: an answer of a job that was replaced has nobody to take it, so nothing here compares names or
//! numbers of loads.

use blam_render::main::preview_load::{LevelRequest, LoadError, LoadOptions, LoadedPreview, PreviewLoad};
use blam_render::render::render_structure::level_camera;
use blam_sim::game::game_rules::GameRules;
use blam_sim::game::world_clock::Discontinuity;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_tags::game::GameId;

use super::clock::PreviewClock;
use super::level_tab::{LevelPageCx, LevelTab, Retry, ZoneSwitch};
use super::panel::{scenario_path, selection_label};
use super::sidebar::LogLevel;
use super::state::host;
use super::view::ViewHost;
use crate::app::model_preview::load::job::{JobKind, LoadJob, drop_off_thread};
use crate::app::model_preview::next::camera::ViewCamera;

/// About what one level holds in main memory. Two may wait for the thread that frees them; a third is freed by whoever let go of it.
const LEVEL_BYTES: usize = 256 << 20;

/// Why there is no level when there is no graphics device to make one for.
const NO_RENDERER: &str = "the renderer has not started";

impl LevelTab {
    /// Load again with the picture held: File > Reload level, Retry, a change the engine could not patch. With a zone switch on its way, that one.
    pub(in crate::app) fn reload(&mut self, cx: &LevelPageCx<'_>) {
        self.suspend_picking();
        self.failed = None;
        self.page.outdated = false;
        self.start(self.selection(), cx);
    }

    /// Show another zone set or BSP. The present level stays on screen meanwhile. Picking the level that is still held cancels the switch.
    pub(in crate::app) fn switch_to(&mut self, selection: BspSelection, cx: &LevelPageCx<'_>) {
        let held = self.held_selection();
        if held == Some(selection) {
            self.cancel_switch();
            return;
        }
        // One that landed without having shown a whole picture is no level to go back to.
        self.put_back();
        self.suspend_picking();
        self.cards.area_picking.armed = false;
        self.cards.area_picking.clicks.clear();
        self.dialogs.open = None;
        self.edits.discard_stale();
        self.failed = None;
        if let Some(label) = self.level().map(|level| selection_label(level, selection)) {
            self.log(seconds(cx), LogLevel::Info, format!("loading {label}"));
        }
        self.switch = Some(ZoneSwitch { selection, previous: None });
        self.start(Some(selection), cx);
    }

    /// Drop the zone switch. If its level had landed already, the one left behind comes back with its camera, time and selection.
    pub(in crate::app) fn cancel_switch(&mut self) {
        if self.switch.is_some() {
            self.put_back();
            self.failed = None;
        }
    }

    /// Start the first load of the tab, and one again when the shown level turned out to be older than its tags.
    pub(super) fn ensure_level(&mut self, cx: &LevelPageCx<'_>) {
        if self.job.is_some() || self.failed.is_some() {
            return;
        }
        if self.page.outdated {
            self.reload(cx);
        } else if self.shown.is_none() {
            self.start(None, cx);
        }
    }

    /// Take in the load result at the app frame boundary, even without a pane.
    pub(in crate::app) fn poll_load(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.job else { return };
        let Some(finished) = job.poll() else { return };
        let since = job.since();
        let now = ctx.input(|input| input.time);
        self.page.loading = Some((job.progress().clone(), since));
        self.job = None;
        match finished {
            Ok(loaded) if loaded.level.is_some() => self.land(loaded, now, now - since),
            Ok(loaded) => {
                drop_off_thread(loaded, LEVEL_BYTES);
                self.give_up("the scenario gave no level".to_owned(), now);
            }
            Err(LoadError::Failed(why)) => self.give_up(why, now),
            // Only a job that was dropped is cancelled, and that one is not polled.
            Err(LoadError::Cancelled) => self.put_back(),
        }
    }

    /// Tell the panes and the clock that another world is on show, once after it came in. True: it did.
    pub(super) fn announce_world(&mut self, views: &mut ViewHost, clock: &mut PreviewClock, game: Option<GameId>) -> bool {
        if !std::mem::take(&mut self.page.replaced) {
            return false;
        }
        let Some(shown) = &self.shown else { return false };
        views.restart(&shown.world);
        if std::mem::replace(&mut self.page.clock_runs, true) {
            // The same scenario: its time goes on, a held level's too.
            clock.note(Discontinuity::Reload);
        } else {
            // At the game's own tick rate, so that picture and sound count the same ticks.
            let paused = clock.is_paused();
            *clock = PreviewClock::for_game(game);
            clock.set_paused(paused);
        }
        true
    }

    /// The level on show has shown a whole picture: let go of the one left behind.
    pub(super) fn finish_switch(&mut self) {
        if self.job.is_some() || self.page.replaced {
            return;
        }
        self.page.loading = None;
        if let Some(ZoneSwitch { previous: Some(previous), .. }) = self.switch.take() {
            drop_off_thread(previous, LEVEL_BYTES);
        }
    }

    /// The renderer cannot draw the level that landed: back to the one left behind, with `why` on the failure card.
    pub(super) fn refuse_landed(&mut self, why: &str, time: f64) {
        let label = self.level().map(|level| selection_label(level, level.selection));
        self.give_up(label.map_or_else(|| why.to_owned(), |label| format!("{label}: {why}")), time);
    }

    /// What the Retry button of the failure card does.
    pub(super) fn retry(&mut self, cx: &LevelPageCx<'_>) {
        self.failed = None;
        match std::mem::take(&mut self.page.retry) {
            Retry::Load => self.reload(cx),
            Retry::Switch(selection) if self.level().is_some_and(|level| level.selection == selection) => self.reload(cx),
            Retry::Switch(selection) => self.switch_to(selection, cx),
            Retry::Follow => self.live.retry(),
        }
    }

    fn start(&mut self, selection: Option<BspSelection>, cx: &LevelPageCx<'_>) {
        let Some(host) = host(cx.ctx) else {
            self.give_up(NO_RENDERER.to_owned(), seconds(cx));
            return;
        };
        let request = LevelRequest {
            scenario: scenario_path(cx.tag.display_path).into(),
            selection,
            creation: self.overlays.state.creation.clone(),
            previous: self.level().cloned(),
            options: LoadOptions::default(),
        };
        let (owner, kit) = (cx.owner, cx.tag.tags.clone());
        self.job = Some(LoadJob::start(cx.ctx, JobKind::Level, true, move |job| {
            PreviewLoad::new(host.load_services(owner, kit, job)).level(request)
        }));
    }

    /// Put a loaded level on show.
    fn land(&mut self, loaded: LoadedPreview, now: f64, seconds_taken: f64) {
        self.suspend_picking();
        let before = self.shown.replace(loaded);
        if let Some(before) = before {
            match &mut self.switch {
                Some(switch) if switch.previous.is_none() => switch.previous = Some(Box::new(before)),
                _ => drop_off_thread(before, LEVEL_BYTES),
            }
        }
        self.failed = None;
        self.page.retry = Retry::Load;
        self.page.outdated = false;
        self.adopt_shown();
        self.log_loaded(seconds_taken, now);
        if self.camera.is_none() {
            self.camera = self.opening_camera();
        }
    }

    /// Everything of the tab that follows the level on show.
    fn adopt_shown(&mut self) {
        let Some(shown) = &self.shown else { return };
        self.live.adopt(shown, &mut self.editor, &mut self.hierarchy);
        self.picture.available = shown.world.game.layers();
        // These can hold a large selection from the old world. A hidden
        // page may not draw again for a while after its load lands.
        self.page.facts = None;
        self.page.asked.clear();
        self.page.picked = None;
        self.page.problems.clear();
        self.page.replaced = true;
    }

    /// End the switch, with the level left behind on show again if the new one had taken its place.
    fn put_back(&mut self) {
        self.job = None;
        let Some(switch) = self.switch.take() else { return };
        // A reload the switch took over may have been in flight. Replay its
        // requested changes against the world that is still on screen.
        self.live.retry();
        self.page.loading = None;
        let Some(previous) = switch.previous else { return };
        let Some(left) = self.shown.replace(*previous) else { return };
        // Changes made while the other level loaded were read by it and are in no queue any more.
        self.page.outdated = self.shown.as_ref().is_some_and(|shown| {
            shown.reads.iter().any(|(key, version)| left.reads.get(key).is_some_and(|newer| !newer.same(version)))
        });
        drop_off_thread(left, LEVEL_BYTES);
        self.adopt_shown();
    }

    fn give_up(&mut self, why: String, time: f64) {
        self.page.retry = self.switch.as_ref().map_or(Retry::Load, |switch| Retry::Switch(switch.selection));
        self.put_back();
        self.page.loading = None;
        self.log(time, LogLevel::Error, format!("the level did not load: {why}"));
        self.failed = Some(why);
    }

    /// The zone set or BSP that Cancel leads back to, or that is on show.
    fn held_selection(&self) -> Option<BspSelection> {
        let held = self.switch.as_ref().and_then(|switch| switch.previous.as_ref()).and_then(|previous| previous.level.as_ref());
        held.or_else(|| self.level()).map(|level| level.selection)
    }

    /// The camera of a level that is shown for the first time, with the field of view the
    /// Camera card has, else that of the game's Sapien.
    fn opening_camera(&self) -> Option<ViewCamera> {
        let shown = self.shown.as_ref()?;
        let level = shown.level.as_ref()?;
        let mut camera = level_camera(level, &shown.world.assets.bounds);
        camera.field_of_view = self.input.fov_degrees.unwrap_or(GameRules::of(Some(level.scenario.game)).camera.field_of_view);
        Some(ViewCamera::Fly(camera))
    }

    fn log_loaded(&mut self, seconds_taken: f64, time: f64) {
        let Some(shown) = &self.shown else { return };
        let Some(level) = &shown.level else { return };
        let line = format!("loaded {} ({}) in {:.0} ms", level.scenario.path, selection_label(level, level.selection), seconds_taken * 1000.0);
        let notes = shown.notes.clone();
        self.log(time, LogLevel::Info, line);
        for note in notes {
            self.log(time, LogLevel::Warning, &*note);
        }
    }
}

/// egui's time, as the log's lines and the jobs have it.
fn seconds(cx: &LevelPageCx<'_>) -> f64 {
    cx.ctx.input(|input| input.time)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use super::*;
    use blam_render::render::{render_scene::Scene, render_scene_patch::PlacementPose, render_world::RenderWorld};
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::SubjectRef;
    use blam_tags::{StoreId, TagFileName, TagKey, TagVersion};

    fn blank_preview() -> LoadedPreview {
        LoadedPreview {
            world: RenderWorld::of_scene(Some(GameId::Halo3), Scene::default()),
            level: None,
            object: None,
            index: None,
            complete: true,
            reads: Default::default(),
            steps: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// The gizmo is done and its edit was thrown away while the rows were
    /// others: what the drag left is let go of, or no change would be taken in
    /// again and nothing could be picked.
    #[test]
    fn picking_that_stops_lets_go_of_a_drag_that_is_already_over() {
        let mut shown = blank_preview();
        let mut tab = LevelTab::default();
        let subject = SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: 0 };
        let pose = PlacementPose { position: [1.0, 0.0, 0.0], rotation: Default::default(), scale: 1.0 };
        tab.live.drag(&mut shown, &[(subject, pose)]);
        tab.shown = Some(shown);
        assert!(tab.gizmo.drag.is_none() && tab.live.is_dragging());
        assert!(tab.suspend_picking());
        assert!(!tab.live.is_dragging());
        assert!(!tab.suspend_picking(), "nothing is left to let go of");
    }

    /// Cancel before the new level landed: the old one never left, so nothing is announced again. Control: a tab without a switch keeps its failure text.
    #[test]
    fn cancel_ends_the_switch_and_nothing_else() {
        let mut tab = LevelTab { switch: Some(ZoneSwitch { selection: BspSelection::ZoneSet(1), previous: None }), ..LevelTab::default() };
        tab.cancel_switch();
        assert!(!tab.switching());
        assert!(!tab.page.replaced);
        let mut failed = LevelTab { failed: Some("why".to_owned()), ..LevelTab::default() };
        failed.cancel_switch();
        assert_eq!(failed.failed.as_deref(), Some("why"));
    }

    /// Retry asks for what failed: after a failed zone switch the zone set, else the level.
    #[test]
    fn retry_remembers_the_zone_set_that_failed() {
        let mut tab = LevelTab { switch: Some(ZoneSwitch { selection: BspSelection::ZoneSet(1), previous: None }), ..LevelTab::default() };
        tab.give_up("no lightmap".to_owned(), 1.0);
        assert_eq!(tab.page.retry, Retry::Switch(BspSelection::ZoneSet(1)));
        assert_eq!(tab.failed.as_deref(), Some("no lightmap"));
        let mut first = LevelTab::default();
        first.give_up("no scenario".to_owned(), 1.0);
        assert_eq!(first.page.retry, Retry::Load);
    }

    #[test]
    fn polling_a_hidden_level_load_records_the_worker_failure() {
        let ctx = egui::Context::default();
        let mut tab = LevelTab {
            job: Some(LoadJob::start(&ctx, JobKind::Level, false, |_| Err(LoadError::Failed("missing scenario".into())))),
            ..LevelTab::default()
        };
        while tab.job.is_some() {
            tab.poll_load(&ctx);
            std::thread::yield_now();
        }
        assert_eq!(tab.failed.as_deref(), Some("missing scenario"));
        assert_eq!(tab.page.retry, Retry::Load);
    }

    #[test]
    fn a_late_answer_after_cancel_cannot_replace_or_fail_the_held_level() {
        let ctx = egui::Context::default();
        let (finish, finishing) = mpsc::channel();
        let (began, beginning) = mpsc::channel();
        let (answered, answering) = mpsc::channel();
        let old = blank_preview();
        let original = old.world.id;
        let late = blank_preview();
        let late_assets = Arc::downgrade(&late.world.assets);
        let mut tab = LevelTab {
            shown: Some(old),
            switch: Some(ZoneSwitch { selection: BspSelection::ZoneSet(1), previous: None }),
            job: Some(LoadJob::start(&ctx, JobKind::Small, false, move |job| {
                began.send(()).unwrap();
                finishing.recv().unwrap();
                answered.send(job.cancel.is_set()).unwrap();
                Ok(late)
            })),
            ..LevelTab::default()
        };
        beginning.recv_timeout(Duration::from_secs(5)).unwrap();
        tab.cancel_switch();
        finish.send(()).unwrap();
        assert!(answering.recv_timeout(Duration::from_secs(5)).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while late_assets.strong_count() != 0 {
            assert!(Instant::now() < deadline, "the worker retained a cancelled answer");
            std::thread::yield_now();
        }
        tab.poll_load(&ctx);

        assert_eq!(tab.shown.as_ref().map(|shown| shown.world.id), Some(original));
        assert!(tab.job.is_none() && tab.failed.is_none());
        assert!(!tab.page.replaced);
    }

    #[test]
    fn a_landed_switch_releases_old_selection_facts_and_cancel_checks_for_edits() {
        let store = StoreId::of(Path::new("level load tests"), Some(GameId::Halo3), None);
        let key = TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"scnr"), "scenario", r"levels\test\test"));
        let mut original = blank_preview();
        original.reads.set(&key, TagVersion::Document { id: 1, revision: 1 });
        let original_id = original.world.id;
        let mut replacement = blank_preview();
        replacement.reads.set(&key, TagVersion::Document { id: 1, revision: 2 });
        let mut tab = LevelTab {
            shown: Some(original),
            switch: Some(ZoneSwitch { selection: BspSelection::ZoneSet(1), previous: None }),
            ..LevelTab::default()
        };
        let facts = Arc::default();
        let weak = Arc::downgrade(&facts);
        tab.page.facts = Some((0, Default::default(), facts));
        tab.land(replacement, 1.0, 0.5);
        assert!(weak.upgrade().is_none(), "the other world's selection is no longer cached while hidden");
        tab.cancel_switch();
        assert_eq!(tab.shown.as_ref().map(|shown| shown.world.id), Some(original_id));
        assert!(tab.page.outdated, "the held world's copy predates the edit");
    }

    #[test]
    fn cancelling_or_refusing_a_landed_switch_restores_the_original_world() {
        for refused in [false, true] {
            let previous = blank_preview();
            let original = previous.world.id;
            let selection = BspSelection::ZoneSet(2);
            let mut tab = LevelTab {
                shown: Some(blank_preview()),
                switch: Some(ZoneSwitch { selection, previous: Some(Box::new(previous)) }),
                ..LevelTab::default()
            };
            if refused {
                tab.refuse_landed("failed in the second pane", 1.0);
                assert_eq!(tab.page.retry, Retry::Switch(selection));
                assert_eq!(tab.failed.as_deref(), Some("failed in the second pane"));
            } else {
                tab.cancel_switch();
                assert!(tab.failed.is_none());
            }
            assert_eq!(tab.shown.as_ref().map(|shown| shown.world.id), Some(original));
            assert!(!tab.switching());
            assert!(tab.page.replaced);
        }
    }
}
