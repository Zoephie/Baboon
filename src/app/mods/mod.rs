//! Campaign Evolved mods: the .baboon project and its overlays, the container
//! write lease, overwriting a container tag in place, Export Mod and its
//! review, and their windows.

use super::*;
use crate::app::shell::session::save_last_session;
use crate::app::shell::{WorkerMessage, spawn_worker};
use crate::app::kits::{KitId, KitStamp, tag_tree_id};
use crate::app::compare::{TagFieldDiff, describe_tag, diff_tags};
use crate::app::chimp::ChimpMount;
use crate::app::editor::{
    EditSinks, FieldEditContext, FieldFilter, FieldFilterAction, draw_foundation_group,
    draw_struct_fields_inline, strip_node_indices,
};
use crate::app::browser::{
    ModifiedTags, added_text, added_wash, modified_text, removed_text, removed_wash,
};

pub(in crate::app) mod project;
pub(in crate::app) use project::*;
pub(in crate::app) mod container_write;
pub(in crate::app) use container_write::*;
pub(in crate::app) mod mod_export_window;
pub(in crate::app) mod exported_mod_window;
pub(in crate::app) mod overwrite_confirm;
pub(in crate::app) mod clear_stash_confirm;
pub(in crate::app) mod open_project_confirm;
pub(in crate::app) mod in_place;
pub(in crate::app) mod export;
pub(in crate::app) use export::*;
pub(in crate::app) mod review;
pub(in crate::app) use review::*;
pub(in crate::app) mod state;
pub(in crate::app) use state::*;

/// Campaign Evolved mods: container write leases and the remounts they leave,
/// and Export Mod with its review. Their prompts are dialogs in the host.
pub(in crate::app) struct ModsFeature {
    /// Container writes currently in flight, by lease id. A lease outlives the
    /// UI-thread call that took it exactly when the write runs on a worker, and
    /// the terminal `WorkerMessage` carries the id back so the completion
    /// handler can find it. Keyed rather than stacked: two workspaces may be
    /// writing to two different containers at the same time.
    pub(in crate::app) container_write_leases: HashMap<ContainerLeaseId, ContainerWriteLease>,
    pub(in crate::app) next_container_lease: u64,
    /// Workspaces whose Unreal package mount a finished container write idled
    /// and must start again. Queued rather than remounted in place because the
    /// release runs from paths that have no `egui::Context` to spawn with.
    pub(in crate::app) pending_chimp_remounts: Vec<KitId>,
    /// What the last mod exported in this session was called, so exporting
    /// again offers the same name and replaces that mod's files rather than
    /// making the user retype it. Deliberately not persisted: it describes what
    /// this session has been working on, not a preference.
    pub(in crate::app) last_mod_export_name: Option<String>,
    /// The workspace of each in-place save running on a worker, once per
    /// save. Such a save holds a clone of every archive its workspace mounts
    /// until it finishes, so an unmap refused meanwhile can name it.
    pub(in crate::app) in_place_saves_running: Vec<KitId>,
    /// The Export Mod whose container a worker is building, if one is. One at
    /// a time: its lease refuses a second export to the same files anyway,
    /// and the review it was started from waits on it.
    pub(in crate::app) mod_export_in_flight: Option<ModExportInFlight>,
    /// The id the next Export Mod build is sent with, so a finished build is
    /// matched to the export that started it.
    pub(in crate::app) next_mod_export_request: u64,
}

/// What mods can be asked to do. Each names the workspace it was raised
/// from: they all write through that kit's source, so the handler returns to
/// it first and drops the request if it has closed — overwriting the game's
/// paks in place is the last thing that should land on whichever game is
/// focused by now.
pub(in crate::app) enum ModsCommand {
    /// Overwrite the tag at `key` in the game's containers. With
    /// `stop_asking`, also stop confirming overwrites — applied only here,
    /// when the user commits to one.
    Overwrite {
        kit: KitId,
        key: String,
        stop_asking: bool,
    },
    /// Export a mod instead of overwriting.
    ExportInstead { kit: KitId },
    /// Throw away the workspace's stashed project changes.
    ClearStash { kit: KitId },
    /// The answer to a project open held because the recovery file holds
    /// stashed edits the project lacks.
    ResolveProjectOpen { kit: KitId, choice: ProjectOpenChoice },
    /// Write the reviewed changes as a mod at `output`.
    WriteReviewedMod {
        kit: KitId,
        /// The name the mod was given, offered again by the next export.
        name: String,
        snapshot: Box<CampaignProjectSnapshot>,
        included: HashSet<String>,
        output: PathBuf,
    },
    /// Ask for a folder and save the open review's diagnostic into it.
    SaveReviewDiagnostic,
}

impl Baboon {
    pub(in crate::app) fn apply_mods_command(&mut self, command: ModsCommand, ctx: &egui::Context) {
        match command {
            ModsCommand::Overwrite {
                kit,
                key,
                stop_asking,
            } => {
                if stop_asking && self.model.prefs.confirm_container_overwrite {
                    self.model.prefs.confirm_container_overwrite = false;
                    self.persist_prefs_if_changed();
                }
                if self.focus_navigation_kit(kit) {
                    self.begin_overwrite_current_tag_in_place(&key, ctx);
                }
            }
            ModsCommand::ExportInstead { kit } => {
                if self.focus_navigation_kit(kit) {
                    self.export_mod();
                }
            }
            ModsCommand::ClearStash { kit } => {
                // Resolved rather than assumed: the workspace may have been
                // closed while the confirmation was up.
                if let Some(index) = self.model.resolve_kit(kit) {
                    self.clear_campaign_stash(index, ctx);
                }
            }
            ModsCommand::ResolveProjectOpen { kit, choice } => {
                // A workspace closed while the question was up took its held
                // open with it.
                if let Some(index) = self.model.resolve_kit(kit) {
                    let now = ctx.input(|input| input.time);
                    self.resolve_project_open(index, choice, now, ctx);
                }
            }
            ModsCommand::WriteReviewedMod {
                kit,
                name,
                snapshot,
                included,
                output,
            } => {
                // Kept for the next export in this session, so replacing a
                // mod's files does not mean typing its name again.
                self.mods.last_mod_export_name = Some(name);
                // A kit that has gone closes the review as a finished write does.
                if !self.focus_navigation_kit(kit) {
                    self.dialogs.close::<ModExportDialog>();
                } else if self.write_reviewed_mod(&snapshot, &included, &output, ctx) {
                    // The container builds on a worker; the review waits for
                    // it, and closes when the mod is on disk.
                    if let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() {
                        dialog.writing = true;
                        dialog.export_error = None;
                    }
                } else if let Some(dialog) = self.dialogs.get_mut::<ModExportDialog>() {
                    // Every failure is said on the status line; the review
                    // keeps it too, beside the selection it was for.
                    dialog.export_error = Some(self.model.status.text().to_owned());
                }
            }
            ModsCommand::SaveReviewDiagnostic => self.save_review_diagnostic_to_picked_folder(),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// An overwrite confirmed for a workspace that closed before the frame
    /// applied it writes nothing and leaves the focused workspace alone.
    #[test]
    fn an_overwrite_for_a_closed_workspace_writes_nothing() {
        let mut app = Baboon::for_test();
        let first = app.model.kits[0].id;
        let closed = app.add_kit();
        app.focus_navigation_kit(first);
        app.commands.send(ModsCommand::Overwrite {
            kit: closed,
            key: "file:objects/a.weapon".to_owned(),
            stop_asking: false,
        });
        app.remove_kit(closed);
        let status_before = app.model.status.clone();
        app.apply_commands(&egui::Context::default());
        assert_eq!(app.model.active_kit_id(), first);
        assert!(app.mods.container_write_leases.is_empty());
        // An unguarded overwrite would run on the focused kit and stop at the
        // missing tag, leaving that on the status line; the guarded one does
        // not start at all.
        assert_eq!(app.model.status, status_before, "nothing ran for the closed workspace");
    }

    /// An export that fails leaves the review open with the reason in it, so
    /// the selection is still there to retry with.
    #[test]
    fn a_failed_export_keeps_the_review_open_with_its_error() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let folder = crate::core::test_kits::unique_temp_dir("failed-export-review");
        let snapshot = CampaignProjectSnapshot {
            game: GameId::CampaignEvolved,
            source_path: PathBuf::new(),
            selected_identity: None,
            tabs: Vec::new(),
            overlays: HashMap::new(),
            history: Default::default(),
            folders: Default::default(),
        };
        app.dialogs.open(ModExportDialog {
            kit,
            review_only: false,
            snapshot: snapshot.clone(),
            rows: Vec::new(),
            name: "mymod".to_owned(),
            folder: folder.clone(),
            overwrite_acknowledged: false,
            expanded: HashSet::new(),
            diffs: HashMap::new(),
            diffing: HashSet::new(),
            shipped: HashMap::new(),
            checking: HashSet::new(),
            controls_height: 0.0,
            existing_cache: None,
            export_error: None,
            writing: false,
        });
        app.commands.send(ModsCommand::WriteReviewedMod {
            kit,
            name: "mymod".to_owned(),
            snapshot: Box::new(snapshot),
            included: HashSet::new(),
            output: folder.join("mymod_P.utoc"),
        });
        app.apply_commands(&egui::Context::default());
        let review = app.dialogs.get::<ModExportDialog>().expect("the review stays open");
        assert_eq!(review.export_error.as_deref(), Some(app.model.status.text()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The same request for a workspace that is still open returns to it first,
    /// since what it does acts on the active workspace.
    #[test]
    fn a_mods_command_returns_to_the_workspace_it_names() {
        let mut app = Baboon::for_test();
        let first = app.model.kits[0].id;
        let second = app.add_kit();
        app.focus_navigation_kit(first);
        app.commands.send(ModsCommand::ExportInstead { kit: second });
        app.apply_commands(&egui::Context::default());
        assert_eq!(app.model.active_kit_id(), second);
    }

    fn empty_snapshot() -> CampaignProjectSnapshot {
        CampaignProjectSnapshot {
            game: GameId::CampaignEvolved,
            source_path: PathBuf::new(),
            selected_identity: None,
            tabs: Vec::new(),
            overlays: HashMap::new(),
            history: Default::default(),
            folders: Default::default(),
        }
    }

    /// An export whose build is running, as `write_reviewed_mod` leaves it:
    /// the lease on `output` parked, the review waiting.
    fn export_in_flight(app: &mut Baboon, output: &Path, request: u64) -> ModExportInFlight {
        let kit = app.model.kits[0].id;
        let (lease, staging) = app.begin_replacing_container(output).expect("the lease is free");
        let lease = app.park_container_write_lease(lease);
        app.dialogs.open(ModExportDialog {
            kit,
            review_only: false,
            snapshot: empty_snapshot(),
            rows: Vec::new(),
            name: "mymod".to_owned(),
            folder: output.parent().unwrap().to_path_buf(),
            overwrite_acknowledged: false,
            expanded: HashSet::new(),
            diffs: HashMap::new(),
            diffing: HashSet::new(),
            shipped: HashMap::new(),
            checking: HashSet::new(),
            controls_height: 0.0,
            existing_cache: None,
            export_error: None,
            writing: true,
        });
        ModExportInFlight {
            request,
            kit,
            lease,
            staging,
            output: output.to_path_buf(),
            snapshot: empty_snapshot(),
            included: HashSet::new(),
            count: 1,
            skipped: 0,
        }
    }

    /// One export at a time: a second Export while a build runs is refused,
    /// and the one running is left alone.
    #[test]
    fn a_second_export_waits_for_the_one_being_written() {
        let mut app = Baboon::for_test();
        let folder = crate::core::test_kits::unique_temp_dir("export-in-flight");
        let flight = export_in_flight(&mut app, &folder.join("first_P.utoc"), 7);
        let kit = flight.kit;
        app.mods.mod_export_in_flight = Some(flight);
        let included = HashSet::from(["anything".to_owned()]);
        let started = app.write_reviewed_mod(
            &empty_snapshot(),
            &included,
            &folder.join("second_P.utoc"),
            &egui::Context::default(),
        );
        assert!(!started);
        assert_eq!(app.model.status, "An Export Mod is already being written");
        assert_eq!(app.mods.mod_export_in_flight.as_ref().map(|flight| flight.request), Some(7));
        // The first export's answer lets go of its lease, as a real build's does.
        app.handle_mod_export_built(kit, 7, Err("finished elsewhere".to_owned()), &egui::Context::default());
        assert!(app.mods.container_write_leases.is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A build that failed replaces nothing, lets go of its lease and staging,
    /// and leaves the review open with the reason, Export enabled again; an
    /// answer for some other export is dropped and changes nothing.
    #[test]
    fn a_failed_build_keeps_the_review_open_and_an_unknown_answer_is_dropped() {
        let mut app = Baboon::for_test();
        let folder = crate::core::test_kits::unique_temp_dir("export-build-failed");
        let output = folder.join("mymod_P.utoc");
        let flight = export_in_flight(&mut app, &output, 3);
        let kit = flight.kit;
        let staging = flight.staging.clone();
        std::fs::write(&staging, b"half a container").unwrap();
        app.mods.mod_export_in_flight = Some(flight);
        let ctx = egui::Context::default();

        // Not this export's answer: dropped.
        app.handle_mod_export_built(kit, 4, Err("someone else's".to_owned()), &ctx);
        assert!(app.mods.mod_export_in_flight.is_some());
        assert!(app.dialogs.get::<ModExportDialog>().is_some_and(|review| review.writing));
        assert_eq!(app.mods.container_write_leases.len(), 1);

        app.handle_mod_export_built(kit, 3, Err("the disk is full".to_owned()), &ctx);
        assert!(app.mods.mod_export_in_flight.is_none());
        assert!(app.mods.container_write_leases.is_empty(), "the lease is released");
        assert!(!staging.exists(), "the staging files are removed");
        assert!(!output.exists(), "nothing was written over the output");
        let review = app.dialogs.get::<ModExportDialog>().expect("the review stays open");
        assert!(!review.writing);
        let error = review.export_error.as_deref().expect("the reason is in the review");
        assert!(error.contains("the disk is full") && error.contains("Nothing was replaced"), "{error}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
