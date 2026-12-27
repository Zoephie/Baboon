//! Finding a kit's folders and tools, refusing edits to a read-only kit, and
//! launching Sapien, Guerilla, tag_test, Blender and tool imports.

use super::*;

struct BitmapReimportConfirm {
    kit: KitId,
    key: String,
    data_folder: PathBuf,
}

fn draw_bitmap_reimport_confirmation(ctx: &egui::Context, folder: &Path) -> Option<bool> {
    let mut choice = None;
    let response = egui::Modal::new(egui::Id::unique("halo2_bitmap_reimport_confirm"))
        .frame(egui::Frame::window(&ctx.global_style()))
        .show(ctx, |ui| {
            WindowHeader::new("Reimport Bitmap Folder?").icon(ButtonIcon::Import).width(460.0).gap(12.0).draw(ui);
            ui.label("Halo 2's Tool reimports every bitmap in the entire data folder below, including other bitmaps alongside the selected one.");
            ui.add_space(8.0);
            ui.label(RichText::new(folder.display().to_string()).monospace());
            ui.add_space(12.0);
            popup_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked() {
                        choice = Some(false);
                    }
                    if icon_text_button(ui, ButtonIcon::Import, "Reimport Folder", true).clicked() {
                        choice = Some(true);
                    }
                });
            });
        });
    choice.or_else(|| response.should_close().then_some(false))
}

impl Dialog for BitmapReimportConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        if cx.model.kit_index(self.kit).is_none() {
            return false;
        }
        match draw_bitmap_reimport_confirmation(cx.egui, &self.data_folder) {
            Some(true) => {
                cx.send(crate::app::editor::EditorCommand::ConfirmBitmapReimport);
                true // The command takes the approval back out of the host.
            }
            Some(false) => false,
            None => true,
        }
    }
}

fn shortcut_startup_file(executable: &Path) -> Option<&'static str> {
    let name = executable.file_name()?.to_str()?;
    if name.eq_ignore_ascii_case("sapien.exe") {
        Some("editor_init.txt")
    } else if name.eq_ignore_ascii_case("tag_test.exe") || GameId::ALL.into_iter()
        .filter_map(GameFacts::tag_test_executable)
        .any(|executable| name.eq_ignore_ascii_case(executable)) {
        Some("init.txt")
    } else { None }
}

fn prepare_shortcut_startup(executable: &Path) -> Result<(), String> {
    if let Some(file) = shortcut_startup_file(executable) {
        let root = executable.parent().unwrap_or_else(|| Path::new("."));
        clear_scenario_startup_commands(&root.join(file))?;
    }
    Ok(())
}

/// What a refused edit or tool run in a read-only editing kit says.
pub(in crate::app) const READ_ONLY_KIT_MESSAGE: &str =
    "This editing kit is read-only. Change its Editing Kit settings to enable editing.";

impl Baboon {

    pub(in crate::app) fn refuse_read_only_edit(&mut self, kit_index: usize) -> bool {
        if self.model.editing_kit_is_read_only(kit_index) {
            self.model.warning(READ_ONLY_KIT_MESSAGE);
            true
        } else {
            false
        }
    }

    /// Whether the folders of this kit can't be renamed or moved, saying why:
    /// it is read-only, or they are the 1999 Halo CE tools' tag groups.
    pub(in crate::app) fn refuse_folder_change(&mut self, kit_index: usize) -> bool {
        if self.refuse_read_only_edit(kit_index) {
            return true;
        }
        let refused = self.model.keeps_group_folders(kit_index);
        if refused {
            self.model.warning(crate::core::group_folders::GROUP_FOLDER_MESSAGE);
        }
        refused
    }

    /// Whether Fix Dependencies has nowhere to look in this kit, saying so:
    /// it finds a tag that moved to another folder by its name, and a 1999
    /// reference holds the name alone, of a tag that has one folder to be in.
    pub(in crate::app) fn refuse_fixing_name_references(&mut self, kit_index: usize) -> bool {
        let refused = self.model.keeps_group_folders(kit_index);
        if refused {
            self.model.warning(
                "A 1999 Halo CE reference holds only a tag's name, so a missing tag has no other folder to be found in. Create or port the tag, or change the reference.",
            );
        }
        refused
    }

    pub(in crate::app) fn launch_sapien(&mut self) {
        self.launch_kit_tool("Sapien", "sapien.exe");
    }

    pub(in crate::app) fn launch_tag_test(&mut self) {
        self.launch_kit_tool("tag_test", self.model.tag_test_executable());
    }

    /// Re-added tools get the same startup cleanup as the built-in entries.
    pub(in crate::app) fn launch_shortcut_app(&mut self, label: &str, path: &Path) {
        if let Err(error) = crate::core::app_shortcut::validate_app_path(path) {
            self.model.error(error);
            return;
        }
        if let Err(error) = prepare_shortcut_startup(path) {
            self.model.error(error);
            return;
        }
        let root = std::path::absolute(path)
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let options = if shortcut_startup_file(path).is_some()
            && root.as_ref().zip(self.model.editing_kit_root().as_ref())
                .is_some_and(|(selected, active)| same_recent_path(selected, active)) {
            self.model.active_kit_tool_folder_options()
        } else { Vec::new() };
        let mut command = match crate::core::app_shortcut::launch_command(path) {
            Ok(command) => command,
            Err(error) => { self.model.error(error); return; }
        };
        for (option, folder) in &options { command.arg(option).arg(folder); }
        if let Some(root) = root { command.current_dir(root); }
        match crate::app::shell::worker::spawn_detached(&mut command) {
            Ok(_) => self.model.info(format!("Launched {label}")),
            Err(error) => {
                self.model.error(format!("Could not launch {label}: {error}"));
                #[cfg(unix)]
                if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe")) {
                    self.model.status.push_str(". Windows applications require Wine.");
                }
            }
        }
    }

    pub(in crate::app) fn launch_kit_tool(&mut self, label: &str, executable_name: &str) {
        let Some(path) = self.model.kit_tool_path(executable_name) else {
            self.model.warning(format!("{label} requires a loaded editing-kit folder"));
            return;
        };
        if !path.is_file() {
            self.model.warning(format!("{label} executable not found: {}", path.display()));
            return;
        }
        self.launch_shortcut_app(label, &path);
    }

    /// Run a geometry Import request (`tool render/collision/physics/...`)
    /// streamed to the terminal panel.
    pub(in crate::app) fn process_pending_tool_import(&mut self, ctx: &egui::Context) {
        // Runs every frame, so the read-only refusal is raised only when an
        // import was really asked for; otherwise it would replace every other
        // status message while a read-only kit has focus.
        let Some(req) = self.kit_tools.pending_tool_import.take() else {
            return;
        };
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        if self.model.editing_kit_root().is_none() {
            self.model.warning("Import requires a loaded editing-kit folder");
            return;
        }
        let command = format!("tool {} \"{}\"", req.verb, req.source_dir);
        self.spawn_terminal_command(&command, &ctx.clone());
    }

    /// Queue the same editing-kit geometry import that a compatible tag
    /// reference offers, deriving the tool source folder from the clicked tag.
    pub(in crate::app) fn begin_reimport_geometry(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("The tag is no longer in the browser");
            return;
        };
        if !matches!(entry.location, TagEntryLocation::LooseFile(_)) {
            self.model.warning("Reimport requires a loose editing-kit tag");
            return;
        }
        let Some(verb) = geometry_import_verb(self.model.names(), entry.group_tag) else {
            self.model.warning("This tag type does not support reimport");
            return;
        };
        self.kit_tools.pending_tool_import = Some(ToolImportRequest {
            verb,
            source_dir: model_source_dir(&entry_rel_path(&entry)),
        });
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_reimport_bitmap(&mut self, key: String, ctx: &egui::Context) {
        self.reimport_bitmap_with_confirmation(key, ctx, None);
    }

    pub(in crate::app) fn confirm_reimport_bitmap(&mut self, ctx: &egui::Context) {
        let Some(approval) = self.dialogs.close::<BitmapReimportConfirm>() else { return; };
        let Some(index) = self.model.kit_index(approval.kit) else { return; };
        self.focus_kit(index);
        self.reimport_bitmap_with_confirmation(approval.key, &ctx.clone(), Some(&approval.data_folder));
    }

    fn reimport_bitmap_with_confirmation(&mut self, key: String, ctx: &egui::Context, approved_folder: Option<&Path>) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        if self.terminal().running {
            self.model.warning("A command is already running");
            return;
        }
        let Some(source) = self.model.source().map(|source| source.source.clone()) else {
            self.model.warning("Reimport requires a loaded editing-kit folder");
            return;
        };
        let Some(entry) = self.model.entry_for_key(&key).cloned() else {
            self.model.warning("Bitmap tag is no longer in the source");
            return;
        };
        let Some(tags_root) = source.loose_root() else {
            self.model.warning("Bitmap reimport requires a loose tags folder");
            return;
        };
        let Some(layout) = self.model.kit_layout_for(self.model.active) else {
            self.model.error("Could not resolve editing-kit root");
            return;
        };
        let work_dir = layout.root.clone();
        let Some(data_path) = bitmap_reimport_data_path(&entry, Some(tags_root)) else {
            self.model.error("Could not resolve bitmap data path");
            return;
        };
        let Some(game) = self.model.source().and_then(|source| source.game) else {
            self.model.warning("Bitmap reimport needs the kit's game");
            return;
        };
        let plan = match bitmap_reimport_plan(game, &layout.data, &data_path) {
            Ok(plan) => plan,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        if game == GameId::Halo2 {
            let folder = tag_path::parent(&data_path).unwrap_or("");
            let data_folder = layout.data.join(tag_path::to_relative(folder));
            if approved_folder != Some(data_folder.as_path()) {
                self.dialogs.open(BitmapReimportConfirm {
                    kit: self.model.active_kit_id(), key, data_folder,
                });
                return;
            }
        }
        let command = with_tool_folder_options(&plan.command, &self.model.active_kit_tool_folder_options());
        self.model.info(format!("Reimporting bitmap {}", entry.display_path));
        let run = self.begin_terminal_run(&command);
        let run_id = run.run_id;

        let tx = self.tx.clone();
        let kit = self.model.active_kit_id();
        let panic_key = key.clone();
        let worker_ctx = ctx.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                // A source image missing from the data folder is written from
                // the tag's own color plate first (Halo CE, Halo 2).
                let recovered = match &plan.recover_to {
                    Some(path) => crate::app::export::write_bitmap_source(&source, &entry, path)
                        .map(|_| {
                            let _ = tx.send(WorkerMessage::TerminalRunLine { run_id, line: format!("Recovered the source image from the tag to {}", path.display()) });
                            worker_ctx.request_repaint();
                        })
                        .map_err(|error| format!("Could not recover the source image from the tag: {error}")),
                    None => Ok(()),
                };
                let result = recovered
                    .and_then(|_| run_terminal_command_for_reimport(&command, &work_dir, &tx, &worker_ctx, run))
                    .and_then(|_| read_entry(&source, &entry).map_err(|error| error.to_string()));
                WorkerMessage::BitmapReimportFinished { run_id, kit, key, result: result.map(Box::new) }
            },
            move |error| WorkerMessage::BitmapReimportFinished {
                run_id,
                kit,
                key: panic_key,
                result: Err(format!("The reimport crashed: {error}")),
            },
        );
    }
}

impl Model {
    pub(in crate::app) fn editing_kit_root(&self) -> Option<PathBuf> {
        self.editing_kit_root_for(self.active)
    }

    pub(in crate::app) fn editing_kit_root_for(&self, kit_index: usize) -> Option<PathBuf> {
        Some(self.kit_layout_for(kit_index)?.root)
    }

    /// The loaded kit's root, tags and data folders. See [`KitLayout`].
    pub(in crate::app) fn kit_layout_for(&self, kit_index: usize) -> Option<KitLayout> {
        self.kits.get(kit_index)?.source.as_ref()?.kit_layout()
    }

    pub(in crate::app) fn kit_tool_path(&self, executable_name: &str) -> Option<PathBuf> {
        Some(self.editing_kit_root()?.join(executable_name))
    }

    /// The tag_test executable name for the loaded game. Each editing kit ships
    /// its own renamed build (e.g. H3EK is `halo3_tag_test.exe`); fall back to
    /// the generic name when the game is unknown.
    pub(in crate::app) fn tag_test_executable(&self) -> &'static str {
        self.tag_test_executable_for(self.active)
    }

    /// [`Self::tag_test_executable`] for the kit at `kit_index`.
    pub(in crate::app) fn tag_test_executable_for(&self, kit_index: usize) -> &'static str {
        tag_test_executable_for_game(
            self.kits.get(kit_index).and_then(|kit| kit.source.as_ref()).and_then(|s| s.game),
        )
    }

    pub(in crate::app) fn active_game_is_campaign_evolved(&self) -> bool {
        self.source_game().is_some_and(GameId::is_campaign_evolved)
    }

    /// Whether the kit's tags are in group folders, as the 1999 tools keep them.
    pub(in crate::app) fn keeps_group_folders(&self, kit_index: usize) -> bool {
        crate::core::group_folders::keeps_group_folders(
            self.kits.get(kit_index).and_then(|kit| kit.source.as_ref()).and_then(|source| source.game),
        )
    }

    pub(in crate::app) fn editing_kit_is_read_only(&self, kit_index: usize) -> bool {
        let Some(kit) = self.kits.get(kit_index) else {
            return false;
        };
        // The tags folder rather than the kit root: every folder above the
        // root is above the tags folder too, so this matches at least what the
        // root did and never makes a read-only kit writable.
        let root = self
            .kit_layout_for(kit_index)
            .map(|layout| layout.tags)
            .or_else(|| match &kit.source.as_ref()?.source {
                TagSource::SingleFile { path } => Some(path.clone()),
                _ => None,
            });
        self.prefs
            .custom_editing_kit_profiles
            .iter()
            .any(|profile| profile.is_read_only_for(kit.profile.as_ref(), root.as_deref()))
    }
}

#[cfg(test)]
mod bitmap_reimport_tests {
    use super::*;

    #[test]
    fn halo2_bitmap_reimport_waits_before_source_recovery_or_tool_start() {
        let fixture = crate::app::loose_fixture::LooseKit::new("h2-reimport-confirm", "halo2_mcc");
        fixture.write_mcc("ui/example", "bitmap", |_| {});
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let ctx = egui::Context::default();
        let key = fixture.key("ui/example.bitmap");
        let data = app.model.kit_layout_for(app.model.active).unwrap().data;
        app.begin_reimport_bitmap(key.clone(), &ctx.clone());
        let prompt = app.dialogs.get::<BitmapReimportConfirm>().expect("Halo 2 needs approval");
        assert_eq!(prompt.key, key);
        assert_eq!(prompt.data_folder, data.join("ui"));
        assert!(!app.terminal_mut().running);
        assert!(app.terminal_mut().lines.is_empty());
        assert!(!data.join("ui/example.tif").exists(), "Source recovery must wait for approval");

        // Cancel removes the approval; even a later confirm command cannot run it.
        app.dialogs.close::<BitmapReimportConfirm>();
        app.confirm_reimport_bitmap(&ctx);
        assert!(!app.terminal_mut().running);
        assert!(!data.join("ui/example.tif").exists());

        // Approval of another folder cannot authorize the current folder.
        app.reimport_bitmap_with_confirmation(key, &ctx.clone(), Some(&data.join("other")));
        assert_eq!(app.dialogs.get::<BitmapReimportConfirm>().unwrap().data_folder, data.join("ui"));
        assert!(!app.terminal_mut().running);

        // Preconditions are checked again when Proceed is applied.
        app.terminal_mut().running = true;
        app.confirm_reimport_bitmap(&ctx);
        assert!(app.dialogs.get::<BitmapReimportConfirm>().is_none());
        assert_eq!(app.model.status, "A command is already running");
        assert!(app.terminal_mut().lines.is_empty());
        assert!(!data.join("ui/example.tif").exists());
    }

    #[test]
    fn halo2_reimport_confirmation_has_explicit_proceed_and_cancel() {
        for (label, expected) in [("Cancel", false), ("Reimport Folder", true)] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut choice = None;
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    choice = draw_bitmap_reimport_confirmation(ui.ctx(), Path::new("H2EK/data/ui"));
                });
            frame(vec![]);
            let output = frame(vec![]);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label =>
                    Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect(label);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]);
            }
            assert_eq!(choice, Some(expected));
        }
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn shortcut_recognizes_all_supported_tool_executables() {
        for game in GameId::ALL {
            if let Some(name) = game.tag_test_executable() {
                assert_eq!(shortcut_startup_file(Path::new(name)), Some("init.txt"));
            }
        }
        assert_eq!(shortcut_startup_file(Path::new("TAG_TEST.EXE")), Some("init.txt"));
        assert_eq!(shortcut_startup_file(Path::new("SAPIEN.EXE")), Some("editor_init.txt"));
        assert_eq!(shortcut_startup_file(Path::new("blender.exe")), None);
        assert_eq!(shortcut_startup_file(Path::new("not_tag_test.exe")), None);
    }

    #[test]
    fn readded_shortcut_clears_its_own_init_and_preserves_other_settings() {
        for (exe, init, other) in [("halo3_tag_test.exe", "init.txt", "editor_init.txt"),
            ("sapien.exe", "editor_init.txt", "init.txt")] {
            let root = crate::core::test_kits::unique_temp_path("shortcut-init");
            fs::create_dir_all(&root).unwrap();
            let executable = root.join(exe);
            fs::write(&executable, []).unwrap();
            let original = b"; game_start commented\r\ndebug_objects 1\r\ngame_start levels\\old ; note\r\nmap_name old\r\n";
            fs::write(root.join(init), original).unwrap();
            fs::write(root.join(other), original).unwrap();
            // The cleanup a launch runs first, called on its own: launching
            // these empty executables for real started Wine on Unix and
            // deleted the folder from under it.
            prepare_shortcut_startup(&executable).unwrap();
            assert_eq!(fs::read(root.join(init)).unwrap(), b"; game_start commented\r\ndebug_objects 1\r\n; note\r\n");
            assert_eq!(fs::read(root.join(other)).unwrap(), original);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn shortcut_cleanup_leaves_unrelated_apps_and_missing_init_files_alone() {
        let root = crate::core::test_kits::unique_temp_path("shortcut-init");
        fs::create_dir_all(&root).unwrap();
        prepare_shortcut_startup(&root.join("sapien.exe")).unwrap();
        assert!(!root.join("editor_init.txt").exists());
        let original = b"game_start levels\\keep\n";
        fs::write(root.join("init.txt"), original).unwrap();
        prepare_shortcut_startup(&root.join("blender.exe")).unwrap();
        assert_eq!(fs::read(root.join("init.txt")).unwrap(), original);
        fs::write(root.join("init.txt"), [0xff]).unwrap();
        assert!(prepare_shortcut_startup(&root.join("tag_test.exe")).is_err());
        assert_eq!(fs::read(root.join("init.txt")).unwrap(), [0xff]);
        fs::remove_dir_all(root).unwrap();
    }
}
