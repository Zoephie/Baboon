//! Checkpoints and autosave of the recovery file.

use super::*;

impl Baboon {
    pub(in crate::app) fn checkpoint_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
    ) -> Result<bool, String> {
        if self.recovery_write_blocked(kit) {
            return Ok(false);
        }
        let Some(snapshot) = self.capture_campaign_project(kit, now)? else {
            return Ok(false);
        };
        let fingerprint = snapshot.fingerprint();
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return Ok(false);
        };
        if fingerprint == project.last_saved_fingerprint && project.recovery_path.is_file() {
            project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            return Ok(false);
        }
        project.revision = project.revision.wrapping_add(1);
        let revision = project.revision;
        project
            .latest_write_revision
            .store(revision, Ordering::SeqCst);
        // A background autosave may be mid-write. Taking the marker is what
        // discards its result: `handle_campaign_project_saved` matches on
        // `save_in_flight`, so its `CampaignProjectSaved` is dropped and
        // `saved_digests` is never told what those bytes were.
        let in_flight = project.save_in_flight.take();
        project.pending_digests = None;
        let write_lock = project.write_lock.clone();
        let _write_guard = lock_campaign_project_writer(&write_lock);
        // Which is why a checkpoint that waited for that write cannot reconcile
        // against `saved_digests`: it still describes the file as it was *before*
        // the write it just let finish. Two ways to be wrong, both silent -- a row
        // that write added and this snapshot drops is not in `on_disk`, so nothing
        // deletes it and it survives every later save; and an overlay whose bytes
        // this snapshot gives back the pre-write digest is skipped as unchanged,
        // leaving the file holding the other snapshot's bytes. Reconciling against
        // nothing costs one full rewrite of a few hundred kilobytes, on a path the
        // user takes when closing something.
        let on_disk = if in_flight.is_some() {
            None
        } else {
            project.saved_digests.clone()
        };
        save_campaign_project(
            &project.recovery_path,
            &snapshot,
            on_disk.as_ref(),
            ProjectScope::Session,
        )?;
        project.saved_digests = Some(snapshot.digests());
        project.last_saved_fingerprint = fingerprint;
        project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
        // The file is writable again, so the backoff a run of failed autosaves
        // built up no longer applies.
        project.failed_writes = 0;
        self.record_last_session();
        Ok(true)
    }

    /// Autosave every kit's project, not just the focused one — a project left
    /// in a background workspace must keep checkpointing or its edits are the
    /// ones lost to a crash.
    pub(in crate::app) fn maybe_autosave_campaign_projects(&mut self, ctx: &egui::Context) {
        for kit in 0..self.model.kits.len() {
            self.maybe_autosave_campaign_project(kit, ctx);
        }
    }

    pub(super) fn maybe_autosave_campaign_project(&mut self, kit: usize, ctx: &egui::Context) {
        if !self.model.current_source_is_campaign_project_capable(kit) {
            return;
        }
        let now = ctx.input(|input| input.time);
        self.ensure_campaign_project(kit, now);
        self.adopt_pending_new_overlays(kit);
        let due = self.model.kits[kit]
            .project.active
            .as_ref()
            .is_some_and(|project| now >= project.next_autosave_at);
        // A save already running means this tick's work would be thrown away, so
        // do not do it. The check used to sit *after* the capture, which is the
        // expensive part.
        if due
            && self.model.kits[kit]
                .project.active
                .as_ref()
                .is_some_and(|project| project.save_in_flight.is_some())
        {
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(750));
            return;
        }
        // Not while a pointer is held: a slider drag edits every frame, and a
        // capture serializes and hashes each changed document on this thread,
        // which for a large tag is a stall per tick mid-drag. The capture runs
        // once the button is let go.
        if due && ctx.input(|input| input.pointer.any_down()) {
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(750));
            return;
        }
        // The wait is not re-armed short: the block only clears when the kit's
        // project is adopted again, which happens on the next source load.
        if due && self.recovery_write_blocked(kit) {
            return;
        }
        if due {
            let mut failures = Vec::new();
            let captured = self.capture_campaign_project_past_failures(kit, now, &mut failures);
            if !failures.is_empty() {
                // The rest of the project is still stashed; this says which
                // tag's latest edits are not.
                self.model.status = format!(
                    "Campaign project autosave left out a tag: {}",
                    failures.join("; ")
                );
            }
            let snapshot = match captured {
                Ok(Some(snapshot)) => snapshot,
                Ok(None) => return,
                Err(error) => {
                    self.model.status = format!("Campaign project autosave failed: {error}");
                    // Backed off like a failed write: left due, every frame
                    // captured again and re-serialized every document it
                    // reached before the one that fails.
                    if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                        project.failed_writes = project.failed_writes.saturating_add(1);
                        project.next_autosave_at = now + autosave_delay(project.failed_writes);
                    }
                    return;
                }
            };
            let fingerprint = snapshot.fingerprint();
            let Some(project) = self.model.kits[kit].project.active.as_mut() else {
                return;
            };
            if fingerprint == project.last_saved_fingerprint && project.recovery_path.is_file() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
                // Nothing changed, and nothing can change without a frame of
                // its own (input, or a worker's message), which checks again.
                // Asking for a wake-up here kept an idle app capturing the
                // project every 0.75 s for as long as it stayed open.
                return;
            } else {
                project.revision = project.revision.wrapping_add(1);
                let revision = project.revision;
                let path = project.recovery_path.clone();
                let write_lock = project.write_lock.clone();
                let latest_write_revision = project.latest_write_revision.clone();
                latest_write_revision.store(revision, Ordering::SeqCst);
                project.save_in_flight = Some(revision);
                project.next_autosave_at = now + autosave_delay(project.failed_writes);
                // What this write will leave on disk, held until it succeeds.
                let on_disk = project.saved_digests.clone();
                project.pending_digests = Some(snapshot.digests());
                write_campaign_project_in_background(
                    &self.tx,
                    ctx,
                    CampaignProjectWrite {
                        revision,
                        path,
                        fingerprint,
                        snapshot,
                        on_disk,
                        write_lock,
                        latest_write_revision,
                    },
                );
            }
        }
        // Wake when the next check is due: an edit made in this frame must be
        // saved even if nothing else happens after it.
        if let Some(project) = self.model.kits[kit].project.active.as_ref() {
            let wait = (project.next_autosave_at - now).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    pub(in crate::app) fn handle_campaign_project_saved(
        &mut self,
        revision: u64,
        path: &Path,
        fingerprint: Vec<u8>,
        result: Result<(), String>,
    ) -> bool {
        // Locate the kit whose project this save belongs to. Matching on the
        // path and the in-flight revision is enough, and it means a save that
        // outlives its kit is dropped instead of landing on another one.
        let Some(kit) = self.model.kits.iter().position(|kit| {
            kit.project.active.as_ref().is_some_and(|project| {
                project.recovery_path == path && project.save_in_flight == Some(revision)
            })
        }) else {
            return true;
        };
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return true;
        };
        project.save_in_flight = None;
        let pending = project.pending_digests.take();
        match result {
            Ok(()) => {
                // The write started with its due time pushed out by the
                // backoff; the file is writable again, so the next one is due
                // at the usual interval from when this one started.
                let started = project.next_autosave_at - autosave_delay(project.failed_writes);
                project.next_autosave_at = project
                    .next_autosave_at
                    .min(started + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
                project.failed_writes = 0;
                project.last_saved_fingerprint = fingerprint;
                // Only now is this what the file holds; a failed write leaves
                // the previous belief in place, so the next save reconciles
                // against what actually got there.
                if let Some(digests) = pending {
                    project.saved_digests = Some(digests);
                }
                self.record_last_session();
            }
            Err(error) => {
                project.failed_writes = project.failed_writes.saturating_add(1);
                self.model.status = format!("Campaign project autosave failed: {error}");
            }
        }
        false
    }
}
