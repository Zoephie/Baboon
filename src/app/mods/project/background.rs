//! Writing a project's recovery file off the UI thread, one write at a time.

use super::*;

/// Take the lock that keeps a project's writes in order.
///
/// It guards no data, only the order of writes, so a writer that panicked
/// while holding it left nothing half-updated behind it: each write is its
/// own transaction. Refusing a poisoned lock, as it used to be, turned one
/// panicking autosave into every later checkpoint failing for the session.
pub(super) fn lock_campaign_project_writer(lock: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One autosave of a project's recovery file, for
/// [`write_campaign_project_in_background`].
pub(super) struct CampaignProjectWrite {
    pub(super) revision: u64,
    pub(super) path: PathBuf,
    pub(super) fingerprint: Vec<u8>,
    pub(super) snapshot: CampaignProjectSnapshot,
    pub(super) on_disk: Option<SavedProjectState>,
    pub(super) write_lock: Arc<Mutex<()>>,
    pub(super) latest_write_revision: Arc<AtomicU64>,
}

/// Write a project autosave off the UI thread and report it with
/// `CampaignProjectSaved`, which clears the save in flight.
///
/// It goes through `spawn_worker` so that a write that panics still reports:
/// on a bare thread it sent nothing, and the save in flight that refuses
/// every later autosave was never cleared.
pub(super) fn write_campaign_project_in_background(
    tx: &std::sync::mpsc::Sender<WorkerMessage>,
    ctx: &egui::Context,
    write: CampaignProjectWrite,
) {
    let CampaignProjectWrite {
        revision,
        path,
        fingerprint,
        snapshot,
        on_disk,
        write_lock,
        latest_write_revision,
    } = write;
    let (panic_path, panic_fingerprint) = (path.clone(), fingerprint.clone());
    spawn_worker(
        tx,
        ctx,
        move || {
            let result = {
                let _guard = lock_campaign_project_writer(&write_lock);
                if latest_write_revision.load(Ordering::SeqCst) != revision {
                    Ok(())
                } else {
                    save_campaign_project(&path, &snapshot, on_disk.as_ref(), ProjectScope::Session)
                }
            };
            WorkerMessage::CampaignProjectSaved {
                revision,
                path,
                fingerprint,
                result,
            }
        },
        move |error| WorkerMessage::CampaignProjectSaved {
            revision,
            path: panic_path,
            fingerprint: panic_fingerprint,
            result: Err(format!("Saving the project failed: {error}")),
        },
    );
}
