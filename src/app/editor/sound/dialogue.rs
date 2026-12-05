//! The dialogue summary: its rows, referenced sounds and their players.

use super::*;

pub(in crate::app) fn is_dialogue_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"udlg"
}

/// Whether a stored field name, cleaned of its markup, contains `needle`
/// whatever the letter case. The sound views look fields up this way for
/// every row they draw, so it borrows rather than building lowercase copies.
pub(super) fn clean_name_contains(name: &str, needle: &str) -> bool {
    crate::app::browser::contains_ignore_ascii_case(&blam_tags::clean_field_name(name), needle)
}

/// First block field whose cleaned name contains `needle` (lowercased).
pub(in crate::app::editor) fn find_block_field<'a>(element: &TagStruct<'a>, needle: &str) -> Option<TagBlock<'a>> {
    element.field_names().find_map(|name| {
        if clean_name_contains(name, needle) {
            element.field(name).and_then(|field| field.as_block())
        } else {
            None
        }
    })
}

/// First field whose cleaned name contains `needle` (lowercased).
pub(in crate::app::editor) fn find_field_name_containing<'a>(
    element: &TagStruct<'a>,
    needle: &str,
) -> Option<&'a str> {
    element
        .field_names()
        .find(|name| clean_name_contains(name, needle))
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

/// Load a referenced `.sound` tag (from a dialogue or looping container) so its
/// audio can be auditioned/extracted like the primary tag. Classic-aware.
pub(super) fn load_referenced_sound(
    game: Option<GameId>,
    tags_root: Option<&std::path::Path>,
    definitions_root: Option<&std::path::Path>,
    rel_path: &str,
    group: u32,
) -> Result<(TagFile, std::path::PathBuf), String> {
    let tags_root = tags_root.ok_or("There is no tags folder to read it from.")?;
    let abs = blam_tags::paths::resolve_tag_path(tags_root, rel_path, "sound");
    let tag = crate::core::source::read_tag_at_path(&abs, game, definitions_root, group)
        .map_err(|error| error.to_string())?;
    Ok((tag, abs))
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

/// The play action for the first playable unit of a (referenced) sound tag:
/// a Wwise event (H4) or the first pitch-range permutation. `sound_rel` is the
/// referenced tag's rel path, used to compute the FMOD subsound id.
pub(super) fn referenced_sound_play_action(
    tag: &TagFile,
    game: Option<GameId>,
    sound_rel: Option<&str>,
    language: Option<&str>,
    tags_root: Option<&std::path::Path>,
) -> Option<super::audio::SoundAction> {
    if let Some((_, name)) = h4_event_names(tag).into_iter().next() {
        return Some(super::audio::SoundAction::PlayEvent {
            event_name: name.clone(),
            label: name,
            tags_root: tags_root.map(std::path::Path::to_path_buf),
        });
    }

    let h2 = h2_sound_for_game(tag, game);
    let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), game);
    let source = RowSource {
        h2: h2.as_ref(),
        language: language_for(h2.as_ref(), language),
        sound_rel,
        multi_pr: rows_span_multiple_pitch_ranges(&rows),
    };
    rows.first()
        .and_then(|row| row_play_action(tag, row, source, tags_root))
}

/// Extract items for a whole (referenced) sound tag under `base` — Wwise events
/// or pitch-range permutations, matching the primary extractor's layout.
/// `sound_rel` is the referenced tag's rel path (for the FMOD subsound id).
pub(super) fn referenced_sound_extract_items(
    tag: &TagFile,
    game: Option<GameId>,
    base: &std::path::Path,
    sound_rel: Option<&str>,
    language: Option<&str>,
) -> Vec<ExtractItem> {
    let events = h4_event_names(tag);
    if !events.is_empty() {
        return events
            .iter()
            .map(|(_, name)| ExtractItem {
                out_path: base.join(format!("{}.wav", sanitize_component(name))),
                source: ExtractSource::Event {
                    name: name.clone(),
                    language: language.map(str::to_owned),
                },
            })
            .collect();
    }
    let h2 = h2_sound_for_game(tag, game);
    let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), game);
    let source = RowSource {
        h2: h2.as_ref(),
        language: language_for(h2.as_ref(), language),
        sound_rel,
        multi_pr: false,
    };
    build_extract_items(tag, &rows, source, base, false)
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

/// How a referenced sound plays: its tag's first permutation (or Halo 4
/// event), loaded from the tags folder — or, on a Campaign Evolved mount, a
/// reference the app resolves to the tag's Wwise media.
#[allow(clippy::too_many_arguments)]
pub(super) fn referenced_clip_play(
    group: u32,
    path: &str,
    game: Option<GameId>,
    tags_root: Option<&std::path::Path>,
    definitions_root: Option<&std::path::Path>,
    language: Option<&str>,
    container_source: bool,
) -> Option<ClipPlay> {
    let label = tag_path::name(path).to_owned();
    if container_source {
        return Some(ClipPlay::CeRef(CeSoundRefRequest {
            start: None,
            group_tag: group,
            reference: path.to_owned(),
            label,
            extract: false,
            clip: None,
            preview: false,
        }));
    }
    // Listing a clip reads nothing: the referenced tag is read from disk only
    // when the clip is played, previewed or skipped to.
    let tags_root = tags_root?.to_path_buf();
    let definitions_root = definitions_root.map(std::path::Path::to_path_buf);
    let path = path.to_owned();
    let language = language.map(str::to_owned);
    Some(ClipPlay::Deferred(std::sync::Arc::new(move || {
        let (sound, _) = load_referenced_sound(
            game,
            Some(tags_root.as_path()),
            definitions_root.as_deref(),
            &path,
            group,
        )
        .ok()?;
        referenced_sound_play_action(
            &sound,
            game,
            Some(&path),
            language.as_deref(),
            Some(tags_root.as_path()),
        )
    })))
}

/// What a click on a referenced-sound row produced. A container source can only
/// yield `ce_ref`: the referenced tag holds no samples, so the app resolves its
/// Wwise binding after the frame.
#[derive(Default)]
pub(super) struct ReferencedSoundClick {
    pub(super) open: Option<OpenTagRequest>,
    /// A row's ▶: the player clip to select and play.
    pub(super) select: Option<usize>,
    pub(super) extract: Option<ExtractRequest>,
    pub(super) ce_ref: Option<CeSoundRefRequest>,
    /// Why a press did nothing (the referenced tag would not read), for the
    /// status line.
    pub(super) status: Option<String>,
}

impl ReferencedSoundClick {
    /// Fold another row's click into this one. Only one button can be pressed
    /// per frame, so a later row's `Some` simply wins.
    fn take_from(&mut self, other: Self) {
        self.open = other.open.or(self.open.take());
        self.select = other.select.or(self.select.take());
        self.extract = other.extract.or(self.extract.take());
        self.ce_ref = other.ce_ref.or(self.ce_ref.take());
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
        play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
    ) {
        if self.open.is_some() {
            *edit.open_request = self.open;
        }
        if let Some(index) = self.select {
            play_clip_now(ctx, edit, id_salt, clips, index, play);
        }
        if self.extract.is_some() {
            *edit.sound_extract_request = self.extract;
        }
        if self.ce_ref.is_some() {
            *edit.ce_sound_ref_request = self.ce_ref;
        }
        if let Some(status) = self.status
            && let Some(line) = edit.status.as_deref_mut()
        {
            *line = status;
        }
    }
}

/// Render a set of `.sound` refs with a ▶ Play, ⬇ Extract, and the clickable
/// open-label per ref. Shared by the dialogue and sound_looping players; kept out
/// of `edit` so the grid closure needn't borrow it mutably.
///
/// `clips[i]` is the player clip ref `i` plays as; ▶ selects and plays it in
/// the player. Without `clips` there is no ▶ (the player already has one).
///
/// `container_source` marks a Campaign Evolved mount, where there is no tags
/// root to load the referenced tag from — and nothing worth loading if there
/// were, since CE sound tags carry no samples.
#[allow(clippy::too_many_arguments)] // copies out of `edit`, so the grid closure needn't borrow it
pub(super) fn draw_referenced_sound_cell(
    ui: &mut Ui,
    refs: &[(u32, String)],
    clips: Option<&[Option<usize>]>,
    game: Option<GameId>,
    tags_root: Option<&std::path::Path>,
    kit_layout: Option<&KitLayout>,
    definitions_root: Option<&std::path::Path>,
    language: Option<&str>,
    container_source: bool,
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
                let label = tag_path::name(path).to_owned();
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
                        .on_hover_text(if container_source {
                            "Extract this referenced sound's permutations to a folder"
                        } else {
                            "Extract this referenced sound to its data\\ folder"
                        })
                        .clicked()
                {
                    if container_source {
                        click.ce_ref = Some(CeSoundRefRequest {
                            start: None,
                            group_tag: *group,
                            reference: path.clone(),
                            label,
                            extract: true,
                            clip: None,
                            preview: false,
                        });
                    } else {
                        // A press that can't extract says why, rather than
                        // doing nothing.
                        match load_referenced_sound(game, tags_root, definitions_root, path, *group) {
                            Ok((sound, abs)) => {
                                let (bank_language, folder) =
                                    referenced_sound_languages(&sound, game, language);
                                match kit_layout.and_then(|layout| reimport_base_dir_lang(layout, &abs, folder)) {
                                    Some(base) => {
                                        let items = referenced_sound_extract_items(
                                            &sound,
                                            game,
                                            &base,
                                            Some(path.as_str()),
                                            bank_language,
                                        );
                                        click.extract = Some(ExtractRequest {
                                            skipped: 0,
                                            items,
                                            tags_root: tags_root.map(std::path::Path::to_path_buf),
                                            label,
                                        });
                                    }
                                    None => {
                                        click.status = Some(format!(
                                            "Can't extract {path}: there is no kit data folder to extract it to."
                                        ));
                                    }
                                }
                            }
                            Err(error) => click.status = Some(format!("Can't extract {path}: {error}")),
                        }
                    }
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
pub(super) fn dialogue_model(ui: &Ui, tag: &TagFile, edit: &FieldEditContext<'_>) -> Option<std::sync::Arc<DialogueModel>> {
    type Cached = ((u64, u64), Option<String>, Option<std::sync::Arc<DialogueModel>>);
    let id = egui::Id::unique(("dialogue_model", edit.tag_key));
    let cacheable = edit.document_revision != (0, 0);
    if cacheable
        && let Some((revision, language, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && revision == edit.document_revision
        && language.as_deref() == edit.sound_language
    {
        return model;
    }
    let model = build_dialogue_model(tag, edit.sound_language).map(std::sync::Arc::new);
    if cacheable {
        let language = edit.sound_language.map(str::to_owned);
        ui.data_mut(|data| data.insert_temp::<Cached>(id, (edit.document_revision, language, model.clone())));
    }
    model
}

/// [`dialogue_model`], built from the tag.
pub(super) fn build_dialogue_model(tag: &TagFile, language: Option<&str>) -> Option<DialogueModel> {
    let root = tag.root();
    let vocalizations = find_block_field(&root, "vocali")?;
    let total = vocalizations.len();
    let mut rows: Vec<DialogueRow> = Vec::new();
    let mut total_sounds = 0usize;
    for index in 0..total.min(DIALOGUE_MAX_ROWS) {
        let Some(vocal) = vocalizations.element(index) else {
            continue;
        };
        let name = find_field_name_containing(&vocal, "vocali")
            .and_then(|full| read_name_text(&vocal, full))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("#{index}"));
        let mut sounds = Vec::new();
        // Direct: a `sound` reference on the vocalization itself.
        if let Some(reference) = find_full_field_name(&vocal, "sound")
            .and_then(|full| vocal.read_tag_ref_with_group(full))
        {
            sounds.push(reference);
        }
        // Nested: each `stimuli` element carries its own `sound` reference.
        if let Some(stimuli) = find_block_field(&vocal, "stimul") {
            for stimulus_index in 0..stimuli.len() {
                if let Some(reference) = stimuli.element(stimulus_index).and_then(|stimulus| {
                    find_full_field_name(&stimulus, "sound")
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
    let Some(model) = dialogue_model(ui, tag, edit) else {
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
    // Copies so the grid closure needn't borrow `edit`.
    let game = edit.game;
    let tags_root = edit.tags_root;
    let kit_layout = edit.kit_layout;
    let defs = edit.definitions_root;
    let language = edit.sound_language;
    let container_source = edit.ce_paks_root.is_some();
    let languages = language_choices(ui.ctx(), edit, None);
    let mut play = |index: usize| {
        let (group, path) = &clip_refs[index];
        referenced_clip_play(
            *group,
            path,
            game,
            tags_root,
            defs,
            language,
            container_source,
        )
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
            ui.horizontal(|ui| draw_sound_output_controls(ui, edit, &languages, true));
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
                                    game,
                                    tags_root,
                                    kit_layout,
                                    defs,
                                    language,
                                    container_source,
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
