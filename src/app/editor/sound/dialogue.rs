//! The dialogue summary: its rows, referenced sounds and their players.

use super::*;

pub(in crate::app) fn is_dialogue_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"udlg"
}

pub(super) struct DialogueRow {
    name: String,
    sounds: Vec<(u32, String)>,
}

/// A clickable referenced-tag label (filename shown, full path on hover). On
/// click it returns an open request — Alt opens in a floating window.
pub(super) fn ref_open_label(ui: &mut Ui, group_tag: u32, path: &str) -> Option<OpenTagRequest> {
    let filename = tag_path::name(path);
    let clicked = ui
        .add(egui::Label::new(RichText::new(filename).color(text_dark())).sense(Sense::click()))
        .on_hover_text(format!("{path}\n(click to open · Alt: floating)"))
        .clicked();
    clicked.then(|| OpenTagRequest {
        group_tag,

        rel_path: path.to_owned(),
        float: ui.input(|i| i.modifiers.alt),
    })
}

/// Render a row's referenced tags as clickable labels (capped). Returns the
/// first open request triggered this frame.
pub(super) fn draw_ref_cell(ui: &mut Ui, refs: &[(u32, String)]) -> Option<OpenTagRequest> {
    const SHOWN: usize = 4;
    if refs.is_empty() {
        ui.label(RichText::new("(none)").color(subtle_dark()));
        return None;
    }
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        for (index, (group_tag, path)) in refs.iter().take(SHOWN).enumerate() {
            if index > 0 {
                ui.label(RichText::new("·").color(subtle_dark()));
            }
            if let Some(request) = ref_open_label(ui, *group_tag, path) {
                open = Some(request);
            }
        }
        if refs.len() > SHOWN {
            ui.label(RichText::new(format!("+{}", refs.len() - SHOWN)).color(subtle_dark()));
        }
    });
    open
}

/// The chosen language when `h2` carries it, else the default — a referenced
/// sound may lack the language the dialogue player was set to.
pub(super) fn language_for<'a>(h2: Option<&H2Sound>, language: Option<&'a str>) -> Option<&'a str> {
    match h2 {
        Some(h2) => language.filter(|language| h2.has_language(language)),
        None => language,
    }
}

/// A tag's name for a status line, from its key: a loose tag's file name
/// without its extension (the key holds a file system path, whose separator
/// is not a tag path's), or any other key as it reads.
pub(super) fn tag_key_name(key: &str) -> String {
    match crate::core::tag_key::file_key_path(key).and_then(std::path::Path::file_stem) {
        Some(stem) => stem.to_string_lossy().into_owned(),
        None => tag_path::name(crate::core::tag_key::key_label(key)).to_owned(),
    }
}

/// A referenced sound as a player clip: `id` names it within the player.
pub(super) fn referenced_clip(id: String, group: Option<String>, name: String) -> PlayerClip {
    PlayerClip {
        id,
        name,
        group,
        duration: None,
    }
}

/// Where a player's referenced sounds are read from, copied out of `edit` so
/// a grid closure needn't borrow it. Nothing here reads one: a click names the
/// sound, and a worker finds what it plays.
#[derive(Clone, Copy)]
pub(super) struct ReferencedSounds<'a> {
    pub(super) game: Option<GameId>,
    pub(super) tags: Option<&'a TagKit>,
    /// Where a referenced sound's files are extracted beside it.
    pub(super) kit_layout: Option<&'a KitLayout>,
    pub(super) language: Option<&'a str>,
    /// A Campaign Evolved mount's sounds. Its sound tags carry no samples:
    /// each leads to its Wwise media through its package.
    pub(super) ce: Option<&'a CeSounds>,
}

impl<'a> ReferencedSounds<'a> {
    pub(super) fn of<'page: 'a>(edit: &FieldEditContext<'page>, language: Option<&'a str>) -> Self {
        Self {
            game: edit.game,
            tags: edit.tags,
            kit_layout: edit.kit_layout,
            language,
            ce: edit.sound.ce_sounds,
        }
    }

    /// The sound itself: what plays is its first permutation, Wwise event or
    /// media file.
    fn sound(self, group: u32, path: &str) -> ClipSource {
        let sound = TagReference { group: Some(group), path: path.to_owned() };
        match (self.ce, self.tags) {
            (Some(sounds), _) => ClipSource::CampaignEvolved {
                sounds: sounds.clone(),
                tag: sound,
                language: self.language.map(Arc::from),
                row: 0,
            },
            (None, Some(kit)) => ClipSource::Named {
                kit: kit.clone(),
                sound,
                params: audition_params(self.game, self.language),
            },
            (None, None) => ClipSource::Nothing(Arc::from(NO_SOURCE)),
        }
    }

    /// How a referenced sound plays.
    pub(super) fn start(self, group: u32, path: &str) -> ClipStart {
        ClipStart { source: self.sound(group, path), label: tag_path::name(path).to_owned() }
    }

    /// The extraction of all of a referenced sound: to its data folder, or,
    /// from a Campaign Evolved mount, which has none, to one the user picks
    /// (`None`: no pick). The error is for the status line.
    pub(super) fn extract(self, group: u32, path: &str) -> Result<Option<ExtractRequest>, String> {
        let label = tag_path::name(path).to_owned();
        let folder = match (self.ce, self.tags, self.kit_layout) {
            (Some(_), _, _) => {
                let title = format!("Extract {label}");
                let Some(folder) = rfd::FileDialog::new().set_title(title).pick_folder() else {
                    return Ok(None);
                };
                ExtractFolder::Chosen(folder)
            }
            (None, Some(_), Some(layout)) => ExtractFolder::Data(layout.clone()),
            (None, Some(_), None) => {
                return Err(format!("Can't extract {path}: there is no kit data folder to extract it to."));
            }
            (None, None, _) => return Err(format!("Can't extract {path}: {NO_SOURCE}.")),
        };
        let sounds = vec![ExtractSound { sound: self.sound(group, path), folder }];
        Ok(Some(ExtractRequest { sounds, label, ..Default::default() }))
    }

    /// The extraction of several, each to its own data folder.
    pub(super) fn extract_all<'s>(
        self,
        layout: &KitLayout,
        sounds: impl IntoIterator<Item = (u32, &'s str)>,
        label: String,
    ) -> ExtractRequest {
        let sounds = sounds
            .into_iter()
            .map(|(group, path)| ExtractSound {
                sound: self.sound(group, path),
                folder: ExtractFolder::Data(layout.clone()),
            })
            .collect();
        ExtractRequest { sounds, label, ..Default::default() }
    }
}

/// What a click on a referenced-sound row produced.
#[derive(Default)]
pub(super) struct ReferencedSoundClick {
    pub(super) open: Option<OpenTagRequest>,
    /// A row's ▶: the player clip to select and play.
    pub(super) select: Option<usize>,
    pub(super) extract: Option<ExtractRequest>,
    /// Why a press did nothing, for the status line.
    pub(super) status: Option<String>,
}

impl ReferencedSoundClick {
    /// Take what a press on an extract button came to.
    pub(super) fn take_extract(&mut self, answer: Result<Option<ExtractRequest>, String>) {
        match answer {
            Ok(request) => self.extract = request,
            Err(why) => self.status = Some(why),
        }
    }

    /// Fold another row's click into this one. Only one button can be pressed
    /// per frame, so a later row's `Some` simply wins.
    fn take_from(&mut self, other: Self) {
        self.open = other.open.or(self.open.take());
        self.select = other.select.or(self.select.take());
        self.extract = other.extract.or(self.extract.take());
        self.status = other.status.or(self.status.take());
    }

    /// Hand every collected request to the app; a row's ▶ plays through the
    /// player `id_salt` over `clips`.
    pub(super) fn apply(
        self,
        ctx: &egui::Context,
        edit: &mut FieldEditContext<'_>,
        id_salt: &str,
        clips: &[PlayerClip],
        play: &mut dyn FnMut(usize) -> Option<ClipStart>,
    ) {
        if self.open.is_some() {
            edit.out.open_request = self.open;
        }
        if let Some(index) = self.select {
            play_clip_now(ctx, edit, id_salt, clips, index, play);
        }
        if self.extract.is_some() {
            edit.out.sound_extract_request = self.extract;
        }
        if let Some(status) = self.status
            && let Some(line) = edit.status.as_deref_mut()
        {
            *line = Status::error(status);
        }
    }
}

/// Render a set of `.sound` refs with a ▶ Play, ⬇ Extract, and the clickable
/// open-label per ref. Shared by the dialogue and sound_looping players; kept out
/// of `edit` so the grid closure needn't borrow it mutably.
///
/// `clips[i]` is the player clip ref `i` plays as; ▶ selects and plays it in
/// the player. Without `clips` there is no ▶ (the player already has one).
pub(super) fn draw_referenced_sound_cell(
    ui: &mut Ui,
    refs: &[(u32, String)],
    clips: Option<&[Option<usize>]>,
    sounds: ReferencedSounds<'_>,
) -> ReferencedSoundClick {
    let mut click = ReferencedSoundClick::default();
    if refs.is_empty() {
        ui.label(RichText::new("(none)").color(subtle_dark()));
        return click;
    }
    ui.vertical(|ui| {
        for (index, (group, path)) in refs.iter().enumerate() {
            ui.horizontal(|ui| {
                let is_sound = &group.to_be_bytes() == b"snd!";
                if let Some(clip) = clips.and_then(|clips| clips.get(index).copied().flatten())
                    && ui
                        .small_button("\u{25B6}")
                        .on_hover_text("Play this referenced sound in the player")
                        .clicked()
                {
                    click.select = Some(clip);
                }
                // Deliberately a second `if`: chaining these would skip drawing
                // the extract button on the frame Play is clicked.
                if is_sound
                    && ui
                        .small_button("\u{2B07}")
                        .on_hover_text(if sounds.ce.is_some() {
                            "Extract this referenced sound's permutations to a folder"
                        } else {
                            "Extract this referenced sound to its data\\ folder"
                        })
                        .clicked()
                {
                    click.take_extract(sounds.extract(*group, path));
                }
                if let Some(request) = ref_open_label(ui, *group, path) {
                    click.open = Some(request);
                }
            });
        }
    });
    click
}

/// How many vocalizations a dialogue's overview lists.
pub(super) const DIALOGUE_MAX_ROWS: usize = 600;

/// What a dialogue's overview shows: its vocalizations (up to
/// [`DIALOGUE_MAX_ROWS`]) with the sounds each references, and every
/// referenced sound as a clip of one player.
pub(super) struct DialogueModel {
    total: usize,
    rows: Vec<DialogueRow>,
    total_sounds: usize,
    clips: Vec<PlayerClip>,
    clip_refs: Vec<(u32, String)>,
    row_clips: Vec<Vec<Option<usize>>>,
}

/// The dialogue's [`DialogueModel`], or `None` for a Halo CE dialogue, which
/// has no vocalization block. Walking hundreds of vocalizations and naming
/// each clip is kept per document revision and language (the clips' ids name
/// it) rather than redone every frame; a context without a revision builds
/// it every time.
pub(super) fn dialogue_model(ui: &Ui, tag: &TagFile, edit: &FieldEditContext<'_>, selected: Option<&str>) -> Option<Arc<DialogueModel>> {
    type Cached = ((u64, u64), Option<String>, Option<Arc<DialogueModel>>);
    let id = egui::Id::unique(("dialogue_model", edit.kit, edit.tag_key));
    let cacheable = edit.document_revision != (0, 0);
    if cacheable
        && let Some((revision, language, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && revision == edit.document_revision
        && language.as_deref() == selected
    {
        return model;
    }
    let model = build_dialogue_model(tag, selected).map(Arc::new);
    if cacheable {
        let language = selected.map(str::to_owned);
        ui.data_mut(|data| data.insert_temp::<Cached>(id, (edit.document_revision, language, model.clone())));
    }
    model
}

/// [`dialogue_model`], built from the tag.
pub(super) fn build_dialogue_model(tag: &TagFile, language: Option<&str>) -> Option<DialogueModel> {
    let root = tag.root();
    let vocalizations = root.block_containing("vocali")?;
    let total = vocalizations.len();
    let mut rows: Vec<DialogueRow> = Vec::new();
    let mut total_sounds = 0usize;
    for index in 0..total.min(DIALOGUE_MAX_ROWS) {
        let Some(vocal) = vocalizations.element(index) else {
            continue;
        };
        let name = vocal.field_containing("vocali").map(|f| f.name())
            .and_then(|full| read_name_text(&vocal, full))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("#{index}"));
        let mut sounds = Vec::new();
        // Direct: a `sound` reference on the vocalization itself.
        if let Some(reference) = vocal.field_ci("sound").map(|f| f.name())
            .and_then(|full| vocal.read_tag_ref_with_group(full))
        {
            sounds.push(reference);
        }
        // Nested: each `stimuli` element carries its own `sound` reference.
        if let Some(stimuli) = vocal.block_containing("stimul") {
            for stimulus_index in 0..stimuli.len() {
                if let Some(reference) = stimuli.element(stimulus_index).and_then(|stimulus| {
                    stimulus.field_ci("sound").map(|f| f.name())
                        .and_then(|full| stimulus.read_tag_ref_with_group(full))
                }) {
                    sounds.push(reference);
                }
            }
        }
        total_sounds += sounds.len();
        rows.push(DialogueRow { name, sounds });
    }

    // Every referenced sound is a clip in one player; a row's ▶ plays its
    // sound through it.
    let language_key = language.unwrap_or("");
    let mut clips: Vec<PlayerClip> = Vec::new();
    let mut clip_refs: Vec<(u32, String)> = Vec::new();
    let mut row_clips: Vec<Vec<Option<usize>>> = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let mut ids = Vec::new();
        for (sound_index, (group, path)) in row.sounds.iter().enumerate() {
            if &group.to_be_bytes() != b"snd!" {
                ids.push(None);
                continue;
            }
            ids.push(Some(clips.len()));
            clips.push(referenced_clip(
                format!("ref:{row_index}:{sound_index}:{path}:{language_key}"),
                Some(row.name.clone()),
                tag_path::name(path).to_owned(),
            ));
            clip_refs.push((*group, path.clone()));
        }
        row_clips.push(ids);
    }
    Some(DialogueModel { total, rows, total_sounds, clips, clip_refs, row_clips })
}

/// Cross-game-normalized overview of a `dialogue` (`udlg`) tag: one row per
/// vocalization with its identifier and referenced sound(s), each clickable to
/// open the sound tag. Reads whichever layout the game uses — the `sound`
/// reference sits directly on the vocalization (H2/H3/ODST) or nested under a
/// per-vocalization `stimuli` block (Reach/H4/H2A). Classic Halo CE has no
/// vocalization block (fixed per-context fields), so that is noted and the
/// field tree shown.
pub(in crate::app) fn draw_dialogue_summary(
    ui: &mut Ui,
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
) {
    let languages = language_choices(ui.ctx(), edit, None);
    let language = player_language(edit.game, edit.sound.language, &languages);
    let Some(model) = dialogue_model(ui, tag, edit, language) else {
        ui.label(
            RichText::new(
                "Classic Halo CE dialogue: fixed per-context sound references (no vocalization \
                 block). Edit them in the field tree below.",
            )
            .color(subtle_dark()),
        );
        ui.add_space(6.0);
        return;
    };
    let DialogueModel { total, rows, total_sounds, clips, clip_refs, row_clips } = &*model;
    let (total, total_sounds) = (*total, *total_sounds);

    let mut clicked = ReferencedSoundClick::default();
    let sounds = ReferencedSounds::of(edit, language);
    let mut play = |index: usize| {
        let (group, path) = &clip_refs[index];
        Some(sounds.start(*group, path))
    };
    egui::CollapsingHeader::new(
        RichText::new(format!(
            "Dialogue Overview ({total} vocalizations, {})",
            partial_count(total_sounds, "sounds", (total > DIALOGUE_MAX_ROWS).then_some("vocalizations").map(|rows| (DIALOGUE_MAX_ROWS, rows)))
        ))
        .strong()
        .color(text_dark()),
    )
    .id_salt("dialogue_overview")
    .default_open(true)
    .show(ui, |ui| {
        if clips.is_empty() {
            // Nothing to play: just the volume, language and status.
            ui.horizontal(|ui| draw_sound_output_controls(ui, edit, &languages));
            draw_sound_errors(ui, edit);
        } else {
            draw_clip_player(ui, None, edit, "dialogue", clips, &languages, &mut play);
            // Its player in sight keeps the mini player away, as a card's does.
            if ui.is_rect_visible(ui.min_rect()) {
                mini_player::mark_player_on_screen(ui.ctx());
            }
        }
        if total == 0 {
            ui.label(RichText::new("(no vocalizations)").color(subtle_dark()));
            return;
        }
        // The player stays in view; the table of every vocalization, which
        // runs to hundreds of rows, starts closed past 40.
        egui::CollapsingHeader::new(
            RichText::new(format!("Vocalizations ({total})")).color(text_dark()),
        )
        .id_salt("dialogue_vocalizations")
        .default_open(total <= 40)
        .show(ui, |ui| {
            crate::app::ScrollArea::vertical()
                .id_salt("dialogue_overview_scroll")
                .max_height(280.0)
                .show(ui, |ui| {
                    egui::Grid::new("dialogue_overview_grid")
                        .striped(true)
                        .num_columns(2)
                        .show(ui, |ui| {
                            for header in ["vocalization", "sound(s)"] {
                                ui.label(RichText::new(header).strong().color(subtle_dark()));
                            }

                            ui.end_row();
                            for (row, row_clips) in rows.iter().zip(row_clips.iter()) {
                                ui.label(RichText::new(&row.name).color(text_dark()));
                                let click = draw_referenced_sound_cell(
                                    ui,
                                    &row.sounds,
                                    Some(row_clips),
                                    sounds,
                                );
                                clicked.take_from(click);

                                ui.end_row();
                            }
                        });
                    if total > DIALOGUE_MAX_ROWS {
                        ui.label(
                            RichText::new(format!(
                                "… {} more vocalizations not shown",
                                total - DIALOGUE_MAX_ROWS
                            ))
                            .color(subtle_dark()),
                        );
                    }
                });
        });
    });
    clicked.apply(&ui.ctx().clone(), edit, "dialogue", clips, &mut play);
    ui.add_space(6.0);
}

/// A header count, saying when it covers only the rows listed: the overviews
/// stop building rows at their cap, and a full count beside a partial one
/// would read as covering the whole tag.
pub(super) fn partial_count(count: usize, noun: &str, first: Option<(usize, &str)>) -> String {
    match first {
        Some((shown, rows)) => format!("{count} {noun} in the first {shown} {rows}"),
        None => format!("{count} {noun}"),
    }
}
