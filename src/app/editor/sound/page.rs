//! The sound tag page: `draw_sound_player`.

use super::*;

/// What the sound player lists, read out of the tag: a Halo 4 tag's Wwise
/// events, a Halo 2 tag's per-language audio, and the permutation rows.
pub(super) struct SoundPlayerModel {
    events: Vec<(&'static str, String)>,
    h2: Option<H2Sound>,
    rows: Vec<SoundPermRow>,
}

/// The player's model for this document revision. Reading it walks every
/// pitch range and permutation (and a Halo 2 tag's whole language table), so
/// it is read once per revision and game and kept per tag, not every frame.
pub(super) fn sound_player_model(
    ui: &Ui,
    tag: &TagFile,
    edit: &FieldEditContext<'_>,
) -> std::sync::Arc<SoundPlayerModel> {
    type Cached = ((u64, u64), Option<GameId>, std::sync::Arc<SoundPlayerModel>);
    let id = egui::Id::unique(("sound_player_model", edit.tag_key));
    let stamp = (edit.document_revision, edit.game);
    if let Some((revision, game, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && (revision, game) == stamp
    {
        return model;
    }
    let events = h4_event_names(tag);
    let model = if events.is_empty() {
        let h2 = h2_sound_for_game(tag, edit.game);
        let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), edit.game);
        SoundPlayerModel { events, h2, rows }
    } else {
        SoundPlayerModel {
            events,
            h2: None,
            rows: Vec::new(),
        }
    };
    let model = std::sync::Arc::new(model);
    ui.data_mut(|data| data.insert_temp::<Cached>(id, (stamp.0, stamp.1, model.clone())));
    model
}

/// Audition panel for a `sound` (`snd!`) tag. Halo 3+ page the actual samples
/// out to the FMOD bank (`<game>/fmod/pc/*.fsb`) — the tag itself carries only
/// zeroed placeholder buffers — so the tag's pitch-range/permutation names are
/// listed and each plays by resolving its name against the opened banks;
/// Halo CE's and Halo 2's audio is read from the tag itself. Clicking
/// Play/Stop queues an action the app drains after rendering.
pub(in crate::app) fn draw_sound_player(
    ui: &mut Ui,
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
) {
    // Campaign Evolved: audio is reached through package imports, not the tag.
    // `Some` means this is a CE sound tag, whatever it resolved to — so the
    // fall-through below (which reads the Reach permutation table and plays it
    // out of an FMOD bank that does not exist here) must never be reached. It
    // rendered a working-looking player whose every button said "no source
    // loaded".
    if let Some(binding) = edit.ce_sound {
        if binding.is_empty() {
            draw_ce_unbound_note(ui);
        } else {
            // The binding is borrowed for the context's lifetime, not from
            // `edit` itself, so it passes as it is, uncopied.
            draw_ce_wwise_player(ui, binding, edit);
        }
        return;
    }
    let model = sound_player_model(ui, tag, edit);
    // Halo 4: Wwise event reference, no inline pitch-range audio.
    if !model.events.is_empty() {
        draw_wwise_event_player(ui, &model.events, edit);
        return;
    }
    let h2: &Option<H2Sound> = &model.h2;
    let rows: &Vec<SoundPermRow> = &model.rows;
    if rows.is_empty() {
        return;
    }
    // A Halo 2 tag plays the chosen language when it has it, else English;
    // the shared choice may be another game's language this tag never had.
    let chosen = edit.sound_language.map(str::to_owned);
    let missing_language = h2
        .as_ref()
        .zip(chosen.as_deref())
        .filter(|(h2, language)| !h2.has_language(language))
        .map(|(_, language)| language.to_owned());
    let mut language = if missing_language.is_some() {
        None
    } else {
        chosen.as_deref()
    };
    // The raw-passthrough toggle is only meaningful for CE Ogg-format tags
    // (writing the verbatim stream as `.ogg`); ADPCM/PCM tags must decode to WAV.
    let has_inline_ogg = rows.iter().any(|row| {
        matches!(
            row.kind,
            RowKind::InlinePermutation {
                codec: super::audio::InlineCodec::OggVorbis,
                ..
            }
        )
    });
    // Loose `.sound` file path (for the reimport data\ layout + tool tag path).
    let abs_tag_path = file_key_path(edit.tag_key).map(std::path::Path::to_path_buf);
    // This tag's rel path (e.g. `sound\dialog\...\ambush`) + whether it spans
    // multiple pitch ranges — both feed the FMOD subsound id hash.
    let sound_rel = abs_tag_path
        .as_deref()
        .zip(edit.tags_root)
        .and_then(|(abs, root)| sound_tag_rel(abs, root));
    let shared_fmod_audio = sound_audio_is_shared(tag, edit.game);
    if shared_fmod_audio {
        language = None;
    }
    // A single-stream classic sound (CE, or Halo 2 without its language
    // table) has no languages to pick from; the full Halo 2 list, which
    // dialogue and looping players offer for the sounds they reference, would
    // only offer choices that change nothing.
    let languages = if shared_fmod_audio || is_unlocalized_classic(edit.game, h2.is_some()) {
        Vec::new()
    } else {
        language_choices(ui.ctx(), edit, h2.as_ref())
    };
    let multi_pr = rows_span_multiple_pitch_ranges(rows);
    let source = RowSource {
        h2: h2.as_ref(),
        language,
        sound_rel: sound_rel.as_deref(),
        multi_pr,
    };
    // A lone `|default|` pitch range is just the container; name ranges only
    // when there's more than one, or the one there is was named.
    let show_pitch_ranges = multi_pr
        || rows
            .first()
            .is_some_and(|row| !is_default_pitch_range(&row.pitch_range));
    let localized = h2.as_ref().is_some_and(|h2| h2.languages.len() > 1)
        || (is_fmod_language_game(edit.game) && !shared_fmod_audio);
    let language_name = language_label(language.unwrap_or(H2_DEFAULT_LANGUAGE));

    let title = if languages.is_empty() { "Sound Player" } else { "" };
    sound_card(ui, title, "", |ui, header| {
        let clips: Vec<PlayerClip> = rows
            .iter()
            .map(|row| PlayerClip {
                // The language is part of what plays, so a language change is a
                // different clip rather than the loaded one.
                id: format!(
                    "{}:{}:{}",
                    row.pr_index,
                    row.perm_index,
                    language.unwrap_or("")
                ),
                name: row.name.clone(),
                group: show_pitch_ranges.then(|| format!("pitch range: {}", row.pitch_range)),
                duration: row_duration(row, source).0,
            })
            .collect();
        let tags_root = edit.tags_root;
        let selected = draw_clip_player(ui, header, edit, "sound", &clips, &languages, &mut |index| {
            row_play_action(tag, &rows[index], source, tags_root).map(ClipPlay::Action)
        });
        let row = &rows[selected];
        if let Some(missing) = &missing_language {
            ui.label(
                RichText::new(format!(
                    "{} isn't in this tag \u{2014} playing English.",
                    language_label(missing)
                ))
                .color(subtle_dark()),
            );
        }

        // Extract. The CE raw-ogg toggle persists per tag. (Reimport is left
        // to the user via the game's tool.exe.)
        let raw_ce_id = ui.make_persistent_id(("sound_raw_ce", edit.tag_key));
        let mut raw_ce = ui.data(|d| d.get_temp::<bool>(raw_ce_id)).unwrap_or(false);
        let data_language = |language: Option<&str>| {
            extract_data_language(h2.is_some(), language).map(str::to_owned)
        };
        let base_for = |language: Option<&str>| {
            abs_tag_path
                .as_deref()
                .zip(edit.kit_layout)
                .and_then(|(tag_path, layout)| {
                    reimport_base_dir_lang(layout, tag_path, data_language(language).as_deref())
                })
        };
        let extract_base = base_for(if shared_fmod_audio || is_unlocalized_classic(edit.game, h2.is_some()) {
            None
        } else if h2.is_some() {
            language
        } else {
            edit.sound_language
        });
        let format_note = sound_format_note(edit.game);
        let missing_count = rows
            .iter()
            .filter(|row| row_duration(row, source).1)
            .count();
        let (_, fallback) = row_duration(row, source);
        // The footer: About, what the sound is, then extracting it.
        sound_card_footer(ui, |ui| {
            if icon_button(ui, ButtonIcon::About, "About the Sound Player", true, text_dark())
                .clicked()
            {
                edit.sound_help_requested = true;
            }
            draw_sound_format_line(ui, tag, rows, source);
            if fallback {
                sound_footer_divider(ui);
                ui.label(
                    RichText::new(format!("no {language_name} \u{00B7} plays English"))
                        .color(ui.visuals().warn_fg_color),
                );
            }
            if let Some(gain) = row.gain_db.filter(|gain| gain.abs() >= 0.05) {
                sound_footer_divider(ui);
                ui.label(RichText::new(format!("gain {gain:+.1} dB")).color(subtle_dark()));
            }
            if let Some(skip) = row.skip_fraction.filter(|skip| *skip > 0.0) {
                sound_footer_divider(ui);
                ui.label(RichText::new(format!("skip {:.0}%", skip * 100.0)).color(subtle_dark()))
                    .on_hover_text("Fraction of requests for this permutation that are ignored");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right to left: the selected permutation's own, then every one.
                if icon_text_button(ui, ButtonIcon::Export, format!("Extract {}", row.name), true)
                    .on_hover_text(format!(
                        "Extract this permutation to a file\n{}",
                        row_details(row, h2.as_ref())
                    ))
                    .clicked()
                {
                    let ext = row_extract_ext(&row.kind, raw_ce);
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Extract permutation")
                        .set_file_name(format!("{}.{ext}", sanitize_component(&row.name)))
                        .save_file()
                        && let Some(item_source) = row_extract_source(tag, row, source, raw_ce, false)
                    {
                        *edit.sound_extract_request = Some(ExtractRequest {
                            skipped: 0,
                            items: vec![ExtractItem {
                                out_path: path,
                                source: item_source,
                            }],
                            tags_root: edit.tags_root.map(std::path::Path::to_path_buf),
                            label: row.name.clone(),
                        });
                    }
                }
                if let Some(h2) = h2.as_ref().filter(|_| localized) {
                    let all_hover = if extract_base.is_some() {
                        format!(
                            "Extract all {} languages: English to data\\\u{2026}, the others to \
                             data_<language>\\\u{2026}",
                            h2.languages.len()
                        )
                    } else {
                        format!(
                            "Choose a folder and extract all {} languages, one subfolder each",
                            h2.languages.len()
                        )
                    };
                    if icon_text_button(ui, ButtonIcon::Export, "Extract All Languages", true)
                        .on_hover_text(all_hover)
                        .clicked()
                    {
                        // Loose tags extract beside the kit's data roots; anywhere
                        // else, into one chosen folder with a subfolder per language.
                        let picked = if extract_base.is_some() {
                            None
                        } else {
                            rfd::FileDialog::new()
                                .set_title("Extract every language")
                                .pick_folder()
                        };
                        if extract_base.is_some() || picked.is_some() {
                            let mut items = Vec::new();
                            for each in &h2.languages {
                                let base = match &picked {
                                    Some(folder) => Some(folder.join(each)),
                                    None => base_for(Some(each)),
                                };
                                let Some(base) = base else {
                                    continue;
                                };
                                let each_source = RowSource {
                                    language: Some(each),
                                    ..source
                                };
                                items.extend(build_extract_items(
                                    tag,
                                    rows,
                                    each_source,
                                    &base,
                                    false,
                                ));
                            }
                            *edit.sound_extract_request = Some(ExtractRequest {
                                skipped: 0,
                                items,
                                tags_root: edit.tags_root.map(std::path::Path::to_path_buf),
                                label: "all languages".to_owned(),
                            });
                        }
                    }
                }
                let mut extract_hover = match &extract_base {
                    Some(dir) => format!("Extract every permutation to {}", dir.display()),
                    None => "Choose a folder and extract every permutation".to_owned(),
                };
                if missing_count > 0 {
                    let _ = write!(extract_hover, "\n{missing_count} permutation(s) have no {language_name} audio and are skipped");
                }
                if !format_note.is_empty() {
                    let _ = write!(extract_hover, "\nFor tool.exe reimport: {format_note}");
                }
                let extract_label = if localized {
                    format!("Extract All ({language_name})")
                } else {
                    "Extract All".to_owned()
                };
                if icon_text_button(ui, ButtonIcon::Export, extract_label, true)
                    .on_hover_text(extract_hover)
                    .clicked()
                {
                    let base = extract_base.clone().or_else(|| {
                        rfd::FileDialog::new()
                            .set_title("Extract sound permutations")
                            .pick_folder()
                    });
                    if let Some(base) = base {
                        let items = build_extract_items(tag, rows, source, &base, raw_ce);
                        let label = base
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "sound".to_owned());
                        *edit.sound_extract_request = Some(ExtractRequest {
                            skipped: 0,
                            items,
                            tags_root: edit.tags_root.map(std::path::Path::to_path_buf),
                            label,
                        });
                    }
                }
                if has_inline_ogg {
                    ui.baboon_checkbox(&mut raw_ce, "raw .ogg").on_hover_text(
                        "Extract CE audio as the tag's original Ogg stream (lossless) \
                         instead of decoding to WAV",
                    );
                }
            });
        });
        ui.data_mut(|d| d.insert_temp(raw_ce_id, raw_ce));
    });
    ui.add_space(6.0);
}
