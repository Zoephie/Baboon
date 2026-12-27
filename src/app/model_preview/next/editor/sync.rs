//! The shown level follows the open documents ([`LiveSync`]).
//!
//! A change of a tag that the level was read from starts one job on a worker
//! (`PreviewLoad::refresh`). It answers with edits of the drawn world and the
//! level after them, with nothing, or with the wish for a whole load, which
//! the page makes while the picture stays. One job runs at a time and every
//! finished one is applied, so the picture moves on while somebody types; the
//! next job takes everything that came in meanwhile.
//!
//! Which changes matter is said by the list of what the level was read from
//! (`LoadedPreview::reads`): each tag there has the version the picture is at.
//! Nothing here opens a tag or asks the disk.
//!
//! While the gizmo drags, the drawn objects follow the pointer
//! ([`LiveSync::drag`]) and no job starts. The commit of the drag is a change
//! like any other; until its edit lands the objects stay where the drag left
//! them.
//!
//! Halo 3: ODST's Sapien makes devices anew by name with their old places, so
//! its level depends on the way the documents took and not only on where they
//! are. There each commit queues the state it made ([`LiveSync::committed`]),
//! and the job is run once for each of them, in order.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use blam_render::main::preview_load::{LoadError, LoadedPreview, PreviewLoad, Refresh};
use blam_render::render::render_picking_placements::PlacementIndex;
use blam_render::render::render_scene_patch::{EditReport, EditView, PlacementPose};
use blam_render::render::render_world::{RenderWorld, WorldRef};
use blam_sim::game::game_rules::GameRules;
use blam_sim::scenario::scenario::{Placement, PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_constants::PlacementSlot;
use blam_sim::scenario::scenario_subjects::{SubjectBlock, SubjectBlockId, SubjectRef, rows_for};
use blam_sim::scenario::scenario_zone_state::LoadedLevel;
use blam_sim::tag_files::TagKit;
use blam_tags::game::GameId;
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagFieldPath, TagFileName, TagKey, TagReadList, TagVersion};

mod commits;

use super::selection::EditorTabState;
use crate::app::model_preview::load::job::{JobKind, LoadJob, drop_off_thread};
use crate::app::model_preview::next::host::level_tab::LevelPageCx;
use crate::app::model_preview::next::host::sidebar::hierarchy::HierarchyState;
use crate::app::model_preview::next::host::state::host;

/// Above this many changed fields of one tag it counts as changed whole.
const MOST_PATHS: usize = 64;

/// The most ODST states that wait. Each keeps the open tags it was made of.
const MOST_STATES: usize = 64;

/// What cards, overlays, picking and the editor read: the level as the open
/// documents have it. There is no other copy.
#[derive(Clone)]
pub(in crate::app) struct ShownLevel {
    pub(in crate::app) level: Arc<LoadedLevel>,
    pub(in crate::app) index: Arc<PlacementIndex>,
    /// Grows with every change of the level: the key of everything a card
    /// keeps.
    pub(in crate::app) generation: u64,
}

/// What [`LiveSync::step`] did.
pub(in crate::app) enum LiveStep {
    Idle,
    /// A job runs or changes wait: the caller asks for a frame when it ends.
    Working,
    /// The world, the level or both changed in this call.
    Applied,
    /// The caller loads again (`LevelTab::reload`), the picture held.
    Reload(String),
    /// The old level stays; one line for the log and the note line, with
    /// Retry = [`LiveSync::retry`].
    Failed(String),
}

type Places = BTreeMap<SubjectRef, PlacementPose>;

/// From a change of a document to the picture: the one refresh job of a level
/// page.
#[derive(Default)]
pub(in crate::app) struct LiveSync {
    shown: Option<Arc<ShownLevel>>,
    generation: u64,
    /// Changes the level has to take in.
    waiting: Changes,
    /// Changes since the last load that the level has, or that are of tags it
    /// was not read from. A load on its way may have begun before them.
    heard: Changes,
    /// A load was asked for these. Not again for the same versions, or a tag
    /// that no load can take would be loaded forever.
    asked: Changes,
    /// These could not be taken in. They are tried again with the next change.
    failed: Changes,
    /// Tags whose shown state is not quite the version the list names: a
    /// value that is still being typed, or a document that moved while the
    /// job read it. The next change of such a tag always counts.
    loose: BTreeSet<TagKey>,
    /// ODST: the states of the commits that wait, oldest first.
    states: VecDeque<CommittedState>,
    running: Option<Running>,
    /// Where the gizmo has what it drags.
    drag: Places,
    /// Where finished drags left things whose commit is not applied yet.
    released: Places,
    /// Another world came in: put the dragged objects where they were.
    place_again: bool,
    /// Why the world on show could not put something elsewhere: it may be
    /// drawn no more, and only another one can take its place.
    unplaced: Option<String>,
}

/// The job on its way.
struct Running {
    job: LoadJob<Refresh>,
    work: Work,
}

/// What a job takes in.
struct Work {
    told: Changes,
    /// ODST: the state it reads, kept for the case that it is not applied.
    state: Option<CommittedState>,
    /// Whether it may move rows, beyond what still waits.
    moves_rows: bool,
    /// Where the drags whose commits it takes in left things.
    places: Places,
}

/// The open documents of an ODST level as one commit left them.
struct CommittedState {
    versions: Vec<(TagKey, TagVersion)>,
    kit: TagKit,
    /// Whether the commit reached a placed object. `None` until its change is
    /// announced.
    placements: Option<bool>,
}

impl LiveSync {
    /// Another world was put on show. Changes that its load has seen are
    /// dropped, the others wait on; selection, history and drags keep their
    /// elements.
    pub(in crate::app) fn adopt(&mut self, shown: &LoadedPreview, editor: &mut EditorTabState, hierarchy: &mut HierarchyState) {
        let Some(level) = &shown.level else { return };
        let index = shown.index.clone().unwrap_or_else(|| Arc::new(PlacementIndex::build(level, world_ref(&shown.world))));

        // An answer for the level that left fits nothing any more.
        if let Some(running) = self.running.take() {
            self.take_back(running.work);
        }
        self.replay_after_load(&shown.reads);
        self.drop_seen_states(&shown.reads);

        if let Some(before) = self.shown.take() {
            let (old, new) = (&before.level.scenario, &level.scenario);
            self.follow_rows(editor, |subject| carried(old, new, subject));
            drop_off_thread(before, 0);
        }
        editor.active_layer = PlacementSource::Scenario;
        hierarchy.follow(level.scenario.game, &editor.selection);

        if !self.has_work() && self.asked.is_empty() {
            self.released.clear();
        }
        self.unplaced = None;
        self.place_again = !self.drag.is_empty() || !self.released.is_empty();
        self.generation += 1;
        self.shown = Some(Arc::new(ShownLevel { level: Arc::clone(level), index, generation: self.generation }));
    }

    fn replay_after_load(&mut self, reads: &TagReadList) {
        self.waiting.put_before(std::mem::take(&mut self.failed));
        self.waiting.put_before(std::mem::take(&mut self.heard));
        // The replacement may use another zone's dependencies. Keep changes
        // it couldn't observe so returning to the held zone can replay them.
        let mut applied = Changes::default();
        for (key, change) in std::mem::take(&mut self.asked.0) {
            if reads.get(&key).is_some_and(|version| version.same(&change.to)) {
                applied.0.insert(key, change);
            } else {
                self.asked.0.insert(key, change);
            }
        }
        self.waiting.put_before(applied);
        for (key, change) in std::mem::take(&mut self.waiting.0) {
            if reads.affected_by(&change) && !self.asked.holds(&change) {
                self.waiting.0.insert(key, change);
            } else {
                self.heard.0.insert(key, change);
            }
        }
        self.loose.clear();
    }

    pub(in crate::app) fn shown(&self) -> Option<&Arc<ShownLevel>> {
        self.shown.as_ref()
    }

    /// Tags changed. `reads` is the shown level's list; a change without
    /// content (a save) only notes its version there.
    pub(in crate::app) fn changed(&mut self, changes: &[TagChange], reads: &mut TagReadList) {
        self.mark_states(changes);
        for change in changes {
            for held in [&mut self.asked, &mut self.failed] {
                if let Some(earlier) = held.take_other(change) {
                    self.waiting.put_before(earlier);
                }
            }
            if change.settled && self.reaches_drag(change) {
                self.end_drag();
            }
            self.waiting.add(change.clone());
        }
        // The answer of a running job says what the level has then.
        if self.running.is_none() {
            self.sort_out(reads);
        }
    }

    /// ODST only, in the frame of the commit: `state` waits as it is. `tags`
    /// are the documents of the level that the commit changed.
    pub(in crate::app) fn committed(&mut self, tags: Vec<TagKey>, state: TagKit) {
        let open = state.tags();
        let versions: Vec<(TagKey, TagVersion)> = tags
            .into_iter()
            .filter_map(|tag| {
                let group = open.group_name(tag.group)?;
                let version = open.view().version(&TagFileName::new(tag.group, &*group, tag.name.as_str()));
                Some((tag, version))
            })
            .collect();
        if versions.is_empty() {
            return;
        }
        self.states.push_back(CommittedState { versions, kit: state, placements: None });
        self.join_states();
    }

    /// Try again what failed, also what a load was already asked for.
    pub(in crate::app) fn retry(&mut self) {
        self.waiting.put_before(std::mem::take(&mut self.failed));
        self.waiting.put_before(std::mem::take(&mut self.asked));
    }

    /// Take in the finished job and start the next one. Once per app frame,
    /// before anything of the level is drawn.
    pub(in crate::app) fn step(
        &mut self,
        shown: &mut LoadedPreview,
        cx: &LevelPageCx<'_>,
        editor: &mut EditorTabState,
        hierarchy: &mut HierarchyState,
    ) -> LiveStep {
        if std::mem::take(&mut self.place_again) {
            self.place_held(shown);
        }
        let mut done = None;
        if let Some(answer) = self.running.as_mut().and_then(|running| running.job.poll())
            && let Some(running) = self.running.take()
        {
            done = self.land(answer, running.work, shown, editor, hierarchy);
        }
        if self.running.is_none() {
            self.sort_out(&mut shown.reads);
            // The load that is asked for reads everything that waits.
            if self.drag.is_empty() && self.unplaced.is_none() && !matches!(done, Some(LiveStep::Reload(_))) {
                self.start(shown, cx);
            }
        }
        if let Some(why) = self.unplaced.take() {
            return LiveStep::Reload(why);
        }
        done.unwrap_or(if self.has_work() { LiveStep::Working } else { LiveStep::Idle })
    }

    /// Where the gizmo or a held arrow key has things in this frame, absolute.
    pub(in crate::app) fn drag(&mut self, shown: &mut LoadedPreview, places: &[(SubjectRef, PlacementPose)]) {
        self.drag.extend(places.iter().copied());
        let Some(level) = &shown.level else { return };
        let rows: Vec<_> = places.iter().filter_map(|(subject, pose)| Some((level.scenario.slot_of(subject)?, *pose))).collect();
        self.show_at(shown, &rows);
    }

    /// Something is held where a drag has or left it. No change is taken in
    /// before [`Self::cancel_drag`], or the change of its commit, ends that.
    pub(in crate::app) fn is_dragging(&self) -> bool {
        !self.drag.is_empty()
    }

    /// The drag ended without a commit: back to the document's places.
    pub(in crate::app) fn cancel_drag(&mut self, shown: &mut LoadedPreview) {
        let dropped = std::mem::take(&mut self.drag);
        let Some(level) = &shown.level else { return };
        let rows: Vec<_> =
            dropped.keys().filter_map(|subject| Some((level.scenario.slot_of(subject)?, self.pose_of(subject)?))).collect();
        self.show_at(shown, &rows);
    }

    /// Where `subject` stands in the view: the dragged place, else that of the
    /// document. `None`: no placed object, unless it is being dragged; the
    /// caller reads such an element itself, as its orientation is not always
    /// three angles.
    pub(in crate::app) fn pose_of(&self, subject: &SubjectRef) -> Option<PlacementPose> {
        let applying = self.running.as_ref().map(|running| &running.work.places);
        let held = [&self.drag, &self.released].into_iter().chain(applying).find_map(|places| places.get(subject));
        held.copied().or_else(|| {
            let scenario = &self.shown.as_ref()?.level.scenario;
            pose_in(scenario, scenario.slot_of(subject)?)
        })
    }

    /// Whether the row numbers of the shown level are those of the open
    /// documents.
    pub(in crate::app) fn rows_ready(&self) -> bool {
        let Some(shown) = &self.shown else { return false };
        let scenario = &shown.level.scenario;
        let waits = [&self.waiting, &self.failed, &self.asked].into_iter().any(|changes| changes.move_rows_of(scenario));
        !waits && !self.running.as_ref().is_some_and(|running| running.work.moves_rows) && self.states.iter().all(|state| state.placements.is_some())
    }

    /// False: nothing waits and nothing runs.
    pub(in crate::app) fn has_work(&self) -> bool {
        !self.waiting.is_empty() || !self.states.is_empty() || self.running.is_some()
    }

    // -----------------------------------------------------------------------
    // What waits

    /// Take what the level already has, or was never read from, out of
    /// [`Self::waiting`].
    fn sort_out(&mut self, reads: &mut TagReadList) {
        for (_, mut change) in std::mem::take(&mut self.waiting.0) {
            if self.is_needed(&mut change, reads) {
                self.waiting.add(change);
            } else {
                if change.parts == ChangedParts::Nothing && reads.get(&change.tag).is_some_and(|version| version.same(&change.to)) {
                    self.relabel_layer(&change);
                }
                self.heard.add(change);
            }
        }
    }

    /// A save can give the same rows a new version without a refresh job.
    /// Document-backed lists must ask for the version that is now readable.
    fn relabel_layer(&mut self, change: &TagChange) {
        let Some(shown) = &mut self.shown else { return };
        let scenario = &shown.level.scenario;
        let Some(layer) = scenario.layer_of(&change.tag) else { return };
        if !layer.version.same(&change.from) || layer.version.same(&change.to) {
            return;
        }
        let index = layer.source.layer();
        let shown = Arc::make_mut(shown);
        let level = Arc::make_mut(&mut shown.level);
        let scenario = Arc::make_mut(&mut level.level.scenario);
        Arc::make_mut(&mut scenario.layers)[index].version = change.to.clone();
        self.generation += 1;
        shown.generation = self.generation;
    }

    fn is_needed(&self, change: &mut TagChange, reads: &mut TagReadList) -> bool {
        let Some(have) = reads.get(&change.tag) else { return false };
        let loose = self.loose.contains(&change.tag);
        if change.parts == ChangedParts::Nothing {
            if have.same(&change.to) && !loose {
                return false;
            }
            if have.same(&change.from) {
                reads.set(&change.tag, change.to.clone());
                if !loose {
                    return false;
                }
            }
            // The level is at neither end: what lies between is not known.
            change.parts = ChangedParts::Whole;
        }
        !self.asked.holds(change) && (loose || reads.affected_by(change))
    }

    fn reaches_drag(&self, change: &TagChange) -> bool {
        let Some(shown) = &self.shown else { return false };
        let scenario = &shown.level.scenario;
        self.drag.keys().any(|subject| {
            let Some(layer) = subject.source().and_then(|source| scenario.layers.get(source.layer())) else { return false };
            if layer.key != change.tag {
                return false;
            }
            rows_for(scenario.game).filter(|row| Some(row.id) == subject.block_id()).any(|row| {
                row.block.first().is_some_and(|name| change.parts.touches_name(name))
                    || row.resource.is_some_and(|resource| change.parts.touches_name(resource.block))
            })
        })
    }

    // -----------------------------------------------------------------------
    // ODST's states

    /// Say of the states whose commit is announced now whether it reached a
    /// placed object.
    fn mark_states(&mut self, changes: &[TagChange]) {
        for state in self.states.iter_mut().filter(|state| state.placements.is_none()) {
            // A published batch can coalesce several commits. Only classify a
            // snapshot when the batch actually names all its resulting versions.
            let matching = |tag: &TagKey, version: &TagVersion| changes.iter().find(|change| *tag == change.tag && version.same(&change.to));
            if state.versions.iter().all(|(tag, version)| matching(tag, version).is_some()) {
                state.placements = Some(state.versions.iter().filter_map(|(tag, version)| matching(tag, version))
                    .any(|change| reaches_placements(&change.parts, GameId::Halo3Odst)));
            }
        }
    }

    /// Two neighbors become one where the level comes out the same: between
    /// them no placed object changed. Where there is no such pair the two
    /// oldest, so that the newest steps are never the ones that go.
    fn join_states(&mut self) {
        while self.states.len() > MOST_STATES {
            let older = pair_to_join(self.states.iter().map(|state| state.placements));
            let Some(first) = self.states.remove(older) else { return };
            let Some(second) = self.states.get_mut(older) else { return };
            for (tag, version) in first.versions {
                if !second.versions.iter().any(|(own, _)| *own == tag) {
                    second.versions.push((tag, version));
                }
            }
            if second.placements == Some(false) {
                second.placements = first.placements;
            }
        }
    }

    /// A load read the documents as one of the states left them: that one and
    /// all before it are in the level.
    fn drop_seen_states(&mut self, reads: &TagReadList) {
        let is_in = |(tag, version): &(TagKey, TagVersion)| reads.get(tag).is_some_and(|read| read.same(version));
        if let Some(last) = self.states.iter().rposition(|state| state.versions.iter().all(is_in)) {
            self.states.drain(..=last);
        }
        self.states.retain(|state| state.versions.iter().any(|(tag, _)| reads.get(tag).is_some()));
    }

    // -----------------------------------------------------------------------
    // The job

    fn start(&mut self, shown: &LoadedPreview, cx: &LevelPageCx<'_>) {
        // No renderer, no level: the page says so.
        let Some(host) = host(cx.ctx) else { return };
        let Some((work, kit)) = self.next_work(&shown.reads, cx.tag.tags) else { return };
        let base = shown.refresh_base();
        let (owner, changes) = (cx.owner, work.told.to_vec());
        // `base` goes with the closure, before the answer is handed over: a
        // world that is still shared would be copied by its next step.
        let job = LoadJob::start(cx.ctx, JobKind::Level, true, move |job| {
            PreviewLoad::new(host.load_services(owner, kit, job)).refresh(&base, &changes)
        });
        self.running = Some(Running { job, work });
    }

    /// What the next job takes in, and the documents it reads.
    fn next_work(&mut self, reads: &TagReadList, page: &TagKit) -> Option<(Work, TagKit)> {
        while let Some(state) = self.states.pop_front() {
            let mut told = state.changes(reads);
            if !told.is_empty() {
                told.put_before(std::mem::take(&mut self.failed));
                // The change of the commit stays in `waiting` until the level
                // has it, and says there whether rows move.
                let (kit, moves_rows) = (state.kit.clone(), state.placements.is_none());
                return Some((Work { told, state: Some(state), moves_rows, places: std::mem::take(&mut self.released) }, kit));
            }
        }
        if self.waiting.is_empty() {
            return None;
        }
        let mut told = std::mem::take(&mut self.waiting);
        told.put_before(std::mem::take(&mut self.failed));
        let moves_rows = self.shown.as_ref().is_some_and(|shown| told.move_rows_of(&shown.level.scenario));
        Some((Work { told, state: None, moves_rows, places: std::mem::take(&mut self.released) }, page.clone()))
    }

    /// The job was not applied: all it took waits again.
    fn take_back(&mut self, work: Work) {
        self.release(work.places);
        self.waiting.put_before(work.told);
        if let Some(state) = work.state {
            self.states.push_front(state);
            self.join_states();
        }
    }

    /// Apply a finished job. `None`: the picture is the same.
    fn land(
        &mut self,
        answer: Result<Refresh, LoadError>,
        work: Work,
        shown: &mut LoadedPreview,
        editor: &mut EditorTabState,
        hierarchy: &mut HierarchyState,
    ) -> Option<LiveStep> {
        let before = self.shown.clone()?;
        // Slots stay over an edit; the references of rows do not.
        let slots: BTreeSet<PlacementSlot> =
            work.places.keys().filter_map(|subject| before.level.scenario.slot_of(subject)).collect();
        match answer {
            Ok(Refresh::Nothing { reads }) => {
                self.note_reads(&work.told, &reads, &mut shown.reads);
                self.heard.add_all(work.told);
                if slots.is_empty() {
                    return None;
                }
                self.put_back(slots.into_iter(), shown);
                self.place_held(shown);
                Some(LiveStep::Applied)
            }
            Ok(Refresh::Edits { edits, level, reads, notes }) => {
                let after = level.unwrap_or_else(|| Arc::clone(&before.level));
                let anew = renumbered(&before.level.scenario, &after.scenario);
                let mut index = Arc::clone(&before.index);
                let mut edited = BTreeSet::new();
                for edit in edits {
                    let report = match shown.world.edit(edit) {
                        Ok(report) => report,
                        // The edits before this one stand: only a load makes one whole picture again.
                        Err(why) => return Some(self.ask_for_load(why, work.told, work.places)),
                    };
                    if !anew && reaches_instances(&report) {
                        Arc::make_mut(&mut index).follow(world_ref(&shown.world), &report);
                    }
                    edited.extend(report.placements);
                }
                if anew {
                    // The index names rows by their numbers, and a report has none.
                    index = Arc::new(PlacementIndex::build(&after, world_ref(&shown.world)));
                }
                self.note_reads(&work.told, &reads, &mut shown.reads);
                self.heard.add_all(work.told);
                shown.notes.extend(notes);
                shown.notes.sort();
                shown.notes.dedup();
                self.show(&before, after, index, shown, editor, hierarchy);
                self.put_back(slots.into_iter().filter(|slot| !edited.contains(slot)), shown);
                self.place_held(shown);
                Some(LiveStep::Applied)
            }
            Ok(Refresh::Reload { why }) => Some(self.ask_for_load(why, work.told, work.places)),
            Err(LoadError::Failed(why)) => {
                self.release(work.places);
                self.fail(work.told);
                Some(LiveStep::Failed(why))
            }
            // Its tags were taken away under it: once more.
            Err(LoadError::Cancelled) => {
                self.take_back(work);
                None
            }
        }
    }

    /// Put the level after an edit on show.
    fn show(
        &mut self,
        before: &ShownLevel,
        after: Arc<LoadedLevel>,
        index: Arc<PlacementIndex>,
        shown: &mut LoadedPreview,
        editor: &mut EditorTabState,
        hierarchy: &mut HierarchyState,
    ) {
        let other_level = !Arc::ptr_eq(&before.level, &after);
        if !other_level && Arc::ptr_eq(&before.index, &index) {
            return;
        }
        if other_level {
            let (old, new) = (&before.level.scenario, &after.scenario);
            self.follow_rows(editor, |subject| new.follow(old, subject));
            if old.layers.iter().map(|layer| &layer.key).ne(new.layers.iter().map(|layer| &layer.key)) {
                editor.active_layer = PlacementSource::Scenario;
            }
            hierarchy.follow(new.game, &editor.selection);
        }
        shown.level = Some(Arc::clone(&after));
        shown.index = Some(Arc::clone(&index));
        self.generation += 1;
        self.shown = Some(Arc::new(ShownLevel { level: after, index, generation: self.generation }));
    }

    /// The change cannot be made in place. The second time for the same
    /// versions a load has already shown that it cannot help.
    fn ask_for_load(&mut self, why: String, told: Changes, places: Places) -> LiveStep {
        self.release(places);
        if told.0.values().all(|change| self.asked.holds(change)) {
            self.fail(told);
            return LiveStep::Failed(why);
        }
        self.asked.add_all(told);
        LiveStep::Reload(why)
    }

    fn fail(&mut self, told: Changes) {
        self.waiting.0.retain(|_, change| !told.holds(change));
        self.failed.add_all(told);
    }

    /// Take over what a job read into the list of the shown level: `seen` may
    /// name every tag of the level or only those the job asked for.
    ///
    /// A version is noted only if the level has all of it. The version of a
    /// value that is still being typed is not, so the settled change that
    /// follows comes through; nor is one that was not told, as the job looked
    /// only at the parts it was told of.
    fn note_reads(&mut self, told: &Changes, seen: &TagReadList, reads: &mut TagReadList) {
        let before = reads.clone();
        // Tags that came in are at the version they were read at.
        reads.merge(seen);
        for (tag, version) in seen.iter() {
            let Some(old) = before.get(tag) else { continue };
            match told.0.get(tag) {
                Some(change) if !change.settled => {
                    // The refresh deliberately returns the settled version
                    // even when it installed cheaper edits from the draft.
                    reads.set(tag, old.clone());
                    self.loose.insert(tag.clone());
                }
                // The page does not show unsaved edits, and this is one.
                Some(change) if version.same(old) && !change.to.same(old) => {
                    self.loose.remove(tag);
                }
                Some(change) => {
                    reads.set(tag, change.to.clone());
                    self.set_loose(tag, !version.same(&change.to));
                }
                None if version.same(old) => {}
                None => {
                    reads.set(tag, old.clone());
                    self.set_loose(tag, true);
                }
            }
        }
        for change in told.0.values().filter(|change| seen.get(&change.tag).is_none()) {
            if before.get(&change.tag).is_some() {
                if change.settled {
                    reads.set(&change.tag, change.to.clone());
                }
                self.set_loose(&change.tag, !change.settled);
            }
        }
    }

    fn set_loose(&mut self, tag: &TagKey, loose: bool) {
        if loose {
            self.loose.insert(tag.clone());
        } else {
            self.loose.remove(tag);
        }
    }

    // -----------------------------------------------------------------------
    // Rows and places

    /// Every kept reference to a row, over an edit or a load.
    fn follow_rows(&mut self, editor: &mut EditorTabState, follow: impl Fn(SubjectRef) -> Option<SubjectRef>) {
        editor.remap(&follow);
        for places in [&mut self.drag, &mut self.released] {
            *places = std::mem::take(places).into_iter().filter_map(|(subject, pose)| Some((follow(subject)?, pose))).collect();
        }
    }

    /// The drag was committed: what it moved stays there until its edit lands.
    fn end_drag(&mut self) {
        self.released.append(&mut self.drag);
    }

    /// Hold `places` again; where a later drag left the same thing wins.
    fn release(&mut self, places: Places) {
        for (subject, pose) in places {
            self.released.entry(subject).or_insert(pose);
        }
    }

    /// Show what is dragged, or waits for its edit, where it was left.
    fn place_held(&mut self, shown: &mut LoadedPreview) {
        let Some(level) = &shown.level else { return };
        let held = self.released.iter().filter(|(subject, _)| !self.drag.contains_key(*subject)).chain(&self.drag);
        let rows: Vec<_> = held.filter_map(|(subject, pose)| Some((level.scenario.slot_of(subject)?, *pose))).collect();
        self.show_at(shown, &rows);
    }

    /// Show the placements in `slots` where the document has them.
    fn put_back(&mut self, slots: impl Iterator<Item = PlacementSlot>, shown: &mut LoadedPreview) {
        let Some(level) = &shown.level else { return };
        let rows: Vec<_> = slots.filter_map(|slot| Some((slot, pose_in(&level.scenario, slot)?))).collect();
        self.show_at(shown, &rows);
    }

    fn show_at(&mut self, shown: &mut LoadedPreview, places: &[(PlacementSlot, PlacementPose)]) {
        if let Err(why) = show_at(shown, places) {
            self.not_placed(why);
        }
    }

    /// The world refused a move. What was held goes with it: in the next world
    /// the same place would be refused again.
    fn not_placed(&mut self, why: String) {
        self.drag.clear();
        self.released.clear();
        self.unplaced = Some(why);
    }
}

impl CommittedState {
    /// From what the level has to this state. What the commits in between
    /// changed is not kept, so each tag counts as changed whole.
    fn changes(&self, reads: &TagReadList) -> Changes {
        let mut changes = Changes::default();
        for (tag, to) in &self.versions {
            if let Some(from) = reads.get(tag).filter(|from| !from.same(to)) {
                changes.add(TagChange {
                    tag: tag.clone(),
                    from: from.clone(),
                    to: to.clone(),
                    parts: ChangedParts::Whole,
                    cause: ChangeCause::Edit,
                    settled: true,
                });
            }
        }
        changes
    }
}

// ---------------------------------------------------------------------------
// Changes

/// At most one change per tag: from the oldest state to the newest.
#[derive(Default)]
struct Changes(BTreeMap<TagKey, TagChange>);

impl Changes {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn to_vec(&self) -> Vec<TagChange> {
        self.0.values().cloned().collect()
    }

    /// `later` came after everything here.
    fn add(&mut self, later: TagChange) {
        let change = match self.0.remove(&later.tag) {
            Some(earlier) => joined(earlier, later),
            None => later,
        };
        self.0.insert(change.tag.clone(), change);
    }

    fn add_all(&mut self, later: Changes) {
        for (_, change) in later.0 {
            self.add(change);
        }
    }

    /// `earlier` came before everything here.
    fn put_before(&mut self, earlier: Changes) {
        for (tag, change) in earlier.0 {
            let change = match self.0.remove(&tag) {
                Some(later) => joined(change, later),
                None => change,
            };
            self.0.insert(tag, change);
        }
    }

    /// Whether the tag is here and ends at the same version.
    fn holds(&self, change: &TagChange) -> bool {
        self.0.get(&change.tag).is_some_and(|held| held.to.same(&change.to))
    }

    /// Take out the change of the same tag if it ends at another version.
    fn take_other(&mut self, change: &TagChange) -> Option<Changes> {
        if self.holds(change) {
            return None;
        }
        self.0.remove_entry(&change.tag).map(|entry| Changes(BTreeMap::from([entry])))
    }

    /// Whether rows of `scenario` may have other numbers after them.
    fn move_rows_of(&self, scenario: &ScenarioModel) -> bool {
        !self.is_empty() && scenario.tags().filter_map(|tag| self.0.get(tag)).any(|change| moves_rows(&change.parts, scenario.game))
    }
}

fn joined(earlier: TagChange, later: TagChange) -> TagChange {
    let TagChange { tag, to, parts, cause, settled, .. } = later;
    TagChange { tag, from: earlier.from, to, parts: joined_parts(earlier.parts, parts), cause, settled }
}

fn joined_parts(earlier: ChangedParts, later: ChangedParts) -> ChangedParts {
    match (earlier, later) {
        (ChangedParts::Whole, _) | (_, ChangedParts::Whole) => ChangedParts::Whole,
        (ChangedParts::Nothing, parts) | (parts, ChangedParts::Nothing) => parts,
        (ChangedParts::Fields(mut paths), ChangedParts::Fields(more)) => {
            for path in more {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            if paths.len() > MOST_PATHS { ChangedParts::Whole } else { ChangedParts::Fields(paths) }
        }
    }
}

// ---------------------------------------------------------------------------
// What a change reaches

/// The blocks that say which tags a scenario is merged from: with them the
/// numbers of the merged tags change.
const LAYER_LISTS: [&str; 2] = ["child scenarios", "scenario resources"];

/// Whether a change of a scenario, or of a tag merged into it, may give rows
/// other numbers. A changed value inside an element gives none.
fn moves_rows(parts: &ChangedParts, game: GameId) -> bool {
    match parts {
        ChangedParts::Nothing => false,
        ChangedParts::Whole => true,
        ChangedParts::Fields(paths) => {
            LAYER_LISTS.iter().any(|list| parts.touches_name(list)) || paths.iter().any(|path| rows_for(game).any(|row| is_block_of(path, row)))
        }
    }
}

/// Whether `path` names the block of `row`, or one that its elements are in,
/// and not something inside an element.
fn is_block_of(path: &TagFieldPath, row: &SubjectBlock) -> bool {
    let Some(last) = path.segments.last().filter(|last| last.index.is_none()) else { return false };
    // Structs on the way have no index and are no hop of the row.
    let mut hops = path.segments.iter().filter(|segment| segment.index.is_some()).chain([last]).map(|segment| segment.name.as_str());
    let Some(first) = hops.next() else { return false };
    let Some((block, inner)) = row.block.split_first() else { return false };
    let in_resource = row.resource.is_some_and(|resource| resource.block.eq_ignore_ascii_case(first));
    (block.eq_ignore_ascii_case(first) || in_resource) && {
        let mut inner = inner.iter();
        hops.all(|hop| inner.next().is_some_and(|name| name.eq_ignore_ascii_case(hop)))
    }
}

/// Whether a change may show in the placed objects: their blocks, their
/// palettes, the names they are joined by, or the list of merged tags.
fn reaches_placements(parts: &ChangedParts, game: GameId) -> bool {
    let of_row = |row: &SubjectBlock| {
        let palette = row.palette.map(|palette| palette.block);
        let (block, resource_palette) = row.resource.map_or((None, None), |resource| (Some(resource.block), resource.palette));
        row.block.first().copied().into_iter().chain(palette).chain(block).chain(resource_palette).any(|name| parts.touches_name(name))
    };
    LAYER_LISTS.iter().chain(&["object names", "names"]).any(|name| parts.touches_name(name))
        || rows_for(game).filter(|row| matches!(row.id, SubjectBlockId::Object(_))).any(of_row)
}

/// The older of the two neighbors to join: the oldest pair whose newer one
/// changed no placed object, else the oldest pair.
fn pair_to_join(placements: impl Iterator<Item = Option<bool>>) -> usize {
    placements.skip(1).position(|reached| reached == Some(false)).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Placements

/// Whether rows came, went or have another number: what names rows of `old`
/// by number names the wrong ones of `new` then.
fn renumbered(old: &Arc<ScenarioModel>, new: &Arc<ScenarioModel>) -> bool {
    if Arc::ptr_eq(old, new) {
        return false;
    }
    let same = |a: &Placement, b: &Placement| (a.gone, a.source, a.kind, a.block_index) == (b.gone, b.source, b.kind, b.block_index);
    old.placements.slots() != new.placements.slots()
        || (0..new.placements.slots()).any(|slot| match (old.placements.get(slot), new.placements.get(slot)) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b) && !same(a, b),
            (None, None) => false,
            (Some(_), None) | (None, Some(_)) => true,
        })
}

/// The reference that `subject` of `before` has in `after`, which was loaded
/// and not edited. A load gives slots anew, without those of deleted rows, so
/// a placement is found by what it is; `ScenarioModel::follow` goes by slot
/// and serves the rest.
fn carried(before: &ScenarioModel, after: &ScenarioModel, subject: SubjectRef) -> Option<SubjectRef> {
    if !matches!(subject, SubjectRef::Placement { .. }) {
        return after.follow(before, subject);
    }
    let old = &before.placements[before.slot_of(&subject)?];
    let owner = &before.layers.get(old.source.layer())?.key;
    let owns = |model: &ScenarioModel, row: &Placement| row.kind == old.kind
        && model.layers.get(row.source.layer()).is_some_and(|layer| layer.key == *owner);
    let is_it = |row: &Placement| {
        let same_definition = match (&old.definition, &row.definition) {
            (Some(old), Some(new)) => {
                old.group == new.group && old.path.eq_ignore_ascii_case(&new.path)
            }
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        row.unique_id == old.unique_id && same_definition && row.position == old.position
    };
    let there = after.slot_of(&subject).filter(|slot| owns(after, &after.placements[*slot]));
    if there.is_some_and(|slot| is_it(&after.placements[slot])) {
        return Some(subject);
    }
    let mut alike = after.placements.living().filter(|(_, row)| owns(after, row) && is_it(row));
    if let (Some((slot, _)), None) = (alike.next(), alike.next()) {
        return Some(after.subject_of(slot));
    }
    if GameRules::of(Some(before.game)).scenario.unique_ids {
        let mut ids = after.placements.living().filter(|(_, row)| owns(after, row) && row.unique_id == old.unique_id);
        if let (Some((slot, _)), None) = (ids.next(), ids.next()) {
            return Some(after.subject_of(slot));
        }
    }
    // Changed in place, if none came and none went.
    let count = |model: &ScenarioModel| model.placements.living().filter(|(_, row)| owns(model, row)).count();
    (there.is_some() && count(before) == count(after)).then_some(subject)
}

fn pose_in(scenario: &ScenarioModel, slot: PlacementSlot) -> Option<PlacementPose> {
    let row = scenario.placements.get(slot.at())?;
    (!row.gone).then(|| PlacementPose::of(row))
}

/// Whether the index of instances and placements has to hear of an edit.
fn reaches_instances(report: &EditReport) -> bool {
    !report.rows.is_empty() || !report.added.is_empty() || !report.retired.is_empty() || !report.placements.is_empty()
}

fn world_ref(world: &RenderWorld) -> WorldRef<'_> {
    WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects }
}

/// Show placements at `places`; nothing but the drawn world changes. After an
/// error the world may never be drawn again (`RenderWorld::edit`).
fn show_at(shown: &mut LoadedPreview, places: &[(PlacementSlot, PlacementPose)]) -> Result<(), String> {
    if places.is_empty() {
        return Ok(());
    }
    let Some(editor) = shown.world.game.editor() else { return Ok(()) };
    let edit = {
        // Gone before the edit is applied, or the world would copy what this
        // still shares.
        let view = EditView {
            assets: Arc::clone(&shown.world.assets),
            instances: Arc::clone(&shown.world.instances),
            objects: Arc::clone(&shown.world.objects),
            level: shown.level.clone(),
        };
        editor.moved(&view, places)
    };
    shown.world.edit(edit).map(drop)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use blam_render::render::render_game_frame::{ExposureRule, FrameContext, GameFrame, StepContext, ViewContext};
    use blam_render::render::render_layer_filter::AvailableLayers;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_scene_patch::{EditRefused, WorldEdit, WorldEditor};
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_visibility::VisibleLevel;
    use blam_render::render::render_world::SimWorld;
    use blam_render::render::views::render_view_frame::{ExposureValue, GameView, GameViewState, OwnerId};
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_shade::interface::TextureKind;
    use blam_sim::objects::object_placement::{CreationOptions, ObjectType};
    use blam_sim::scenario::level_edit::ScenarioChange;
    use blam_sim::scenario::scenario_zone_state::LevelInputs;
    use blam_sim::tag_files::Tags;
    use blam_sim::visibility::visibility_collection::CameraClusterState;
    use blam_tags::StoreId;

    use super::*;
    use crate::app::kits::kit::KitId;
    use crate::app::model_preview::next::host::panel::PanelTag;
    use crate::core::document::ContentStamp;

    fn scenario() -> TagKey {
        let store = StoreId::of(Path::new("live level tests"), Some(GameId::Halo3), None);
        TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"scnr"), "scenario", r"levels\test\test"))
    }

    fn at(revision: u64) -> TagVersion {
        TagVersion::Document { id: 1, revision }
    }

    fn fields(paths: &[&str]) -> ChangedParts {
        ChangedParts::Fields(paths.iter().map(|path| TagFieldPath::parse(path)).collect())
    }

    fn change(from: u64, to: u64, parts: ChangedParts, settled: bool) -> TagChange {
        TagChange { tag: scenario(), from: at(from), to: at(to), parts, cause: ChangeCause::Edit, settled }
    }

    fn list(revision: u64) -> TagReadList {
        let mut reads = TagReadList::default();
        reads.set(&scenario(), at(revision));
        reads
    }

    fn told(change: TagChange) -> Changes {
        let mut changes = Changes::default();
        changes.add(change);
        changes
    }

    #[test]
    fn changes_of_one_tag_join_from_the_first_state_to_the_last() {
        let (position, name) = (["scenery[2]/object data/position"], ["scenery[2]/name"]);
        let mut changes = told(change(1, 2, fields(&position), false));
        changes.add(change(2, 3, fields(&name), true));
        let all = changes.to_vec();
        assert_eq!(all.len(), 1);
        assert!(all[0].from.same(&at(1)) && all[0].to.same(&at(3)) && all[0].settled);
        assert_eq!(all[0].parts, fields(&[position[0], name[0]]));

        changes.put_before(told(change(0, 1, ChangedParts::Whole, true)));
        let all = changes.to_vec();
        assert!(all[0].from.same(&at(0)) && all[0].to.same(&at(3)));
        assert_eq!(all[0].parts, ChangedParts::Whole);
        assert_eq!(joined_parts(ChangedParts::Nothing, fields(&name)), fields(&name));
    }

    #[test]
    fn a_save_only_notes_its_version() {
        let (mut live, mut reads) = (LiveSync::default(), list(1));
        live.changed(&[change(1, 2, ChangedParts::Nothing, true)], &mut reads);
        assert!(!live.has_work());
        assert!(reads.get(&scenario()).is_some_and(|version| version.same(&at(2))));
        // The control: content waits, and its version is noted when it is in the level.
        live.changed(&[change(2, 3, fields(&["scenery[0]/name"]), true)], &mut reads);
        assert!(live.has_work());
        assert!(reads.get(&scenario()).is_some_and(|version| version.same(&at(2))));
    }

    /// A value that is being typed shows at once; the settled change that
    /// follows has the same content and still has to come through, as only it
    /// samples the light of what moved.
    #[test]
    fn a_settled_change_follows_the_one_that_was_typed() {
        let (mut live, mut reads) = (LiveSync::default(), list(1));
        let typed = change(1, 2, fields(&["scenery[0]/scale"]), false);
        live.note_reads(&told(typed), &list(2), &mut reads);
        assert!(reads.get(&scenario()).is_some_and(|version| version.same(&at(1))));
        let settled = change(1, 2, fields(&["scenery[0]/scale"]), true);
        live.changed(std::slice::from_ref(&settled), &mut reads);
        assert!(live.has_work());

        live.waiting = Changes::default();
        live.note_reads(&told(settled.clone()), &list(2), &mut reads);
        live.changed(&[settled], &mut reads);
        assert!(!live.has_work());
    }

    /// Undone before the settled change came: the document is where the list
    /// says the level is, and the level shows what was typed.
    #[test]
    fn a_typed_value_that_is_taken_back_is_taken_out_of_the_level() {
        let (mut live, mut reads) = (LiveSync::default(), list(1));
        live.note_reads(&told(change(1, 2, fields(&["scenery[0]/scale"]), false)), &list(1), &mut reads);
        live.changed(&[change(2, 1, fields(&["scenery[0]/scale"]), true)], &mut reads);
        assert!(live.has_work());
    }

    /// A tag that no refresh and no load can take in is not loaded forever.
    #[test]
    fn a_load_is_asked_for_once_per_version() {
        let (mut live, mut reads) = (LiveSync::default(), list(1));
        let broken = change(1, 2, ChangedParts::Whole, true);
        assert!(matches!(live.ask_for_load("sky".to_owned(), told(broken.clone()), Places::new()), LiveStep::Reload(_)));
        live.changed(std::slice::from_ref(&broken), &mut reads);
        assert!(!live.has_work());
        assert!(matches!(live.ask_for_load("sky".to_owned(), told(broken), Places::new()), LiveStep::Failed(_)));
        // Another version is another try, and Retry one more.
        live.changed(&[change(2, 3, fields(&["skies[0]/sky"]), true)], &mut reads);
        assert!(live.has_work());
        assert!(live.waiting.to_vec()[0].from.same(&at(1)));
    }

    #[test]
    fn a_change_heard_during_load_replays_only_where_it_is_missing() {
        let (mut live, mut no_level) = (LiveSync::default(), TagReadList::default());
        live.changed(&[change(1, 2, fields(&["scenery[0]/scale"]), true)], &mut no_level);
        assert!(!live.has_work(), "the picture doesn't read this tag yet");

        live.replay_after_load(&list(1));
        assert!(live.has_work(), "the candidate loaded from before the change");
        live.replay_after_load(&list(2));
        assert!(!live.has_work(), "the candidate already read the change");
        live.replay_after_load(&list(1));
        assert!(live.has_work(), "a rollback restored the older picture");
    }

    #[test]
    fn cancelling_a_replacement_requeues_an_unapplied_reload() {
        let (mut live, mut reads) = (LiveSync::default(), list(1));
        let new = change(1, 2, ChangedParts::Whole, true);
        assert!(matches!(live.ask_for_load("sky".to_owned(), told(new), Places::new()), LiveStep::Reload(_)));
        live.retry();
        live.sort_out(&mut reads);
        assert!(live.has_work());
        assert!(live.asked.is_empty());
        assert!(live.waiting.to_vec()[0].to.same(&at(2)));
    }

    #[test]
    fn replacement_reload_remains_replayable_if_the_held_world_returns() {
        let mut live = LiveSync::default();
        let new = change(1, 2, ChangedParts::Whole, true);
        assert!(matches!(live.ask_for_load("sky".to_owned(), told(new), Places::new()), LiveStep::Reload(_)));
        live.replay_after_load(&list(2));
        assert!(!live.has_work());
        assert!(live.asked.is_empty());
        live.replay_after_load(&list(1));
        assert!(live.has_work());
    }

    #[test]
    fn rows_move_with_their_blocks_and_not_with_values() {
        let moves = |path: &str| moves_rows(&fields(&[path]), GameId::HaloReach);
        for block in ["scenery", "squads", "squads[3]/spawn points", "scripting data[0]/point sets"] {
            assert!(moves(block), "{block}");
        }
        for value in ["scenery[4]/object data/position", "squads[3]/name", "scenery palette[1]/name", "local north"] {
            assert!(!moves(value), "{value}");
        }
        assert!(moves("scenario resources[0]/new split resources"));
        assert!(moves_rows(&ChangedParts::Whole, GameId::HaloReach));
        assert!(!moves_rows(&ChangedParts::Nothing, GameId::HaloReach));
    }

    /// Every move is an edit without content.
    struct EmptyMoves;

    impl WorldEditor for EmptyMoves {
        fn prepare(&self, _: &EditView, _: &ScenarioChange, _: &Tags) -> Result<WorldEdit, EditRefused> {
            Ok(WorldEdit::default())
        }

        fn complete(&self, _: &EditView, _: &Tags) -> Result<Option<WorldEdit>, EditRefused> {
            Ok(None)
        }

        fn moved(&self, _: &EditView, _: &[(PlacementSlot, PlacementPose)]) -> WorldEdit {
            WorldEdit::default()
        }
    }

    /// The frame of a world that breaks as soon as something in it is moved.
    struct BreaksWhenMoved(Box<dyn GameFrame>);

    impl GameFrame for BreaksWhenMoved {
        fn step(&mut self, cx: &StepContext<'_>, sim: &mut SimWorld) {
            self.0.step(cx, sim);
        }

        fn visible(&self, cx: &ViewContext<'_>, cluster: &mut CameraClusterState, state: &mut GameViewState) -> VisibleLevel {
            self.0.visible(cx, cluster, state)
        }

        fn view(&self, cx: &ViewContext<'_>, visible: &VisibleLevel, state: &mut GameViewState, exposure: ExposureValue) -> GameView {
            self.0.view(cx, visible, state, exposure)
        }

        fn frame(&self, cx: &FrameContext<'_>) -> FrameDesc {
            self.0.frame(cx)
        }

        fn warm(&self, cx: &FrameContext<'_>, images: &mut dyn FnMut(MaterialTexture, TextureKind)) -> FrameDesc {
            self.0.warm(cx, images)
        }

        fn exposure_rule(&self) -> Option<Box<dyn ExposureRule>> {
            self.0.exposure_rule()
        }

        fn new_view_state(&self) -> GameViewState {
            self.0.new_view_state()
        }

        fn editor(&self) -> Option<Arc<dyn WorldEditor>> {
            Some(Arc::new(EmptyMoves))
        }

        fn layers(&self) -> AvailableLayers {
            self.0.layers()
        }

        fn edited(&mut self, _: &StepContext<'_>, _: &EditReport) {
            panic!("a feature cannot follow the move");
        }

        fn notes(&self) -> Vec<String> {
            self.0.notes()
        }
    }

    /// The world never draws another picture after it broke, so the page loads
    /// a new one, once, and holds nothing that would break that one too.
    #[test]
    fn a_drag_that_breaks_the_world_asks_for_another_one() {
        let path = r"levels\test\test";
        let layout = crate::core::bundled::locate_definitions_root().join("halo3_mcc/scenario.json");
        let mut tag = blam_tags::TagFile::new(layout).expect("the scenario definition");
        tag.root_mut().field_mut("scenery").expect("scenery").as_block_mut().expect("a block").add_element();
        let kit = blam_sim::tag_files::test_kits::documents(GameId::Halo3, vec![(b"scnr", path, tag.clone())]);
        let level = LoadedLevel::load(&kit.tags(), &LevelInputs {
            scenario: path, selection: None, creation: CreationOptions::default(), previous: None, threads: 1,
        }).expect("a level without a BSP");
        let mut world = RenderWorld::of_scene(Some(GameId::Halo3), Scene::default());
        let bare = std::mem::replace(&mut world.game, RenderWorld::of_scene(Some(GameId::Halo3), Scene::default()).game);
        world.game = Box::new(BreaksWhenMoved(bare));
        let mut shown = LoadedPreview {
            world,
            level: Some(Arc::new(level)),
            object: None,
            index: None,
            complete: true,
            reads: TagReadList::default(),
            steps: Vec::new(),
            notes: Vec::new(),
        };

        let ctx = eframe::egui::Context::default();
        let tag = Arc::new(tag);
        let page = PanelTag {
            kit: KitId(0),
            key: path,
            display_path: path,
            tag: &tag,
            stamp: ContentStamp { document: 1, revision: 0 },
            tags: &kit,
            game: Some(GameId::Halo3),
        };
        let cx = LevelPageCx { ctx: &ctx, tag: &page, owner: OwnerId(1) };
        let (mut live, mut editor, mut hierarchy) = (LiveSync::default(), EditorTabState::default(), HierarchyState::default());
        assert!(matches!(live.step(&mut shown, &cx, &mut editor, &mut hierarchy), LiveStep::Idle), "control: nothing was moved");

        let subject = SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: 0 };
        let pose = PlacementPose { position: [1.0, 0.0, 0.0], rotation: Default::default(), scale: 1.0 };
        live.drag(&mut shown, &[(subject, pose)]);
        assert!(!live.is_dragging(), "no later world is given the same move");
        let LiveStep::Reload(why) = live.step(&mut shown, &cx, &mut editor, &mut hierarchy) else { panic!("the world stays broken") };
        assert!(why.contains("cannot follow the move"), "{why}");
        assert!(matches!(live.step(&mut shown, &cx, &mut editor, &mut hierarchy), LiveStep::Idle), "it is asked for once");
    }

    #[test]
    fn states_are_joined_where_no_placed_object_changed() {
        assert_eq!(pair_to_join([Some(true), Some(true), Some(false), Some(false)].into_iter()), 1);
        assert_eq!(pair_to_join([Some(false), Some(true), Some(true)].into_iter()), 0);
        assert_eq!(pair_to_join([None, None].into_iter()), 0);
        let reaches = |path: &str| reaches_placements(&fields(&[path]), GameId::Halo3Odst);
        assert!(reaches("scenery[0]/object data/position") && reaches("object names") && reaches("crate palette"));
        assert!(!reaches("cutscene flags[2]/position"));
    }
}
