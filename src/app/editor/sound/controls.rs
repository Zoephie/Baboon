//! The sound header controls: output, volume, speed, language picker and errors.

use super::*;

/// A slider over `0..=max` read out as a percentage, with `icon` after its
/// value. Dragging stays in the range; a value typed into the box (`150`,
/// `150%`) stands even past it, for the audio state to bound.
pub(super) fn percent_slider<'a>(value: &'a mut f32, max: f32, icon: &str) -> egui::Slider<'a> {
    egui::Slider::new(value, 0.0..=max)
        .clamping(egui::SliderClamping::Never)
        .text(RichText::new(icon).color(subtle_dark()))
        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
        .custom_parser(|text| parse_percent(text).map(f64::from))
}

/// A typed percentage (`150`, `150%`) as a multiple: `1.5`. Refused when it
/// is not a finite, non-negative number, so neither the sliders nor the
/// boxes send the audio state a `NaN` or a negative volume or speed.
pub(super) fn parse_percent(text: &str) -> Option<f32> {
    text.trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|percent| percent.is_finite() && *percent >= 0.0)
        .map(|percent| percent / 100.0)
}

/// Volume, speed, the language choice and the status line, shared by every player.
pub(in crate::app::editor) fn draw_sound_output_controls(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    languages: &[LanguageChoice],
) {
    let error_status = sound_error_status(edit);
    let mut volume = edit.sound.volume;
    ui.spacing_mut().slider_width = 90.0;
    if plain_railed_slider(
        ui,
        percent_slider(&mut volume, super::audio::VOLUME_SLIDER_MAX, "\u{1F50A}"),
        true,
        editor_bg(),
    )
        .on_hover_text("Playback volume; type a value for more than 100%.")
        .changed()
    {
        edit.sound.requests
            .push_back(super::audio::SoundAction::SetVolume(volume));
    }
    // A slider's label sits after its value, so each icon would otherwise
    // read as the start of the control after it.
    ui.separator();
    let mut speed = edit.sound.speed;
    let response = plain_railed_slider(
        ui,
        percent_slider(&mut speed, super::audio::SPEED_SLIDER_MAX, SPEED_ICON),
        true,
        editor_bg(),
    )
        .on_hover_text(
            "Playback speed; pitch moves with it. Type a value for more than 500%; \
             double-click for 100%.",
        );
    // A slider senses drags only, so its response never reports a click; a
    // double-click is read off the pointer while over it.
    let reset = response.hovered()
        && ui.input(|input| {
            input
                .pointer
                .button_double_clicked(egui::PointerButton::Primary)
        });
    if reset {
        speed = 1.0;
    }
    if response.changed() || reset {
        edit.sound.requests
            .push_back(super::audio::SoundAction::SetSpeed(speed));
    }
    if !languages.is_empty() {
        ui.separator();
        draw_sound_language_picker(ui, edit, languages);
    }
    if let Some(status) = edit.sound.status.filter(|_| error_status.is_none()) {
        ui.label(RichText::new(status.text()).color(subtle_dark()));
    }
}

/// The player's status line, when no error stands in for it.
pub(in crate::app::editor) fn draw_sound_status(ui: &mut Ui, edit: &FieldEditContext<'_>) {
    if let Some(status) = edit.sound.status.filter(|_| sound_error_status(edit).is_none()) {
        ui.label(RichText::new(status.text()).color(subtle_dark()));
    }
}

/// A percentage in a value cell, as the function editor's Min and Max:
/// typed and committed when it loses focus, Escape discarding the draft.
/// The typed value, as a fraction, once committed.
pub(super) fn percent_cell(
    ui: &mut Ui,
    id: egui::Id,
    value: f32,
    corners: egui::CornerRadius,
    hover: &str,
) -> Option<f32> {
    let draft_id = id.with("draft");
    // Escape clears egui's focus before widgets draw: remember the focus so
    // that its loss discards the draft rather than committing it.
    let cancelled = ui.memory(|memory| memory.has_focus(id) || memory.had_focus_last_frame(id))
        && ui.input(|input| input.key_pressed(egui::Key::Escape));
    let parse = parse_percent;
    let mut text = ui
        .data(|data| data.get_temp::<String>(draft_id))
        .unwrap_or_else(|| format!("{:.0}%", value * 100.0));
    let invalid = parse(&text).is_none();
    let response = crate::app::editor::fields::foundation_value_cell_with_error_and_corners(
        ui, &mut text, 56.0, id, true, invalid, corners,
    )
    .on_hover_text(hover);
    let mut typed = None;
    if cancelled {
        response.surrender_focus();
    } else if crate::app::editor::fields::lost_focus_once(&response) {
        typed = parse(&text);
    }
    if response.has_focus() && !cancelled {
        ui.data_mut(|data| data.insert_temp(draft_id, text));
    } else {
        ui.data_mut(|data| data.remove::<String>(draft_id));
    }
    typed
}

/// "Speed", its percentage, and arrows that step it by 10%, in the format of
/// the function editor's Min and Max.
pub(in crate::app::editor) fn draw_sound_speed_stepper(ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
    const HOVER: &str = "Playback speed; pitch moves with it. Drag, type or step it; \
                         double-click Speed for 100%.";
    let mut speed = edit.sound.speed;
    let before = speed;
    let label = ui
        .add(egui::Label::new(RichText::new("Speed").color(text_dark())).sense(Sense::click()))
        .on_hover_text(HOVER);
    if label.double_clicked() {
        speed = 1.0;
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let id = ui.make_persistent_id("sound_speed_field");
        let corners = egui::CornerRadius { nw: 2, sw: 2, ne: 0, se: 0 };
        let typed = percent_cell(ui, id, speed, corners, HOVER);
        if let Some(typed) = typed.filter(|typed| *typed > 0.0) {
            speed = typed.clamp(0.05, super::audio::SPEED_LIMIT);
        }
        let step = crate::app::editor::fields::value_stepper(ui, id, true, "10% faster", "10% slower");
        if step != 0.0 {
            speed = (((speed * 10.0).round() + step) / 10.0).clamp(0.1, super::audio::SPEED_LIMIT);
            ui.memory_mut(|memory| memory.surrender_focus(id));
            ui.data_mut(|data| data.remove::<String>(id.with("draft")));
        }
    });
    if speed != before {
        edit.sound.requests
            .push_back(super::audio::SoundAction::SetSpeed(speed));
    }
}

/// Below this width a sound card's header takes two rows: the clip and its
/// transport, then the time, speed, volume and zoom.
pub(super) const SOUND_HEADER_WRAP_WIDTH: f32 = 1200.0;

/// How wide [`draw_sound_volume_control`] draws.
pub(in crate::app::editor) const VOLUME_CONTROL_WIDTH: f32 = 24.0 + 110.0 + 56.0 + 2.0 * 8.0;

/// The Volume button, which mutes and unmutes, the volume's slider and its
/// percentage.
pub(in crate::app::editor) fn draw_sound_volume_control(ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
    // What the volume was before Mute, for Unmute to put back.
    let unmuted_id = egui::Id::unique("sound_volume_before_mute");
    let mut volume = edit.sound.volume;
    let before = volume;
    let muted = volume <= 0.0;
    let (icon, hover) = if muted {
        (ButtonIcon::Mute, "Unmute")
    } else {
        (ButtonIcon::Volume, "Mute")
    };
    if icon_button(ui, icon, hover, true, text_dark()).clicked() {
        if muted {
            volume = ui
                .data(|data| data.get_temp::<f32>(unmuted_id))
                .filter(|volume| *volume > 0.0)
                .unwrap_or(1.0);
        } else {
            ui.data_mut(|data| data.insert_temp(unmuted_id, volume));
            volume = 0.0;
        }
    }
    ui.spacing_mut().slider_width = 110.0;
    plain_railed_slider(
        ui,
        egui::Slider::new(&mut volume, 0.0..=super::audio::VOLUME_SLIDER_MAX)
            .clamping(egui::SliderClamping::Never)
            .show_value(false),
        true,
        foundation_section_bar(),
    )
    .on_hover_text("Playback volume");
    if let Some(typed) = percent_cell(
        ui,
        ui.make_persistent_id("sound_volume_field"),
        volume,
        egui::CornerRadius::same(2),
        "Playback volume; type a value for more than 100%.",
    ) {
        volume = typed.clamp(0.0, super::audio::VOLUME_LIMIT);
    }
    if volume != before {
        edit.sound.requests
            .push_back(super::audio::SoundAction::SetVolume(volume));
    }
}

/// Resolve the displayed option by the kit's own language spellings.
/// Actions drawn in the same frame must use this answer before the shared
/// language change is drained.
fn shown_language<'a>(current: Option<&str>, languages: &'a [LanguageChoice]) -> Option<&'a LanguageChoice> {
    languages.iter()
        .find(|choice| choice.available && match (choice.value.as_deref(), current) {
            (Some(value), Some(current)) => value.eq_ignore_ascii_case(current),
            (None, None) => true,
            _ => false,
        })
        .or_else(|| languages.iter().find(|choice| {
            choice.available && !fallback_language_differs(current, choice.value.as_deref())
        }))
        .or_else(|| languages.iter().find(|choice| choice.available))
        .or(languages.first())
}

pub(super) fn player_language<'a>(
    game: Option<GameId>,
    current: Option<&'a str>,
    languages: &'a [LanguageChoice],
) -> Option<&'a str> {
    if sound_languages_are_bank_installed(game) {
        shown_language(current, languages).and_then(|choice| choice.value.as_deref())
    } else {
        current
    }
}

/// The language a localized sound plays and extracts (to `data_<lang>\`),
/// with the Strings Editor's language icon. A language this source lacks
/// shows as the default, which is what plays.
pub(in crate::app::editor) fn draw_sound_language_picker(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    languages: &[LanguageChoice],
) {
    {
        let current = edit.sound.language;
        let shown = shown_language(current, languages);
        let mut selected = shown.and_then(|choice| choice.value.clone());
        // The selection is shared between editing kits. Commit the visual
        // fallback too: otherwise a language chosen in H2 but absent from
        // H3 continues opening that missing bank while the combo says
        // "default".
        let label = shown.map_or("default", |choice| choice.label.as_str()).to_owned();
        let mut picked = false;
        ui.push_id("sound_language", |ui| {
            fixed_width_icon_text_dropdown_button(ui, ButtonIcon::Localization, &label, 120.0, |ui| {
                for choice in languages {
                    let response = ui
                        .add_enabled_ui(choice.available, |ui| {
                            ui.selectable_value(&mut selected, choice.value.clone(), &choice.label)
                        })
                        .inner;
                    if response.clicked() {
                        picked = true;
                        ui.close();
                    }
                    if let Some(reason) = &choice.unavailable_reason {
                        response.on_hover_text(reason);
                    }
                }
            });
        })
        .response
        .on_hover_text(format!(
                "Language to play and extract ({} of {} available)",
                languages.iter().filter(|choice| choice.available).count(),
                languages.len()
            ));
        if picked {
            edit.sound.requests
                .push_back(super::audio::SoundAction::SetLanguage(selected));
        } else if shown.is_some_and(|choice| choice.available)
            && fallback_language_differs(current, selected.as_deref())
        {
            // Only one that is there: while no bank is known, the first of
            // the list stands in for the label and must not replace the
            // choice the other kits play in.
            edit.sound.requests
                .push_back(super::audio::SoundAction::FallbackLanguage(selected));
        }
    }
}

/// Whether the picker's fallback names a different language from the shared
/// choice, so that it has to be committed.
///
/// Panes drawn together spell English differently: Halo 2 stores it as
/// `None`, FMOD as `"english"` and Wwise as `"english(us)"`.
/// Compared as written, each pane re-committed its own spelling
/// every frame, and every commit reset the audio banks. Letter case is ignored
/// for the same reason. A language the user picks is committed as picked.
pub(super) fn fallback_language_differs(before: Option<&str>, fallback: Option<&str>) -> bool {
    let key = |value: Option<&str>| {
        value
            .map(str::to_ascii_lowercase)
            .filter(|language| !is_default_external_language(language))
    };
    key(before) != key(fallback)
}

/// A status line that reports a failure, which [`draw_sound_errors`] shows on
/// its own line rather than beside the controls. Told by its kind, set where
/// the message is written, so rewording a message cannot move it off this
/// line.
pub(super) fn sound_error_status<'a>(edit: &FieldEditContext<'a>) -> Option<&'a Status> {
    edit.sound.status.filter(|status| status.is_error())
}

/// The player's failure line, and the missing-language-bank warning.
pub(in crate::app::editor) fn draw_sound_errors(ui: &mut Ui, edit: &FieldEditContext<'_>) {
    let error_status = sound_error_status(edit);
    let missing_fmod_languages = matches!(
        edit.game,
        Some(GameId::Halo3) | Some(GameId::Halo3Odst) | Some(GameId::HaloReach)
    )
    .then(|| edit.tags_root)
    .flatten()
    .filter(|root| installed_sound_languages(ui.ctx(), edit.game, root).is_empty())
    .map(|root| root.parent().unwrap_or(root).join("fmod").join("pc"));
    if let Some(error) = error_status {
        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {error}"));
    }
    if let Some(path) = missing_fmod_languages {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "⚠ No localized FMOD language bank is installed in {}. Effects in sfx.fsb can still play, but dialogue requires english.fsb and its matching .fsb.info.",
                path.display()
            ),
        );
    }
}

/// `m:ss.mmm`, the time format the transport shows.
pub(in crate::app::editor) fn format_play_time(seconds: f64) -> String {
    let millis = (seconds.max(0.0) * 1000.0).round() as u64;
    format!(
        "{}:{:02}.{:03}",
        millis / 60_000,
        millis / 1000 % 60,
        millis % 1000
    )
}
