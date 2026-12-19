//! The sound tag page: `draw_sound_player`.

use super::*;

/// What the sound player lists, read out of the tag: a Halo 4 tag's Wwise
/// events, a Halo 2 tag's per-language audio, and the permutation rows.
pub(super) struct SoundPlayerModel {
    wwise: Vec<WwiseAudition>,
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
    let model = std::sync::Arc::new(build_sound_player_model(tag, edit.game));
    ui.data_mut(|data| data.insert_temp::<Cached>(id, (stamp.0, stamp.1, model.clone())));
    model
}

fn build_sound_player_model(tag: &TagFile, game: Option<GameId>) -> SoundPlayerModel {
    let wwise = wwise_auditions(tag, game);
    if wwise.is_empty() {
        let h2 = h2_sound_for_game(tag, game);
        let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), game);
        SoundPlayerModel { wwise, h2, rows }
    } else {
        SoundPlayerModel { wwise, h2: None, rows: Vec::new() }
    }
}

/// Audition panel for a `sound` (`snd!`) tag. Halo 3+ page the actual samples
/// out to the FMOD bank (`<game>/fmod/pc/*.fsb`) — the tag itself carries only
/// zeroed placeholder buffers — so the tag's pitch-range/permutation names are
/// listed and each plays by its ID in the bank its class selects;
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
    if let Some(binding) = edit.sound.ce {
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
    if !model.wwise.is_empty() {
        draw_wwise_event_player(ui, &model.wwise, edit);
        return;
    }
    let h2: &Option<H2Sound> = &model.h2;
    let rows: &Vec<SoundPermRow> = &model.rows;
    if rows.is_empty() {
        return;
    }
    // A Halo 2 tag plays the chosen language when it has it, else English;
    // the shared choice may be another game's language this tag never had.
    let chosen = edit.sound.language.map(str::to_owned);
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
                codec: Some(super::audio::InlineCodec::OggVorbis),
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
    let language = player_language(edit.game, language, &languages);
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
        } else {
            language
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
                edit.sound.help_requested = true;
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
                        let item = ExtractItem {
                            out_path: path,
                            source: item_source,
                        };
                        edit.out.sound_extract_request =
                            Some(sound_extract_request(vec![item], edit.tags_root, row.name.clone()));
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
                            edit.out.sound_extract_request = Some(sound_extract_request(items, edit.tags_root, "all languages".to_owned()));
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
                        edit.out.sound_extract_request = Some(sound_extract_request(items, edit.tags_root, folder_label(&base)));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::audio::SoundAction;
    use blam_tags::{StringIdData, TagFieldData};
    use std::path::{Path, PathBuf};

    fn set_name(tag: &mut TagFile, field: &str, text: &str) {
        let full = tag.root().field_ci(field).expect("Wwise name field").name().to_owned();
        tag.root_mut().field_mut(&full).unwrap()
            .set(TagFieldData::StringId(StringIdData { string: text.to_owned() }))
            .unwrap();
    }

    fn halo4_sound_for_wwise_export(external: bool, voice_paths: &[&str]) -> TagFile {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo4_mcc/sound.json"))
            .expect("Halo 4 sound layout");
        set_name(&mut tag, "event name", r"primary\event:name");
        set_name(&mut tag, "player event name", "player_event");
        set_name(&mut tag, "fallback event name", "fallback_event");
        if external {
            assert_eq!(tag.root_mut().set_flags("flags", &["is external source"], true), 1);
        }
        if !voice_paths.is_empty() {
            let mut root = tag.root_mut();
            root.field_mut("lipsync info").unwrap().as_block_mut().unwrap().add_element();
            let block = "lipsync info[0]/deterministic event info";
            for path in voice_paths {
                let variant = root.field_path_mut(block).unwrap().as_block_mut().unwrap().add_element();
                root.field_path_mut(&format!("{block}[{variant}]/voice file path")).unwrap()
                    .set(TagFieldData::StringId(StringIdData { string: (*path).to_owned() })).unwrap();
            }
        }
        tag
    }

    fn wwise_export_routes(
        tag: &TagFile,
        language: Option<&str>,
    ) -> [(PathBuf, Vec<ExtractItem>); 3] {
        let game = Some(GameId::Halo4);
        let layout = KitLayout::from_tags_folder(Path::new("synthetic-kit/tags")).unwrap();
        let abs_tag_path = layout.tags.join("sound/example.sound");
        let (reference_language, folder) = referenced_sound_languages(tag, game, language);
        let base = reimport_base_dir_lang(&layout, &abs_tag_path, folder).unwrap();
        let card = build_sound_player_model(tag, game).wwise.iter()
            .filter_map(|choice| choice.extract_item(Path::new(""), language))
            .collect();
        let reference = referenced_sound_extract_items(
            tag, game, &base, Some(r"sound\example"), reference_language,
        );
        let browser = browser_sound_extract_items(tag, &abs_tag_path, &layout, game, language, false);
        [(PathBuf::new(), card), (base.clone(), reference), (base, browser)]
    }

    #[test]
    fn wwise_export_uses_each_authored_variant_and_selected_language() {
        use blam_sim::sound::sound_definitions::{
            EXTERNAL_VOICE_CODEC, EXTERNAL_VOICE_COOKIE, external_voice_file_id,
        };

        let first = r"some\tag\bad:name.WAV";
        let last = "another/tag/bad?name.wav";
        let mut tag = halo4_sound_for_wwise_export(true, &[first, "", first, last]);
        let expected = [(0, first), (2, first), (3, last)];
        let expected_base = Path::new("synthetic-kit/data_french/sound/example");
        set_name(&mut tag, "event name", "authored_override");
        for (override_event, expected_event) in [(false, "play_external_voice_2D"), (true, "authored_override")] {
            assert_eq!(tag.root_mut().set_flags("flags", &["override external source event"], override_event), 1);
            for ((base, items), expected_base) in wwise_export_routes(&tag, Some("french"))
                .into_iter().zip([Path::new(""), expected_base, expected_base])
            {
                assert_eq!(base.as_path(), expected_base);
                assert_eq!(items.len(), expected.len());
                for (item, (variant, path)) in items.iter().zip(expected) {
                    let file_id = external_voice_file_id(path);
                    let ExtractSource::ExternalEvent { name, binding, language } = &item.source else {
                        panic!("variant {variant} needs an external binding");
                    };
                    assert_eq!(name, expected_event);
                    assert_eq!(language.as_deref(), Some("french"));
                    assert_eq!(binding.variant, variant);
                    assert_eq!(binding.file_id, file_id);
                    assert_eq!(binding.voice_path, path);
                    assert_eq!(binding.cookie, EXTERNAL_VOICE_COOKIE);
                    assert_eq!(binding.codec, EXTERNAL_VOICE_CODEC);
                    assert_eq!(
                        item.out_path,
                        base.join(format!("bad_name_variant_{}_{file_id}.wav", variant + 1)),
                    );
                }
            }
        }
    }

    #[test]
    fn wwise_export_does_not_fall_back_when_external_descriptors_are_missing_or_invalid() {
        for paths in [&[][..], &["", ""][..]] {
            let mut tag = halo4_sound_for_wwise_export(true, paths);
            assert_eq!(tag.root_mut().set_flags("flags", &["override external source event"], true), 1);
            let model = build_sound_player_model(&tag, Some(GameId::Halo4));
            assert!(matches!(&model.wwise[..], [WwiseAudition::External { binding: None, .. }]));
            for (_, items) in wwise_export_routes(&tag, Some("french")) {
                assert!(items.is_empty(), "an external tag must not export a named event");
            }
        }
    }

    #[test]
    fn wwise_export_preserves_ordinary_event_names_and_english_routing() {
        let tag = halo4_sound_for_wwise_export(false, &[]);
        let expected = [
            (r"primary\event:name", "primary_event_name.wav"),
            ("player_event", "player_event.wav"),
            ("fallback_event", "fallback_event.wav"),
        ];
        let expected_base = Path::new("synthetic-kit/data/sound/example");

        for ((base, items), expected_base) in wwise_export_routes(&tag, Some("english(us)"))
            .into_iter().zip([Path::new(""), expected_base, expected_base])
        {
            assert_eq!(base.as_path(), expected_base);
            assert_eq!(items.len(), expected.len());
            for (item, (name, filename)) in items.iter().zip(expected) {
                let ExtractSource::Event { name: event_name, language } = &item.source else {
                    panic!("expected the ordinary Wwise event {name}");
                };
                assert_eq!(event_name, name);
                assert_eq!(language.as_deref(), Some("english(us)"));
                assert_eq!(item.out_path, base.join(filename));
            }
        }
    }

    #[test]
    fn wwise_player_and_references_capture_the_language_that_selected_the_clip() {
        let root = Path::new("synthetic-kit/tags");
        let language = Some("french(france)");
        for external in [false, true] {
            let tag = halo4_sound_for_wwise_export(external, &["test.wav"]);
            let game = Some(GameId::Halo4);
            let model = build_sound_player_model(&tag, game);
            let choice = &model.wwise[0];
            let card = choice.play_action(choice.event_name(), Some(root), language).unwrap();
            let reference = referenced_sound_play_action(&tag, game, None, language, Some(root)).unwrap();
            for action in [card, reference] {
                let selected = match action {
                    SoundAction::PlayEvent { language, .. } if !external => language,
                    SoundAction::PlayExternalEvent { language, .. } if external => language,
                    _ => panic!("wrong Wwise route"),
                };
                assert_eq!(selected.as_deref(), language);
            }
        }
    }

    #[test]
    fn a_wwise_card_queues_the_language_it_shows_during_an_automatic_fallback() {
        use crate::app::editor::sound::tests::support::click_and_capture;

        let kit = crate::core::test_kits::guarded_temp_dir("wwise-visible-language");
        let root = kit.join("tags");
        std::fs::create_dir_all(&root).unwrap();
        let english = blam_tags::audio::wwise_package_dir(&root).join("english(us)");
        std::fs::create_dir_all(&english).unwrap();
        std::fs::write(english.join("soundbank.pck"), []).unwrap();
        let game = Some(GameId::Halo4);
        for external in [false, true] {
            let tag = halo4_sound_for_wwise_export(external, &["line.wav"]);
            let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
                edit.sound.language = Some("french"); // shared picker from another kit
                draw_sound_player(ui, &tag, edit);
            };
            let (_, queued, _) = click_and_capture(game, Some(&root), &[("\u{25B6}", 0)], &draw);
            let mut preview = false;
            let mut play = false;
            let mut fallback = false;
            for request in queued {
                let selected = match request.action {
                    SoundAction::FallbackLanguage(language) => {
                        assert_eq!(language.as_deref(), Some("english(us)"));
                        fallback = true;
                        continue;
                    }
                    SoundAction::SetLanguage(_) => panic!("an automatic fallback was treated as a click"),
                    SoundAction::PlayEvent { language, .. } if !external => language,
                    SoundAction::PlayExternalEvent { language, .. } if external => language,
                    _ => continue,
                };
                assert_eq!(selected.as_deref(), Some("english(us)"));
                assert!(request.clip.as_deref().unwrap().ends_with(":english(us)"));
                preview |= request.preview;
                play |= !request.preview;
            }
            assert!(preview && play && fallback, "preview={preview}, play={play}, fallback={fallback}");
        }
    }

    #[test]
    fn all_languages_exports_each_installed_wwise_locale_once_without_english() {
        let kit = crate::core::test_kits::guarded_temp_dir("wwise-no-english");
        let root = kit.join("tags");
        std::fs::create_dir_all(&root).unwrap();
        let layout = KitLayout::from_tags_folder(&root).unwrap();
        let packages = blam_tags::audio::wwise_package_dir(&root);
        for locale in ["german", "italian"] {
            std::fs::create_dir_all(packages.join(locale)).unwrap();
            std::fs::write(packages.join(locale).join("soundbank.pck"), []).unwrap();
        }
        let tag = halo4_sound_for_wwise_export(true, &["test.wav"]);
        let path = root.join("sound/example.sound");
        let items = browser_sound_extract_items(&tag, &path, &layout, Some(GameId::Halo4), None, true);
        assert_eq!(items.len(), 2);
        for (item, locale) in items.iter().zip(["german", "italian"]) {
            assert!(item.out_path.starts_with(kit.join(format!("data_{locale}"))));
            assert!(matches!(&item.source,
                ExtractSource::ExternalEvent { language, .. } if language.as_deref() == Some(locale)));
        }
    }

    #[test]
    #[ignore = "read-only Halo 4 kit fixture; set BLAM_TEST_H4EK"]
    fn halo4_external_audition_survives_override_and_name_edits() {
        let game = Some(GameId::Halo4);
        let root = crate::core::test_kits::kit_tags(GameId::Halo4);
        let path = root.join("sound/dialog/combat/masterchief/default/09_involuntary/ass_grabbed.sound");
        let original = TagFile::read(&path).expect("read ass_grabbed.sound");
        let expected = [3_999_326_682, 3_265_826_605, 3_815_374_908, 2_855_421_911];

        for (override_event, blank_primary, secondary, event) in [
            (true, false, None, "play_euv61_masterchief3d"),
            (false, false, None, "play_external_voice_2D"),
            (true, true, Some(""), "play_external_voice_2D"),
            (true, true, Some("unrelated_event"), "play_external_voice_2D"),
        ] {
            let mut tag = original.clone();
            assert_eq!(tag.root_mut().set_flags("flags", &["override external source event"], override_event), 1);
            if blank_primary {
                set_name(&mut tag, "event name", "");
            }
            if let Some(secondary) = secondary {
                set_name(&mut tag, "player event name", secondary);
                set_name(&mut tag, "fallback event name", secondary);
            }

            let model = build_sound_player_model(&tag, game);
            assert_eq!(model.wwise.len(), expected.len(), "override={override_event}, blank primary={blank_primary}");
            for (variant, (choice, file_id)) in model.wwise.iter().zip(expected).enumerate() {
                let Some(SoundAction::PlayExternalEvent { event_name, binding, .. }) =
                    choice.play_action(choice.event_name(), Some(&root), Some("english(us)"))
                else {
                    panic!("the Sound Player did not bind external variant {variant}");
                };
                assert_eq!(event_name, event);
                assert_eq!((binding.variant, binding.file_id), (variant, file_id));
            }

            let Some(SoundAction::PlayExternalEvent { event_name, binding, tags_root, .. }) =
                referenced_sound_play_action(&tag, game, None, Some("english(us)"), Some(&root))
            else {
                panic!("the referenced sound did not bind the first external variant");
            };
            assert_eq!(event_name, event);
            assert_eq!((binding.variant, binding.file_id), (0, expected[0]));
            assert_eq!(tags_root.as_deref(), Some(root.as_path()));
        }
    }

    #[test]
    fn h2amp_external_audition_without_a_descriptor_stays_external() {
        let game = Some(GameId::Halo2Amp);
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo2amp_mcc/sound.json"))
            .expect("H2AMP sound layout");
        set_name(&mut tag, "event name", "named_event");
        set_name(&mut tag, "fallback event name", "fallback_event");
        assert_eq!(tag.root_mut().set_flags("flags", &["override external source event"], true), 1);

        // The override alone is not external dispatch.
        let model = build_sound_player_model(&tag, game);
        assert!(matches!(&model.wwise[..], [WwiseAudition::Event { .. }, WwiseAudition::Event { .. }]));
        assert!(matches!(referenced_sound_play_action(&tag, game, None, None, None),
            Some(SoundAction::PlayEvent { event_name, .. }) if event_name == "named_event"));

        assert_eq!(tag.root_mut().set_flags("flags", &["is external source"], true), 1);
        let model = build_sound_player_model(&tag, game);
        assert!(matches!(&model.wwise[..], [WwiseAudition::External { binding: None, .. }]));
        assert!(model.wwise[0].play_action("named_event", None, None).is_none());
        assert!(referenced_sound_play_action(&tag, game, None, None, None).is_none());
    }
}
