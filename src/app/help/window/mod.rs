//! The Help window: About, documentation, tutorials, HaloScript docs, tag
//! compatibility and map names.

use super::*;

mod compat_tab;
mod doc_tab;
mod script_doc_tab;
mod tutorial_tab;
use compat_tab::*;
use doc_tab::*;
use script_doc_tab::*;
use tutorial_tab::*;
#[cfg(test)]
pub(in crate::app) use compat_tab::draw_tag_compat_body_for_tests;

/// The Help window: what it shows and the choices made in it. The documents
/// and tutorials are read once per session and shared from [`HelpFeature`].
pub(in crate::app) struct HelpWindow {
    pub(in crate::app) tab: HelpPanelTab,
    pub(in crate::app) doc_section: Option<String>,
    pub(in crate::app) doc_reveal_selection: bool,
    /// Opened from a feature's About button: Help floats above other windows,
    /// including a modal one such as Bulk Rename, so it can be read and used
    /// without closing that window.
    pub(in crate::app) above_dialogs: bool,
    pub(super) docs: Rc<HelpDocsState>,
    tutorials: Rc<TutorialsState>,
    tutorials_game: GameId,
    tutorials_category: TutorialCategory,
    script_docs: ScriptDocsUiState,
    pub(in crate::app) tag_compat: TagCompatUiState,
    map_names_game_tab: MapNamesGameTab,
}

impl HelpWindow {
    /// A Help window on `tab`, over the session's documents.
    pub(in crate::app) fn new(help: &HelpFeature, tab: HelpPanelTab) -> Self {
        Self {
            tab,
            doc_section: None,
            doc_reveal_selection: false,
            above_dialogs: false,
            docs: help.docs.clone(),
            tutorials: help.tutorials.clone(),
            tutorials_game: GameId::CampaignEvolved,
            tutorials_category: TutorialCategory::ThreeD,
            script_docs: ScriptDocsUiState::default(),
            tag_compat: TagCompatUiState::default(),
            map_names_game_tab: MapNamesGameTab::HaloCe,
        }
    }
}

impl Dialog for HelpWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let id = egui::Id::unique("baboon_help");
        let order = if self.above_dialogs { egui::Order::Foreground } else { egui::Order::Middle };
        // A modal shown since (or clicked) would lock Help again: stay above it.
        let layer = egui::LayerId::new(order, id);
        if self.above_dialogs && !ctx.memory(|memory| memory.is_above_modal_layer(layer)) {
            ctx.move_to_top(layer);
        }
        WindowHeader::new("Baboon Help").icon(ButtonIcon::About).close(&mut open).no_gap().show(ctx, |window| window
            .constrain_to(window_work_area(ctx))
            .id(id)
            .order(order)
            .collapsible(false)
            .resizable(true)
            .constrain(true)
            .default_size(window_size(ctx, Vec2::new(780.0, 560.0), true))
            .min_size(window_size(ctx, Vec2::new(520.0, 360.0), true)),
            |ui| {
                // The view tabs Tag Fields and Model Preview use, text only;
                // they scroll sideways when the window is narrower than them.
                ScrollArea::horizontal()
                    .id_salt("help_tabs_scroll")
                    .max_height(BUTTON_ICON_SIZE + 20.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (tab, label) in [
                                (HelpPanelTab::About, "About"),
                                (HelpPanelTab::Doc, "Doc"),
                                (HelpPanelTab::Tutorials, "Tutorials"),
                                (HelpPanelTab::ScriptDoc, "Script Doc"),
                                (HelpPanelTab::TagCompat, "Tag Compatibility"),
                                (HelpPanelTab::MapNames, "Map Names"),
                            ] {
                                if crate::app::editor::view_text_tab_button(ui, label, self.tab == tab).clicked() {
                                    self.tab = tab;
                                }
                            }
                        });
                    });
                // A rule under the tabs across the whole window. A side
                // panel meets it; other pages keep a gap.
                let margin = ui.spacing().window_margin;
                ui.add_space(-ui.spacing().item_spacing.y);
                let (rule, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().hline(
                    (rule.left() - f32::from(margin.left))..=(rule.right() + f32::from(margin.right)),
                    rule.center().y,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
                ui.add_space(-ui.spacing().item_spacing.y);
                if !matches!(self.tab, HelpPanelTab::Doc | HelpPanelTab::Tutorials | HelpPanelTab::MapNames) {
                    ui.add_space(8.0);
                }
                match self.tab {
                    HelpPanelTab::About => draw_about_tab(ui),
                    HelpPanelTab::Doc => draw_doc_tab(ui, &self.docs, &mut self.doc_section, &mut self.doc_reveal_selection),
                    HelpPanelTab::Tutorials => draw_tutorials_tab(
                        ui,
                        &self.tutorials,
                        &mut self.tutorials_game,
                        &mut self.tutorials_category,
                    ),
                    HelpPanelTab::ScriptDoc => draw_script_doc_tab(ui, &mut self.script_docs),
                    HelpPanelTab::TagCompat => draw_tag_compat_tab(cx, ui, &mut self.tag_compat),
                    HelpPanelTab::MapNames => draw_map_names_tab(ui, &mut self.map_names_game_tab),
                }
            });
        open
    }
}

fn draw_about_tab(ui: &mut Ui) {
    ui.heading(RichText::new("Baboon").color(text_dark()));
    ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(subtle_dark()));
    if let Some(adapter) = crate::app::model_preview::next::host::state::graphics_adapter(ui.ctx()) {
        ui.add(egui::Label::new(RichText::new(format!("Graphics: {adapter}")).color(subtle_dark())).wrap().selectable(true));
    }
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("blam-tags created by").color(text_dark()));
        ui.label(
            RichText::new("Camden Smallwood")
                .color(foundation_blue())
                .strong(),
        );
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Baboon created by").color(text_dark()));
        ui.label(
            RichText::new("Zoephie Sinyard")
                .color(foundation_blue())
                .strong(),
        );
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Additional development & UI/UX by").color(text_dark()));
        ui.label(RichText::new("Paddy Tee").color(foundation_blue()).strong());
    });
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(RichText::new("Source").color(text_dark()).strong());
    ui.hyperlink_to(BABOON_GITHUB_URL, BABOON_GITHUB_URL);
}

/// A page's side navigation. Its fill runs out over the window's padding to
/// the window's left and bottom edges, so the panel fills its side of the
/// window, the bottom-left corner rounded as the window's is.
pub(super) fn help_sidebar<R>(ui: &mut Ui, size: Vec2, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = ui.spacing().window_margin;
    let corner = ui.visuals().window_corner_radius.sw;
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        let mut fill = egui::Rect::from_min_size(ui.max_rect().min, size);
        fill.min.x -= f32::from(margin.left);
        fill.max.y += f32::from(margin.bottom);
        ui.painter().rect_filled(fill, egui::CornerRadius { sw: corner, ..Default::default() }, left_panel());
        Frame::NONE
            .inner_margin(egui::Margin { left: 0, right: 8, top: 8, bottom: 6 })
            .show(ui, |ui| {
                ui.set_width((size.x - 8.0).max(0.0));
                ui.set_min_height((size.y - 14.0).max(0.0));
                contents(ui)
            }).inner
    }).inner
}

pub(super) fn help_sidebar_button(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    ui.add(egui::Button::selectable(selected, label).right_text("").wrap()
        .min_size(Vec2::new(ui.available_width(), BUTTON_HEIGHT)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_opened_from_the_menu_after_an_about_button_no_longer_floats_above_dialogs() {
        let mut app = Baboon::for_test();
        app.apply_help_command(HelpCommand::ShowDocSection(STRING_EDITOR_HELP_SECTION));
        assert!(app.dialogs.get::<HelpWindow>().unwrap().above_dialogs);
        app.apply_help_command(HelpCommand::Open(HelpPanelTab::Doc));
        assert!(!app.dialogs.get::<HelpWindow>().unwrap().above_dialogs);
        app.apply_help_command(HelpCommand::ShowDocSection(STRING_EDITOR_HELP_SECTION));
        app.apply_help_command(HelpCommand::ShowTagCompat {
            source_game: GameId::HaloReach,
            target_game: GameId::CampaignEvolved,
            group: "sound_looping".to_owned(),
        });
        assert!(!app.dialogs.get::<HelpWindow>().unwrap().above_dialogs);
    }

    #[test]
    fn a_field_cell_shows_the_type_only_when_the_two_sides_disagree() {
        let text = |name, type_name, other| field_cell(name, type_name, other).text().to_owned();
        assert_eq!(text(Some("scale"), Some("real"), Some("real")), "scale");
        assert_eq!(text(Some("scale"), Some("real"), Some("short")), "scale\nreal");
        assert_eq!(text(Some("scale"), Some("real"), None), "scale\nreal");
        assert_eq!(text(None, None, Some("real")), "—");
    }

    #[test]
    fn a_capped_type_detail_says_how_many_usages_it_leaves_out() {
        assert_eq!(type_usage_cap_notice(3, 3), None);
        assert_eq!(
            type_usage_cap_notice(500, 2285).as_deref(),
            Some("Showing the first 500 of 2285 usages.")
        );
    }

    #[test]
    fn compat_messages_carry_no_source_indentation_and_break_lines_with_a_newline() {
        for message in [NO_COMPAT_PAIRS_MESSAGE, LOSSES_ONLY_TOOLTIP] {
            assert!(!message.contains("  "), "{message:?}");
            assert!(!message.contains('\n'), "{message:?}");
        }
        let row = CompatGroupRow {
            group: "sound".to_owned(),
            verdict: CompatVerdict::SourceOnly,
            size_diff_structs: 1,
            source_only_fields: 2,
            target_only_fields: 3,
            blocked_reason: None,
        };
        let tooltip = compat_group_tooltip(&row);
        let (explanation, counts) = tooltip.split_once('\n').expect("two lines");
        assert_eq!(explanation, CompatVerdict::SourceOnly.explain());
        assert_eq!(
            counts,
            "1 struct(s) change size · 2 field(s) dropped · 3 left at default"
        );
    }

    #[test]
    fn reopening_help_retries_failed_documentation_after_files_are_repaired() {
        let mut app = Baboon::for_test();
        app.apply_help_command(HelpCommand::Open(HelpPanelTab::Doc));
        let failed = Rc::new(HelpDocsState::Failed("previously missing Markdown file".to_owned()));
        app.help.docs = failed.clone();
        app.dialogs.get_mut::<HelpWindow>().unwrap().docs = failed;
        app.apply_help_command(HelpCommand::ShowDocSection(STRING_EDITOR_HELP_SECTION));
        assert!(matches!(app.help.docs.as_ref(), HelpDocsState::Loaded(_)));
        assert!(matches!(app.dialogs.get::<HelpWindow>().unwrap().docs.as_ref(), HelpDocsState::Loaded(_)));
        assert_eq!(app.dialogs.get::<HelpWindow>().unwrap().doc_section.as_deref(), Some(STRING_EDITOR_HELP_SECTION));
    }

    #[test]
    fn string_editor_help_opens_its_sidebar_section_and_navigates_to_other_docs() {
        let mut app = Baboon::for_test();
        app.apply_help_command(HelpCommand::ShowDocSection(STRING_EDITOR_HELP_SECTION));
        let help = app.dialogs.get::<HelpWindow>().unwrap();
        assert!(help.tab == HelpPanelTab::Doc);
        assert_eq!(help.doc_section.as_deref(), Some(STRING_EDITOR_HELP_SECTION));
        let mut driver = crate::app::loose_fixture::PromptDriver::new();
        driver.frame(&mut app, Vec::new());
        let page = driver.frame(&mut app, Vec::new());
        assert!(page.iter().any(|(text, _)| text == "Strings Editor"));
        assert!(page.iter().any(|(text, _)| text == "Sections"));
        driver.click(&mut app, "Function editor");
        let function = driver.frame(&mut app, Vec::new());
        assert_eq!(app.dialogs.get::<HelpWindow>().unwrap().doc_section.as_deref(), Some("Function editor"));
        assert!(function.iter().filter(|(text, _)| text == "Function editor").count() >= 2, "sidebar and selected content heading");
        app.apply_help_command(HelpCommand::ShowDocSection(STRING_EDITOR_HELP_SECTION));
        app.apply_help_command(HelpCommand::Open(HelpPanelTab::Doc));
        assert_eq!(app.dialogs.get::<HelpWindow>().unwrap().doc_section.as_deref(), Some(STRING_EDITOR_HELP_SECTION), "ordinary Help retains the last selected documentation section");
    }

    #[test]
    fn tutorial_tab_renders_at_minimum_size_in_both_themes() {
        let ctx = egui::Context::default();
        let tutorials = TutorialsState::load();

        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            ctx.set_visuals(visuals);
            for category in TUTORIAL_CATEGORIES {
                let mut selected_game = GameId::CampaignEvolved;
                let mut selected_category = category;
                let output = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(520.0, 360.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            draw_tutorials_tab(
                                ui,
                                &tutorials,
                                &mut selected_game,
                                &mut selected_category,
                            );
                        });
                    },
                );
                assert!(!output.shapes.is_empty());
            }
        }
    }

    #[test]
    fn tutorial_url_requests_a_new_browser_tab() {
        let ctx = egui::Context::default();
        let url = "https://www.youtube.com/watch?v=2xL2AiuaFwE";
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |_| {
            open_tutorial_url(&ctx, url);
        });
        let request = output
            .platform_output
            .commands
            .iter()
            .find_map(|c| match c {
                egui::OutputCommand::OpenUrl(open) => Some(open.clone()),
                _ => None,
            })
            .expect("tutorial action should request an external URL");
        assert_eq!(request.url, url);
        assert!(request.new_tab);
    }
}
