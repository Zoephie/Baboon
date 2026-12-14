//! Mandatory first-run setup shown before the normal application shell.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum FirstRunPage {
    Storage,
    Interface,
    EditingKits,
}

pub(in crate::app) struct FirstRunWizardState {
    pub(in crate::app) page: FirstRunPage,
    pub(in crate::app) selected_storage: Option<crate::core::storage::StorageMode>,
    pub(in crate::app) committed_storage: Option<crate::core::storage::StorageMode>,
    pub(in crate::app) editing_kit_detection_ran: bool,
    pub(in crate::app) validation_error: Option<String>,
    /// The UI scale while its slider is dragged, applied on release.
    pub(in crate::app) pending_ui_scale: f32,
}

impl FirstRunWizardState {
    /// Setup from the start, or from the interface page when a storage mode
    /// was already chosen; its inputs start from `prefs`.
    pub(in crate::app) fn new(
        existing_mode: Option<crate::core::storage::StorageMode>,
        prefs: &GuiPrefs,
    ) -> Self {
        Self {
            page: if existing_mode.is_some() {
                FirstRunPage::Interface
            } else {
                FirstRunPage::Storage
            },
            selected_storage: existing_mode,
            committed_storage: existing_mode,
            editing_kit_detection_ran: false,
            validation_error: None,
            pending_ui_scale: prefs.ui_scale,
        }
    }
}

/// Whether the scale the slider is showing should be applied to the window yet.
///
/// The value this slider edits is the zoom factor of the window the slider is
/// drawn in, so applying it every frame of a drag rescaled the slider under the
/// pointer: the handle slid away from the cursor and the value could not be aimed
/// at all. Deferring to the end of the interaction fixes that.
///
/// Phrased as "the two disagree and nothing is holding the widget" rather than as
/// an event, because the events do not cover it. `drag_stopped()` never fires for
/// a click that moves the handle without crossing the drag threshold, and
/// `changed()` is true only on the frame the value moves — which for a click is
/// the frame the button is still down. Either one alone leaves a value showing in
/// the slider that never reaches the window. A difference, by contrast, cannot be
/// missed: whatever frame the pointer comes up on, it is applied then.
pub(in crate::app) fn commit_ui_scale_now(response: &egui::Response, pending: f32, live: f32) -> bool {
    pending != live && !response.is_pointer_button_down_on()
}

/// What the wizard draws on: a draft of the preferences, the state it owns
/// and what its buttons asked for, held until the draft has been sent.
struct FirstRunDraw<'a> {
    prefs: crate::app::shell::settings::PrefsDraft,
    wizard: &'a mut FirstRunWizardState,
    app: &'a AppReads<'a>,
    effects: Vec<FirstRunCommand>,
}

/// What the first-run wizard's buttons ask for. Each page's Next (and
/// Finish) saves the preferences so far, moving on only when that worked and
/// otherwise keeping the page up with the reason.
pub(in crate::app) enum FirstRunCommand {
    /// Keep Baboon's state in `mode`'s location, and go on to the interface
    /// page.
    CommitStorage(crate::core::storage::StorageMode),
    /// Go on to the editing kits page, detecting kits the first time.
    LeaveInterface,
    /// Save the setup and close the wizard.
    Finish,
    SetEditingKitPath(EditingKitShortcut, String),
    ChooseEditingKitPath(EditingKitShortcut),
    /// The update channel changed: forget the last check's verdict.
    ForgetUpdateCheck,
}

impl Baboon {
    pub(in crate::app) fn apply_first_run_command(&mut self, command: FirstRunCommand) {
        match command {
            FirstRunCommand::CommitStorage(mode) => {
                crate::core::storage::activate(mode);
                self.adopt_committed_storage();
                match self.save_first_run_checkpoint(false) {
                    Ok(()) => {
                        if let Some(state) = self.dialogs.get_mut::<FirstRunWizardState>() {
                            state.committed_storage = Some(mode);
                            state.page = FirstRunPage::Interface;
                            state.validation_error = None;
                        }
                    }
                    Err(error) => self.first_run_failed(error),
                }
            }
            FirstRunCommand::LeaveInterface => match self.save_first_run_checkpoint(false) {
                Ok(()) => {
                    let should_detect = self
                        .dialogs
                        .get::<FirstRunWizardState>()
                        .is_some_and(|state| !state.editing_kit_detection_ran);
                    if should_detect {
                        self.auto_detect_editing_kit_paths();
                    }
                    if let Some(state) = self.dialogs.get_mut::<FirstRunWizardState>() {
                        state.editing_kit_detection_ran = true;
                        state.validation_error = None;
                        state.page = FirstRunPage::EditingKits;
                    }
                }
                Err(error) => self.first_run_failed(error),
            },
            // The kit paths typed on the last page become profiles here, in
            // the same save that finishes setup: a path that does not
            // validate, or a save that fails, keeps the page up with the
            // reason and the profiles as they were.
            FirstRunCommand::Finish => {
                let previous = match self.commit_typed_editing_kit_paths() {
                    Ok(previous) => previous,
                    Err(error) => return self.first_run_failed(error),
                };
                match self.save_first_run_checkpoint(true) {
                    Ok(()) => {
                        self.refresh_editing_kit_validation();
                        self.shell.first_run_pending = false;
                        self.dialogs.close::<FirstRunWizardState>();
                        self.model.info("Setup complete");
                    }
                    Err(error) => {
                        self.model.prefs.custom_editing_kit_profiles = previous;
                        self.first_run_failed(error);
                    }
                }
            }
            FirstRunCommand::SetEditingKitPath(shortcut, input) => {
                self.set_editing_kit_path_input(shortcut, input)
            }
            FirstRunCommand::ChooseEditingKitPath(shortcut) => self.choose_editing_kit_path(shortcut),
            FirstRunCommand::ForgetUpdateCheck => self.forget_update_check(),
        }
    }

    /// Point what startup bound to a storage location at the one just
    /// chosen. The keyword catalog keeps the path it was loaded from, which at
    /// startup was the Installed default, so choosing Portable left
    /// `keywords.json` behind in the Installed folder. The legacy deleted-tags
    /// migration waits for the choice for the same reason.
    fn adopt_committed_storage(&mut self) {
        use crate::core::keyword_catalog::KeywordCatalog;
        // Tests keep the catalog in memory: they run side by side.
        if !cfg!(test) && !self.model.keyword_catalog.is_dirty() {
            std::sync::Arc::make_mut(&mut self.model.keyword_catalog)
                .load_at(Some(KeywordCatalog::default_path()));
        }
        if let Err(error) =
            crate::core::recovery::migrate_legacy(&crate::core::storage::data_path("deleted-tags"))
        {
            self.model.error(format!("Deleted-tags migration: {error}"));
        }
        // The theme library read its folder at startup, before this choice;
        // left there, a theme saved or dropped into the chosen folder was
        // never found this session.
        crate::app::ui_kit::themes::state::use_folder(crate::app::ui_kit::themes::state::themes_folder());
    }

    fn first_run_failed(&mut self, error: String) {
        if let Some(state) = self.dialogs.get_mut::<FirstRunWizardState>() {
            state.validation_error = Some(error);
        }
    }

    fn save_first_run_checkpoint(&mut self, complete: bool) -> Result<(), String> {
        self.write_prefs(complete)
    }
}

/// The first-run wizard, while setup is unfinished. Like Settings it
/// edits a draft of the preferences; once drawn, a changed draft is sent
/// first and then what a page's button asked for, which saves the
/// preferences as just set.
impl Dialog for FirstRunWizardState {
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool {
        let page = self.page;
        let ctx = cx.egui;
        let mut s = FirstRunDraw {
            prefs: crate::app::shell::settings::PrefsDraft::of(&cx.model.prefs),
            wizard: self,
            app,
            effects: Vec::new(),
        };

        WindowHeader::new("Welcome to Baboon").icon(ButtonIcon::Home).show(ctx, |window| window
            .id(egui::Id::unique("first_run_wizard"))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 720.0)),
            |ui| {
                match page {
                    FirstRunPage::Storage => draw_first_run_storage(ui, &mut s),
                    FirstRunPage::Interface => draw_first_run_interface(ui, &mut s),
                    FirstRunPage::EditingKits => draw_first_run_editing_kits(ui, &mut s),
                }
            });
        let FirstRunDraw { prefs, effects, .. } = s;
        if prefs != crate::app::shell::settings::PrefsDraft::of(&cx.model.prefs) {
            cx.edit_prefs(move |live| prefs.apply(live));
        }
        for effect in effects {
            cx.send(effect);
        }
        // Finish closes it, once the setup is saved.
        true
    }
}

fn draw_first_run_storage(ui: &mut Ui, s: &mut FirstRunDraw) {
    ui.heading("Welcome to Baboon");
    ui.label(
        "Welcome to Baboon, the all-in-one tag editor created by Zoephie Sinyard and Camden Smallwood.",
    );
    ui.add_space(12.0);
    ui.label("Choose where Baboon should keep its automatic settings and cache files.");
    ui.add_space(8.0);

    let locked = s.wizard.committed_storage.is_some();
    let state = &mut *s.wizard;
    ui.add_enabled_ui(!locked, |ui| {
        ui.baboon_radio_value(
            &mut state.selected_storage,
            Some(crate::core::storage::StorageMode::Installed),
            "Installed mode (recommended)",
        );
        ui.indent("installed_description", |ui| {
            ui.label(installed_mode_description());
        });
        ui.add_space(6.0);
        ui.baboon_radio_value(
            &mut state.selected_storage,
            Some(crate::core::storage::StorageMode::Portable),
            "Portable mode",
        );
        ui.indent("portable_description", |ui| {
            ui.label("Store all automatic Baboon state beside the executable.");
        });
    });
    if locked {
        ui.add_space(6.0);
        ui.label(RichText::new("The storage location was saved for this setup.").italics());
    }
    draw_first_run_error(ui, s.wizard);
    ui.add_space(14.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let selected = s.wizard.selected_storage;
        if ui.add_enabled(selected.is_some(), egui::Button::new("Next")).clicked()
            && let Some(mode) = selected
        {
            s.effects.push(FirstRunCommand::CommitStorage(mode));
        }
    });
}

/// What Installed mode offers, naming the folder it will really use: it is
/// AppData only on Windows, and `~/.config/baboon` on macOS and Linux.
fn installed_mode_description() -> String {
    format!(
        "Store preferences, sessions, indexes, keywords, and logs in {}.",
        crate::core::storage::root_for(crate::core::storage::StorageMode::Installed).display()
    )
}

fn draw_first_run_interface(ui: &mut Ui, s: &mut FirstRunDraw) {
    ui.heading("Updates and interface");
    ui.label("You can change these settings later.");
    ui.add_space(10.0);
    ui.label(RichText::new("Updates").strong());
    if draw_update_channel_picker(ui, &mut s.prefs) {
        s.effects.push(FirstRunCommand::ForgetUpdateCheck);
    }
    ui.add_space(12.0);
    ui.label(RichText::new("Tag editor").strong());
    draw_nested_default_picker(ui, &mut s.prefs.nested_default);
    ui.add_space(12.0);
    ui.label(RichText::new("Appearance").strong());
    crate::app::shell::settings::draw_theme_picker(ui, &mut s.prefs);
    ui.horizontal(|ui| {
        ui.label("UI scale");
        let response = plain_railed_slider(
            ui,
            egui::Slider::new(&mut s.wizard.pending_ui_scale, MIN_UI_SCALE..=MAX_UI_SCALE),
            true,
            editor_bg(),
        );
        if commit_ui_scale_now(&response, s.wizard.pending_ui_scale, s.prefs.ui_scale) {
            s.prefs.ui_scale = s.wizard.pending_ui_scale;
        }
    });
    ui.add_space(12.0);
    ui.label(RichText::new("Tag browser").strong());
    ui.baboon_checkbox(
        &mut s.prefs.double_click_to_open_tags,
        "Double-click to open tags",
    );
    ui.baboon_checkbox(
        &mut s.prefs.folders_before_tags,
        "List subfolders before tags",
    );
    draw_first_run_error(ui, s.wizard);
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            s.wizard.page = FirstRunPage::Storage;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Next").clicked() {
                s.effects.push(FirstRunCommand::LeaveInterface);
            }
        });
    });
}

fn draw_first_run_editing_kits(ui: &mut Ui, s: &mut FirstRunDraw) {
    ui.heading("Editing kits");
    ui.label("Detected paths fill only empty entries. Every editing-kit path is optional; each becomes an editing kit when you finish.");
    ui.add_space(8.0);
    crate::app::ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            for shortcut in EDITING_KIT_SHORTCUTS {
                let mut input = s
                    .app
                    .kit_tools
                    .editing_kit_path_inputs
                    .get(&shortcut.game)
                    .cloned()
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.add_sized([130.0, 20.0], egui::Label::new(shortcut.label()));
                    if ui
                        .add(crate::app::ui_kit::singleline_text_edit(&mut input).desired_width(382.0))
                        .changed()
                    {
                        s.effects.push(FirstRunCommand::SetEditingKitPath(shortcut, input.clone()));
                    }
                    if ui.button("Browse...").clicked() {
                        s.effects.push(FirstRunCommand::ChooseEditingKitPath(shortcut));
                    }
                    if ui.button("Clear").clicked() {
                        s.effects.push(FirstRunCommand::SetEditingKitPath(shortcut, String::new()));
                    }
                });
            }
        });
    draw_first_run_error(ui, s.wizard);
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            s.wizard.page = FirstRunPage::Interface;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Finish").clicked() {
                s.effects.push(FirstRunCommand::Finish);
            }
        });
    });
}

fn draw_first_run_error(ui: &mut Ui, wizard: &FirstRunWizardState) {
    if let Some(error) = wizard.validation_error.as_deref() {
        ui.add_space(8.0);
        ui.colored_label(first_run_error_text(), error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Installed mode names the folder it will really use. It said "AppData"
    /// everywhere, a folder that doesn't exist on macOS or Linux.
    #[test]
    fn the_installed_mode_description_names_the_folder_it_will_use() {
        let root = crate::core::storage::root_for(crate::core::storage::StorageMode::Installed);
        let text = installed_mode_description();
        assert!(text.contains(&root.display().to_string()), "{text}");
    }

    fn halo3() -> EditingKitShortcut {
        EDITING_KIT_SHORTCUTS
            .into_iter()
            .find(|shortcut| shortcut.game == GameId::Halo3)
            .unwrap()
    }

    fn wizard_on_the_kits_page() -> Baboon {
        let mut app = Baboon::for_test();
        app.model.prefs.custom_editing_kit_profiles.clear();
        let mut wizard = FirstRunWizardState::new(
            Some(crate::core::storage::StorageMode::Installed),
            &app.model.prefs,
        );
        wizard.page = FirstRunPage::EditingKits;
        app.dialogs.open(wizard);
        app.shell.first_run_pending = true;
        app
    }

    /// A kit path typed on the last page changes nothing while it is typed;
    /// Finish makes it its game's standard profile, named for the kit, in the
    /// save that finishes setup, and the kit menu lists that profile's row.
    #[test]
    fn finishing_the_wizard_makes_a_typed_kit_path_a_profile() {
        let root = crate::core::test_kits::unique_temp_dir("first-run-typed-kit");
        let kit = root.join("H3EK");
        std::fs::create_dir_all(kit.join("tags")).unwrap();
        let mut app = wizard_on_the_kits_page();

        app.set_editing_kit_path_input(halo3(), kit.display().to_string());
        assert!(app.model.prefs.custom_editing_kit_profiles.is_empty(), "typing alone saves nothing");
        app.apply_first_run_command(FirstRunCommand::Finish);

        assert!(app.dialogs.get::<FirstRunWizardState>().is_none(), "Finish closes the wizard");
        assert!(!app.shell.first_run_pending);
        let profiles = &app.model.prefs.custom_editing_kit_profiles;
        assert_eq!(profiles.len(), 1, "{profiles:?}");
        assert_eq!(profiles[0].game, GameId::Halo3);
        assert_eq!(profiles[0].name, halo3().label());
        assert!(same_recent_path(&profiles[0].root, &crate::app::kits::canonical_or_clean(&kit)));
        assert_eq!(app.saved_prefs.custom_editing_kit_profiles, *profiles, "saved with the setup");
        let id = profiles[0].id.clone();
        assert!(app.kit_tools.editing_kit_validation.custom_status(&id).0.is_some());

        let ctx = egui::Context::default();
        let pass = crate::app::ui_kit::frame_pass(&ctx);
        ctx.data_mut(|data| data.insert_temp(crate::app::shell::menus::editing_kits_menu_drawn(), pass));
        assert_eq!(app.menu_state(&ctx).editing_kit_ids(), [id]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A typed path that is not a kit keeps the page up with the reason, the
    /// profiles as they were and setup unfinished.
    #[test]
    fn an_invalid_typed_kit_path_keeps_the_wizard_open() {
        let root = crate::core::test_kits::unique_temp_dir("first-run-invalid-kit");
        let mut app = wizard_on_the_kits_page();
        app.set_editing_kit_path_input(halo3(), root.join("missing").display().to_string());
        app.apply_first_run_command(FirstRunCommand::Finish);

        let wizard = app.dialogs.get::<FirstRunWizardState>().expect("the wizard stays open");
        let error = wizard.validation_error.as_deref().unwrap_or_default();
        assert!(error.starts_with(halo3().label()), "{error}");
        assert!(app.shell.first_run_pending);
        assert!(app.model.prefs.custom_editing_kit_profiles.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A box the wizard filled from an existing profile (whatever its state
    /// on disk) is not a new kit: Finish leaves the profiles alone.
    #[test]
    fn a_box_showing_an_existing_profile_adds_nothing() {
        let mut app = wizard_on_the_kits_page();
        let gone = std::env::temp_dir().join("baboon-first-run-gone-kit");
        crate::app::kits::detect::configure_standard_kit(&mut app.model.prefs, GameId::Halo3, &gone);
        let before = app.model.prefs.custom_editing_kit_profiles.clone();
        let root = before[0].root.display().to_string();
        app.set_editing_kit_path_input(halo3(), root);
        app.apply_first_run_command(FirstRunCommand::Finish);
        assert!(app.dialogs.get::<FirstRunWizardState>().is_none());
        assert_eq!(app.model.prefs.custom_editing_kit_profiles, before);
    }

    #[test]
    fn fresh_wizard_requires_storage_first() {
        let state = FirstRunWizardState::new(None, &GuiPrefs::default());
        assert_eq!(state.page, FirstRunPage::Storage);
        assert_eq!(state.selected_storage, None);
        assert!(!state.editing_kit_detection_ran);
    }

    #[test]
    fn interrupted_wizard_resumes_after_storage_selection() {
        let state = FirstRunWizardState::new(
            Some(crate::core::storage::StorageMode::Portable),
            &GuiPrefs::default(),
        );
        assert_eq!(state.page, FirstRunPage::Interface);
        assert_eq!(
            state.committed_storage,
            Some(crate::core::storage::StorageMode::Portable)
        );
    }
}
