//! The Poke Runtime dialog and the `Baboon` actions behind it.

use super::*;

impl Baboon {
    pub(in crate::app) fn reset_runtime_poke_source_state(&mut self) {
        platform::clear_runtime_cache();
        self.dialogs.close::<PokeDialog>();
    }

    pub(super) fn current_poke_request(&self) -> Result<PokeRequest, String> {
        if !cfg!(windows) {
            return Err("Runtime poking is only available on Windows".to_owned());
        }
        let key = self.model.kits[self.model.active]
            .selected_key
            .clone()
            .ok_or_else(|| "No tag selected".to_owned())?;
        let entry = self
            .model.entry_for_key(&key)
            .cloned()
            .ok_or_else(|| "Selected tag is no longer in the source".to_owned())?;
        if !matches!(entry.location, TagEntryLocation::Container { .. }) {
            return Err(match entry.location {
                TagEntryLocation::NewContainer { .. } => {
                    "New tags cannot be poked; export them as a mod".to_owned()
                }
                _ => "Poke Current Tag is only for Campaign Evolved container tags".to_owned(),
            });
        }
        let source_data = self.model.kits[self.model.active]
            .source
            .as_ref()
            .ok_or_else(|| "No source loaded".to_owned())?;
        let document = self.model.kits[self.model.active]
            .parsed_tags
            .get(&key)
            .ok_or_else(|| "Load the selected tag before poking".to_owned())?;
        let edited_bytes = document
            .tag()
            .write_to_bytes()
            .map_err(|error| format!("Could not snapshot edited tag: {error}"))?;
        Ok(PokeRequest {
            kit: self.model.active_kit_id(),
            key,
            source: source_data.source.clone(),
            entries: source_data.shared_full_entry_set(),
            prior: self.poke.record_for(&entry.display_path, entry.group_tag).cloned(),
            entry,
            edited_bytes,
        })
    }

    /// The single entry point for File → Poke Current Tag and Ctrl+P. Whether
    /// the preflight plan is shown for confirmation first is the user's
    /// `confirm_runtime_poke` preference, not a property of how it was invoked.
    pub(in crate::app) fn begin_poke_current_tag(&mut self, ctx: &egui::Context) {
        if !self.model.prefs.confirm_runtime_poke {
            self.begin_poke_current_tag_direct(ctx);
            return;
        }
        // A write in flight belongs to the open dialog; replacing that dialog
        // would orphan the write's answer, or let it close the new dialog.
        let writing = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| matches!(dialog.state, PokeDialogState::Writing));
        if self.poke.poke_direct_running || self.poke.poke_undo_running || writing {
            self.model.warning("A runtime poke or undo is already in progress");
            return;
        }
        let request = match self.current_poke_request() {
            Ok(request) => request,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let PokeRequest {
            kit,
            key,
            source,
            entries,
            entry,
            edited_bytes,
            prior,
        } = request;
        let tx = self.tx.clone();
        self.model.info("Preparing runtime poke…");
        let preflight = next_poke_preflight();
        self.dialogs.open(PokeDialog {
            kit,
            key: key.clone(),
            state: PokeDialogState::Scanning,
            dont_ask: false,
            preflight,
        });
        // Every poke job goes through `spawn_worker`, so one that panics still
        // answers and its dialog or running flag settles.
        let panic_key = key.clone();
        spawn_worker(
            &tx,
            ctx,
            move || WorkerMessage::PokePreflightFinished {
                kit,
                key,
                preflight,
                result: platform::prepare(&source, &entries, &entry, &edited_bytes, prior.as_ref()),
            },
            move |error| WorkerMessage::PokePreflightFinished {
                kit,
                key: panic_key,
                preflight,
                result: Err(error),
            },
        );
    }

    pub(in crate::app) fn begin_poke_current_tag_direct(&mut self, ctx: &egui::Context) {
        if self.poke.poke_direct_running
            || self.poke.poke_undo_running
            || self.dialogs.get::<PokeDialog>().is_some()
        {
            self.model.warning("A runtime poke or undo is already in progress");
            return;
        }
        let request = match self.current_poke_request() {
            Ok(request) => request,
            Err(error) => {
                self.model.error(format!("Poke failed: {error}"));
                return;
            }
        };
        let PokeRequest {
            kit,
            key,
            source,
            entries,
            entry,
            edited_bytes,
            prior,
        } = request;
        self.poke.poke_direct_running = true;
        self.model.info("Poking current tag…");
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = platform::prepare(&source, &entries, &entry, &edited_bytes, prior.as_ref())
                    .and_then(|plan| {
                        if plan.patches.is_empty() {
                            Ok(None)
                        } else {
                            platform::execute(plan).map(Some)
                        }
                    });
                WorkerMessage::PokeDirectFinished { kit, key, result }
            },
            move |error| WorkerMessage::PokeDirectFinished {
                kit,
                key: panic_key,
                result: Err(error),
            },
        );
    }

    pub(super) fn confirm_poke(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get_mut::<PokeDialog>() else {
            return;
        };
        let PokeDialogState::Ready(plan) = &dialog.state else {
            return;
        };
        let plan = plan.clone();
        let kit = dialog.kit;
        let key = dialog.key.clone();
        dialog.state = PokeDialogState::Writing;
        self.model.info("Poking current tag…");
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::PokeWriteFinished {
                kit,
                key,
                result: platform::execute(*plan),
            },
            move |error| WorkerMessage::PokeWriteFinished {
                kit,
                key: panic_key,
                result: Err(error),
            },
        );
    }

    pub(in crate::app) fn begin_undo_last_poke(&mut self, ctx: &egui::Context) {
        if self.poke.poke_undo_running
            || self.poke.poke_direct_running
            || self.dialogs.get::<PokeDialog>().is_some()
        {
            self.model.warning("A runtime poke or undo is already in progress");
            return;
        }
        let Some(last) = self.poke.last_poke.take() else {
            self.model.warning("There is no runtime poke to undo");
            return;
        };
        // The next Undo Last Poke takes the poke before this one, on another
        // tag, which is still in the game.
        self.poke.last_poke = self.poke.earlier_pokes.pop();
        self.poke.poke_undo_running = true;
        // Kept for a panic: the record was taken to run the undo, and an undo
        // that panicked used to lose it, leaving the game patched with no way
        // back. Its writes restore the original bytes, so offering it again
        // is safe.
        let record = last.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::PokeUndoFinished {
                result: platform::undo(&last),
                unapplied: None,
            },
            move |error| WorkerMessage::PokeUndoFinished {
                result: Err(error),
                unapplied: Some(record),
            },
        );
    }

    pub(in crate::app) fn handle_poke_preflight(
        &mut self,
        kit: KitId,
        key: &str,
        preflight: u64,
        result: Result<PokePlan, String>,
    ) {
        let Some(dialog) = self.dialogs.get::<PokeDialog>() else {
            return;
        };
        // Only the preflight this dialog started, and only while it still
        // waits: a late answer must not turn a Writing dialog back to Ready.
        if dialog.kit != kit
            || dialog.key != key
            || dialog.preflight != preflight
            || !matches!(dialog.state, PokeDialogState::Scanning)
        {
            return;
        }
        // Mirror the outcome to the status line as well as the dialog, so the
        // two poke paths report the same way and the result survives the
        // dialog being dismissed.
        let (state, status) = match result {
            Ok(plan) => {
                let status = if plan.patches.is_empty() {
                    Status::info("Runtime poke preflight: no changed fields")
                } else {
                    Status::info(format!(
                        "Runtime poke ready: {} field change(s), {} byte(s)",
                        plan.patches.len(),
                        plan.byte_count()
                    ))
                };
                (PokeDialogState::Ready(Box::new(plan)), status)
            }
            Err(error) => {
                let status = Status::error(format!("Poke failed: {error}"));
                (PokeDialogState::Error(error), status)
            }
        };
        if let Some(dialog) = self.dialogs.get_mut::<PokeDialog>() {
            dialog.state = state;
        }
        self.model.set_status(status);
    }

    pub(in crate::app) fn handle_poke_write(
        &mut self,
        kit: KitId,
        key: &str,
        result: Result<(LastPoke, PokeReport), String>,
    ) {
        // Which dialog this answer belongs to decides what *window* state it may
        // touch. It does not decide whether the poke happened: the write lands in
        // the game before the answer comes back, so a dialog the user closed, or a
        // tag they moved away from, cannot undo it. Dropping the result there left
        // the process patched with no undo record and nothing saying so.
        let this_dialog = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| dialog.kit == kit && dialog.key == key);
        match result {
            Ok((last, report)) => {
                self.poke.record(last);
                self.model.info(report.status());
                if this_dialog {
                    self.dialogs.close::<PokeDialog>();
                }
            }
            Err(error) => {
                self.model.error(format!("Poke failed: {error}"));
                if this_dialog
                    && let Some(dialog) = self.dialogs.get_mut::<PokeDialog>()
                {
                    dialog.state = PokeDialogState::Error(error);
                }
            }
        }
    }

    pub(in crate::app) fn handle_poke_direct(
        &mut self,
        kit: KitId,
        key: &str,
        result: Result<Option<(LastPoke, PokeReport)>, String>,
    ) {
        self.poke.poke_direct_running = false;
        // There used to be a check here that the kit still held `key`, with an
        // early `return` under it: close the tab while the worker is writing and the
        // answer was dropped. The poke had already reached the game, so that left it
        // patched with no undo record and no word about either.
        let shown_in_dialog = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| dialog.kit == kit && dialog.key == key);
        match result {
            Ok(Some((last, report))) => {
                let target = last.plan.tag_path.clone();
                self.poke.record(last);
                // The dialog is where the target normally appears. With it gone the
                // status line has to name the tag the poke landed on, or "poked" is
                // not enough to know what to undo.
                let status = report.status();
                self.model.info(if shown_in_dialog {
                    status
                } else {
                    format!("{status} — {target}")
                });
            }
            Ok(None) => {
                self.model.info("Poke complete: no changed fields");
            }
            Err(error) => {
                self.model.error(format!("Poke failed: {error}"));
            }
        }
    }

    pub(in crate::app) fn handle_poke_undo(
        &mut self,
        result: Result<PokeReport, String>,
        unapplied: Option<LastPoke>,
    ) {
        self.poke.poke_undo_running = false;
        match result {
            Ok(report) => self.model.info(report.status()),
            Err(error) => {
                self.model.error(format!("Undo Last Poke failed: {error}"));
                // A failed undo is intentionally not offered again. Its
                // process-bound state may now be only partially applicable.
                // An undo that crashed is the exception: its record comes back
                // so the game is not left patched with no way to undo it.
                // No poke can land while an undo runs, so the newest record
                // now is the earlier one this undo uncovered; the crashed one
                // goes back on top of it.
                if let Some(record) = unapplied {
                    self.poke.record(record);
                    self.model.status.push_str("; it can be tried again");
                }
            }
        }
    }
}

/// The poke window, while a poke is being planned, confirmed or written.
impl Dialog for PokeDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut dont_ask = self.dont_ask;
        let dialog = &*self;
        let ctx = cx.egui;
        // A poke that never ran reports as cancelled; an error already put its
        // own message on the status line, so closing that must not erase it.
        let cancellable = matches!(
            dialog.state,
            PokeDialogState::Scanning | PokeDialogState::Ready(_)
        );
        let mut open = true;
        let mut confirm = false;
        let mut close = false;
        egui::Window::new("Poke Current Tag")
            .id(egui::Id::unique("poke_current_tag"))
            .constrain_to(window_work_area(ctx))
            .collapsible(false)
            .resizable(true)
            .default_width(window_width(ctx, 620.0))
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Poke Current Tag", ButtonIcon::Poke, &mut open);
                ui.add_space(8.0);
                match &dialog.state {
                    PokeDialogState::Scanning => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                "Resolving the live tag, validating the game build, and building a read-only plan…",
                            );
                        });
                    }
                    PokeDialogState::Writing => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Writing and verifying runtime memory…");
                        });
                    }
                    PokeDialogState::Error(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                        ui.add_space(8.0);
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    }
                    PokeDialogState::Ready(plan) => {
                        ui.label(format!(
                            "Process: {} (PID {})",
                            PROCESS_NAME, plan.identity.process_id
                        ));
                        ui.label(format!("Build: {}", plan.profile.label));
                        ui.label(format!(
                            "Live tag: {}.{}",
                            plan.tag_path,
                            format_group_tag(plan.group_tag)
                        ));
                        ui.label(format!(
                            "{} supported field change(s), {} byte(s)",
                            plan.patches.len(),
                            plan.byte_count()
                        ));
                        ui.separator();
                        if plan.patches.is_empty() {
                            // Said of the tag, not of the game: with no record of an
                            // earlier poke, a value poked before and reverted here is
                            // not seen.
                            ui.label("No supported field differs from the shipped tag.");
                        } else {
                            // Only the visible rows are formatted: a plan can
                            // hold hundreds of patches and this draws every frame.
                            // Rows are truncated so each stays one line high.
                            let row_height = ui.text_style_height(&egui::TextStyle::Body);
                            ScrollArea::vertical().max_height(300.0).show_rows(
                                ui,
                                row_height,
                                plan.patches.len(),
                                |ui, rows| {
                                    for patch in plan.patches.get(rows).unwrap_or_default() {
                                        ui.add(
                                            egui::Label::new(format!(
                                                "{} — {} byte(s) at 0x{:X}",
                                                patch.field_path,
                                                patch.edited.len(),
                                                patch.address
                                            ))
                                            .truncate(),
                                        );
                                    }
                                },
                            );
                        }
                        ui.separator();
                        ui.baboon_checkbox(&mut dont_ask, "Don't ask again (changeable in Settings)");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!plan.patches.is_empty(), egui::Button::new("Poke"))
                                .clicked()
                            {
                                confirm = true;
                            }
                            if ui.button("Cancel").clicked() {
                                close = true;
                            }
                        });
                    }
                }
            });
        self.dont_ask = dont_ask;
        if !open || close {
            if cancellable {
                cx.set_status(Status::info("Runtime poke cancelled"));
            }
            return false;
        }
        // Left open for the poke, which reports into it.
        if confirm {
            cx.send(PokeCommand::Confirm {
                stop_asking: dont_ask,
            });
        }
        true
    }
}
