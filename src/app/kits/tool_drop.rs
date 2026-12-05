//! Ending a browser drag on Sapien's or Guerilla's window: the gate on what may go, the feedback while hovering, and the hand-over itself.
//! It owns application actions and workflow coordination; the Win32 delivery belongs to [`super::tool_drop_delivery`] and the palette table to [`super::scenario_palettes`].

use super::*;

/// egui temp-data key under which a frame leaves the cursor it wants shown
/// while a drag hovers a kit tool. Read by the end-of-pass hook
/// `Baboon::configure_context` installs, which has the last word over the
/// widgets; egui's drag-and-drop then shows its grabbing hand only when no
/// cursor was chosen.
pub(in crate::app) const KIT_TOOL_DROP_CURSOR: &str = "kit_tool_drop_cursor";

/// What a drop on a kit tool does, once every objection is out of the way.
struct KitToolDropPlan {
    file: PathBuf,
    /// The scenario palette the tag lands in, when Baboon can tell: only for
    /// Sapien, and only when the tag comes from a kit whose game is known.
    palette: Option<String>,
}

impl Baboon {
    /// Once per frame: follow a browser drag that has left Baboon's window,
    /// and when it ends over a kit tool's window, hand that tool the tag file
    /// the way Explorer would. Sapien then adds the tag to its scenario's
    /// matching palette; Guerilla opens it.
    pub(in crate::app) fn track_kit_tool_drop(&mut self, ctx: &egui::Context) {
        let payload = crate::app::browser::drag_move::dragged_tag(ctx);
        // The tool under the cursor is only worth asking Windows about while
        // something is being dragged. egui keeps the payload through the frame
        // the pointer is released in, which is the frame the drop happens.
        let target = payload
            .as_ref()
            .and_then(|_| kit_tool_under_cursor(&mut self.kit_tools.kit_tool_drag.executables));
        let cursor_id = egui::Id::unique(KIT_TOOL_DROP_CURSOR);
        let (Some(payload), Some(target)) = (payload, target) else {
            ctx.data_mut(|data| data.remove_temp::<egui::CursorIcon>(cursor_id));
            if !egui::DragAndDrop::has_any_payload(ctx) {
                self.kit_tools.kit_tool_drag.executables.clear();
            }
            self.end_kit_tool_hover(ctx);
            return;
        };
        let plan = self.plan_kit_tool_drop(&target, &payload, ctx);
        // egui-winit drops a button event that arrives while it thinks the
        // pointer has left the window, so the button's own state is asked as
        // well: a drag over another program's window with no button held is
        // a release by any name.
        let released = ctx.input(|input| input.pointer.any_released()) || mouse_buttons_are_up();
        if released {
            // From here the drop is this window's, not that of whatever
            // reference cell may sit under the same spot in Baboon's window.
            egui::DragAndDrop::clear_payload(ctx);
            ctx.data_mut(|data| data.remove_temp::<egui::CursorIcon>(cursor_id));
            self.end_kit_tool_hover(ctx);
            let status = match plan {
                Ok(plan) => self.drop_tag_on_kit_tool(&target, &plan),
                Err(objection) => Status::warning(objection),
            };
            self.model.set_status(status);
            return;
        }

        let cursor = match &plan {
            Ok(_) => egui::CursorIcon::Copy,
            Err(_) => egui::CursorIcon::NotAllowed,
        };
        ctx.data_mut(|data| data.insert_temp(cursor_id, cursor));
        let message = match &plan {
            Ok(plan) => hover_message(target.tool, plan),
            Err(objection) => objection.clone(),
        };
        if self.kit_tools.kit_tool_drag.hover.is_none() {
            // The first frame over a tool: keep the status the drag interrupted
            // so it can come back if the drag leaves without dropping.
            let interrupted = std::mem::take(&mut self.model.status);
            self.kit_tools.kit_tool_drag.saved_status = Some((interrupted, self.status_changed_at));
        }
        self.kit_tools.kit_tool_drag.hover = Some(target);
        self.model.info(message);
    }

    /// Undo the hover feedback: the drag left the tool's window, ended
    /// somewhere else, or is about to drop. The hover message always goes,
    /// since releasing over Baboon does something else; the interrupted
    /// status comes back in its place only if it would still be showing had
    /// nothing interrupted it.
    fn end_kit_tool_hover(&mut self, ctx: &egui::Context) {
        let left_a_tool = self.kit_tools.kit_tool_drag.hover.take().is_some();
        let saved = self.kit_tools.kit_tool_drag.saved_status.take();
        if !left_a_tool {
            return;
        }
        self.model.set_status(match saved {
            Some((saved, shown_at)) if ctx.input(|input| input.time) - shown_at < STATUS_LINGER_SECS => saved,
            _ => Status::default(),
        });
    }

    /// Every reason the drop cannot or should not happen, or the plan for it.
    ///
    /// The objections are the ones Sapien would otherwise answer with a modal
    /// error or silence: a tag with no file, a window that takes no drops, a
    /// tag from another kit, and a group the scenario has no palette for.
    /// Guerilla opens anything, so only the first three apply to it.
    fn plan_kit_tool_drop(
        &mut self,
        target: &KitToolDropTarget,
        payload: &DraggedTagRef,
        ctx: &egui::Context,
    ) -> Result<KitToolDropPlan, String> {
        let tool = target.tool.label();
        let Some(file) = payload.file_path.clone() else {
            return Err(format!(
                "Only a tag on disk can be dropped into {tool}; this one lives in a cache or container"
            ));
        };
        let leaf = file_leaf(&file);
        if !target.accepts_files {
            // Sapien's Hierarchy, Properties and Output windows are separate
            // top-level windows that take no drops; the main window does.
            // A tool with no such window anywhere is another matter.
            return Err(if target.tool_accepts_files {
                format!(
                    "This {tool} window does not take dropped files; drop {leaf} on {tool}'s main window instead"
                )
            } else {
                match target.tool {
                    KitTool::Sapien => format!(
                        "This Sapien does not take dropped files (Halo CE's and Halo 2's do not); add {leaf} to the palette from Edit Types in Sapien instead"
                    ),
                    KitTool::Guerilla => format!(
                        "This Guerilla does not take dropped files; open {leaf} from Guerilla's File menu instead"
                    ),
                }
            });
        }
        if !tag_within_kit(&file, &target.kit_root) {
            return Err(format!(
                "{leaf} is not inside {tool}'s editing kit ({}), so {tool} could not use it; open the kit in Baboon by the same path {tool} runs from",
                target.kit_root.join("tags").display()
            ));
        }
        if target.tool != KitTool::Sapien {
            return Ok(KitToolDropPlan {
                file,
                palette: None,
            });
        }
        // Which palette is the scenario definition's call, and the definition
        // is the source kit's game. A kit Baboon has not loaded, or whose
        // definitions it cannot read, gets no gate: Sapien decides.
        let Some(game) = self.model.game_of_loaded_kit_containing(&file) else {
            return Ok(KitToolDropPlan {
                file,
                palette: None,
            });
        };
        let Some(palettes) = self.scenario_palettes_for_game(game, ctx) else {
            return Ok(KitToolDropPlan {
                file,
                palette: None,
            });
        };
        let palette = palettes_for_group(palettes, payload.group_tag)
            .first()
            .map(|palette| palette.name.clone());
        if palette.is_none() {
            return Err(no_palette_message(&file));
        }
        Ok(KitToolDropPlan { file, palette })
    }



    /// The scenario palette table for `game`, once a worker has read it from
    /// the definitions. The first ask starts that read and answers `None`, as
    /// does a definition that could not be read: the UI thread does not wait
    /// on disk, least of all with a drag in hand.
    pub(in crate::app) fn scenario_palettes_for_game(
        &mut self,
        game: GameId,
        ctx: &egui::Context,
    ) -> Option<&[ScenarioPalette]> {
        if let std::collections::hash_map::Entry::Vacant(e) = self.kit_tools.kit_tool_drag.palettes.entry(game) {
            e.insert(PaletteTable::Loading);
            // A read that panicked used to leave the table `Loading` for the
            // session; it is unreadable instead, like any other failed read.
            spawn_worker(
                &self.tx,
                ctx,
                move || WorkerMessage::ScenarioPalettesRead {
                    palettes: scenario_palettes(&locate_definitions_root(), game).ok(),
                    game,
                },
                move |_| WorkerMessage::ScenarioPalettesRead {
                    game,
                    palettes: None,
                },
            );
        }
        match self.kit_tools.kit_tool_drag.palettes.get(&game) {
            Some(PaletteTable::Ready(palettes)) => Some(palettes.as_slice()),
            _ => None,
        }
    }

    fn drop_tag_on_kit_tool(
        &mut self,
        target: &KitToolDropTarget,
        plan: &KitToolDropPlan,
    ) -> Status {
        let leaf = file_leaf(&plan.file);
        match deliver_file_drop(target, &plan.file) {
            Ok(()) => Status::info(match (target.tool, &plan.palette) {
                (KitTool::Sapien, Some(palette)) => {
                    format!("Handed {leaf} to Sapien for its {palette}")
                }
                (KitTool::Sapien, None) => format!("Handed {leaf} to Sapien"),
                (KitTool::Guerilla, _) => format!("Handed {leaf} to Guerilla to open"),
            }),
            Err(error) => Status::error(error),
        }
    }
}

/// Why Sapien refuses a tag none of its scenario palettes takes, naming the
/// tag's type by its extension when it has one.
fn no_palette_message(file: &Path) -> String {
    let kind = match file.extension() {
        Some(extension) => format!(".{} tags", extension.to_string_lossy()),
        None => "this tag".to_owned(),
    };
    format!(
        "Sapien has no scenario palette for {kind}; it takes objects such as weapons, vehicles, bipeds, crates and scenery"
    )
}

fn hover_message(tool: KitTool, plan: &KitToolDropPlan) -> String {
    let leaf = file_leaf(&plan.file);
    match (tool, &plan.palette) {
        (KitTool::Sapien, Some(palette)) => {
            format!("Release to add {leaf} to Sapien's {palette}")
        }
        (KitTool::Sapien, None) => format!("Release to hand {leaf} to Sapien"),
        (KitTool::Guerilla, _) => format!("Release to open {leaf} in Guerilla"),
    }
}

fn file_leaf(file: &Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.display().to_string())
}

impl Model {
    /// The game of the loaded editing kit whose tags folder holds `file`.
    fn game_of_loaded_kit_containing(&self, file: &Path) -> Option<GameId> {
        (0..self.kits.len()).find_map(|kit_index| {
            let kit_root = self.editing_kit_root_for(kit_index)?;
            if !tag_within_kit(file, &kit_root) {
                return None;
            }
            self.kits[kit_index].source.as_ref()?.game
        })
    }
}

/// Cross-frame state of a tag drag that may end on a kit tool's window
/// (Sapien, Guerilla) rather than inside Baboon. See
/// [`crate::app::kits::tool_drop`].
#[derive(Default)]
pub(in crate::app) struct KitToolDragState {
    /// The kit tool window the drag is over right now, if any. The hover
    /// feedback is redone when this changes and undone when it goes away.
    pub(in crate::app) hover: Option<KitToolDropTarget>,
    /// The status line as it was before the hover feedback replaced it, and
    /// when it was shown; put back when the drag leaves the tool's window
    /// without dropping, unless it had already run its course.
    pub(in crate::app) saved_status: Option<(Status, f64)>,
    /// What the drag learned about each process it passed over, by process
    /// id, so a drag hovering a window costs one process query rather than
    /// one per frame. Emptied between drags: a process id can be reused.
    pub(in crate::app) executables: HashMap<u32, crate::app::kits::KitToolProcess>,
    /// Palette tables per game, read from the definitions on a worker.
    pub(in crate::app) palettes: HashMap<GameId, PaletteTable>,
}

/// A game's scenario palette table on its way from the definitions.
pub(in crate::app) enum PaletteTable {
    /// Requested from a worker; a drop meanwhile goes through ungated.
    Loading,
    /// The definition could not be read. Remembered so a hover does not ask
    /// again every frame.
    Unreadable,
    Ready(Vec<ScenarioPalette>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(file: Option<&str>) -> DraggedTagRef {
        DraggedTagRef {
            group_tag: u32::from_be_bytes(*b"weap"),
            input: r"weap:objects\weapons\rifle\rifle".to_owned(),
            rel_path: "objects/weapons/rifle/rifle".to_owned(),
            file_path: file.map(PathBuf::from),
            kit: None,
        }
    }

    const IN_KIT: &str = "/kits/h3ek/tags/objects/weapons/rifle/rifle.weapon";

    fn plan(
        tool: KitTool,
        accepts_files: bool,
        tool_accepts_files: bool,
        file: Option<&str>,
    ) -> Result<KitToolDropPlan, String> {
        let mut app = Baboon::for_test();
        let target = KitToolDropTarget::for_tests(
            tool,
            Path::new("/kits/h3ek"),
            accepts_files,
            tool_accepts_files,
            0,
        );
        app.plan_kit_tool_drop(&target, &payload(file), &egui::Context::default())
    }

    /// The cursor a drag over a kit tool asks for is the one shown, over
    /// egui's grabbing hand for a drag. Without a request the hand shows,
    /// which is what the request has to win against.
    #[test]
    fn a_kit_tool_drop_cursor_outlasts_the_drag_hand() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let cursor_after = |requested: Option<egui::CursorIcon>| {
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::DragAndDrop::set_payload(ui.ctx(), "rifle.weapon");
                if let Some(cursor) = requested {
                    let id = egui::Id::unique(KIT_TOOL_DROP_CURSOR);
                    ui.ctx().data_mut(|data| data.insert_temp(id, cursor));
                }
            });
            output.platform_output.cursor_icon
        };
        assert_eq!(cursor_after(None), egui::CursorIcon::Grabbing);
        assert_eq!(cursor_after(Some(egui::CursorIcon::Copy)), egui::CursorIcon::Copy);
        assert_eq!(
            cursor_after(Some(egui::CursorIcon::NotAllowed)),
            egui::CursorIcon::NotAllowed
        );
    }

    /// A tag file with no extension is named as "this tag", not ".this".
    #[test]
    fn a_tag_with_no_extension_is_refused_without_a_made_up_one() {
        assert_eq!(
            no_palette_message(Path::new("/kits/h3ek/tags/objects/thing")),
            "Sapien has no scenario palette for this tag; it takes objects such as weapons, vehicles, bipeds, crates and scenery"
        );
        assert!(no_palette_message(Path::new("/kits/h3ek/tags/a.sound")).contains("for .sound tags;"));
    }

    /// Leaving a tool's window without dropping takes the hover message off
    /// the status line even when there is nothing recent to put back, since
    /// releasing over Baboon does something else.
    #[test]
    fn leaving_a_kit_tool_clears_the_hover_message_when_nothing_recent_comes_back() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.kit_tools.kit_tool_drag.hover = Some(KitToolDropTarget::for_tests(
            KitTool::Sapien,
            Path::new("/kits/h3ek"),
            true,
            true,
            0,
        ));
        app.kit_tools.kit_tool_drag.saved_status = Some((Status::default(), -100.0));
        app.model.info("Release to add rifle.weapon to Sapien's weapons palette");
        app.end_kit_tool_hover(&ctx);
        assert_eq!(app.model.status, "");

        // A status shown just before the hover comes back.
        app.kit_tools.kit_tool_drag.hover = Some(KitToolDropTarget::for_tests(
            KitTool::Sapien,
            Path::new("/kits/h3ek"),
            true,
            true,
            0,
        ));
        app.kit_tools.kit_tool_drag.saved_status = Some((Status::info("Saved rifle.weapon"), 0.0));
        app.model.info("Release to add rifle.weapon to Sapien's weapons palette");
        app.end_kit_tool_hover(&ctx);
        assert_eq!(app.model.status, "Saved rifle.weapon");
    }

    /// Every objection, in the order a drop meets them, and the plans that
    /// pass. No Windows needed: the target is what the window lookup reports.
    #[test]
    fn a_drop_on_a_kit_tool_is_planned_or_refused_with_the_reason() {
        let refused = |result: Result<KitToolDropPlan, String>| result.err().unwrap();
        assert!(
            refused(plan(KitTool::Sapien, true, true, None))
                .starts_with("Only a tag on disk can be dropped into Sapien")
        );
        assert!(
            refused(plan(KitTool::Sapien, false, true, Some(IN_KIT)))
                .contains("drop rifle.weapon on Sapien's main window instead")
        );
        assert!(
            refused(plan(KitTool::Sapien, false, false, Some(IN_KIT)))
                .contains("Halo CE's and Halo 2's do not")
        );
        assert!(
            refused(plan(KitTool::Guerilla, false, false, Some(IN_KIT)))
                .contains("open rifle.weapon from Guerilla's File menu instead")
        );
        assert!(
            refused(plan(
                KitTool::Sapien,
                true,
                true,
                Some("/kits/hrek/tags/objects/weapons/rifle/rifle.weapon")
            ))
            .starts_with("rifle.weapon is not inside Sapien's editing kit")
        );

        // A kit Baboon has not loaded gets no palette gate: Sapien decides.
        let sapien = plan(KitTool::Sapien, true, true, Some(IN_KIT)).expect("planned");
        assert_eq!(sapien.file, PathBuf::from(IN_KIT));
        assert_eq!(sapien.palette, None);
        assert_eq!(
            hover_message(KitTool::Sapien, &sapien),
            "Release to hand rifle.weapon to Sapien"
        );
        let guerilla = plan(KitTool::Guerilla, true, true, Some(IN_KIT)).expect("planned");
        assert_eq!(guerilla.palette, None);
        assert_eq!(
            hover_message(KitTool::Guerilla, &guerilla),
            "Release to open rifle.weapon in Guerilla"
        );
        let with_palette = KitToolDropPlan {
            file: PathBuf::from(IN_KIT),
            palette: Some("weapons palette".to_owned()),
        };
        assert_eq!(
            hover_message(KitTool::Sapien, &with_palette),
            "Release to add rifle.weapon to Sapien's weapons palette"
        );
        assert_eq!(
            hover_message(KitTool::Guerilla, &with_palette),
            "Release to open rifle.weapon in Guerilla",
            "Guerilla has no palettes"
        );
    }
}
