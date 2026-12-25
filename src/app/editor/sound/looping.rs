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

/// What the player lists: one clip per component sound, under its track (or
/// "detail sounds") as the part it plays.
struct LoopingModel {
    refs: Vec<LoopingRef>,
    clips: Vec<PlayerClip>,
    unique: Vec<usize>,
}

/// The tag's [`LoopingModel`] in `language`, which the clips' ids name. On the
/// tag's own page it is kept per document revision; the level's sidebar draws
/// the player of another tag than its page's, and reads it every time.
fn looping_model(ui: &Ui, tag: &TagFile, edit: &FieldEditContext<'_>, language: Option<&str>) -> Arc<LoopingModel> {
    type Cached = ((u64, u64), Option<String>, Arc<LoopingModel>);
    let id = egui::Id::unique(("looping_model", edit.kit, edit.tag_key));
    let cacheable = edit.document_revision != (0, 0)
        && edit.string_editor_tag.is_some_and(|page| is_sound_looping_group(page.entry.group_tag));
    if cacheable
        && let Some((revision, spoken, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && revision == edit.document_revision
        && spoken.as_deref() == language
    {
        return model;
    }
    let refs = sound_looping_refs(tag);
    let language_key = language.unwrap_or("");
    let clips = refs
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
    let mut seen = HashSet::new();
    let unique = refs.iter().enumerate()
        .filter_map(|(index, component)| seen.insert(component.path.as_str()).then_some(index))
        .collect();
    let model = Arc::new(LoopingModel { refs, clips, unique });
    if cacheable {
        let spoken = language.map(str::to_owned);
        ui.data_mut(|data| data.insert_temp::<Cached>(id, (edit.document_revision, spoken, Arc::clone(&model))));
    }
    model
}

/// Audition/extract panel for a `sound_looping` (`lsnd`) tag: it carries no audio
/// itself, only `.sound` refs, each a clip of the player as in a dialogue's.
pub(in crate::app) fn draw_sound_looping_player(
    ui: &mut Ui,
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
) {
    let languages = language_choices(ui.ctx(), edit, None);
    let language = player_language(edit.game, edit.sound.language, &languages);
    let model = looping_model(ui, tag, edit, language);
    let LoopingModel { refs, clips, unique } = &*model;
    if refs.is_empty() {
        return;
    }
    let mut clicked = ReferencedSoundClick::default();
    let sounds = ReferencedSounds::of(edit, language);
    let mut play = |index: usize| {
        let LoopingRef { group, path, .. } = &refs[index];
        Some(sounds.start(*group, path))
    };
    let title = if languages.is_empty() { "Sound Looping Player" } else { "" };
    sound_card(ui, title, "", |ui, header| {
        let selected = draw_clip_player(ui, header, edit, "looping", clips, &languages, &mut play);
        let LoopingRef { group, path, .. } = &refs[selected];
        let leaf = tag_path::name(path).to_owned();
        // The footer, as a sound's: About, the sounds it plays (the selected
        // one opens), then extracting them.
        sound_card_footer(ui, |ui| {
            if icon_button(ui, ButtonIcon::About, "About the Sound Player", true, text_dark())
                .clicked()
            {
                edit.sound.help_requested = true;
            }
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
                let one_hover = if sounds.ce.is_some() {
                    "Extract this sound's permutations to a folder"
                } else {
                    "Extract this sound to its data\\ folder"
                };
                let extractable = sounds.ce.is_some() || sounds.kit_layout.is_some();
                if icon_text_button(ui, ButtonIcon::Export, format!("Extract {leaf}"), extractable)
                    .on_hover_text(one_hover)
                    .clicked()
                {
                    clicked.take_extract(sounds.extract(*group, path));
                }
                // Campaign Evolved extracts one referenced sound at a time.
                if sounds.ce.is_none()
                    && count > 1
                    && icon_text_button(ui, ButtonIcon::Export, "Extract All", sounds.kit_layout.is_some())
                        .on_hover_text("Extract every sound this loop plays to its data\\ folder")
                        .clicked()
                    && let Some(layout) = sounds.kit_layout
                {
                    let all = unique.iter().map(|&index| {
                        let component = &refs[index];
                        (component.group, component.path.as_str())
                    });
                    clicked.extract = Some(sounds.extract_all(layout, all, tag_key_name(edit.tag_key)));
                }
            });
        });
    });
    clicked.apply(&ui.ctx().clone(), edit, "looping", clips, &mut play);
    ui.add_space(6.0);
}
