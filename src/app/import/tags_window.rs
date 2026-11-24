//! The Import Tags window: a tag, or a folder of them, from another game's
//! kit (converted) or from another kit or download of this game (copied).
//! It owns presentation and action collection; measuring, converting, and
//! writing are [`ImportCommand`]s and the workers they start.

use super::*;
use crate::app::editor::{TagPathCompletion, add_completing};
use crate::app::shell::frame::is_file_cached;
use crate::core::tag_path_completion::Wanted;
use crate::app::shell::frame::recheck_cached;
use crate::app::browser::{format_file_size, local_date};
use crate::core::folder_merge::Choice;
use crate::core::kit_import::{Clash, ReferenceCheck};
use crate::core::tag_key::key_identity;

/// What the Import Tags window asked for this frame.
///
/// Collected rather than applied inline: every one of these needs `&mut self`,
/// and the window is drawn while the dialog is already borrowed.
pub(super) enum ImportDialogAction {
    Resolve,
    BrowseFile,
    BrowseFolder,
    /// The source profile changed, so the preview no longer describes the
    /// conversion that would run.
    InvalidateAnalysis,
    Import,
    /// Write the tag whose data loss the user has just been shown and accepted.
    AcceptLosses,
    /// Write the tags a folder run held back, same bargain.
    AcceptHeldBack,
    /// Throw away a lossy conversion rather than write it.
    DiscardLossy,
    /// Stop a same-game import and put the kit back.
    CancelCopy,
    /// Port Tags: empty the Source box.
    ClearSource,
    /// Port Tags: pick where the tags go, in this kit or another.
    BrowseDestination,
    /// Port Tags' Destination set to another kit.
    PortInto(KitTarget),
    /// Port Tags: the tags are another game's, so hand them to Import Tags.
    OpenInImport,
    /// Port Tags: answer the conflicts as the dropdown says, or ask about
    /// each, then port.
    Port,
    /// Port Tags: close the window.
    Close,
}

/// Import Tags: bring a tag, or a whole folder of them, in from another
/// game's editing kit.
///
/// One window covers both, because the difference is a property of the path
/// the user gave rather than a decision they should have to make first. The
/// slow parts — measuring the source and building the preview — run on
/// workers, so a path naming a whole kit's tag tree does not stall a frame.
impl Dialog for TagImportDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        if self.port {
            return super::port_window::show_port(self, cx);
        }
        let ctx = cx.egui;
        // Resolved before the dialog is borrowed mutably, so the banner lags an
        // edit by one frame. That is the same bargain the Campaign Evolved
        // import dialog makes, and it beats re-statting the disk mid-render.
        let (single_output, folder_output, existing) = {
            let dialog = &*self;
            let copy_output = if dialog.is_copy() { copy_output(dialog) } else { None };
            let single = copy_output.clone().or_else(|| dialog.single_output());
            let folder = copy_output.or_else(|| dialog.folder_output_root());
            // A copy's review lists what is already there, tag by tag.
            let existing = if dialog.is_copy() {
                false
            } else if dialog.source_is_folder() {
                folder
                    .as_ref()
                    .is_some_and(|path| recheck_cached(ctx, ("is_dir", path), || path.is_dir()))
            } else {
                single
                    .as_ref()
                    .is_some_and(|path| is_file_cached(ctx, path))
            };
            (single, folder, existing)
        };

        let mut open = true;
        let mut action = None;
        let running;
        let mut destination_focused = false;
        {
            let dialog = &mut *self;
            running = dialog.running || dialog.copy.applying;
            let busy = dialog.running || dialog.analyzing || dialog.copy.applying;
            egui::Window::new("Import Tags")
                .constrain_to(window_work_area(ctx))
                .id(egui::Id::unique("tag_import"))
                .title_bar(false)
                .frame(egui::Frame::window(&ctx.global_style()))
                .default_width(window_width(ctx, 720.0))
                .show(ctx, |ui| {
                    crate::app::search::draw_icon_window_header(ui, "Import Tags", ButtonIcon::Import, &mut open);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Into").color(subtle_dark()));
                        ui.label(RichText::new(&dialog.target_game).color(text_dark()).strong());
                        ui.label(
                            RichText::new(dialog.target_tags_root.display().to_string())
                                .monospace()
                                .small()
                                .color(subtle_dark()),
                        );
                    });
                    ui.add_space(8.0);

                    // ── Source ────────────────────────────────────────────────
                    ui.label(RichText::new("Source").color(subtle_dark()).small());
                    ui.horizontal(|ui| {
                        let response = ui.add_enabled(
                            !busy,
                            crate::app::ui_kit::singleline_text_edit(&mut dialog.source_input)
                                .hint_text(placeholder_text("Paste a path to a tag or a folder"))
                                .desired_width(400.0),
                        );
                        // On leaving the box — which Enter also does — never on
                        // a keystroke: resolving walks the path, and a path can
                        // name a folder holding tens of thousands of files.
                        if lost_focus_once(&response) {
                            action = Some(ImportDialogAction::Resolve);
                        }
                        if ui.add_enabled(!busy, egui::Button::new("Choose tag...")).clicked() {
                            action = Some(ImportDialogAction::BrowseFile);
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("Choose folder..."))
                            .on_hover_text("Every tag in the folder and all its subfolders")
                            .clicked()
                        {
                            action = Some(ImportDialogAction::BrowseFolder);
                        }
                    });

                    let typed = normalize_import_input(&dialog.source_input);
                    if dialog.resolving {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("Checking what is in there...")
                                    .color(subtle_dark())
                                    .small(),
                            );
                        });
                        ctx.request_repaint();
                    } else if typed.is_empty() {
                        ui.label(
                            RichText::new(
                                "Pick a tag, or a folder to bring in everything under it.",
                            )
                            .color(subtle_dark())
                            .small(),
                        );
                    } else if !dialog.facts_are_current() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("This path has not been checked yet.")
                                    .color(import_warning_text())
                                    .small(),
                            );
                            if ui.small_button("Check").clicked() {
                                action = Some(ImportDialogAction::Resolve);
                            }
                        });
                    } else if let Some(facts) = dialog.facts.as_ref() {
                        if facts.is_folder {
                            let mut summary = format!("{} tag(s) found", facts.tag_files);
                            if facts.skipped_files > 0 {
                                summary.push_str(&format!(
                                    ", {} other file(s) will be skipped",
                                    facts.skipped_files
                                ));
                            }
                            ui.label(
                                RichText::new(summary)
                                    .color(if facts.tag_files == 0 {
                                        error_text()
                                    } else {
                                        text_dark()
                                    })
                                    .small(),
                            );
                        } else {
                            let group = facts
                                .group_tag
                                .map(format_group_tag)
                                .unwrap_or_else(|| "unknown".to_owned());
                            ui.label(
                                RichText::new(format!("One tag, group {group}"))
                                    .color(text_dark())
                                    .small(),
                            );
                        }
                    }

                    // ── Which game it came from ───────────────────────────────
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("From").color(subtle_dark()));
                        let previous = dialog.source_game.clone();
                        let target = dialog.target_game.clone();
                        ui.add_enabled_ui(!busy, |ui| {
                            crate::app::ui_kit::ValueComboBox::from_id_salt("tag_import_source_game")
                                .selected_text(&dialog.source_game)
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    // This kit's own game's tags are ported,
                                    // in Port Tags.
                                    for game in import_sources_for(&target) {
                                        ui.selectable_value(
                                            &mut dialog.source_game,
                                            game.to_owned(),
                                            game,
                                        );
                                    }
                                });
                        });
                        if dialog.source_game != previous {
                            dialog.source_game_note = "Chosen by hand".to_owned();
                            // A copy lands where the source's own kit has it; a
                            // conversion under the folder it was raised on.
                            if !dialog.destination_touched
                                && let Some(facts) = dialog.facts.as_ref()
                            {
                                dialog.destination_rel = if dialog.is_copy() {
                                    dialog.copy_seed(&facts.layout, facts.is_folder)
                                } else {
                                    seeded_destination(
                                        &dialog.destination_base,
                                        &facts.path,
                                        facts.is_folder,
                                    )
                                };
                            }
                            dialog.copy = CopyImport::default();
                            action = Some(ImportDialogAction::InvalidateAnalysis);
                        }
                    });
                    ui.label(
                        RichText::new(&dialog.source_game_note)
                            .color(subtle_dark())
                            .small(),
                    );
                    if dialog.is_copy() {
                        ui.label(
                            RichText::new(format!(
                                "Already {} tags, so they are copied as they are, with nothing \
                                 to convert.",
                                dialog.target_game
                            ))
                            .color(subtle_dark())
                            .small(),
                        );
                    }

                    // ── Where it lands ────────────────────────────────────────
                    ui.add_space(8.0);
                    ui.label(RichText::new("Destination").color(subtle_dark()).small());
                    ui.horizontal(|ui| {
                        // The target kit's folders, listed as a path is typed.
                        let completion = cx.model.kit_index(dialog.kit).and_then(|kit| {
                            TagPathCompletion::for_model_kit(cx.model, kit, Wanted::Folders)
                        });
                        let before = dialog.destination_rel.clone();
                        let (response, changed) = ui.add_enabled_ui(!busy, |ui| {
                            add_completing(
                                ui,
                                crate::app::ui_kit::singleline_text_edit(&mut dialog.destination_rel)
                                    .hint_text(placeholder_text("objects\\characters\\masterchief"))
                                    .desired_width(440.0),
                                egui::Id::unique("tag_import_destination"),
                                completion.as_ref(),
                                &before,
                            )
                        }).inner;
                        if changed {
                            dialog.destination_touched = true;
                        }
                        destination_focused = response.has_focus();
                    });
                    let resolved = if dialog.source_is_folder() {
                        folder_output.clone()
                    } else {
                        single_output.clone()
                    };
                    match resolved.as_ref() {
                        Some(path) => {
                            ui.label(
                                RichText::new(path.display().to_string())
                                    .monospace()
                                    .small()
                                    .color(subtle_dark()),
                            );
                        }
                        None if dialog.is_copy() => {
                            ui.label(
                                RichText::new("The top of this kit's tags folder")
                                    .small()
                                    .color(subtle_dark()),
                            );
                        }
                        None if !dialog.source_is_folder() && dialog.draft.is_none() => {
                            // The extension belongs to the *target* group, so
                            // there is no full path to show until the conversion
                            // has said what the tag becomes.
                            ui.label(
                                RichText::new(
                                    "The file extension follows from the target group, and is \
                                     filled in once the conversion is analyzed.",
                                )
                                .color(subtle_dark())
                                .small(),
                            );
                        }
                        None => {}
                    }
                    if existing {
                        ui.label(
                            RichText::new(if dialog.source_is_folder() {
                                "\u{27f3} This folder already exists — tags with matching names \
                                 are replaced"
                            } else {
                                "\u{27f3} Replaces the tag already at this path"
                            })
                            .color(import_warning_text())
                            .small(),
                        );
                    }

                    // ── Preview and run ───────────────────────────────────────
                    ui.add_space(10.0);
                    let ready = dialog.facts_are_current()
                        && dialog
                            .facts
                            .as_ref()
                            .is_some_and(|facts| facts.tag_files > 0);
                    if dialog.is_copy() && dialog.facts_are_current() {
                        draw_copy_review(ui, dialog);
                    }

                    // The question. Nothing has been written at this point --
                    // the tag is converted and sitting here, and the user is
                    // being shown exactly what it costs before it lands.
                    if !dialog.pending_losses.is_empty() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(
                            RichText::new(format!(
                                "\u{26a0} This tag converts, but loses {} field(s) {} has no counterpart for:",
                                dialog.pending_losses.len(),
                                dialog.target_game
                            ))
                            .color(import_warning_text()),
                        );
                        crate::app::ScrollArea::vertical()
                            .id_salt("tag_import_losses")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                for loss in &dialog.pending_losses {
                                    ui.label(
                                        RichText::new(format!("    {loss}"))
                                            .monospace()
                                            .small()
                                            .color(subtle_dark()),
                                    );
                                }
                            });
                        ui.label(
                            RichText::new(
                                "Everything else came across. Import it anyway, or leave it out and nothing is written.",
                            )
                            .color(subtle_dark())
                            .small(),
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .button("Import anyway, losing those fields")
                                .clicked()
                            {
                                action = Some(ImportDialogAction::AcceptLosses);
                            }
                            if ui
                                .button("Leave it out")
                                .on_hover_text("Discards the conversion; nothing is written")
                                .clicked()
                            {
                                action = Some(ImportDialogAction::DiscardLossy);
                            }
                        });
                    }

                    if let Some(written) = dialog.written.as_ref() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("\u{2714} {written}"))
                                .color(match_tick()),
                        );
                    }

                    if let Some(draft) = dialog.draft.as_ref() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(
                            RichText::new(format!(
                                "Becomes a {} {} tag (.{})",
                                dialog.target_game, draft.target_group_name, draft.target_extension
                            ))
                            .color(text_dark())
                            .strong(),
                        );
                        // A routed conversion has been through two or more
                        // engines' worth of loss. Saying so above the numbers is
                        // the difference between a reader trusting them and
                        // knowing what they are.
                        if !draft.route.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "\u{21b3} Routed via {} — {} does not convert to {} \
                                     directly for this tag, so it was carried through in stages. \
                                     Nothing was written along the way.",
                                    draft.route.join(" \u{2192} "),
                                    dialog.source_game,
                                    dialog.target_game,
                                ))
                                .color(import_warning_text())
                                .small(),
                            );
                        }
                        match draft.native_layout_template.as_ref() {
                            None => {
                                ui.label(
                                    RichText::new(format!(
                                        "Built from {}'s own definitions — no tag in your kit \
                                         was used or needed",
                                        dialog.target_game
                                    ))
                                    .color(subtle_dark())
                                    .small(),
                                );
                            }
                            // Named, not just counted. A kit ships one group at
                            // several layout revisions, so this is the single
                            // fact that explains why the same import can behave
                            // differently on someone else's copy of the kit —
                            // and it is a line two people can compare.
                            Some(template) => {
                                let shown = template
                                    .strip_prefix(&dialog.target_tags_root)
                                    .unwrap_or(template);
                                ui.label(
                                    RichText::new(format!(
                                        "Started from the kit's {} — {} cannot be built from the \
                                         definitions alone, so its layout came from that tag",
                                        shown.display(),
                                        draft.target_group_name
                                    ))
                                    .color(import_warning_text())
                                    .small(),
                                );
                            }
                        }
                        draw_conversion_report(ui, &draft.report, "tag_import");
                    }

                    if let Some(progress) = dialog.progress.as_ref() {
                        ui.add_space(8.0);
                        let fraction = if progress.total == 0 {
                            0.0
                        } else {
                            progress.processed as f32 / progress.total as f32
                        };
                        ui.label(RichText::new(&progress.phase).strong());
                        ui.add(
                            egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
                                .animate(progress.total == 0)
                                .text(format!(
                                    "{} / {} — {} imported, {} failed",
                                    progress.processed,
                                    progress.total,
                                    progress.converted,
                                    progress.failed
                                )),
                        );
                        if !progress.current.is_empty() {
                            ui.label(
                                RichText::new(&progress.current)
                                    .monospace()
                                    .small()
                                    .color(subtle_dark()),
                            );
                        }
                        ctx.request_repaint();
                    }

                    if let Some(report) = dialog.report.as_ref() {
                        ui.add_space(8.0);
                        ui.separator();
                        draw_folder_import_report(ui, report);
                        if !report.held_back.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!(
                                    "\u{26a0} {} tag(s) converted but were not written, because they lose fields {} has no counterpart for.",
                                    report.held_back.len(),
                                    report.target_game
                                ))
                                .color(import_warning_text()),
                            );
                            egui::CollapsingHeader::new("What each of them gives up")
                                .id_salt("tag_import_held_back")
                                .show(ui, |ui| {
                                    for entry in &report.held_back {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} — {}",
                                                entry.source,
                                                entry.losses.join(", ")
                                            ))
                                            .small()
                                            .color(subtle_dark()),
                                        );
                                    }
                                });
                            if ui
                                .add_enabled(
                                    !busy,
                                    egui::Button::new(format!(
                                        "Import those {} too, losing those fields",
                                        report.held_back.len()
                                    )),
                                )
                                .on_hover_text(
                                    "Converts and writes only the held-back tags; the rest are already in",
                                )
                                .clicked()
                            {
                                action = Some(ImportDialogAction::AcceptHeldBack);
                            }
                        }
                    }

                    if let Some(error) = dialog.error.as_ref() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(error).color(error_text()));
                    }
                    ui.add_space(12.0);
                    popup_footer(ui, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // One button. Converting and writing are one intention,
                            // and the report below appears once it has run rather
                            // than behind a preview step nothing depends on.
                            let blocked = if !ready {
                                Some("Choose a tag or a folder that holds tags first".to_owned())
                            } else if dialog.is_copy() {
                                copy_blocked(dialog)
                            } else {
                                None
                            };
                            if ui
                                .add_enabled(blocked.is_none() && !busy, egui::Button::new("Import"))
                                .on_disabled_hover_text(blocked.unwrap_or_default())
                                .clicked()
                            {
                                action = Some(ImportDialogAction::Import);
                            }
                            if dialog.copy.applying {
                                if ui
                                    .button("Cancel")
                                    .on_hover_text("Stops, and takes out every tag imported so far")
                                    .clicked()
                                {
                                    action = Some(ImportDialogAction::CancelCopy);
                                }
                                ui.spinner();
                                ui.label(RichText::new("Importing...").color(subtle_dark()).small());
                                ctx.request_repaint();
                            }
                            if dialog.analyzing {
                                ui.spinner();
                                ui.label(RichText::new("Converting...").color(subtle_dark()).small());
                                ctx.request_repaint();
                            }
                        });
                    });
                });
        }

        if let Some(action) = action {
            dispatch_import_action(self, action, cx);
        }
        if std::mem::take(&mut self.copy.undo_requested) {
            cx.send(ImportCommand::UndoImport);
        }
        // A same-game source is checked against the kit once it is resolved,
        // and again when the destination changes, though not mid-typing.
        if self.copy_check_wanted() && !destination_focused {
            cx.send(ImportCommand::CheckCopy);
        }
        // A running import owns the dialog: closing it would orphan the progress
        // and the report of a job that is still writing files.
        open || running
    }
}

/// Act on what Import Tags or Port Tags asked for this frame.
pub(super) fn dispatch_import_action(dialog: &mut TagImportDialog, action: ImportDialogAction, cx: &Ctx) {
    match action {
        ImportDialogAction::Resolve => cx.send(ImportCommand::ResolveSource),
        ImportDialogAction::BrowseFile => cx.send(ImportCommand::BrowseSourceFile),
        ImportDialogAction::BrowseFolder => cx.send(ImportCommand::BrowseSourceFolder),
        ImportDialogAction::InvalidateAnalysis => {
            dialog.draft = None;
            dialog.draft_stamp = None;
            dialog.written = None;
            dialog.error = None;
        }
        ImportDialogAction::Import => cx.send(ImportCommand::Import),
        ImportDialogAction::AcceptLosses => cx.send(ImportCommand::AcceptLosses),
        ImportDialogAction::AcceptHeldBack => cx.send(ImportCommand::AcceptHeldBack),
        ImportDialogAction::CancelCopy => cx.send(ImportCommand::CancelCopy),
        ImportDialogAction::DiscardLossy => {
            dialog.draft = None;
            dialog.draft_stamp = None;
            dialog.pending_losses.clear();
            dialog.error = dialog.pending_refusal.take();
        }
        ImportDialogAction::ClearSource => {
            dialog.source_input.clear();
            dialog.source_rel.clear();
            dialog.resolved_input.clear();
            dialog.facts = None;
            dialog.copied_from = None;
            dialog.copy = CopyImport::default();
            dialog.source_game = dialog.target_game.clone();
            dialog.source_game_note.clear();
            dialog.error = None;
            if !dialog.destination_touched {
                dialog.destination_rel = dialog.destination_base.clone();
            }
        }
        ImportDialogAction::BrowseDestination => cx.send(ImportCommand::BrowsePortDestination),
        ImportDialogAction::PortInto(target) => {
            let source = dialog
                .facts
                .as_ref()
                .filter(|_| dialog.facts_are_current())
                .map(|facts| facts.path.clone());
            cx.send(ImportCommand::PortIntoKit {
                target,
                source,
                destination_base: Some(dialog.destination_base.clone()),
                carry: PortCarry {
                    port_from: dialog.port_from,
                    source_kit: dialog.source_kit.clone(),
                    into_saved: dialog.into_saved,
                },
            });
        }
        ImportDialogAction::OpenInImport => {
            dialog.port = false;
            dialog.copy = CopyImport::default();
            if !dialog.destination_touched
                && let Some(facts) = dialog.facts.as_ref()
            {
                dialog.destination_rel =
                    seeded_destination(&dialog.destination_base, &facts.path, facts.is_folder);
            }
        }
        ImportDialogAction::Port => {
            let policy = dialog.copy.conflicts;
            if let Some(review) = dialog.copy.review.as_mut() {
                review.apply_policy(policy);
                if review.unanswered() == 0 {
                    cx.send(ImportCommand::Import);
                } else {
                    dialog.copy.deciding = true;
                }
            }
        }
        ImportDialogAction::Close => {}
    }
}

/// Where a copy lands: the destination folder, or for one tag, the tag with
/// its own extension.
fn copy_output(dialog: &TagImportDialog) -> Option<PathBuf> {
    let facts = dialog.facts.as_ref()?;
    let relative = dialog.copy_destination();
    if relative.is_empty() {
        return None;
    }
    let mut path = dialog.target_tags_root.join(tag_path::to_relative(&relative));
    if !facts.is_folder {
        path.set_extension(facts.path.extension()?);
    }
    Some(path)
}

/// Why a reviewed copy can't run yet, if it can't.
fn copy_blocked(dialog: &TagImportDialog) -> Option<String> {
    if !dialog.copy_review_is_current() {
        return Some("Checking the tags against this kit first".to_owned());
    }
    let review = dialog.copy.review.as_ref()?;
    match review.unanswered() {
        0 if review.nothing_new() => Some(if review.include_data && !review.data.is_empty() {
            "Every one of these tags and data files is already here".to_owned()
        } else {
            "Every one of these tags is already here".to_owned()
        }),
        0 => None,
        1 => Some("Choose Replace, Skip or Keep Both for the file already here".to_owned()),
        left => Some(format!(
            "Choose Replace, Skip or Keep Both for each file already here ({left} left)"
        )),
    }
}

/// A same-game import's review: how many tags, and a row for each that
/// clashes with one already in the kit, with its Replace, Skip and Keep Both.
fn draw_copy_review(ui: &mut Ui, dialog: &mut TagImportDialog) {
    // A hint's button moves the destination; the window then checks again.
    if let Some(destination) = draw_copy_review_body(ui, dialog) {
        dialog.destination_rel = destination;
        dialog.destination_touched = true;
    }
}

/// [`draw_copy_review`]'s contents: the destination a hint's button asks
/// for, if one was clicked.
fn draw_copy_review_body(ui: &mut Ui, dialog: &mut TagImportDialog) -> Option<String> {
    ui.separator();
    if dialog.copy.checking {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Checking the tags against this kit...")
                    .color(subtle_dark())
                    .small(),
            );
        });
        ui.ctx().request_repaint();
        return None;
    }
    if let Some(summary) = dialog.copy.summary.as_ref() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("\u{2714} {summary}")).color(match_tick()));
            if dialog.copy.can_undo
                && ui
                    .button("Undo Import")
                    .on_hover_text(
                        "Take this import back: the tags it added are removed and any it \
                         replaced are put back. Also in the Edit menu, until another file \
                         operation starts.",
                    )
                    .clicked()
            {
                dialog.copy.undo_requested = true;
            }
        });
        return None;
    }
    let applying = dialog.copy.applying;
    let destination = dialog.copy_destination();
    // What was picked, as a path in its own kit, for saying where it expects
    // to live; and as the destination would name it (a tag without its
    // extension).
    let (picked, from) = dialog
        .facts
        .as_ref()
        .map(|facts| {
            let picked = facts.layout.picked_rel();
            let from = if facts.is_folder {
                picked.clone()
            } else {
                tag_path::without_extension(&picked).to_owned()
            };
            (picked, from)
        })
        .unwrap_or_default();
    let review = dialog.copy.review.as_mut()?;
    let mut counts = vec![format!("{} new", review.new_tags())];
    if review.identical() > 0 {
        counts.push(format!(
            "{} already here and identical (left as they are)",
            review.identical()
        ));
    }
    let clashes = review.clashes();
    if clashes > 0 {
        counts.push(format!("{clashes} already here and different"));
    }
    ui.label(
        RichText::new(format!("{} tag(s): {}", review.items.len(), counts.join(", ")))
            .color(text_dark()),
    );
    let mut moved = None;
    if review.references.whole_tree {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "\u{26a0} This folder looks like a whole tags folder: its folders are this \
                 kit's own top-level ones, so they would land inside {destination}."
            ))
            .color(import_warning_text())
            .small(),
        );
        if ui
            .add_enabled(!applying, egui::Button::new("Import at the Top of the Tags Folder"))
            .on_hover_text("Put its folders straight into the tags folder, beside the kit's own")
            .clicked()
        {
            moved = Some(String::new());
        }
    }
    if let Some(home) = draw_reference_warnings(
        ui,
        &review.references,
        &picked,
        &from,
        &destination,
        !applying,
    ) {
        moved = Some(home);
    }
    let mut chosen = None;
    if clashes > 0 {
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Choose what to do with each tag this kit already has. Replaced tags go to the \
                 kit's Deleted Tags folder.",
            )
            .color(subtle_dark())
            .small(),
        );
        egui::Frame::group(ui.style()).show(ui, |ui| {
            crate::app::ScrollArea::vertical()
                .id_salt("tag_import_clashes")
                .max_height(240.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (index, item) in review.items.iter().enumerate() {
                        if !item.clash.needs_choice() {
                            continue;
                        }
                        let choice = review.choices[index];
                        if let Some(option) =
                            draw_clash_row(ui, &item.target_rel, &item.clash, choice, applying)
                        {
                            chosen = Some((index, option));
                        }
                        if review.unsaved[index] {
                            ui.label(
                                RichText::new(if choice == Some(Choice::Replace) {
                                    "\u{26a0} Replacing discards your unsaved changes to this tag"
                                } else {
                                    "\u{26a0} Open with unsaved changes"
                                })
                                .small()
                                .color(import_warning_text()),
                            );
                        }
                        ui.add_space(4.0);
                    }
                });
        });
    }
    let chosen_data = draw_data_files(ui, review, applying);
    if clashes > 0 || (review.include_data && review.data_counts().2 > 0) {
        ui.add_enabled_ui(!applying, |ui| {
            ui.baboon_checkbox(
                &mut review.apply_to_rest,
                "Apply this choice to all remaining conflicts",
            );
        });
    }
    if let Some((index, option)) = chosen {
        review.choose(index, option);
    }
    if let Some((index, option)) = chosen_data {
        review.choose_data(index, option);
    }
    moved
}

/// One clash's row: its path, Replace / Skip / Keep Both, and what is here
/// against what is coming. Returns the option clicked.
fn draw_clash_row(
    ui: &mut Ui,
    path: &str,
    clash: &Clash,
    choice: Option<Choice>,
    applying: bool,
) -> Option<Choice> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(RichText::new(path).monospace().small().color(text_dark())).truncate(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(!applying, |ui| {
                for (option, label) in [
                    (Choice::KeepBoth, "Keep Both"),
                    (Choice::Skip, "Skip"),
                    (Choice::Replace, "Replace"),
                ] {
                    let allowed = option != Choice::Replace || clash.replace_allowed();
                    if ui
                        .add_enabled(allowed, egui::Button::selectable(choice == Some(option), label))
                        .clicked()
                    {
                        chosen = Some(option);
                    }
                }
            });
        });
    });
    let detail = match clash {
        Clash::Differs { incoming_info, existing_info, .. } => format!(
            "Here: {} \u{b7} Incoming: {}",
            describe_file(existing_info),
            describe_file(incoming_info)
        ),
        _ => "A folder here has this name, so it can't be replaced".to_owned(),
    };
    ui.label(RichText::new(detail).small().color(subtle_dark()));
    chosen
}

/// A package's data files (the models, bitmaps and other sources its tags
/// were built from): a box to leave them out, how many are new, and a row
/// for each that clashes with a file already in the kit's `data` folder.
/// Returns the data file whose option was clicked.
fn draw_data_files(
    ui: &mut Ui,
    review: &mut crate::app::import::CopyReview,
    applying: bool,
) -> Option<(usize, Choice)> {
    if review.data.is_empty() {
        return None;
    }
    let (new, identical, differs) = review.data_counts();
    ui.add_space(6.0);
    ui.add_enabled_ui(!applying, |ui| {
        ui.baboon_checkbox(
            &mut review.include_data,
            format!("Copy its data files too ({})", review.data.len()),
        )
        .on_hover_text(
            "The package's data folder: the models, bitmaps and other source files its tags \
             were built from. They go into this kit's data folder, beside where the tags land.",
        );
    });
    if !review.include_data {
        return None;
    }
    let mut counts = vec![format!("{new} new")];
    if identical > 0 {
        counts.push(format!("{identical} already here and identical (left as they are)"));
    }
    if differs > 0 {
        counts.push(format!("{differs} already here and different"));
    }
    ui.label(
        RichText::new(format!("Data files: {}", counts.join(", ")))
            .color(subtle_dark())
            .small(),
    );
    if differs == 0 {
        return None;
    }
    ui.label(
        RichText::new(
            "Choose what to do with each data file this kit already has. Replaced files go \
             to the kit's Deleted Tags folder.",
        )
        .color(subtle_dark())
        .small(),
    );
    let mut chosen = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        crate::app::ScrollArea::vertical()
            .id_salt("tag_import_data_clashes")
            .max_height(160.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (index, item) in review.data.iter().enumerate() {
                    if !item.clash.needs_choice() {
                        continue;
                    }
                    let path = format!("data\\{}", item.target_rel);
                    if let Some(option) = draw_clash_row(
                        ui,
                        &path,
                        &item.clash,
                        review.data_choices[index],
                        applying,
                    ) {
                        chosen = Some((index, option));
                    }
                    ui.add_space(4.0);
                }
            });
    });
    chosen
}

/// What the incoming tags' references say: where the tags expect to live,
/// when that isn't where they were, and every tag they reference that
/// neither they nor this kit have, with the tags that need it.
///
/// `picked` is what was picked as a path in its own kit, `from` the same as
/// a destination names it. Returns the destination "Put Them There" asks for.
fn draw_reference_warnings(
    ui: &mut Ui,
    check: &ReferenceCheck,
    picked: &str,
    from: &str,
    destination: &str,
    enabled: bool,
) -> Option<String> {
    let mut moved = None;
    if let Some(prefix) = check.expected_prefix.as_deref() {
        let home = if picked.is_empty() {
            prefix.to_owned()
        } else {
            tag_path::join(prefix, picked)
        };
        let home_destination = tag_path::join(prefix, from);
        let there = key_identity(&home_destination) == key_identity(destination);
        ui.add_space(4.0);
        ui.label(
            RichText::new(if there {
                format!(
                    "\u{27f3} These tags are going where they expect to live, {home}. Their \
                     references to each other are fixed for it."
                )
            } else {
                format!(
                    "\u{27f3} These tags expect to live in {home}. Their references to each \
                     other are fixed for wherever they land."
                )
            })
            .color(import_warning_text())
            .small(),
        );
        if !there
            && ui
                .add_enabled(enabled, egui::Button::new("Put Them There"))
                .on_hover_text(format!("Set the destination to {home_destination}"))
                .clicked()
        {
            moved = Some(home_destination);
        }
    }
    if check.missing.is_empty() {
        return moved;
    }
    let in_source = check.missing.iter().filter(|row| row.in_source).count();
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!(
            "\u{26a0} {} referenced tag(s) won't be found in this kit",
            check.missing.len()
        ))
        .color(import_warning_text()),
    );
    ui.label(
        RichText::new(if in_source > 0 {
            format!(
                "Neither these tags nor this kit have them. {in_source} of them are in the \
                 source's tags folder, outside what you picked: pick a folder further up to \
                 bring them along."
            )
        } else {
            "Neither these tags nor this kit have them. The import still runs; those \
             references stay as they are until the tags are added."
                .to_owned()
        })
        .color(subtle_dark())
        .small(),
    );
    egui::CollapsingHeader::new("Missing tags")
        .id_salt("tag_import_missing")
        .show(ui, |ui| {
            crate::app::ScrollArea::vertical()
                .id_salt("tag_import_missing_scroll")
                .max_height(160.0)
                .show(ui, |ui| {
                    for row in &check.missing {
                        let mut text = row.expected.clone();
                        if row.in_source {
                            text.push_str("  (in the source, not picked)");
                        }
                        let needed = match row.needed_by.as_slice() {
                            [one] => format!("Needed by {one}"),
                            [first, rest @ ..] => {
                                format!("Needed by {first} and {} more", rest.len())
                            }
                            [] => String::new(),
                        };
                        ui.label(RichText::new(text).monospace().small().color(text_dark()))
                            .on_hover_text(row.needed_by.join("\n"));
                        ui.label(RichText::new(needed).small().color(subtle_dark()));
                    }
                });
        });
    moved
}

/// A file's size and modified date: "12.0 KB, modified 3 Nov 2026".
pub(super) fn describe_file(info: &crate::core::folder_merge::Fingerprint) -> String {
    let size = format_file_size(info.size);
    match info.modified.and_then(local_date) {
        Some(date) => format!("{size}, modified {date}"),
        None => size,
    }
}
