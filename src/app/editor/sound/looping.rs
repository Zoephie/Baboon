//! The looping-sound player.

use super::*;

/// The `sound_looping` (`lsnd`) tag group — a container of `.sound` refs.
pub(in crate::app) fn is_sound_looping_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"lsnd"
}

/// Who in a `sound_looping` tag owns a component sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LoopOwner {
    /// A track, by its name (or `track {n}` when it has none).
    Track(String),
    /// The detail sound at this index.
    Detail(usize),
}

/// One component `.sound` reference of a `sound_looping` tag, kept as its
/// parts rather than one label, so nothing has to parse a track name back
/// out of display text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LoopingRef {
    pub(super) owner: LoopOwner,
    /// The reference's own field label (`in`, `loop`, `sound`...).
    pub(super) part: String,
    pub(super) group: u32,
    pub(super) path: String,
}

impl LoopingRef {
    /// The list label: owner, then the part.
    #[cfg(test)]
    pub(super) fn label(&self) -> String {
        match &self.owner {
            LoopOwner::Track(name) => format!("{name} \u{00B7} {}", self.part),
            LoopOwner::Detail(index) => format!("detail {index} \u{00B7} {}", self.part),
        }
    }

    /// The player group the clip is listed under.
    pub(super) fn player_group(&self) -> String {
        match &self.owner {
            LoopOwner::Track(name) => name.clone(),
            LoopOwner::Detail(_) => "detail sounds".to_owned(),
        }
    }
}

/// Collect the `.sound` refs of a `sound_looping` (`lsnd`) tag: each track's
/// in/loop/out/alt* references, plus each detail sound.
pub(super) fn sound_looping_refs(tag: &TagFile) -> Vec<LoopingRef> {
    let root = tag.root();
    let mut out = Vec::new();
    if let Some(tracks) = root.block_containing("track") {
        for index in 0..tracks.len() {
            let Some(track) = tracks.element(index) else {
                continue;
            };
            let track_name = track.field_ci("name").map(|f| f.name())
                .and_then(|full| read_name_text(&track, full))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("track {index}"));
            for (label, group, path) in struct_tag_refs_labeled(&track) {
                if &group.to_be_bytes() == b"snd!" {
                    out.push(LoopingRef { owner: LoopOwner::Track(track_name.clone()), part: label, group, path });
                }
            }
        }
    }
    if let Some(details) = root.block_containing("detail sound") {
        for index in 0..details.len() {
            let Some(detail) = details.element(index) else {
                continue;
            };
            for (label, group, path) in struct_tag_refs_labeled(&detail) {
                if &group.to_be_bytes() == b"snd!" {
                    out.push(LoopingRef { owner: LoopOwner::Detail(index), part: label, group, path });
                }
            }
        }
    }
    out
}

/// Audition/extract panel for a `sound_looping` (`lsnd`) tag: it carries no audio
/// itself, only `.sound` refs, so we resolve each component sound and reuse the
/// per-sound player (load-on-click, like the dialogue player).
pub(in crate::app) fn draw_sound_looping_player(
    ui: &mut Ui,
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
) {
    let refs = sound_looping_refs(tag);
    if refs.is_empty() {
        return;
    }
    let mut clicked = ReferencedSoundClick::default();
    let game = edit.game;
    let tags_root = edit.tags_root;
    let kit_layout = edit.kit_layout;
    let defs = edit.definitions_root;
    let language = edit.sound_language;
    let container_source = edit.ce_paks_root.is_some();
    let languages = language_choices(ui.ctx(), edit, None);
    // One clip per component sound, listed under its track (or "detail
    // sounds") as the part it plays.
    let language_key = language.unwrap_or("");
    let clips: Vec<PlayerClip> = refs
        .iter()
        .enumerate()
        .map(|(index, component)| {
            let path = &component.path;
            let leaf = tag_path::name(path);
            referenced_clip(
                format!("ref:{index}:{path}:{language_key}"),
                Some(component.player_group()),
                format!("{} \u{00B7} {leaf}", component.part),
            )
        })
        .collect();
    let mut play = |index: usize| {
        let LoopingRef { group, path, .. } = &refs[index];
        referenced_clip_play(
            *group,
            path,
            ReferencedSounds { game, tags_root, kit_layout, definitions_root: defs, language, container_source },
        )
    };
    let title = if languages.is_empty() { "Sound Looping Player" } else { "" };
    // A referenced sound's files, extracted beside it in its data folder;
    // `None` when the sound would not read or has no data folder.
    let extract_items = |group: u32, path: &str| -> Option<Vec<ExtractItem>> {
        load_referenced_sound(game, tags_root, defs, path, group)
            .ok()
            .and_then(|(sound, abs)| {
                let (bank_language, folder) =
                    referenced_sound_languages(&sound, game, language);
                kit_layout
                    .and_then(|layout| reimport_base_dir_lang(layout, &abs, folder))
                    .map(|base| {
                        referenced_sound_extract_items(
                            &sound,
                            game,
                            &base,
                            Some(path),
                            bank_language,
                        )
                    })
            })
    };
    sound_card(ui, title, "", |ui, header| {
        let selected = draw_clip_player(ui, header, edit, "looping", &clips, &languages, &mut play);
        let LoopingRef { group, path, .. } = &refs[selected];
        let leaf = tag_path::name(path).to_owned();
        // The footer, as a sound's: About, the sounds it plays (the selected
        // one opens), then extracting them.
        sound_card_footer(ui, |ui| {
            if icon_button(ui, ButtonIcon::About, "About the Sound Player", true, text_dark())
                .clicked()
            {
                edit.sound_help_requested = true;
            }
            let unique: Vec<&LoopingRef> = refs
                .iter()
                .enumerate()
                .filter(|(index, component)| {
                    refs[..*index].iter().all(|earlier| earlier.path != component.path)
                })
                .map(|(_, entry)| entry)
                .collect();
            let count = unique.len();
            ui.label(
                RichText::new(format!("{count} sound{}", if count == 1 { "" } else { "s" }))
                    .color(subtle_dark()),
            );
            sound_footer_divider(ui);
            if let Some(request) = ref_open_label(ui, *group, path) {
                clicked.open = Some(request);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right to left: the selected sound's own, then every one.
                let one_hover = if container_source {
                    "Extract this sound's permutations to a folder"
                } else {
                    "Extract this sound to its data\\ folder"
                };
                let extractable = container_source || kit_layout.is_some();
                if icon_text_button(ui, ButtonIcon::Export, format!("Extract {leaf}"), extractable)
                    .on_hover_text(one_hover)
                    .clicked()
                {
                    if container_source {
                        clicked.ce_ref = Some(CeSoundRefRequest {
                            start: None,
                            group_tag: *group,
                            reference: path.clone(),
                            label: leaf.clone(),
                            extract: true,
                            clip: None,
                            preview: false,
                        });
                    } else {
                        let items = extract_items(*group, path).unwrap_or_default();
                        if !items.is_empty() {
                            clicked.extract = Some(ExtractRequest {
                                skipped: 0,
                                items,
                                tags_root: tags_root.map(std::path::Path::to_path_buf),
                                label: leaf.clone(),
                            });
                        }
                    }
                }
                // Campaign Evolved extracts one referenced sound at a time.
                if !container_source
                    && count > 1
                    && icon_text_button(ui, ButtonIcon::Export, "Extract All", kit_layout.is_some())
                        .on_hover_text("Extract every sound this loop plays to its data\\ folder")
                        .clicked()
                {
                    // A sound that will not read is counted, so the status
                    // line says how many were left out.
                    let mut items: Vec<ExtractItem> = Vec::new();
                    let mut skipped = 0;
                    for component in &unique {
                        match extract_items(component.group, &component.path) {
                            Some(component_items) => items.extend(component_items),
                            None => skipped += 1,
                        }
                    }
                    if items.is_empty() {
                        if skipped > 0 {
                            clicked.status = Some(format!("No sound this loop plays could be read ({skipped} skipped)"));
                        }
                    } else {
                        clicked.extract = Some(ExtractRequest {
                            skipped,
                            items,
                            tags_root: tags_root.map(std::path::Path::to_path_buf),
                            label: tag_key_name(edit.tag_key),
                        });
                    }
                }
            });
        });
    });
    clicked.apply(&ui.ctx().clone(), edit, "looping", &clips, &mut play);
    ui.add_space(6.0);
}
