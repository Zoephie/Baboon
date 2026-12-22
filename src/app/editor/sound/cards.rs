//! The sound cards: Wwise and CE players, the card frame and the format line.

use super::*;

/// Whether an FMOD game's `sound` lives only in the shared, unlocalized bank
/// (`sfx.fsb`): then no language applies to its streams or its files. The
/// main player, the browser and the referenced-sound paths all ask this one
/// question, so a tag extracts to the same place from each.
pub(super) fn sound_audio_is_shared(sound: &TagFile, game: Option<GameId>) -> bool {
    sound_bank_role(sound, game) == Some(blam_tags::audio::banks::BankRole::Shared)
}

/// Per-game one-line note on the format `tool.exe` requires when reimporting the
/// extracted files (RE-verified from each tool binary). Empty for Wwise games.
pub(super) fn sound_format_note(game: Option<GameId>) -> &'static str {
    match game {
        Some(GameId::HaloCe) => "16-bit WAV, 22050 or 44100 Hz, mono/stereo",
        Some(GameId::Halo2) => "16-bit WAV, 22050/32000/44100/48000 Hz (resampled), mono/stereo",
        Some(GameId::Halo3) | Some(GameId::Halo3Odst) | Some(GameId::HaloReach) => {
            "16-bit WAV, 48000 Hz, mono/stereo"
        }
        _ => "",
    }
}

/// Why a tag that speaks a voice from outside plays nothing.
const NO_VOICE_ROWS: &str = "No usable external voice rows in this tag.";

/// Render the Wwise event player, listing either named events or the
/// external event's usable authored voice variants.
pub(super) fn draw_wwise_event_player(
    ui: &mut Ui,
    choices: &[WwiseAudition],
    edit: &mut FieldEditContext<'_>,
) {
    let languages = language_choices(ui.ctx(), edit, None);
    let title = if languages.is_empty() { "Sound Player" } else { "" };
    sound_card(ui, title, "", |ui, header| {
        let selected_language = player_language(edit.game, edit.sound.language, &languages);
        let language = selected_language.unwrap_or("");
        let clips: Vec<_> = choices.iter().enumerate()
            .map(|(index, choice)| match choice {
                WwiseAudition::Event { field, name } => PlayerClip {
                    id: format!("event:{index}:{name}:{language}"),
                    name: name.clone(),
                    group: (choices.len() > 1).then(|| (*field).to_owned()),
                    duration: None,
                },
                WwiseAudition::External { event_name, binding: Some(binding) } => {
                    let file = binding.voice_path.rsplit(['\\', '/']).next().unwrap_or(&binding.voice_path);
                    PlayerClip {
                        id: format!("external:0:{event_name}:{}:{}:{language}", binding.variant, binding.file_id),
                        name: format!("Variant {} — {file}", binding.variant + 1),
                        group: Some(format!("Event: {event_name}")),
                        duration: None,
                    }
                }
                WwiseAudition::External { event_name, binding: None } => PlayerClip {
                    id: format!("external:missing:{event_name}:{language}"),
                    name: event_name.clone(),
                    group: None,
                    duration: None,
                },
            })
            .collect();
        let place = ClipPlace::of(edit, selected_language);
        let selected =
            draw_clip_player(ui, header, edit, "wwise_event", &clips, &languages, &mut |index| {
                let source = choices[index].clip(place).unwrap_or_else(|| ClipSource::Nothing(Arc::from(NO_VOICE_ROWS)));
                Some(ClipStart { source, label: clips[index].name.clone() })
            });
        ui.label(
            RichText::new(
                "Wwise-authored \u{2014} audio lives in sound\\pc\\*.pck; \
                 extract-only (no tool.exe reimport).",
            )
            .color(subtle_dark()),
        );
        let choice = &choices[selected];
        let (button, detail, tooltip, title) = match choice {
            WwiseAudition::Event { field, name } => (
                name.as_str(),
                *field,
                "Extract this event to WAV",
                "Extract Wwise event",
            ),
            WwiseAudition::External { binding: Some(binding), .. } => (
                "Extract",
                binding.voice_path.as_str(),
                "Extract this voice variant to WAV",
                "Extract Wwise voice variant",
            ),
            WwiseAudition::External { binding: None, .. } => {
                ui.label(NO_VOICE_ROWS);
                return;
            }
        };
        ui.horizontal(|ui| {
            if icon_text_button(ui, ButtonIcon::Export, button, true)
                .on_hover_text(tooltip)
                .clicked()
                && let Some(mut item) = choice.extract_item(Path::new(""), place)
                && let Some(path) = rfd::FileDialog::new()
                    .set_title(title)
                    .set_file_name(item.out_path.to_string_lossy())
                    .save_file()
            {
                item.out_path = path;
                edit.out.sound_extract_request =
                    Some(sound_extract_request(vec![item], clips[selected].name.clone()));
            }
            ui.label(RichText::new(detail).color(subtle_dark()));
        });
    });
}

/// A sound card's footer: a band along the card's foot, edge to edge, its
/// contents in one row, as the Model Preview's stats footer has them.
pub(super) fn sound_card_footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    const HEIGHT: f32 = 36.0;
    // The card body's inner margin, which the band runs out over.
    const MARGIN: f32 = 8.0;
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT - MARGIN), Sense::hover());
    let band = egui::Rect::from_min_max(
        rect.min - Vec2::new(MARGIN, 0.0),
        rect.max + Vec2::splat(MARGIN),
    );
    ui.painter().rect_filled(
        band,
        egui::CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 },
        foundation_section_bar(),
    );
    ui.painter().hline(band.x_range(), band.top(), egui::Stroke::new(1.0_f32, crate::app::ui_kit::style::foundation_group_edge()));
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(band.shrink(6.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    footer.spacing_mut().item_spacing.x = 8.0;
    add(&mut footer);
}

/// A sound tag's player, boxed as the Model Preview's Animation Player is:
/// `title` in the header bar with `note` at its right, `body` under it.
/// `body` is given the header's room after the title, where the player puts
/// its clip picker.
pub(super) fn sound_card(ui: &mut Ui, title: &str, note: &str, body: impl FnOnce(&mut Ui, Option<egui::Rect>)) {
    let mut body = Some(body);
    let mut header = None;
    // A player's controls take two header rows below this width; a card
    // with a note has no controls in its header.
    let wrap = note.is_empty().then_some(SOUND_HEADER_WRAP_WIDTH);
    crate::app::model_preview::draw_model_preview_section_with_header_wrap(
        ui,
        crate::app::model_preview::SectionKind::of_title(title),
        title,
        None,
        wrap,
        |ui, part| match part {
            crate::app::model_preview::ModelPreviewSectionPart::Header => {
                header = Some(ui.max_rect());
                if !note.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(note).color(subtle_dark()));
                    });
                }
            }
            crate::app::model_preview::ModelPreviewSectionPart::Body => {
                if let Some(body) = body.take() {
                    ui.push_id(title, |ui| body(ui, header));
                }
                // Any of the card in sight keeps the mini player away.
                let card = header.map_or(ui.min_rect(), |header| header.union(ui.min_rect()));
                if ui.is_rect_visible(card) {
                    mini_player::mark_player_on_screen(ui.ctx());
                }
            }
        },
    );
}

/// Stand-in for a Campaign Evolved `sound` tag that reaches no Wwise event.
///
/// About a tenth of the game's sound tags are like this — Reach metadata kept
/// for the simulation with no audio asset behind them. Saying so is the whole
/// point: the alternative is a player that looks playable and never is.
pub(super) fn draw_ce_unbound_note(ui: &mut Ui) {
    sound_card(ui, "Sound Player", "no audio bound", |ui, _| {
            ui.label(
                RichText::new(
                    "This tag's permutation table is inherited Reach metadata. Campaign \
                 Evolved plays audio through Wwise, and no event is wired to this tag, \
                 so there is nothing to audition or extract.",
                )
                .color(subtle_dark()),
            );
        });
    ui.add_space(6.0);
}

/// Stand-in for a Campaign Evolved `sound` tag while a worker looks for the
/// Wwise events its package leads to, which can take a second for the first
/// tag of a source.
pub(super) fn draw_ce_resolving_note(ui: &mut Ui) {
    sound_card(ui, "Sound Player", "finding its audio", |ui, _| {
        ui.label(
            RichText::new("Looking for the Wwise events this tag plays in the game's packages\u{2026}")
                .color(subtle_dark()),
        );
    });
    ui.add_space(6.0);
}

/// Render the Campaign Evolved player.
///
/// CE `sound` tags hold no sample data and — unlike Halo 4 — name no event
/// either, so there is nothing in the tag to play from. The rows here come from
/// the binding the app already resolved by walking the tag's package
/// imports out to its Wwise event(s); each row is one `.wem` permutation.
pub(super) fn draw_ce_wwise_player(
    ui: &mut Ui,
    binding: &crate::core::source::ce_audio::CeSoundBinding,
    edit: &mut FieldEditContext<'_>,
) {
    let languages = binding.languages();
    let localized = !(languages.len() == 1 && languages[0].eq_ignore_ascii_case("SFX"));
    // The global selector is shared with every other game's player, so it may
    // hold a language this tag doesn't carry (or nothing at all). Let the
    // binding pick what it can actually show.
    let selected = binding.language_to_show(edit.sound.language);
    let media = binding.media_for_language(&selected);

    let language_picker = language_choices(ui.ctx(), edit, None);
    let title = if language_picker.is_empty() { "Sound Player" } else { "" };
    sound_card(ui, title, "", |ui, header| {
        if media.is_empty() {
            ui.label(RichText::new("(no media in this language)").color(subtle_dark()));
            return;
        }
        // Name the event each file plays for only when there is more than one.
        let grouped = media.iter().any(|m| m.event_name != media[0].event_name);
        let clips: Vec<PlayerClip> = media
            .iter()
            .enumerate()
            .map(|(index, m)| PlayerClip {
                id: format!("ce:{selected}:{index}:{}", m.source_name),
                name: m.display_name(),
                group: grouped.then(|| m.event_name.clone()),
                duration: None,
            })
            .collect();
        // A row is a file's place among those of the language shown, so its
        // source asks in that language too, whatever the picker says.
        let sounds = edit.sound.ce_sounds;
        let tag = page_sound(edit, None);
        let row_source = |row: usize| match (sounds, &tag) {
            (Some(sounds), Some(tag)) => ClipSource::CampaignEvolved {
                sounds: sounds.clone(),
                tag: tag.clone(),
                language: Some(Arc::from(selected.as_str())),
                row,
            },
            _ => ClipSource::Nothing(Arc::from(NO_SOURCE)),
        };
        let chosen = draw_clip_player(
            ui,
            header,
            edit,
            "ce_media",
            &clips,
            &language_picker,
            &mut |index| Some(ClipStart { source: row_source(index), label: media[index].display_name() }),
        );
        ui.label(
            RichText::new(if localized {
                "Wwise-authored \u{2014} localized voice; media lives in the \
                 language pak chunks. Extract-only."
            } else {
                "Wwise-authored \u{2014} the tag carries no samples; media lives \
                 in the pak chunks. Extract-only."
            })
            .color(subtle_dark()),
        );
        if localized {
            ui.label(
                RichText::new(format!(
                    "languages: {}  (showing {selected})",
                    languages.join(", ")
                ))
                .color(subtle_dark()),
            );
        }

        // The selected file, then the whole tag. CE media is addressed
        // directly in the pak set, so unlike the Halo 4 event player this
        // needs no prior playback.
        let m = media[chosen];
        ui.horizontal_wrapped(|ui| {
            if icon_text_button(ui, ButtonIcon::Export, "Extract All", true)
                .on_hover_text("Extract every permutation of this language to WAV")
                .clicked()
                && let Some(base) = rfd::FileDialog::new()
                    .set_title("Extract Wwise media")
                    .pick_folder()
            {
                let label = folder_label(&base);
                let sounds = vec![ExtractSound { sound: row_source(0), folder: ExtractFolder::Chosen(base) }];
                edit.out.sound_extract_request = Some(ExtractRequest { sounds, label, ..Default::default() });
            }

            if icon_text_button(ui, ButtonIcon::Export, m.display_name(), true)
                .on_hover_text(format!(
                    "Extract this permutation to WAV\n{}",
                    m.source_name
                ))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Extract Wwise media")
                    .set_file_name(format!("{}.wav", sanitize_component(&m.display_name())))
                    .save_file()
            {
                let item = ExtractItem { out_path: path, source: ExtractSource::Clip(row_source(chosen)) };
                edit.out.sound_extract_request = Some(sound_extract_request(vec![item], m.display_name()));
            }
            ui.label(RichText::new(&m.event_name).color(subtle_dark()));
            ui.label(RichText::new(m.location_label()).color(subtle_dark()));
        });
    });
}

/// `1` → `mono`, `2` → `stereo`, `4` → `quad`.
pub(super) fn channel_label(channels: u16) -> String {
    match channels {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        4 => "quad".to_owned(),
        6 => "5.1".to_owned(),
        n => format!("{n} channels"),
    }
}

/// The codec's name; for a `compression` with no decoder, that name marked
/// unsupported.
pub(super) fn codec_label(codec: Option<InlineCodec>, compression: &str) -> String {
    match codec {
        Some(InlineCodec::OggVorbis) => "ogg vorbis".to_owned(),
        Some(InlineCodec::Opus) => "opus".to_owned(),
        Some(InlineCodec::XboxAdpcm) => "xbox adpcm".to_owned(),
        Some(InlineCodec::Pcm { .. }) => "pcm".to_owned(),
        None => format!("{compression} (unsupported)"),
    }
}

/// Why a legacy entry's rate is shown as inferred.
pub(super) const INFERRED_RATE_HOVER: &str = "Legacy Xbox audio. The tag doesn't record this language's sample \
     rate (the tool writes every language at the tag's rate; this one predates that), so it is \
     recovered from the lip-sync mouth data, which runs at the same pace in every language.";

/// The audio a row plays for `language`, as `(duration, fell back to English)`.
pub(super) fn row_duration(row: &SoundPermRow, source: RowSource<'_>) -> (Option<f64>, bool) {
    match &row.kind {
        RowKind::Bank(_) => (None, false),
        RowKind::InlinePermutation {
            codec,
            channels,
            sample_rate,
            ..
        } => (
            codec.and_then(|codec| fixed_rate_duration(codec, row.inline_bytes, *channels, *sample_rate)),
            false,
        ),
        RowKind::InlineH2 { lpi } => {
            let Some((entry, fallback)) =
                source.h2.and_then(|h2| h2.entry_for(*lpi, source.place.language))
            else {
                return (None, false);
            };
            (source.h2.and_then(|h2| h2.duration_secs(entry)), fallback)
        }
    }
}

/// Everything a row holds, for its hover: every Halo 2 language with its codec,
/// rate, length and size, or the permutation's own format.
pub(super) fn row_details(row: &SoundPermRow, h2: Option<&H2Sound>) -> String {
    match &row.kind {
        RowKind::Bank(_) => format!("{}\nplays from the FMOD sound bank", row.name),
        RowKind::InlinePermutation {
            codec,
            channels,
            sample_rate,
            compression,
        } => format!(
            "{}\n{} \u{00B7} {} \u{00B7} {} \u{00B7} {}",
            row.name,
            codec_label(*codec, compression),
            channel_label(*channels),
            format_rate(*sample_rate),
            crate::app::editor::fields::format_byte_count(row.inline_bytes)
        ),
        RowKind::InlineH2 { lpi } => {
            let Some(h2) = h2 else {
                return row.name.clone();
            };
            let mut lines = vec![row.name.clone()];
            let mut entries: Vec<&H2Entry> = h2.entries(*lpi).iter().collect();
            entries.sort_by_key(|entry| {
                h2.languages
                    .iter()
                    .position(|language| *language == entry.language)
            });
            for entry in entries {
                let (rate, rate_source) = h2.rate_of(entry);
                let duration = h2
                    .duration_secs(entry)
                    .map(|seconds| format!(" \u{00B7} {seconds:.2} s"))
                    .unwrap_or_default();
                let inferred = match rate_source {
                    H2RateSource::Tag => "",
                    H2RateSource::Inferred => " (inferred)",
                    H2RateSource::Unknown => " (unknown, assumed)",
                };
                lines.push(format!(
                    "{}: {} \u{00B7} {}{inferred}{duration} \u{00B7} {}",
                    language_label(&entry.language),
                    entry.compression,
                    format_rate(rate),
                    crate::app::editor::fields::format_byte_count(entry.sample_bytes)
                ));
            }
            lines.join("\n")
        }
    }
}

/// The class · codec · channels · rate line under the transport, describing
/// what the chosen language actually plays.
pub(super) fn draw_sound_format_line(
    ui: &mut Ui,
    (class, compression): &(Option<String>, String),
    rows: &[SoundPermRow],
    source: RowSource<'_>,
) {
    ui.horizontal_wrapped(|ui| {
        if let Some(class) = class {
            ui.label(RichText::new(format!("class: {class}")).color(subtle_dark()));
            sound_footer_divider(ui);
        }
        let h2_entry = source.h2.and_then(|h2| {
            rows.iter().find_map(|row| match row.kind {
                RowKind::InlineH2 { lpi } => h2.entry_for(lpi, source.place.language),
                _ => None,
            })
        });
        let (Some(h2), Some((entry, _))) = (source.h2, h2_entry) else {
            let text = match rows.first().map(|row| &row.kind) {
                Some(RowKind::InlinePermutation {
                    codec,
                    channels,
                    sample_rate,
                    compression,
                }) => format!(
                    "{} \u{00B7} {} \u{00B7} {}",
                    codec_label(*codec, compression),
                    channel_label(*channels),
                    format_rate(*sample_rate)
                ),
                _ => format!("codec: {compression}"),
            };
            ui.label(RichText::new(text).color(subtle_dark()));
            return;
        };
        let (rate, rate_source) = h2.rate_of(entry);
        ui.label(
            RichText::new(format!(
                "{} \u{00B7} {} \u{00B7} {}",
                entry.compression,
                channel_label(h2.channels),
                format_rate(rate)
            ))
            .color(subtle_dark()),
        );
        match rate_source {
            H2RateSource::Tag => {}
            H2RateSource::Inferred => {
                ui.label(RichText::new("(rate inferred)").color(ui.visuals().warn_fg_color))
                    .on_hover_text(INFERRED_RATE_HOVER);
            }
            H2RateSource::Unknown => {
                ui.label(
                    RichText::new("(rate unknown \u{2014} assumed)")
                        .color(ui.visuals().warn_fg_color),
                )
                .on_hover_text(INFERRED_RATE_HOVER);
            }
        }
    });
}

/// A line between the footer's groups.
pub(super) fn sound_footer_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, BUTTON_HEIGHT), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0_f32, crate::app::ui_kit::style::foundation_group_edge()),
    );
}
