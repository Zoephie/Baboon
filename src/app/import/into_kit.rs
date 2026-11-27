//! Copying tags into another kit: Copy to Another Kit on a tag or folder,
//! a browser drag onto another kit's tab, and a folder Copy To that lands in
//! another kit. Each opens Import Tags in that kit with the tags already
//! picked, so the copy goes through the same review as any other import
//! (`copy_import`). A kit that isn't open yet is opened first, and Import
//! Tags follows once it has loaded.

use super::*;
use super::port_window::PortFrom;
use crate::app::kits::profile_tags_folder_unchecked;
use crate::core::tag_key::key_identity;

/// A kit tags can be copied into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum KitTarget {
    /// A kit open in Baboon.
    Open(KitId),
    /// A configured editing kit profile, by its id, that isn't open.
    Profile(String),
    /// The built-in kit configured for a game, that isn't open.
    Builtin(GameId),
}

/// One kit in Copy to Another Kit's list.
#[derive(Clone, Debug)]
pub(in crate::app) struct OtherKit {
    pub(in crate::app) name: String,
    /// The game the kit is for.
    pub(in crate::app) game: GameId,
    pub(in crate::app) tags: PathBuf,
    pub(in crate::app) target: KitTarget,
    /// Why the tags can't go there, when they can't.
    pub(in crate::app) refusal: Option<String>,
}

const READ_ONLY: &str =
    "This kit is read-only. Change its Editing Kit settings to allow changes.";

fn same_folder(a: &Path, b: &Path) -> bool {
    key_identity(&a.to_string_lossy()) == key_identity(&b.to_string_lossy())
}

/// The kits kit `from`'s tags could be ported into: those of its own game,
/// then those of each game its tags convert into, each open ones first.
/// Worked out without touching the disk, so a window can ask every frame.
pub(in crate::app) fn other_kits(model: &Model, from: usize) -> Vec<OtherKit> {
    let Some(source) = model.kits.get(from).and_then(|kit| kit.source.as_ref()) else {
        return Vec::new();
    };
    let Some(game) = source.game else {
        return Vec::new();
    };
    let own = match &source.source {
        TagSource::LooseFolder { root, .. } => Some(root.clone()),
        _ => None,
    };
    let games = std::iter::once(game).chain(
        CONVERSION_PROFILES
            .iter()
            .filter(|target| **target != game.as_str() && conversion_pair_supported(game.as_str(), target))
            .filter_map(|target| GameId::from_id(target)),
    );
    let mut kits: Vec<OtherKit> = Vec::new();
    for game in games {
        for kit in kits_of_game(model, game) {
            let mine = own.as_deref().is_some_and(|own| same_folder(own, &kit.tags));
            if !mine && !kits.iter().any(|seen| same_folder(&seen.tags, &kit.tags)) {
                kits.push(kit);
            }
        }
    }
    kits
}

/// The kits Port Tags in a `target` kit can pick its source from: those of
/// its own game, then those of each game that converts into it.
pub(in crate::app) fn port_source_kits(model: &Model, target: GameId) -> Vec<OtherKit> {
    let mut kits = kits_of_game(model, target);
    for game in import_sources_for(target.as_str()) {
        let Some(game) = GameId::from_id(game).filter(|game| *game != target) else {
            continue;
        };
        for kit in kits_of_game(model, game) {
            if !kits.iter().any(|seen| same_folder(&seen.tags, &kit.tags)) {
                kits.push(kit);
            }
        }
    }
    kits
}

/// The kits of `game` for Port Tags' kit dropdowns, each once: those open
/// in Baboon first, then those set up under Editing Kits and the game's own
/// kit that aren't open. An open kit's target is [`KitTarget::Open`].
pub(in crate::app) fn kits_of_game(model: &Model, game: GameId) -> Vec<OtherKit> {
    fn push(kits: &mut Vec<OtherKit>, kit: OtherKit) {
        if !kits.iter().any(|seen| same_folder(&seen.tags, &kit.tags)) {
            kits.push(kit);
        }
    }
    let open: Vec<(usize, PathBuf)> = model
        .kits
        .iter()
        .enumerate()
        .filter_map(|(index, kit)| {
            let source = kit.source.as_ref()?;
            let TagSource::LooseFolder { root, .. } = &source.source else {
                return None;
            };
            (source.game == Some(game)).then(|| (index, root.clone()))
        })
        .collect();
    let mut kits = Vec::new();
    for (index, root) in &open {
        push(&mut kits, OtherKit {
            game,
            name: crate::app::kits::kit_strip_label(&model.kits[*index]),
            tags: root.clone(),
            target: KitTarget::Open(model.kits[*index].id),
            refusal: model.editing_kit_is_read_only(*index).then(|| READ_ONLY.to_owned()),
        });
    }
    let opened = |tags: &Path| {
        open.iter()
            .find(|(_, root)| same_folder(root, tags))
            .map(|(index, _)| KitTarget::Open(model.kits[*index].id))
    };
    for profile in &model.prefs.custom_editing_kit_profiles {
        if profile.game != game.as_str() {
            continue;
        }
        let tags = profile_tags_folder_unchecked(profile);
        push(&mut kits, OtherKit {
            game,
            name: profile.name.clone(),
            refusal: profile.is_read_only_for(None, Some(&tags)).then(|| READ_ONLY.to_owned()),
            target: opened(&tags).unwrap_or_else(|| KitTarget::Profile(profile.id.clone())),
            tags,
        });
    }
    if let Some(root) = model.prefs.editing_kit_paths.get(game.as_str()) {
        let tags = import_tags_root(root);
        let read_only = model
            .prefs
            .custom_editing_kit_profiles
            .iter()
            .any(|profile| profile.is_read_only_for(None, Some(&tags)));
        push(&mut kits, OtherKit {
            game,
            name: game.display_name().to_owned(),
            refusal: read_only.then(|| READ_ONLY.to_owned()),
            target: opened(&tags).unwrap_or(KitTarget::Builtin(game)),
            tags,
        });
    }
    kits
}

/// The kit in `kits` whose tags folder holds `path`, and `path` relative
/// to it.
pub(in crate::app) fn kit_holding<'a>(
    kits: &'a [OtherKit],
    path: &Path,
) -> Option<(&'a OtherKit, String)> {
    let key = key_identity(&path.to_string_lossy());
    kits.iter()
        .filter(|kit| {
            let root = key_identity(&kit.tags.to_string_lossy());
            key == root || key.starts_with(&format!("{root}\\"))
        })
        .max_by_key(|kit| kit.tags.components().count())
        .map(|kit| {
            let rel = path
                .strip_prefix(&kit.tags)
                .map(tag_path::relative_tag_path)
                .unwrap_or_else(|_| {
                    // Letter case differs: cut by length instead.
                    let text = path.to_string_lossy();
                    let cut = kit.tags.to_string_lossy().len();
                    text.get(cut..)
                        .unwrap_or_default()
                        .trim_start_matches(['\\', '/'])
                        .replace('/', "\\")
                });
            (kit, rel)
        })
}

/// What dropping a browser drag on kit `target`'s tab does: the label
/// beside the pointer and the tag or folder to copy there, or why it can't.
pub(in crate::app) fn kit_tab_drop(
    model: &Model,
    drag: &crate::app::browser::drag_move::DraggedItems,
    target: KitId,
) -> Result<(String, PathBuf), String> {
    kit_drop(model, drag, target).map(|(name, source)| (format!("Port to {name}"), source))
}

/// While a browser drag is under way, what dropping it into each other open
/// kit would do, for that kit's folders to show before the panes draw:
/// they can't reach the model. Once a frame, before the kits draw.
pub(in crate::app) fn note_kit_drops(model: &Model, ctx: &egui::Context) {
    let Some(drag) = egui::DragAndDrop::payload::<crate::app::browser::drag_move::DraggedItems>(ctx)
    else {
        return;
    };
    let verdicts = model
        .kits
        .iter()
        .filter(|kit| kit.id != drag.kit)
        .map(|kit| (kit.id, kit_drop(model, &drag, kit.id)))
        .collect();
    crate::app::browser::drag_move::set_kit_drops(ctx, verdicts);
}

/// Whether a browser drag can be copied into open kit `target`: that kit's
/// name and the tag or folder to copy, or why it can't.
fn kit_drop(
    model: &Model,
    drag: &crate::app::browser::drag_move::DraggedItems,
    target: KitId,
) -> Result<(String, PathBuf), String> {
    let from = model
        .kit_index(drag.kit)
        .ok_or_else(|| "The kit these came from has closed".to_owned())?;
    let Some(TagSource::LooseFolder { root, .. }) =
        model.kits[from].source.as_ref().map(|source| &source.source)
    else {
        return Err("Only a loose kit's tags can be copied into another kit".into());
    };
    let kit = other_kits(model, from)
        .into_iter()
        .find(|kit| kit.target == KitTarget::Open(target))
        .ok_or_else(|| "Baboon can't port these tags into that kit".to_owned())?;
    if let Some(refusal) = kit.refusal {
        return Err(refusal);
    }
    let [item] = drag.items.as_slice() else {
        return Err("Drop one tag or folder at a time".into());
    };
    Ok((kit.name, root.join(tag_path::to_relative(&item.path))))
}

/// Copy to Another Kit: a tag or folder of the kit it was opened from, and
/// the kits it could go into.
pub(in crate::app) struct CopyToKitDialog {
    pub(in crate::app) kit: KitId,
    /// The tag file or folder on disk.
    pub(in crate::app) source: PathBuf,
    /// What is copied, as the title names it.
    pub(in crate::app) label: String,
}

impl Dialog for CopyToKitDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        // The kit it was opened from closed: its list no longer means anything.
        let Some(from) = cx.model.kit_index(self.kit) else {
            return false;
        };
        let kits = other_kits(cx.model, from);
        let game = cx.model.kits[from]
            .source
            .as_ref()
            .and_then(|source| source.game)
            .map(|game| game.display_name())
            .unwrap_or("this game");
        let mut open = true;
        let mut chosen = None;
        egui::Window::new(format!("Port {} to Another Kit", self.label))
            .id(egui::Id::unique("copy_to_another_kit"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(cx.egui, |ui| {
                ui.set_min_width(380.0);
                if kits.is_empty() {
                    ui.label(format!("There is no other kit to port {game} tags into."));
                    ui.label(
                        RichText::new(
                            "Open another kit, or set one up under Editing Kits in Settings, \
                             and it is listed here.",
                        )
                        .color(subtle_dark())
                        .small(),
                    );
                    return;
                }
                ui.label(
                    RichText::new(
                        "Port Tags opens in the kit you choose, with the same path ready, so \
                         you can review what it already has before anything is copied.",
                    )
                    .color(subtle_dark())
                    .small(),
                );
                ui.add_space(6.0);
                for kit in &kits {
                    let opened = matches!(kit.target, KitTarget::Open(_));
                    ui.horizontal(|ui| {
                        let button = ui
                            .add_enabled(kit.refusal.is_none(), egui::Button::new(&kit.name))
                            .on_hover_text(kit.tags.display().to_string());
                        if let Some(refusal) = &kit.refusal {
                            button.on_disabled_hover_text(refusal);
                        } else if button.clicked() {
                            chosen = Some(kit.target.clone());
                        }
                        let note = match (&kit.refusal, opened) {
                            (Some(_), _) => "read-only",
                            (None, true) => "open",
                            (None, false) => "opens it first",
                        };
                        // Another game's kit converts the tags.
                        let note = if kit.game.display_name() == game {
                            note.to_owned()
                        } else {
                            format!("{note} \u{b7} converted to {}", kit.game.display_name())
                        };
                        ui.label(RichText::new(note).color(subtle_dark()).small());
                    });
                }
            });
        if let Some(target) = chosen {
            cx.send(ImportCommand::CopyIntoKit {
                from: self.kit,
                target,
                source: self.source.clone(),
                destination_base: None,
            });
            return false;
        }
        open
    }
}

impl Baboon {
    /// Copy to Another Kit on a tag or folder of the active kit, at
    /// `rel_path` in its tags folder.
    pub(in crate::app) fn open_copy_to_kit(&mut self, rel_path: &Path) {
        let Some(root) = self.model.loaded_tags_root() else {
            self.model.status = "Copy to Another Kit needs a loaded tags folder".to_owned();
            return;
        };
        let source = root.join(rel_path);
        if !source.exists() {
            self.model.status = format!("{} is no longer on disk", source.display());
            return;
        }
        let label = rel_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Tags".to_owned());
        self.dialogs.open(CopyToKitDialog {
            kit: self.model.active_kit_id(),
            source,
            label,
        });
    }

    /// Open Import Tags in `target` with `source`, from kit `from`, picked,
    /// opening the kit first if it isn't. `destination_base` puts the tags
    /// inside that folder of the kit; `None` keeps their own path.
    pub(in crate::app) fn copy_into_kit(
        &mut self,
        from: KitId,
        target: KitTarget,
        source: PathBuf,
        destination_base: Option<String>,
        ctx: &egui::Context,
    ) {
        let Some(from_index) = self.model.kit_index(from) else {
            self.model.status = "The kit these came from has closed".to_owned();
            return;
        };
        let from_name = crate::app::kits::kit_strip_label(&self.model.kits[from_index]);
        let pending = PendingCopy {
            kit: from,
            source: Some(source),
            destination_base,
            from_name: Some(from_name),
            carry: None,
        };
        self.open_kit_for_port(target, pending, ctx);
    }

    /// Port Tags' Destination set to another kit: Port Tags opens there,
    /// with the source and the Source pane's choices carried over.
    pub(in crate::app) fn port_into_kit(
        &mut self,
        target: KitTarget,
        source: Option<PathBuf>,
        destination_base: Option<String>,
        carry: PortCarry,
        ctx: &egui::Context,
    ) {
        let pending = PendingCopy {
            kit: self.model.active_kit_id(),
            source,
            destination_base,
            from_name: None,
            carry: Some(carry),
        };
        self.open_kit_for_port(target, pending, ctx);
    }

    /// Focus kit `target`, opening it first if it isn't, then open its Port
    /// Tags with `pending`.
    fn open_kit_for_port(&mut self, target: KitTarget, pending: PendingCopy, ctx: &egui::Context) {
        match target {
            KitTarget::Open(kit) => {
                let Some(index) = self.model.kit_index(kit) else {
                    self.model.status = "That kit has closed".to_owned();
                    return;
                };
                self.focus_kit(index);
                self.start_copy_into_active(pending, ctx);
            }
            KitTarget::Profile(id) => {
                let Some(profile) = self
                    .model
                    .prefs
                    .custom_editing_kit_profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .cloned()
                else {
                    self.model.status = "That editing kit is no longer set up".to_owned();
                    return;
                };
                self.load_custom_editing_kit_profile(profile, ctx.clone());
                self.copy_once_loaded(pending, ctx);
            }
            KitTarget::Builtin(game) => {
                let Some(shortcut) = EDITING_KIT_SHORTCUTS
                    .iter()
                    .find(|shortcut| shortcut.game == game)
                    .copied()
                else {
                    return;
                };
                self.load_editing_kit_shortcut(shortcut, ctx.clone());
                self.copy_once_loaded(pending, ctx);
            }
        }
    }

    /// A Copy To or Move To destination picked outside the kit's tags
    /// folder, for `sources` (tag files or folders). A copy of one of them
    /// into another kit of this game goes through that kit's Import Tags;
    /// anything else says in the status bar why it can't.
    pub(in crate::app) fn picked_outside_kit(&mut self, picked: &Path, sources: &[PathBuf], copying: bool) {
        let kits = other_kits(&self.model, self.model.active);
        let Some((kit, rel)) = kit_holding(&kits, picked) else {
            self.model.status = "That folder isn't in this kit. To copy into another kit, open it \
                                 in Baboon or set it up under Editing Kits."
                .to_owned();
            return;
        };
        if let Some(refusal) = &kit.refusal {
            self.model.status = refusal.clone();
            return;
        }
        if !copying {
            self.model.status = format!(
                "Tags can't be moved into another kit. Copy them to {} instead, then delete them here.",
                kit.name
            );
            return;
        }
        let [source] = sources else {
            self.model.status =
                "Copy one tag or folder at a time into another kit".to_owned();
            return;
        };
        let target = kit.target.clone();
        let ctx = self.egui_ctx.clone();
        let from = self.model.active_kit_id();
        self.copy_into_kit(from, target, source.clone(), Some(rel), &ctx);
    }

    /// After asking for a kit to open: Import Tags now if it was already
    /// open, or once its load lands.
    fn copy_once_loaded(&mut self, pending: PendingCopy, ctx: &egui::Context) {
        let kit = &self.model.kits[self.model.active];
        if kit.id == pending.kit {
            // The load was refused before it started; its reason is in the
            // status bar.
            return;
        }
        if kit.source.is_some() {
            self.start_copy_into_active(pending, ctx);
        } else if kit.requested_path.is_some() {
            self.import.pending_copy = Some((kit.id, pending));
        }
    }

    /// The load of `kit` has landed: open the Import Tags waiting for it.
    pub(in crate::app) fn continue_copy_into_kit(&mut self, kit: KitId, loaded: bool, ctx: &egui::Context) {
        if self.import.pending_copy.as_ref().is_none_or(|(waiting, _)| *waiting != kit) {
            return;
        }
        let Some((_, pending)) = self.import.pending_copy.take() else {
            return;
        };
        if !loaded {
            return;
        }
        if let Some(index) = self.model.kit_index(kit) {
            self.focus_kit(index);
            self.start_copy_into_active(pending, ctx);
        }
    }

    /// Open Import Tags in the active kit with `pending`'s source picked.
    fn start_copy_into_active(&mut self, pending: PendingCopy, ctx: &egui::Context) {
        let from_game = self
            .model
            .kit_index(pending.kit)
            .and_then(|index| self.model.kits[index].source.as_ref())
            .and_then(|source| source.game)
            .map(|game| game.as_str().to_owned());
        self.open_port_tags_dialog(pending.destination_base);
        let kit = self.model.active_kit_id();
        let Some(dialog) = self
            .dialogs
            .get_mut::<TagImportDialog>()
            .filter(|dialog| dialog.kit == kit)
        else {
            // Refused (a read-only kit); the status bar says why.
            return;
        };
        if let Some(carry) = pending.carry {
            dialog.port_from = carry.port_from;
            dialog.source_kit = carry.source_kit;
        }
        let Some(source) = pending.source else {
            return;
        };
        if let Some(from_name) = pending.from_name {
            // The source is that kit's game, whatever its layout says: copied
            // as they are into a kit of the same game, converted into
            // another's. The Source pane shows the kit it is in.
            dialog.source_game = from_game.unwrap_or_else(|| dialog.target_game.clone());
            let input = source.display().to_string();
            dialog.copied_from = Some((input, format!("From {from_name}")));
            if let Some(game) = GameId::from_id(&dialog.target_game) {
                let kits = port_source_kits(&self.model, game);
                if let Some((kit, _)) = kit_holding(&kits, &source) {
                    dialog.port_from = PortFrom::Kit;
                    dialog.source_kit = Some(kit.tags.clone());
                }
            }
        }
        self.set_import_source(source, ctx);
    }
}

/// An Import Tags waiting for a kit to open.
#[derive(Clone, Debug)]
pub(in crate::app) struct PendingCopy {
    /// The kit the tags come from.
    pub(in crate::app) kit: KitId,
    /// `None` when Port Tags moves to another kit before a source is picked.
    pub(in crate::app) source: Option<PathBuf>,
    pub(in crate::app) destination_base: Option<String>,
    /// The kit the tags are copied from, for Port to Another Kit and drops.
    pub(in crate::app) from_name: Option<String>,
    /// The Source pane's choices, when Port Tags moves to another kit.
    pub(in crate::app) carry: Option<PortCarry>,
}

/// The Source and Destination panes' choices, carried into another kit's
/// Port Tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct PortCarry {
    pub(in crate::app) port_from: PortFrom,
    pub(in crate::app) source_kit: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    fn source_kit() -> LooseKit {
        let kit = LooseKit::new("into-kit-source", "halo3_mcc");
        kit.write_mcc("objects\\props\\crate", "render_model", |_| {});
        kit.write_mcc("objects\\props\\barrel", "render_model", |_| {});
        kit
    }

    /// Two open H3 kits: the source in kit 0, focused, and `destination`.
    fn two_kits(source: &LooseKit, destination: &LooseKit) -> Baboon {
        let mut app = app();
        source.install(&mut app);
        app.add_kit();
        destination.install(&mut app);
        app.focus_kit(0);
        app
    }

    fn dialog(app: &Baboon) -> &TagImportDialog {
        app.dialogs.get::<TagImportDialog>().expect("Import Tags is open")
    }

    #[test]
    fn the_list_offers_open_and_configured_kits_of_the_same_game_once_each() {
        let (source, destination, other) = (
            source_kit(),
            LooseKit::new("into-kit-destination", "halo3_mcc"),
            LooseKit::new("into-kit-other-game", "haloreach_mcc"),
        );
        let mut app = two_kits(&source, &destination);
        app.add_kit();
        other.install(&mut app);
        app.focus_kit(0);
        // The open destination is also the configured kit: listed once.
        app.model
            .prefs
            .editing_kit_paths
            .insert("halo3_mcc".to_owned(), destination.root.clone());
        let all = other_kits(&app.model, 0);
        // The Reach kit comes after this game's: Halo 3 tags convert into it.
        assert_eq!(all.last().map(|kit| kit.game), Some(GameId::HaloReach), "{all:?}");
        let halo3 = |kits: Vec<OtherKit>| -> Vec<OtherKit> {
            kits.into_iter().filter(|kit| kit.game == GameId::Halo3).collect()
        };
        let kits = halo3(all);
        assert_eq!(kits.len(), 1, "{kits:?}");
        assert_eq!(kits[0].target, KitTarget::Open(app.model.kits[1].id));
        assert_eq!(kits[0].refusal, None);
        // Configured elsewhere: listed after the open kits, to be opened.
        let closed = LooseKit::new("into-kit-closed", "halo3_mcc");
        app.model
            .prefs
            .editing_kit_paths
            .insert("halo3_mcc".to_owned(), closed.root.clone());
        let kits = halo3(other_kits(&app.model, 0));
        assert_eq!(kits.len(), 2);
        assert_eq!(kits[1].target, KitTarget::Builtin(GameId::from_id("halo3_mcc").unwrap()));
        assert!(same_folder(&kits[1].tags, &import_tags_root(&closed.root)));
        let (kit, rel) =
            kit_holding(&kits, &import_tags_root(&closed.root).join("objects").join("props")).unwrap();
        assert_eq!(kit.target, kits[1].target);
        assert_eq!(rel, "objects\\props");
        assert!(kit_holding(&kits, &source.root).is_none());
    }

    #[test]
    fn port_tags_lists_open_or_saved_kits_and_moves_into_another_with_its_choices() {
        let (source, destination) =
            (source_kit(), LooseKit::new("into-kit-destination", "halo3_mcc"));
        let mut app = two_kits(&source, &destination);
        let game = GameId::from_id("halo3_mcc").unwrap();
        // Both open kits, the one Port Tags is in included. The game's own
        // kit is the open destination, so it is listed once, through its tab.
        app.model
            .prefs
            .editing_kit_paths
            .insert("halo3_mcc".to_owned(), destination.root.clone());
        let kits = kits_of_game(&app.model, game);
        assert_eq!(kits.len(), 2, "{kits:?}");
        assert_eq!(kits[1].target, KitTarget::Open(app.model.kits[1].id));
        // A saved kit that isn't open follows the open ones.
        let closed = LooseKit::new("into-kit-closed", "halo3_mcc");
        app.model
            .prefs
            .editing_kit_paths
            .insert("halo3_mcc".to_owned(), closed.root.clone());
        let kits = kits_of_game(&app.model, game);
        assert_eq!(kits.len(), 3, "{kits:?}");
        assert_eq!(kits[2].target, KitTarget::Builtin(game));

        // Choosing the other kit as the Destination moves Port Tags there,
        // with the source and the Source pane's choices.
        app.open_port_tags_dialog(None);
        let carry = PortCarry {
            port_from: PortFrom::Kit,
            source_kit: Some(app.model.loaded_tags_root().unwrap()),
        };
        let picked = source.path("objects\\props");
        app.port_into_kit(kits[1].target.clone(), Some(picked.clone()), None, carry.clone(), &ctx());
        let moved = dialog(&app);
        assert_eq!(moved.kit, app.model.kits[1].id);
        assert_eq!(app.model.active_kit_id(), app.model.kits[1].id);
        assert_eq!(
            PortCarry {
                port_from: moved.port_from,
                source_kit: moved.source_kit.clone(),
            },
            carry
        );
        assert_eq!(PathBuf::from(&moved.source_input), picked);
        assert!(moved.copied_from.is_none());
    }

    #[test]
    fn copying_into_an_open_kit_opens_its_import_tags_with_the_folder_picked() {
        let (source, destination) =
            (source_kit(), LooseKit::new("into-kit-destination", "halo3_mcc"));
        let mut app = two_kits(&source, &destination);
        app.open_copy_to_kit(Path::new("objects\\props"));
        assert!(app.dialogs.get::<CopyToKitDialog>().is_some());
        let target = KitTarget::Open(app.model.kits[1].id);
        let from = app.model.kits[0].id;
        app.copy_into_kit(from, target, source.path("objects\\props"), None, &ctx());
        assert_eq!(app.model.active, 1, "the destination kit comes forward");
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        let dialog = dialog(&app);
        assert_eq!(dialog.kit, app.model.kits[1].id);
        assert!(dialog.is_copy());
        assert_eq!(dialog.source_game_note, "From Halo 3");
        assert_eq!(dialog.destination_rel, "objects\\props");
        // The Source pane shows the kit the tags come from.
        assert_eq!(dialog.port_from, PortFrom::Kit);
        assert_eq!(dialog.source_kit.as_deref(), Some(source.path("").as_path()));
    }

    /// Port Tags in a Reach kit lists the open Halo 3 kit as a source, and
    /// porting from it, as a drop does, converts the tags.
    #[test]
    fn another_games_kit_is_a_source_and_its_tags_are_converted() {
        let (source, destination) =
            (source_kit(), LooseKit::new("into-kit-reach", "haloreach_mcc"));
        let mut app = two_kits(&source, &destination);
        let halo3 = app.model.kits[0].id;
        let kits = port_source_kits(&app.model, GameId::HaloReach);
        assert!(
            kits.iter().any(|kit| kit.game == GameId::Halo3 && kit.target == KitTarget::Open(halo3)),
            "{kits:?}"
        );
        let reach = KitTarget::Open(app.model.kits[1].id);
        app.copy_into_kit(halo3, reach, source.path("objects\\props"), None, &ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        let dialog = dialog(&app);
        assert_eq!(dialog.target_game, "haloreach_mcc");
        assert_eq!(dialog.source_game, "halo3_mcc", "{}", dialog.source_game_note);
        assert!(dialog.is_conversion());
        assert_eq!(dialog.port_from, PortFrom::Kit);
    }

    #[test]
    fn a_drag_onto_another_kits_tab_copies_one_item_into_it() {
        use crate::app::browser::drag_move::{DraggedItem, DraggedItems};
        let (source, destination, other) = (
            source_kit(),
            LooseKit::new("into-kit-destination", "halo3_mcc"),
            LooseKit::new("into-kit-other-game", "haloreach_mcc"),
        );
        let mut app = two_kits(&source, &destination);
        app.add_kit();
        other.install(&mut app);
        let drag = |items: &[(&str, bool)]| DraggedItems {
            kit: app.model.kits[0].id,
            pane: String::new(),
            items: items
                .iter()
                .map(|(path, folder)| DraggedItem {
                    key: String::new(),
                    path: (*path).to_owned(),
                    folder: *folder,
                })
                .collect(),
            tag: None,
        };
        let (label, path) =
            kit_tab_drop(&app.model, &drag(&[("objects\\props", true)]), app.model.kits[1].id)
                .unwrap();
        assert!(label.starts_with("Port to "), "{label}");
        assert_eq!(path, source.path("objects\\props"));
        let two = drag(&[
            ("objects\\props\\crate.render_model", false),
            ("objects\\props\\barrel.render_model", false),
        ]);
        assert_eq!(
            kit_tab_drop(&app.model, &two, app.model.kits[1].id).unwrap_err(),
            "Drop one tag or folder at a time"
        );
        // Another game's kit takes them too, converted.
        assert_eq!(
            kit_tab_drop(&app.model, &drag(&[("objects", true)]), app.model.kits[2].id).unwrap().0,
            "Port to Halo: Reach"
        );
    }

    /// A folder dragged from one kit onto a folder of another kit open beside
    /// it opens that kit's Port Tags, with the destination inside the folder
    /// it was dropped on. Several items are refused there, as on a kit tab;
    /// a kit of another game takes them, converted.
    #[test]
    fn a_drag_onto_another_kits_folder_copies_into_that_folder() {
        use crate::app::browser::BrowserAction;
        use crate::app::browser::drag_move::{DraggedItem, DraggedItems, drop_target};
        let (source, destination, other) = (
            source_kit(),
            LooseKit::new("into-kit-destination", "halo3_mcc"),
            LooseKit::new("into-kit-other-game", "haloreach_mcc"),
        );
        let mut app = two_kits(&source, &destination);
        app.add_kit();
        other.install(&mut app);
        app.focus_kit(0);
        let (from, into, elsewhere) =
            (app.model.kits[0].id, app.model.kits[1].id, app.model.kits[2].id);
        let drag = |paths: &[&str]| DraggedItems {
            kit: from,
            pane: String::new(),
            items: paths
                .iter()
                .map(|path| DraggedItem {
                    key: String::new(),
                    path: (*path).to_owned(),
                    folder: true,
                })
                .collect(),
            tag: None,
        };
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(50.0));
        // Hover `kit`'s `objects\shared` with `items` and let go: the label
        // beside the pointer and the action it gives.
        let drop = |items: DraggedItems, kit: KitId| {
            let mut action = None;
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(egui::pos2(10.0, 10.0)),
                        egui::Event::PointerButton {
                            pos: egui::pos2(10.0, 10.0),
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::DragAndDrop::set_payload(ui.ctx(), items.clone());
                    note_kit_drops(&app.model, ui.ctx());
                    action = drop_target(
                        ui.ctx(),
                        ui.painter(),
                        true,
                        rect,
                        kit,
                        Path::new("objects/shared"),
                        true,
                    );
                },
            );
            let hint = crate::app::browser::drag_move::hint_this_frame(&ctx);
            (hint, action)
        };

        let (hint, action) = drop(drag(&["objects\\props"]), into);
        let hint = hint.expect("labelled").expect("allowed");
        assert!(hint.starts_with("Port to shared in "), "{hint}");
        let Some(BrowserAction::CopyFromKit { from: dragged_from, source: copied, folder }) = action
        else {
            panic!("no copy");
        };
        assert_eq!(dragged_from, from);
        assert_eq!(copied, source.path("objects\\props"));
        let (hint, action) = drop(drag(&["objects\\props", "objects"]), into);
        assert_eq!(hint, Some(Err("Drop one tag or folder at a time".to_owned())));
        assert!(action.is_none());
        let (hint, _) = drop(drag(&["objects\\props"]), elsewhere);
        assert_eq!(hint, Some(Ok("Port to shared in Halo: Reach".to_owned())));

        // As the browser sends it: to the kit dropped on, which comes forward.
        app.focus_kit(1);
        app.handle_browser_action(
            BrowserAction::CopyFromKit { from, source: copied, folder },
            ctx.clone(),
        );
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        let dialog = dialog(&app);
        assert_eq!(dialog.kit, app.model.kits[1].id);
        assert!(dialog.is_copy());
        assert_eq!(dialog.source_game_note, "From Halo 3");
        assert_eq!(dialog.destination_rel, "objects\\shared\\props");
    }

    #[test]
    fn a_copy_to_outside_the_kit_says_why_unless_another_kit_takes_it() {
        let (source, destination) =
            (source_kit(), LooseKit::new("into-kit-destination", "halo3_mcc"));
        let mut app = two_kits(&source, &destination);
        let folder = source.path("objects\\props");
        let elsewhere = std::env::temp_dir();
        app.picked_outside_kit(&elsewhere, std::slice::from_ref(&folder), true);
        assert!(app.model.status.starts_with("That folder isn't in this kit"), "{}", app.model.status);
        let inside = import_tags_root(&destination.root).join("objects");
        app.picked_outside_kit(&inside, std::slice::from_ref(&folder), false);
        assert!(app.model.status.starts_with("Tags can't be moved into another kit"));
        app.picked_outside_kit(&inside, &[folder.clone(), folder.clone()], true);
        assert_eq!(app.model.status, "Copy one tag or folder at a time into another kit");
        assert!(app.dialogs.get::<TagImportDialog>().is_none());
        app.picked_outside_kit(&inside, std::slice::from_ref(&folder), true);
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        assert_eq!(dialog(&app).kit, app.model.kits[1].id);
        assert_eq!(dialog(&app).destination_rel, "objects\\props");
    }

    #[test]
    fn a_kit_still_loading_gets_its_import_tags_when_the_load_lands() {
        let (source, destination) =
            (source_kit(), LooseKit::new("into-kit-destination", "halo3_mcc"));
        let mut app = app();
        source.install(&mut app);
        let from = app.model.kits[0].id;
        app.add_kit();
        app.model.kits[1].requested_path = Some(destination.root.clone());
        let loading = app.model.kits[1].id;
        app.copy_once_loaded(
            PendingCopy {
                kit: from,
                source: Some(source.path("objects\\props\\crate.render_model")),
                destination_base: Some("objects\\shared".to_owned()),
                from_name: Some("Halo 3".to_owned()),
                carry: None,
            },
            &ctx(),
        );
        assert!(app.dialogs.get::<TagImportDialog>().is_none(), "waits for the load");
        app.handle_source_loaded(loading, Ok(destination.source()), None, &ctx());
        pump_until(&mut app, "the source to resolve", |app| {
            app.dialogs.get::<TagImportDialog>().is_some_and(|dialog| !dialog.resolving)
        });
        let dialog = dialog(&app);
        assert_eq!(dialog.kit, loading);
        assert!(dialog.is_copy());
        assert_eq!(dialog.destination_rel, "objects\\shared\\crate");
        assert!(app.import.pending_copy.is_none());
    }

    /// Another game's tags being ported keep their game when the destination
    /// folder is picked in a second kit: they used to take the first kit's
    /// game there, and would have been copied in unconverted.
    #[test]
    fn a_destination_in_another_kit_keeps_the_sources_game() {
        let odst = LooseKit::new("into-kit-odst-source", "halo3odst_mcc");
        odst.write_mcc("objects\\props\\crate", "render_model", |_| {});
        let (here, there) = (
            LooseKit::new("into-kit-h3-here", "halo3_mcc"),
            LooseKit::new("into-kit-h3-there", "halo3_mcc"),
        );
        let mut app = two_kits(&here, &there);
        app.model
            .prefs
            .editing_kit_paths
            .insert(odst.game.to_owned(), odst.root.clone());
        app.open_port_tags_dialog(None);
        app.dialogs.get_mut::<TagImportDialog>().unwrap().source_input =
            odst.path("objects\\props").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        assert!(dialog(&app).is_conversion(), "{}", dialog(&app).source_game_note);

        let inside = import_tags_root(&there.root).join("objects");
        app.set_port_destination(&inside, &ctx());
        pump_until(&mut app, "the source to resolve there", |app| {
            app.dialogs
                .get::<TagImportDialog>()
                .is_some_and(|dialog| dialog.kit == app.model.kits[1].id && !dialog.resolving)
        });
        let moved = dialog(&app);
        assert_eq!(moved.source_game, "halo3odst_mcc", "{}", moved.source_game_note);
        assert!(moved.is_conversion());
    }
}
