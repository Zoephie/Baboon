//! Preview loading and refresh at the app frame boundary.

use std::sync::{Arc, OnceLock};

use blam_render::main::preview_load::{LoadError, LoadServices, LoadedPreview, PreviewLoad, Refresh, RefreshBase};
use blam_sim::animations::clip_poses::ObjectClips;
use blam_sim::models::models::{LoadedObject, LoadedRenderModel, ModelErrorPrimitive, load_error_reports, load_helpers};
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::tag_files::TagKit;
use blam_sim::units::units::{UnitHolds, kit_equippables};
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagKey, TagReadList, TagVersion};
use eframe::egui;

use super::changes::{DueChanges, put};
use super::job::{JobKind, LoadJob, drop_off_thread};
use super::settings::{LoadNeed, ObjectChoices};
use crate::app::editor::is_previewable_geometry_group_for_game;
use crate::app::model_preview::animation::decode_picked_clip;
use crate::app::model_preview::data::{clip_after_load, load_notes};
use crate::app::model_preview::next::host::level_tab::LevelPageCx;
use crate::app::model_preview::next::host::panel::{PanelTag, is_scenario};
use crate::app::model_preview::next::host::state::{Host, begin_app_frame, host};
use crate::app::model_preview::next::host::view::WorldAdoption;
use crate::app::model_preview::panel::notes::{Note, NoteLevel, NoteSource};
use crate::app::model_preview::snapshot;
use crate::app::model_preview::state::{ModelTagPanelTab, OBJECT_PANE, ObjectAdoption, PreviewTab};
use crate::app::ui_kit::pace::window_hidden;
use crate::app::Baboon;
use crate::core::source::store::tag_key;

pub(in crate::app::model_preview) struct RefreshJob {
    job: LoadJob<Refresh>,
    changes: Vec<TagChange>,
    animation: Arc<OnceLock<LoadedObject>>,
}

pub(in crate::app::model_preview) struct HelpersRead {
    reads: TagReadList,
    notes: Vec<Arc<str>>,
}

pub(in crate::app::model_preview) struct ErrorReports {
    primitives: Arc<[ModelErrorPrimitive]>,
    reads: TagReadList,
    notes: Vec<Arc<str>>,
}

impl Baboon {
    pub(in crate::app) fn previews_tags_changed(&mut self, changes: &[TagChange], ctx: &egui::Context) {
        let unsaved = self.model.prefs.viewport.unsaved_edits;
        for kit in &self.model.kits {
            let Some(source) = &kit.source else { continue };
            let in_kit: Vec<_> = changes.iter().filter(|change| change.tag.store == source.tags.store().id()).cloned().collect();
            if in_kit.is_empty() {
                continue;
            }
            let documents: Vec<_> = kit.parsed_tags.iter().filter_map(|(key, document)| {
                let tag = tag_key(&source.tags, kit.entry_for_key(key)?);
                in_kit.iter().any(|change| change.tag == tag).then_some((tag, key, document))
            }).collect();
            for (key, tab) in &mut self.views[kit.id].caches.model_previews {
                let Some(entry) = kit.entry_for_key(key) else { continue };
                let own = tag_key(&source.tags, entry);
                let applicable: Vec<_> = in_kit.iter().filter_map(|change| {
                    let open = documents.iter().find(|(tag, _, _)| *tag == change.tag);
                    let shows = change.tag == own || unsaved || open.is_some_and(|(_, edited, _)| {
                        kit.held_documents.get(*edited).is_some_and(|holders| holders.contains(key))
                    });
                    if !shows && matches!(change.to, TagVersion::Document { .. }) {
                        return None;
                    }
                    if shows && matches!(change.cause, ChangeCause::Disk | ChangeCause::Mount | ChangeCause::Delete)
                        && open.is_some_and(|(_, _, document)| !document.matches_file())
                    {
                        return None;
                    }
                    Some(super::live::committed_for_page(tab, change, open.map(|(_, _, doc)| *doc), source.game))
                }).collect();
                note_tab_changes(tab, &own, &applicable);
            }
        }
        self.start_visible_refreshes(ctx);
    }

    pub(in crate::app) fn update_previews(&mut self, ctx: &egui::Context) {
        if ctx.current_pass_index() > 0 {
            return;
        }
        begin_app_frame(ctx);
        let host = host(ctx);
        let frame = host.as_ref().map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame());
        let shown = !window_hidden(ctx);
        for kit in &self.model.kits {
            let view = &mut self.views[kit.id];
            let tabs = &mut view.caches.model_previews;
            for (key, tab) in tabs.iter_mut() {
                tab.hud.poll(&mut tab.changes);
                let visible = shown && drawn_recently(tab, frame);
                if let Some(job) = &tab.object.job {
                    job.set_visible(visible);
                }
                if let Some(level) = &mut tab.level {
                    if let Some(job) = &level.job {
                        job.set_visible(visible);
                    }
                    level.poll_load(ctx);
                }
                let state = &tab.object;
                if (state.adoption.is_some() || state.job.is_some() || state.refresh.is_some() || state.complete.is_some()
                    || state.helpers.is_some() || state.error_report_job.is_some())
                    && let Some((source, entry)) = kit.source.as_ref().zip(kit.entry_for_key(key))
                {
                    let own = tag_key(&source.tags, entry);
                    poll_adoption(tab, &own, host.as_deref());
                    poll_object(tab, &own);
                }
                if tab.object.animation.decoding.is_some() && tab.object.job.is_none() {
                    decode_picked_clip(&mut tab.object, false, ctx);
                }
            }
            if let Some(host) = &host
                && (view.chimp.has_snapshot_work() || tabs.values().any(|tab| {
                    !matches!(tab.snapshot, snapshot::SnapshotPhase::Idle | snapshot::SnapshotPhase::Confirming(_))
                }))
            {
                let chimp = &mut view.chimp;
                if let Some(status) = host.with_viewport_mut(|viewport| {
                    for tab in tabs.values_mut() {
                        snapshot::advance(ctx, tab, viewport);
                    }
                    chimp.advance_snapshots(ctx, viewport)
                }).flatten() {
                    self.model.status = status;
                }
            }
        }
        self.start_visible_refreshes(ctx);
    }

    pub(super) fn start_visible_refreshes(&mut self, ctx: &egui::Context) {
        if window_hidden(ctx) {
            return;
        }
        let frame = app_frame(ctx);
        for (index, kit) in self.model.kits.iter().enumerate() {
            let tabs = &mut self.views[kit.id].caches.model_previews;
            // Tab order decides which simultaneous visible job enters the queue first.
            for key in &kit.open_tabs {
                let Some(tab) = tabs.get_mut(key) else { continue };
                if drawn_recently(tab, frame) && (tab.changes.is_waiting() || tab.object.load_again) {
                    request_work(&self.model, index, key, tab, ctx);
                }
            }
        }
    }

    pub(in crate::app) fn request_preview_work(&mut self, kit_index: usize, key: &str, ctx: &egui::Context) -> bool {
        let Some(kit) = self.model.kits.get(kit_index) else { return false };
        let Some(tab) = self.views[kit.id].caches.model_previews.get_mut(key) else { return false };
        if tab.active_tab != ModelTagPanelTab::ModelPreview || window_hidden(ctx) {
            return false;
        }
        tab.object.drawn = Some(app_frame(ctx));
        if let Some(job) = tab.level.as_ref().and_then(|level| level.job.as_ref()) {
            job.set_visible(true);
        }
        request_work(&self.model, kit_index, key, tab, ctx)
    }
}

fn drawn_recently(tab: &PreviewTab, frame: u64) -> bool {
    tab.active_tab == ModelTagPanelTab::ModelPreview
        && tab.object.drawn.is_some_and(|drawn| frame.saturating_sub(drawn) <= 1)
}

fn app_frame(ctx: &egui::Context) -> u64 {
    host(ctx).map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame())
}

pub(super) fn note_tab_changes(tab: &mut PreviewTab, own: &TagKey, changes: &[TagChange]) {
    tab.changes.note_for_hud(changes);
    if let Some(level) = &mut tab.level {
        let mut empty = TagReadList::default();
        let reads = level.shown.as_mut().map_or(&mut empty, |shown| &mut shown.reads);
        level.live.changed(changes, reads);
        return;
    }
    let state = &mut tab.object;
    note_report_changes(state, changes);
    if state.adoption_failure.is_some()
        && let Some(shown) = state.shown()
        && changes.iter().any(|change| shown.reads.affected_by(change))
    {
        tab.changes.give_back(std::mem::take(&mut state.load_changes));
    }
    for change in changes {
        if state.helpers.is_some() {
            put(&mut state.helper_changes, change.clone());
        } else if state.helpers_read.get().is_some_and(|done| done.reads.affected_by(change)) {
            if change.parts == ChangedParts::Nothing {
                if let Some(done) = Arc::get_mut(&mut state.helpers_read).and_then(OnceLock::get_mut) {
                    done.reads.set(&change.tag, change.to.clone());
                }
            } else {
                invalidate_helpers(state);
            }
        }
    }
    let mut empty = TagReadList::default();
    let reads = state.shown_mut().map_or(&mut empty, |shown| &mut shown.reads);
    tab.changes.note(changes, own, reads);
}

fn request_work(model: &crate::app::model::Model, index: usize, key: &str, tab: &mut PreviewTab, ctx: &egui::Context) -> bool {
    let kit = &model.kits[index];
    let Some((source, entry)) = kit.source.as_ref().zip(kit.entry_for_key(key)) else { return false };
    update_held(model, index, key, tab);
    if is_scenario(entry.group_tag, kit.names.name_for(entry.group_tag)) || tab.level.is_some() {
        let Some(level) = tab.level.as_mut().filter(|_| tab.changes.wants_everything()) else { return false };
        let Some((document, tags)) = kit.parsed_tags.get(key).zip(model.page_tags(index, key, tab.changes.drafts())) else { return false };
        let (tag, stamp) = document.share();
        let tag = PanelTag { kit: kit.id, key, display_path: &entry.display_path, tag: &tag, stamp, tags: &tags, game: source.game };
        tab.changes.take();
        tab.object.load_again = false;
        level.reload(&LevelPageCx { ctx, tag: &tag, prefs: &model.prefs.viewport, owner: tab.views.owner() });
        return true;
    }
    if !is_previewable_geometry_group_for_game(entry.group_tag, &kit.names, source.game) {
        return false;
    }
    let Some(host) = host(ctx) else { return false };
    let tag = tag_key(&source.tags, entry);
    let state = &mut tab.object;
    if state.adoption.is_some() {
        return false;
    }
    let choices = ObjectChoices::of(state);
    if state.adoption_failure.is_some() && state.asked_with.as_ref() != Some(&choices) {
        tab.changes.give_back(std::mem::take(&mut state.load_changes));
        state.asked_with = None;
        state.adoption_failure = None;
    }
    if state.job.is_some() && state.asked_with.as_ref() == Some(&choices) && !state.load_again {
        if let Some(job) = &state.job {
            job.set_visible(true);
        }
        return false;
    }
    if state.job.take().is_some() {
        tab.changes.give_back(std::mem::take(&mut state.load_changes));
        let mut empty = TagReadList::default();
        tab.changes.landed(&tag, state.shown_mut().map_or(&mut empty, |shown| &mut shown.reads));
        state.asked_with = None;
    }
    let need = if state.load_again || tab.changes.wants_everything() {
        LoadNeed::All
    } else if state.asked_with.as_ref() == Some(&choices) {
        LoadNeed::Nothing
    } else {
        choices.need(state)
    };

    let reader = || model.page_tags(index, key, tab.changes.drafts());
    let owner = tab.views.owner();
    if need != LoadNeed::Nothing {
        let Some(tags) = reader() else { return false };
        let request = choices.request(&tag, &source.source);
        let base = if need == LoadNeed::Again && !tab.changes.is_waiting() && state.refresh.is_none() {
            state.shown().map(|shown| (shown.refresh_base(), shown.reads.clone()))
        } else {
            None
        };
        if let Some(refresh) = state.refresh.take() {
            tab.changes.give_back(refresh.changes);
        }
        // Keep what this load took until an answer replaces the old world.
        state.load_changes = match tab.changes.take() {
            Some(DueChanges::Tags(changes)) => changes,
            Some(DueChanges::Everything) | None => Vec::new(),
        };
        tab.changes.begins();
        state.complete = None;
        state.helpers = None;
        state.helper_changes.clear();
        state.error_report_job = None;
        state.error_report_changes.clear();
        state.adoption_failure = None;
        state.asked_with = Some(choices);
        state.load_again = false;
        state.job = Some(LoadJob::start(ctx, JobKind::Object, true, move |job| {
            let loader = PreviewLoad::new(host.load_services(owner, tags, job));
            match base {
                Some((base, mut reads)) => {
                    let mut loaded = loader.object_again(request, &base)?;
                    // Shared forms such as the graph and helper geometry need not have been reread.
                    reads.merge(&loaded.reads);
                    loaded.reads = reads;
                    Ok(loaded)
                }
                None => loader.object(request),
            }
        }));
        return true;
    }

    if tab.changes.is_waiting() && state.refresh.is_none() && state.complete.is_none() {
        let Some(tags) = reader() else { return false };
        let Some(shown) = state.shown() else {
            tab.changes.take();
            state.needs_load();
            return true;
        };
        let base = shown.refresh_base();
        let object = shown.object.clone();
        let reads = shown.reads.clone();
        let Some(DueChanges::Tags(changes)) = tab.changes.take() else { return false };
        tab.changes.begins();
        state.complete = None;
        let told = changes.clone();
        let animation = Arc::new(OnceLock::new());
        let replaced = Arc::clone(&animation);
        let job = LoadJob::start(ctx, JobKind::Small, true, move |job| {
            refresh_object(host.load_services(owner, tags, job), &base, reads, object.as_deref(), &told, &replaced)
        });
        state.refresh = Some(RefreshJob { job, changes, animation });
        return true;
    }
    if state.refresh.is_some() || !tab.views.world_shown() {
        return false;
    }
    let mut started = false;
    if state.complete.is_none() && !state.completion_failed
        && let Some(shown) = state.shown().filter(|shown| !shown.complete)
        && let Some(tags) = reader()
    {
        let base = shown.refresh_base();
        let host = Arc::clone(&host);
        tab.changes.begins();
        state.complete = Some(LoadJob::start(ctx, JobKind::Small, false, move |job| {
            PreviewLoad::new(host.load_services(owner, tags, job)).refresh(&base, &[])
        }));
        started = true;
    }
    let wants_helpers = state.show_collision || state.show_physics || state.pose.on;
    if wants_helpers && state.helpers.is_none() && !state.helpers_failed
        && let Some(object) = state.loaded_object().filter(|object| object.helpers.get().is_none())
        && let Some(tags) = model.page_tags(index, key, tab.changes.drafts())
    {
        let object = LoadedObject { helpers: Arc::default(), ..LoadedObject::clone(object) };
        let read = Arc::new(OnceLock::new());
        state.helpers_read = Arc::clone(&read);
        state.helpers = Some(LoadJob::start(ctx, JobKind::Small, true, move |job| {
            let tags = tags.tags();
            job.cancel.watch(tags.view());
            let helpers = load_helpers(&object, &tags);
            job.cancel.check()?;
            let _ = read.set(HelpersRead { reads: tags.finish(), notes: tags.report().notes() });
            Ok(helpers)
        }));
        started = true;
    }
    if state.show_errors && state.error_report_job.is_none() && !state.error_report_failed
        && let Some(object) = state.loaded_object().filter(|object| object.error_reports.get().is_none())
        && let Some(kit) = model.page_tags(index, key, tab.changes.drafts())
    {
        // Only the accepted object receives the result, after checking the reader's versions.
        let object = LoadedObject { error_reports: Arc::default(), ..LoadedObject::clone(object) };
        state.error_report_changes.clear();
        state.error_report_job = Some(LoadJob::start(ctx, JobKind::Small, true, move |job| {
            let tags = kit.tags();
            job.cancel.watch(tags.view());
            let primitives = load_error_reports(&object, &tags);
            job.cancel.check()?;
            Ok(ErrorReports { primitives, reads: tags.finish(), notes: tags.report().notes() })
        }));
        started = true;
    }
    let decoding = state.animation.decoding.is_some();
    decode_picked_clip(state, true, ctx);
    started || (!decoding && state.animation.decoding.is_some())
}

fn update_held(model: &crate::app::model::Model, index: usize, key: &str, tab: &mut PreviewTab) {
    use std::collections::BTreeSet;

    let kit = &model.kits[index];
    let Some((source, entry)) = kit.source.as_ref().zip(kit.entry_for_key(key)) else { return };
    if kit.held_documents.is_empty() && tab.object.held.is_empty() {
        return;
    }
    let now: BTreeSet<_> = kit.held_documents.iter().filter(|(_, holders)| holders.contains(key)).map(|(key, _)| key.clone()).collect();
    let before = std::mem::replace(&mut tab.object.held, now);
    if model.prefs.viewport.unsaved_edits {
        return;
    }
    let own = tag_key(&source.tags, entry);
    let changed: Vec<_> = before.symmetric_difference(&tab.object.held).map(|key| (key.clone(), tab.object.held.contains(key))).collect();
    for (key, shows) in changed {
        if let Some((entry, document)) = kit.entry_for_key(&key).zip(kit.parsed_tags.get(&key)) {
            let tag = tag_key(&source.tags, entry);
            super::live::follow_document(tab, &own, &tag, document, shows);
        }
    }
}

impl ObjectChoices {
    fn need(&self, state: &crate::app::model_preview::state::ModelPreviewState) -> LoadNeed {
        let Some(loaded) = &state.loaded_with else { return LoadNeed::All };
        if state.shown().is_some_and(|shown| !shown.complete) && self.picks.variant != loaded.picks.variant {
            let mut now = self.clone();
            now.picks.variant.clone_from(&loaded.picks.variant);
            return now.need_from(loaded);
        }
        self.need_from(loaded)
    }
}

fn poll_object(tab: &mut PreviewTab, own: &TagKey) {
    let state = &mut tab.object;
    if let Some(result) = state.job.as_mut().and_then(LoadJob::poll) {
        state.job = None;
        let claimed = std::mem::take(&mut state.load_changes);
        let current = state.asked_with.as_ref().is_some_and(|asked| *asked == ObjectChoices::of(state));
        if current {
            match result {
                Ok(mut loaded) => {
                    if state.shown().is_some() && tab.changes.interrupts(&loaded.reads) {
                        tab.changes.give_back(claimed);
                        if let Some(shown) = state.shown_mut() {
                            tab.changes.landed(own, &mut shown.reads);
                        }
                        state.needs_load();
                        drop_off_thread(loaded, 0);
                        return;
                    }
                    if state.shown().is_some() {
                        tab.views.restart(&loaded.world);
                        state.adoption = Some(ObjectAdoption { loaded, claimed });
                        return;
                    }
                    tab.changes.landed(own, &mut loaded.reads);
                    tab.views.restart(&loaded.world);
                    land_object(tab, loaded);
                    return;
                }
                Err(LoadError::Cancelled) => {
                    tab.changes.give_back(claimed);
                    state.asked_with = None;
                }
                Err(LoadError::Failed(why)) => {
                    failure(&mut tab.notes, &why);
                    if state.shown().is_none() {
                        state.data = Some(Err(why));
                    }
                }
            }
        } else {
            tab.changes.give_back(claimed);
            drop_off_thread(result, 0);
            state.asked_with = None;
        }
        let mut empty = TagReadList::default();
        tab.changes.landed(own, state.shown_mut().map_or(&mut empty, |shown| &mut shown.reads));
    }

    if let Some(result) = state.refresh.as_mut().and_then(|refresh| refresh.job.poll())
        && let Some(refresh) = state.refresh.take()
    {
        let animation = Arc::into_inner(refresh.animation).and_then(OnceLock::into_inner);
        apply_refresh(tab, own, result, false, Some((refresh.changes, animation)));
    }
    if let Some(result) = tab.object.complete.as_mut().and_then(LoadJob::poll) {
        tab.object.complete = None;
        apply_refresh(tab, own, result, true, None);
    }
    poll_helpers(tab);
    poll_error_reports(tab);
}

fn poll_adoption(tab: &mut PreviewTab, own: &TagKey, host: Option<&Host>) {
    let Some(trial) = &tab.object.adoption else { return };
    if tab.object.load_again || tab.changes.interrupts(&trial.loaded.reads) {
        reject_adoption(tab, own, None);
        return;
    }
    let Some(host) = host else { return };
    match tab.views.world_adoption(host.app_frame(), host.generation(), OBJECT_PANE, trial.loaded.world.id) {
        WorldAdoption::Ready => {
            let Some(ObjectAdoption { mut loaded, .. }) = tab.object.adoption.take() else { return };
            tab.changes.landed(own, &mut loaded.reads);
            land_object(tab, loaded);
        }
        WorldAdoption::Refused(why) => reject_adoption(tab, own, Some(why)),
        WorldAdoption::Waiting => {}
    }
}

pub(super) fn reject_adoption(tab: &mut PreviewTab, own: &TagKey, refused: Option<String>) {
    let Some(trial) = tab.object.adoption.take() else { return };
    match refused {
        Some(why) => {
            // Retry these edits only when the user retries or the inputs change.
            tab.object.load_changes = trial.claimed;
            failure(&mut tab.notes, &why);
            tab.object.adoption_failure = Some(why);
        }
        None => {
            if !tab.changes.wants_everything() {
                tab.changes.give_back(trial.claimed);
            }
            tab.object.needs_load();
        }
    }
    if let Some(previous) = tab.object.shown_mut() {
        tab.changes.landed(own, &mut previous.reads);
        tab.views.restart(&previous.world);
    }
    drop_off_thread(trial.loaded, 0);
}

fn land_object(tab: &mut PreviewTab, mut loaded: LoadedPreview) {
    let state = &mut tab.object;
    let before_bounds = state.shown().map(|shown| shown.world.assets.bounds);
    if let Some(object) = &loaded.object {
        if let Some(before) = state.loaded_object().cloned() {
            state.inputs = std::mem::take(&mut state.inputs).moved(&before.objects, &object.objects, tab.clock.time());
        }
        state.choose_selection(object);
        carry_clip(state, object);
    }
    state.follow_bounds(before_bounds, loaded.world.assets.bounds);
    state.loaded_with = state.asked_with.take();
    state.completion_failed = false;
    state.permutation_memo = Default::default();
    state.inspect = Default::default();
    // `object_again` can retain the very same lazy meshes.
    let kept_helpers = state.loaded_object().zip(loaded.object.as_ref())
        .is_some_and(|(before, after)| Arc::ptr_eq(&before.helpers, &after.helpers));
    if !kept_helpers {
        state.helpers_read = Arc::default();
        state.helpers_failed = false;
    }
    let kept_reports = state.loaded_object().zip(loaded.object.as_ref())
        .is_some_and(|(before, after)| Arc::ptr_eq(&before.error_reports, &after.error_reports));
    if !kept_reports {
        state.error_report_reads = None;
        state.error_report_failed = false;
        if let Some(object) = &mut loaded.object
            && object.error_reports.get().is_some()
        {
            Arc::make_mut(object).error_reports = Arc::default();
        }
        tab.notes.set(NoteSource::Reports, []);
    }
    tab.notes.set(NoteSource::Load, load_notes(&loaded));
    tab.notes.set(NoteSource::Change, []);
    if let Some(read) = state.helpers_read.get() {
        loaded_helper_notes(&mut tab.notes, read);
    }
    if let Some(old) = state.data.replace(Ok(loaded)) {
        drop_off_thread(old, 0);
    }
}

fn apply_refresh(
    tab: &mut PreviewTab,
    own: &TagKey,
    result: Result<Refresh, LoadError>,
    completing: bool,
    replacement: Option<(Vec<TagChange>, Option<LoadedObject>)>,
) {
    let state = &mut tab.object;
    let Some(shown) = state.shown_mut() else { return };
    let (changes, animation) = replacement.unwrap_or_default();
    let result_reads = match &result {
        Ok(Refresh::Edits { reads, .. } | Refresh::Nothing { reads }) => reads,
        Ok(Refresh::Reload { .. }) | Err(_) => &shown.reads,
    };
    if tab.changes.interrupts(result_reads) {
        tab.changes.give_back(changes);
        tab.changes.landed(own, &mut shown.reads);
        drop_off_thread(result, 0);
        return;
    }
    let result = match result {
        Ok(Refresh::Nothing { reads }) => Ok((Vec::new(), None, reads, Vec::new())),
        Ok(Refresh::Edits { edits, level, reads, notes }) => Ok((edits, level, reads, notes)),
        Ok(Refresh::Reload { .. }) => {
            state.needs_load();
            Err(None)
        }
        Err(LoadError::Cancelled) => Err(None),
        Err(LoadError::Failed(why)) => Err(Some(why)),
    };
    match result {
        Ok((edits, level, mut reads, notes)) => {
            let Some(shown) = state.shown_mut() else { return };
            let edited = edits.into_iter().try_for_each(|edit| shown.world.edit(edit).map(|_| ()));
            if let Err(why) = edited {
                tab.changes.give_back(changes);
                tab.changes.landed(own, &mut shown.reads);
                state.needs_load();
                failure(&mut tab.notes, &why);
                return;
            }
            tab.changes.landed(own, &mut reads);
            shown.reads = reads;
            if let Some(level) = level {
                shown.level = Some(level);
            }
            shown.complete |= completing;
            if let Some(mut animation) = animation {
                if let Some(object) = &shown.object {
                    animation.error_reports = Arc::clone(&object.error_reports);
                }
                let animation = Arc::new(animation);
                let old = shown.object.replace(Arc::clone(&animation));
                let name = old.as_ref().and_then(|object| object.entries.get(state.animation.selected?)).map(|entry| entry.name.as_str());
                carry_clip_named(state, &animation, name);
                drop_off_thread(old, 0);
            }
            if completing {
                let need_load = state.loaded_with.as_ref().is_some_and(|loaded| {
                    ObjectChoices::of(state).need_from(loaded) != LoadNeed::Nothing
                });
                if !need_load {
                    state.show_waiting_picks();
                }
            } else {
                state.completion_failed = false;
            }
            tab.notes.set(NoteSource::Change, notes.into_iter().map(|text| Note { level: NoteLevel::Partial, text }));
        }
        Err(why) => {
            if why.is_none() {
                tab.changes.give_back(changes);
            }
            if let Some(shown) = state.shown_mut() {
                tab.changes.landed(own, &mut shown.reads);
            }
            if let Some(why) = why {
                failure(&mut tab.notes, &why);
                state.completion_failed |= completing;
            }
        }
    }
}

fn poll_helpers(tab: &mut PreviewTab) {
    let state = &mut tab.object;
    let Some(result) = state.helpers.as_mut().and_then(LoadJob::poll) else { return };
    state.helpers = None;
    let changes = std::mem::take(&mut state.helper_changes);
    match result {
        Ok(mesh) => {
            let Some(read) = Arc::get_mut(&mut state.helpers_read).and_then(OnceLock::get_mut) else { return };
            for change in changes {
                if read.reads.affected_by(&change) {
                    if change.parts != ChangedParts::Nothing
                        || read.reads.get(&change.tag).is_some_and(|version| !version.same(&change.from))
                    {
                        drop_off_thread(mesh, 0);
                        return;
                    }
                    read.reads.set(&change.tag, change.to);
                }
            }
            let reads = read.reads.clone();
            loaded_helper_notes(&mut tab.notes, read);
            if let Some(shown) = state.shown_mut() {
                // A helper also asks for the render model. Only its own additional inputs are new to the main read list.
                for (tag, version) in reads.iter() {
                    if shown.reads.get(tag).is_none() {
                        shown.reads.set(tag, version.clone());
                    }
                }
                if let Some(object) = &shown.object {
                    let _ = object.helpers.set(mesh);
                }
            }
        }
        Err(LoadError::Cancelled) => {}
        Err(LoadError::Failed(why)) => {
            state.helpers_failed = true;
            failure(&mut tab.notes, &why);
        }
    }
}

fn note_report_changes(state: &mut crate::app::model_preview::state::ModelPreviewState, changes: &[TagChange]) {
    if state.error_report_job.is_some() {
        for change in changes {
            put(&mut state.error_report_changes, change.clone());
        }
    } else if let Some(reads) = &mut state.error_report_reads
        && !relabel_reports(reads, changes)
    {
        state.error_report_reads = None;
        state.error_report_failed = false;
        if let Some(object) = state.shown_mut().and_then(|shown| shown.object.as_mut()) {
            drop_off_thread(std::mem::take(&mut Arc::make_mut(object).error_reports), 0);
        }
    }
}

/// A content-free save can relabel the report. Anything else requires reading it again.
pub(super) fn relabel_reports(reads: &mut TagReadList, changes: &[TagChange]) -> bool {
    for change in changes {
        if !reads.affected_by(change) {
            continue;
        }
        if change.parts != ChangedParts::Nothing
            || reads.get(&change.tag).is_some_and(|version| !version.same(&change.from))
        {
            return false;
        }
        reads.set(&change.tag, change.to.clone());
    }
    true
}

fn poll_error_reports(tab: &mut PreviewTab) {
    let state = &mut tab.object;
    let Some(result) = state.error_report_job.as_mut().and_then(LoadJob::poll) else { return };
    state.error_report_job = None;
    let changes = std::mem::take(&mut state.error_report_changes);
    match result {
        Ok(mut reports) => {
            if !relabel_reports(&mut reports.reads, &changes) {
                drop_off_thread(reports, 0);
                return;
            }
            if let Some(object) = state.loaded_object() {
                let _ = object.error_reports.set(reports.primitives);
            }
            state.error_report_reads = Some(reports.reads);
            tab.notes.set(NoteSource::Reports, reports.notes.into_iter().map(|text| Note { level: NoteLevel::Partial, text }));
        }
        Err(LoadError::Cancelled) => {}
        Err(LoadError::Failed(why)) => {
            state.error_report_failed = true;
            tab.notes.set(NoteSource::Reports, [Note { level: NoteLevel::Partial, text: why.into() }]);
        }
    }
}

fn invalidate_helpers(state: &mut crate::app::model_preview::state::ModelPreviewState) {
    state.helpers_failed = false;
    state.helpers_read = Arc::default();
    if let Some(object) = state.shown_mut().and_then(|shown| shown.object.as_mut()) {
        let mut updated = LoadedObject::clone(object);
        updated.helpers = Arc::default();
        drop_off_thread(std::mem::replace(object, Arc::new(updated)), 0);
    }
}

fn loaded_helper_notes(notes: &mut crate::app::model_preview::panel::notes::Notes, read: &HelpersRead) {
    notes.set(NoteSource::Change, read.notes.iter().cloned().map(|text| Note { level: NoteLevel::Partial, text }));
}

fn failure(notes: &mut crate::app::model_preview::panel::notes::Notes, why: &str) {
    notes.set(NoteSource::Change, [Note { level: NoteLevel::Partial, text: Arc::from(why) }]);
}

fn carry_clip(state: &mut crate::app::model_preview::state::ModelPreviewState, new: &LoadedObject) {
    let before = state.loaded_object().cloned();
    let name = before.as_ref().and_then(|object| object.entries.get(state.animation.selected?)).map(|entry| entry.name.as_str());
    carry_clip_named(state, new, name);
}

fn carry_clip_named(state: &mut crate::app::model_preview::state::ModelPreviewState, new: &LoadedObject, before: Option<&str>) {
    let asked = state.next_picks.clip.take();
    let picked = asked.as_deref().or(before).and_then(|name| {
        clip_after_load(new, name, state.weapon.as_deref(), state.secondary_weapon.as_deref())
    });
    if picked.is_some() && asked.as_deref().is_none_or(|name| Some(name) == before) {
        state.animation.selected = picked;
        state.animation.decode_again();
    } else {
        state.animation.pick(picked);
    }
}

/// Refresh graph forms without rebuilding the drawn object. The player will decode only its selected clip.
fn refresh_object(
    services: LoadServices,
    base: &RefreshBase,
    reads: TagReadList,
    object: Option<&LoadedObject>,
    changes: &[TagChange],
    animation: &OnceLock<LoadedObject>,
) -> Result<Refresh, LoadError> {
    let (graphs, other): (Vec<_>, Vec<_>) = changes.iter().cloned().partition(|change| {
        matches!(&change.tag.group.to_be_bytes(), b"jmad" | b"antr" | b"magy")
    });
    if graphs.is_empty() {
        return PreviewLoad::new(services).refresh(base, changes);
    }
    let tags = services.kit.tags();
    let cancel = services.cancel.clone();
    let mut refreshed = if other.is_empty() {
        // A graph-only change should not also trigger the deferred geometry build.
        Refresh::Nothing { reads }
    } else {
        PreviewLoad::new(services).refresh(base, &other)?
    };
    if matches!(&refreshed, Refresh::Reload { .. }) {
        return Ok(refreshed);
    }
    let Some(object) = object else { return Ok(Refresh::Reload { why: "animation graph changed".into() }) };
    let Some(definition) = object.objects.definition_of(ObjectIndex(0)) else { return Ok(refreshed) };
    cancel.watch(tags.view());
    let clips = ObjectClips::new(&tags);
    let chain = clips.chain(definition).ok_or_else(|| LoadError::Failed("The animation graph could not be read again.".into()))?;
    let graph_reads = tags.view().read_list();
    if graphs.iter().any(|change| graph_reads.get(&change.tag).is_none()) {
        return Ok(Refresh::Reload { why: "an attached object's animation graph changed".into() });
    }
    let reads = match &mut refreshed {
        Refresh::Nothing { reads } | Refresh::Edits { reads, .. } => reads,
        Refresh::Reload { .. } => return Ok(refreshed),
    };
    let same = object.chain.as_ref().is_some_and(|old| Arc::ptr_eq(old, &chain));
    let replaced = if same {
        None
    } else {
        let entries = chain.entries().into();
        let holds = object.holds.as_ref().map(|_| Arc::new(UnitHolds::read(definition, &chain, &kit_equippables(&tags))));
        Some(LoadedObject { clips, chain: Some(chain), entries, holds, ..object.clone() })
    };
    cancel.check()?;
    reads.merge(&tags.finish());
    if let Some(replaced) = replaced {
        let _ = animation.set(replaced);
    }
    Ok(refreshed)
}
