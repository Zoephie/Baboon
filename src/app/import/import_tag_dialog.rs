//! The Import Tag window and its discard confirmation.
//! It owns presentation and request collection; analysing and writing the
//! conversion are [`ImportCommand::AnalyzeTag`] and [`ImportCommand::ConfirmTag`].

use super::*;
use crate::app::editor::{TagPathCompletion, add_completing};
use crate::core::tag_path_completion::Wanted;

impl Dialog for PendingImport {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let pending = &*self;
        let label = cx.model.tag_path_label(&pending.target_key);
        let mut discard = false;
        let mut cancel = false;
        egui::Window::new("Discard unsaved changes?")
            .id(egui::Id::unique("import_discard_confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false).default_width(window_width(ctx, 420.0))
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header_without_close(ui, "Discard unsaved changes?", ButtonIcon::Warning);
                ui.add_space(8.0);
                ui.label(format!(
                    "{label} has unsaved edits. Replace it with the imported tag?"
                ));
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if ui.button("Discard & Replace").clicked() {
                        discard = true;
                    }
                });
            });
        // Left open for the discard, which takes it back from the host.
        if discard {
            cx.send(ImportCommand::Discard);
        }
        !cancel
    }
}

impl Dialog for ImportTagDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        // Snapshot fields for the immutable overwrite lookup before borrowing the
        // dialog mutably for rendering (the banner lags edits by one frame).
        let (folder_snapshot, name_snapshot, group_tag) = {
            let dialog = &*self;
            (
                dialog.folder_rel.clone(),
                dialog.name.clone(),
                dialog.group_tag,
            )
        };
        let overwrite_logical =
            cx.model
                .import_overwrite_target(self.kit, &folder_snapshot, &name_snapshot, group_tag);

        let mut open = true;
        let mut do_import = false;
        let mut do_cancel = false;
        let mut do_analyze = false;
        // Set to the source profile when the user asks what this conversion
        // will cost; opens the compatibility sheet pre-aimed at the answer.
        let mut show_compat: Option<String> = None;
        egui::Window::new("Import Tag")
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("import_tag_dialog"))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 560.0))
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Import Tag", ButtonIcon::Import, &mut open);
                ui.add_space(8.0);
                let dialog = &mut *self;

                ui.horizontal(|ui| {
                    ui.label(RichText::new("File").color(subtle_dark()));
                    ui.label(
                        dialog
                            .source_path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("(unknown)"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Group").color(subtle_dark()));
                    ui.label(format!(
                        "{} ({})",
                        dialog.group_name,
                        format_group_tag(dialog.group_tag)
                    ));
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Folder").color(subtle_dark()));
                    // The kit's folders, listed as a path is typed.
                    let completion = cx.model.kit_index(dialog.kit).and_then(|kit| {
                        TagPathCompletion::for_model_kit(cx.model, kit, Wanted::Folders)
                    });
                    let before = dialog.folder_rel.clone();
                    add_completing(
                        ui,
                        crate::app::ui_kit::singleline_text_edit(&mut dialog.folder_rel)
                            .hint_text(placeholder_text("objects\\characters\\foo (blank = root)"))
                            .desired_width(440.0),
                        egui::Id::unique("import_tag_folder"),
                        completion.as_ref(),
                        &before,
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Name").color(subtle_dark()));
                    ui.add(crate::app::ui_kit::singleline_text_edit(&mut dialog.name).desired_width(440.0));
                });

                match &overwrite_logical {
                    Some(logical) => {
                        ui.label(
                            RichText::new(format!(
                                "⟳ Overwrites existing tag  {logical}.{}",
                                dialog.extension
                            ))
                            .color(import_warning_text())
                            .small(),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new("✦ New tag (no base-game counterpart)")
                                .color(subtle_dark())
                                .small(),
                        );
                    }
                }

                let group_name = dialog.group_name.clone();
                // Only profiles that convert into Campaign Evolved are worth
                // offering as the source.
                let identical_profiles: Vec<String> = dialog
                    .profile_verdicts
                    .iter()
                    .filter(|(game, fit)| {
                        fit.is_identical()
                            && blam_tags::convert::conversion_pair_supported(
                                game,
                                GameId::CampaignEvolved.as_str(),
                            )
                    })
                    .map(|(game, _)| game.clone())
                    .collect();
                // Campaign Evolved's own verdict, which is what the Convert
                // explanation has to describe.
                let target_verdict = dialog
                    .profile_verdicts
                    .iter()
                    .find(|(game, _)| game == GameId::CampaignEvolved.as_str())
                    .map(|(_, fit)| fit.clone());
                // Where the destination's own layout differs below the root,
                // if it does: a matching root cannot vouch for the wire layout.
                let target_divergence = dialog.profile_verdicts.iter().find_map(|(game, fit)| match fit {
                    ProfileFit::Diverges(at) if game == GameId::CampaignEvolved.as_str() => Some(at.clone()),
                    _ => None,
                });
                match &mut dialog.mode {
                    ImportMode::Convert { source_game, draft } => {
                        ui.label(
                            RichText::new(format!("⟳ This is a {source_game} tag"))
                                .color(import_warning_text())
                                .small(),
                        );
                        let (explanation, can_convert) = convert_explanation(target_verdict.as_ref(), &group_name);
                        ui.label(RichText::new(explanation).color(subtle_dark()).small());
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Source profile").color(subtle_dark()));
                            crate::app::ui_kit::ValueComboBox::from_id_salt("import_source_profile")
                                .selected_text(source_game.as_str())
                                .show_ui(ui, |ui| {
                                    for game in &identical_profiles {
                                        if ui.selectable_label(game == source_game, game).clicked()
                                        {
                                            source_game.clone_from(game);
                                            // The draft belongs to the profile
                                            // it was made from.
                                            *draft = None;
                                        }
                                    }
                                });
                            if ui
                                .add_enabled(
                                    can_convert,
                                    egui::Button::new(if draft.is_some() {
                                        "Re-analyze"
                                    } else {
                                        "Analyze conversion"
                                    }),
                                )
                                .clicked()
                            {
                                do_analyze = true;
                            }
                            if ui
                                .link("What transfers?")
                                .on_hover_text(
                                    "Open the compatibility sheet for this group, in this \
                                     direction",
                                )
                                .clicked()
                            {
                                show_compat = Some(source_game.clone());
                            }
                        });
                        if let Some(draft) = draft.as_ref() {
                            ui.add_space(6.0);
                            draw_conversion_report(ui, &draft.report, "import_conversion");
                        }
                    }
                    ImportMode::Native {
                        comparison,
                        import_anyway,
                    } => match comparison {
                        Some(cmp) => match cmp.severity {
                            blam_tags::LayoutSeverity::Match => {
                                ui.label(
                                    RichText::new(format!("✔ Schema matches {group_name}"))
                                        .color(match_tick())
                                        .small(),
                                );
                            }
                            blam_tags::LayoutSeverity::Drift => {
                                let text = match &target_divergence {
                                    Some(at) => format!(
                                        "⚠ The root matches, but the nested layout differs from this \
                                         game's ({at}), and no other game claims this tag. Its bytes \
                                         may not read back as they should."
                                    ),
                                    None => "⚠ Schema differs in field metadata only (wire layout \
                                         matches), and no other game claims this tag. Tick \
                                         \"Import anyway\" to bring it in."
                                        .to_owned(),
                                };
                                ui.label(RichText::new(text).color(import_warning_text()).small());
                                ui.baboon_checkbox(import_anyway, "Import anyway");
                            }
                            blam_tags::LayoutSeverity::Incompatible => {
                                ui.label(
                                    RichText::new(
                                        "✖ Schema is incompatible (group, version, or size \
                                         differs) — this tag does not match the base game.",
                                    )
                                    .color(error_text())
                                    .small(),
                                );
                            }
                        },
                        None => {
                            ui.label(
                                RichText::new(format!("✖ {}", super::single_tag::NO_NATIVE_SCHEMA))
                                    .color(error_text())
                                    .small(),
                            );
                        }
                    },
                }

                if dialog.profile_verdicts.len() > 1 {
                    egui::CollapsingHeader::new("Compared against each game")
                        .id_salt("import_profile_verdicts")
                        .show(ui, |ui| {
                            for (game, fit) in &dialog.profile_verdicts {
                                let (mark, color) = match fit {
                                    ProfileFit::Identical => {
                                        ("✔ identical", match_tick())
                                    }
                                    ProfileFit::Diverges(_) => {
                                        ("⚠ differs", import_warning_text())
                                    }
                                    ProfileFit::WrongGroup => {
                                        ("✖ different group", error_text())
                                    }
                                };
                                ui.label(
                                    RichText::new(format!("{game}  {mark}"))
                                        .color(color)
                                        .small(),
                                );
                                if let ProfileFit::Diverges(where_) = fit {
                                    ui.label(
                                        RichText::new(format!("      {where_}"))
                                            .color(subtle_dark())
                                            .small(),
                                    );
                                }
                            }
                        });
                }

                if let Some(error) = &dialog.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(error).color(error_text()));
                }

                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        do_cancel = true;
                    }
                    let blocked = match &dialog.mode {
                        // Nothing to confirm until a conversion exists.
                        ImportMode::Convert { draft, .. } => draft.is_none(),
                        ImportMode::Native { comparison, import_anyway } => {
                            native_import_blocked(comparison.as_ref(), *import_anyway)
                        }
                    } || dialog.name.trim().is_empty();
                    if ui
                        .add_enabled(!blocked, egui::Button::new("Import"))
                        .clicked()
                    {
                        do_import = true;
                    }
                });
            });

        if !open {
            do_cancel = true;
        }
        if let Some(source_game) = show_compat {
            let group = self.group_name.clone();
            cx.send(HelpCommand::ShowTagCompat {
                source_game,
                target_game: GameId::CampaignEvolved.as_str().to_owned(),
                group,
            });
        }
        if do_cancel {
            return false;
        }
        if do_analyze {
            cx.send(ImportCommand::AnalyzeTag);
        } else if do_import {
            cx.send(ImportCommand::ConfirmTag);
        }
        open
    }
}

/// What Convert mode says about why the tag is converted, from Campaign
/// Evolved's own verdict on it, and whether a conversion can be tried at all.
///
/// It used to say the root matched whatever the verdict was, and told the
/// user to analyze a conversion into a group the game does not define.
fn convert_explanation(target: Option<&ProfileFit>, group: &str) -> (String, bool) {
    match target {
        Some(ProfileFit::Diverges(at)) => (
            format!(
                "Its layout differs from Campaign Evolved's at {at}. Copying the bytes would \
                 land a tag the game reads at the wrong offsets, so it is converted instead."
            ),
            true,
        ),
        Some(ProfileFit::Identical) => (
            "It already matches Campaign Evolved's layout.".to_owned(),
            true,
        ),
        Some(ProfileFit::WrongGroup) | None => (
            format!("Campaign Evolved has no {group} definition, so this tag cannot be imported."),
            false,
        ),
    }
}

/// Whether a Native import cannot be confirmed as it stands: no definition to
/// check against, an incompatible layout, or a drifted one the user has not
/// said to bring in anyway. The same answers the confirm step gives, so the
/// button is never enabled for an import that would only fail.
fn native_import_blocked(comparison: Option<&blam_tags::LayoutComparison>, import_anyway: bool) -> bool {
    match comparison.map(|cmp| cmp.severity) {
        None | Some(blam_tags::LayoutSeverity::Incompatible) => true,
        Some(blam_tags::LayoutSeverity::Drift) => !import_anyway,
        Some(blam_tags::LayoutSeverity::Match) => false,
    }
}

#[cfg(test)]
mod native_gate_tests {
    use super::*;

    #[test]
    fn the_convert_explanation_follows_campaign_evolveds_verdict() {
        let (text, can) = convert_explanation(Some(&ProfileFit::Diverges("root/regions".to_owned())), "model");
        assert!(text.contains("root/regions") && can);
        let (text, can) = convert_explanation(None, "model");
        assert!(text.contains("no model definition") && !can);
    }

    #[test]
    fn a_native_import_is_blocked_until_it_can_pass_the_confirm() {
        assert!(native_import_blocked(None, true), "nothing to check against");
        let tag = blam_tags::TagFile::new(
            crate::core::bundled::locate_definitions_root().join("haloce_evolved").join("weapon.json"),
        )
        .expect("a Campaign Evolved weapon");
        let mut comparison = blam_tags::compare_root_layout(&tag, &tag);
        assert!(!native_import_blocked(Some(&comparison), false));
        comparison.severity = blam_tags::LayoutSeverity::Drift;
        assert!(native_import_blocked(Some(&comparison), false), "drift needs Import anyway");
        assert!(!native_import_blocked(Some(&comparison), true));
    }
}
