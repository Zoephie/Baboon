//! The clip player: one sound out of a tag's several, picked from a dropdown,
//! played and scrubbed on a timeline.
//! It owns presentation and the clip selection; playback belongs to `audio`.

use super::*;

use std::collections::HashSet;

use crate::app::audio::{PlaybackView, Preview, PreviewState, SoundAction};

/// One clip the player can choose: a permutation, an event, a media file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PlayerClip {
    /// Names the clip to `audio`, so the player can tell whether it is the
    /// one loaded. Unique within the player.
    pub(super) id: String,
    pub(super) name: String,
    /// The heading it is listed under (a pitch range), if any.
    pub(super) group: Option<String>,
    /// Its length, when known before it is decoded.
    pub(super) duration: Option<f64>,
}

/// How a clip is played: an action for the audio queue, or — for a sound a
/// Campaign Evolved tag references — a request the app resolves to one after
/// the frame.
pub(super) enum ClipPlay {
    Action(SoundAction),
    CeRef(CeSoundRefRequest),
    /// A play that reads another tag first, such as a referenced sound. It is
    /// read only when the clip is actually played or previewed, not when a
    /// player lists it.
    Deferred(DeferredPlay),
}

/// The read behind a [`ClipPlay::Deferred`]: `None` when the tag it reads
/// is missing or has nothing to play.
pub(super) type DeferredPlay = std::sync::Arc<dyn Fn() -> Option<SoundAction> + Send + Sync>;

/// A deferred play read now, for a click or a preview that needs it.
fn resolve_deferred(play: Option<ClipPlay>) -> Option<ClipPlay> {
    match play {
        Some(ClipPlay::Deferred(read)) => read().map(ClipPlay::Action),
        other => other,
    }
}

/// What a [`PlayerDeck`] clip starts: its play, or the read that makes it,
/// left until the mini player skips to the clip.
#[derive(Clone)]
pub(super) enum DeckPlay {
    Ready(SoundAction),
    Deferred(DeferredPlay),
}

impl DeckPlay {
    pub(super) fn action(&self) -> Option<SoundAction> {
        match self {
            Self::Ready(action) => Some(action.clone()),
            Self::Deferred(read) => read(),
        }
    }
}

/// The random-pick button. A shuffle sign: `⤨`, the obvious choice, is in
/// none of the app's fonts and drew as an empty box.
const RANDOM_ICON: &str = "\u{1F500}";

/// The playback speed slider's label.
pub(super) const SPEED_ICON: &str = "\u{23E9}";

/// The zoom-out button: a minus sign, matching the plus beside it.
const ZOOM_OUT_ICON: &str = "\u{2212}";

/// Every glyph the player draws, which the tests check the app's fonts have.
#[cfg(test)]
const PLAYER_GLYPHS: [&str; 12] = [
    SPEED_ICON,
    ZOOM_OUT_ICON,
    "\u{25C0}",
    "\u{25B6}",
    RANDOM_ICON,
    "\u{23F8}",
    "\u{25A0}",
    "\u{27F2}",
    "\u{2B07}",
    "\u{25B8}",
    "\u{1F310}",
    "\u{1F50A}",
];

/// Height of the time ruler above the timeline's track.
const RULER_HEIGHT: f32 = 14.0;
/// Height of the track for mono and stereo, and before a clip is loaded.
const TRACK_HEIGHT: f32 = 64.0;
/// Height of the overview strip shown under the lanes while zoomed in.
const OVERVIEW_HEIGHT: f32 = 14.0;
/// Height of each lane past two channels.
const SURROUND_LANE_HEIGHT: f32 = 16.0;

/// The track's height for a sound of `channels` channels.
fn track_height(channels: Option<u16>) -> f32 {
    match channels {
        Some(channels) if channels > 2 => SURROUND_LANE_HEIGHT * f32::from(channels),
        _ => TRACK_HEIGHT,
    }
}

/// Search clips while retaining their grouped natural order and source indices.
#[allow(clippy::too_many_arguments)]
fn draw_clip_selector(
    ui: &mut Ui,
    id_salt: &str,
    tag_key: &str,
    clips: &[PlayerClip],
    order: &[usize],
    selected: usize,
    width: f32,
) -> Option<usize> {
    let popup_id = ui.make_persistent_id(("clip_player_combo", id_salt, tag_key));
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let title = clips
        .get(selected)
        .map(clip_title)
        .unwrap_or_else(|| "<None>".to_owned());
    let response = picker_button(
        ui,
        popup_id,
        &title,
        Some(clips.len()),
        width,
        text_dark(),
        !clips.is_empty(),
    );
    let just_opened = response.clicked() && !open;
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let mut selection = None;
    // Open while its id is open in memory, as the button above toggles it;
    // left alone, a popup built from a response is always open.
    egui::Popup::from_response(&response)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup_width(ui, &response);
            let filter_id = popup_id.with("entry_search");
            let mut filter = ui
                .data(|data| data.get_temp::<String>(filter_id))
                .unwrap_or_default();
            let changed = picker_search_field(ui, &mut filter, "search sounds…", just_opened);
            ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
            ui.separator();
            let query = filter.trim().to_lowercase();
            picker_results(ui, 300.0, changed, |ui| {
                let mut group: Option<&str> = None;
                let mut shown = 0;
                for &index in order {
                    let clip = &clips[index];
                    if !query.is_empty() && !clip_title(clip).to_lowercase().contains(&query) {
                        continue;
                    }
                    shown += 1;
                    if clip.group.as_deref() != group {
                        group = clip.group.as_deref();
                        if let Some(heading) = group {
                            ui.label(RichText::new(heading).strong().color(subtle_dark()));
                        }
                    }
                    let text = match clip.duration {
                        Some(seconds) => format!("{}    {}", clip.name, format_play_time(seconds)),
                        None => clip.name.clone(),
                    };
                    let row = ui.selectable_label(index == selected, text);
                    if just_opened && query.is_empty() && index == selected {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        selection = Some(index);
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
                if shown == 0 {
                    ui.label(RichText::new("No sounds match.").color(subtle_dark()));
                }
            });
        });
    selection
}

/// Draw the player over `clips` and return the index of the selected one.
/// `play` only builds audio for a clip being played. Selection is stored per tab
/// by clip id, so it survives the rows being rebuilt.
pub(super) fn draw_clip_player(
    ui: &mut Ui,
    header: Option<egui::Rect>,
    edit: &mut FieldEditContext<'_>,
    id_salt: &str,
    clips: &[PlayerClip],
    languages: &[LanguageChoice],
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) -> usize {
    register_player(ui.ctx(), id_salt, edit.tag_key);
    // Whether a text field had the keyboard as the frame began. Asked after
    // the transport row is drawn, the answer misses an Enter that confirmed a
    // typed volume or speed: the box gives the keyboard up while handling it.
    let keyboard_busy = ui.ctx().egui_wants_keyboard_input();
    let selection_id = clip_selection_id(id_salt, edit.tag_key);
    let stored = ui.data(|data| data.get_temp::<String>(selection_id));
    // Listed, stepped through and defaulted in display order: groups as the
    // tag has them, names numerically within each (1, 2 … 10, not 1, 10, 2).
    let order = display_order(clips);
    let found = stored.as_deref().and_then(|id| stored_clip_index(clips, id));
    // Found across a language change: keep the clip's id for this language,
    // which the mini player and the deck look the selection up by.
    if let Some((index, false)) = found {
        ui.data_mut(|data| data.insert_temp(selection_id, clips[index].id.clone()));
    }
    let mut selected = found
        .map(|(index, _)| index)
        .or_else(|| order.first().copied())
        .unwrap_or(0);
    let Some(clip) = clips.get(selected) else {
        return 0;
    };

    let playback = edit.sound_playback.clone();
    let loaded = playback
        .as_ref()
        .filter(|playback| playback.clip.as_deref() == Some(clip.id.as_str()));
    let playing = playback.as_ref().is_some_and(|playback| playback.playing);
    let mut choose: Option<usize> = None;

    // Clip choice: previous, the dropdown, next, random.
    let rank = order
        .iter()
        .position(|&index| index == selected)
        .unwrap_or(0);
    // A card's header bar holds the language, the clip choice and the
    // transport, then the time, speed, volume and zoom: on one row, or on
    // a second when the card is narrow. Without a card each has its own row.
    let (row_one, row_two) = match header {
        Some(rect) if rect.height() > 40.0 => (
            Some(egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + 24.0))),
            Some(egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - 24.0), rect.max)),
        ),
        other => (other, None),
    };
    let mut header_ui = row_one.map(|rect| {
        let mut header_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        header_ui.spacing_mut().item_spacing.x = 8.0;
        header_ui
    });
    if let Some(header_ui) = header_ui.as_mut()
        && !languages.is_empty()
    {
        draw_sound_language_picker(header_ui, edit, languages);
    }
    let in_header = header_ui.is_some();
    // Two rows: the language, the clip and the volume on the first; the
    // speed, then the transport and time centred, then the zoom on the second.
    let mut second = row_two.map(|rect| {
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 8.0;
        row
    });
    let centred = second.as_mut().map(|row| {
        draw_sound_speed_stepper(row, edit);
        let rect = row.max_rect();
        let left = row.min_rect().right() + 16.0;
        let right = rect.right() - ZOOM_BUTTON_WIDTH - 16.0;
        let group = TRANSPORT_WIDTH + 8.0 + TIME_BOX_WIDTH;
        let start = ((left + right - group) / 2.0).max(left);
        let at = |x: f32, width: f32| {
            egui::Rect::from_min_size(
                egui::pos2(x, rect.center().y - ICON_BUTTON_SIZE.y / 2.0),
                Vec2::new(width, ICON_BUTTON_SIZE.y),
            )
        };
        (at(start, TRANSPORT_WIDTH), at(start + TRANSPORT_WIDTH + 8.0, TIME_BOX_WIDTH))
    });
    let many = clips.len() > 1;
    let previous_index = order[(rank + order.len() - 1) % order.len()];
    let next_index = order[(rank + 1) % order.len()];
    let mut pick = |ui: &mut Ui| {
        if in_header {
            // The clip, then Shuffle, Skip Back, Play, Stop, Skip Forward
            // and Loop; the time, speed, volume and zoom follow on this
            // row. On two rows the clip runs up to the volume, and the
            // transport has the second row's middle.
            let width = match centred {
                Some(_) => (ui.available_width() - VOLUME_CONTROL_WIDTH - 16.0).max(160.0),
                None => (ui.available_width() - TRANSPORT_WIDTH - 16.0 - HEADER_TAIL_WIDTH)
                    .clamp(160.0, 360.0),
            };
            if let Some(index) =
                draw_clip_selector(ui, id_salt, edit.tag_key, clips, &order, selected, width)
            {
                choose = Some(index);
            }
            let mut placed = centred.zip(second.as_mut()).map(|((rect, _), row)| {
                row.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                )
            });
            let ui = match placed.as_mut() {
                Some(row) => row,
                None => {
                    ui.add_space(16.0);
                    ui
                }
            };
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let shuffle = icon_button(
                    ui,
                    ButtonIcon::Shuffle,
                    "Play a random one, as the game picks",
                    many,
                    text_dark(),
                );
                mark_button(ui, RANDOM_ICON, shuffle.rect);
                if shuffle.clicked() {
                    let next = random_other(selected, clips.len());
                    choose = Some(next);
                    // Random always plays: it is how the game would sound.
                    queue_play(edit, clips, next, play);
                }
                let previous = icon_button(ui, ButtonIcon::SkipBack, "Previous", many, text_dark());
                mark_button(ui, "\u{25C0}", previous.rect);
                if previous.clicked() {
                    choose = Some(previous_index);
                }
                draw_play_and_stop(ui, edit, clips, selected, loaded, play);
                let next = icon_button(ui, ButtonIcon::SkipForward, "Next", many, text_dark());
                mark_button(ui, "\u{25B6}", next.rect);
                if next.clicked() {
                    choose = Some(next_index);
                }
                draw_loop_button(ui, edit);
            });
            return;
        }
        let previous = icon_button(ui, ButtonIcon::SkipBack, "Previous", many, text_dark());
        mark_button(ui, "\u{25C0}", previous.rect);
        if previous.clicked() {
            choose = Some(previous_index);
        }
        let width = (ui.available_width() - 90.0).clamp(160.0, 420.0);
        if let Some(index) =
            draw_clip_selector(ui, id_salt, edit.tag_key, clips, &order, selected, width)
        {
            choose = Some(index);
        }
        let next = icon_button(ui, ButtonIcon::SkipForward, "Next", many, text_dark());
        mark_button(ui, "\u{25B6}", next.rect);
        if next.clicked() {
            choose = Some(next_index);
        }
        let shuffle = icon_button(
            ui,
            ButtonIcon::Shuffle,
            "Play a random one, as the game picks",
            many,
            text_dark(),
        );
        mark_button(ui, RANDOM_ICON, shuffle.rect);
        if shuffle.clicked() {
            let next = random_other(selected, clips.len());
            choose = Some(next);
            queue_play(edit, clips, next, play);
        }
    };
    match header_ui.as_mut() {
        Some(header_ui) => pick(header_ui),
        None => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                pick(ui);
            });
        }
    }

    // Changing clip while this tab's sound plays carries on with the new one.
    if let Some(index) = choose.filter(|index| *index != selected) {
        // A region belongs to the clip it was drawn on.
        if stored_region(ui, edit.tag_key, &clips[selected].id).is_some() {
            ui.data_mut(|data| data.remove::<(String, f64, f64)>(clip_region_id(edit.tag_key)));
            edit.sound_play_request
                .push_for_clip(SoundAction::SetRegion(None), clips[selected].id.clone());
        }
        if playing && !queued_play_for(edit, clips, index) {
            queue_play(edit, clips, index, play);
        }
        selected = index;
        ui.data_mut(|data| data.insert_temp(selection_id, clips[selected].id.clone()));
    }
    let clip = &clips[selected];
    let loaded = loaded.filter(|playback| playback.clip.as_deref() == Some(clip.id.as_str()));

    // Decode the selected clip for its waveform before anything plays.
    let preview = edit
        .sound_preview
        .clone()
        .filter(|preview| preview.clip == clip.id);
    if loaded.is_none() && preview.is_none() {
        request_preview(ui, edit, clips, selected, play);
    }
    publish_deck(ui, header.is_some(), edit, id_salt, clips, &order, play);
    let preview_length = match preview.as_ref().map(|preview| &preview.state) {
        Some(PreviewState::Ready(waveform)) => Some(waveform.duration_secs()),
        _ => None,
    };
    let (position, duration) = match loaded {
        Some(playback) => (playback.position, Some(playback.duration)),
        // A decoded preview is the length itself; the clip's is worked out
        // from its byte count, and may not have one at all (Ogg).
        None => (0.0, preview_length.or(clip.duration)),
    };
    let waveform = loaded.map(|playback| playback.waveform.clone()).or(
        match preview.as_ref().map(|preview| &preview.state) {
            Some(PreviewState::Ready(waveform)) => Some(waveform.clone()),
            _ => None,
        },
    );
    let track_width = ui.available_width().max(1.0);

    // The header's time, speed, volume and zoom.
    if let Some(header_ui) = header_ui.as_mut() {
        let volume = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
            // Its own box, laid out left to right.
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(VOLUME_CONTROL_WIDTH, ICON_BUTTON_SIZE.y),
                Sense::hover(),
            );
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            draw_sound_volume_control(&mut row, edit);
        };
        match (second.as_mut(), centred) {
            (Some(row), Some((_, time))) => {
                header_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    volume(ui, edit);
                });
                draw_play_time_box(row, Some(time), position, duration);
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    draw_zoom_menu(ui, edit, &clip.id, duration, waveform.as_deref(), track_width, loaded);
                });
            }
            _ => {
                header_ui.add_space(8.0);
                draw_play_time_box(header_ui, None, position, duration);
                header_ui.add_space(8.0);
                draw_sound_speed_stepper(header_ui, edit);
                header_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    draw_zoom_menu(ui, edit, &clip.id, duration, waveform.as_deref(), track_width, loaded);
                    ui.add_space(8.0);
                    volume(ui, edit);
                });
            }
        }
    }

    draw_timeline(ui, edit, clips, selected, loaded, preview.as_ref(), play);

    // The region and the status; without a header, the transport, time,
    // zoom, volume and speed too.
    let has_region = stored_region(ui, edit.tag_key, &clip.id).is_some();
    if !in_header || has_region || edit.sound_status.is_some() {
        ui.horizontal(|ui| {
            if !in_header {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_play_and_stop(ui, edit, clips, selected, loaded, play);
                    draw_loop_button(ui, edit);
                });
                draw_play_time(ui, position, duration);
                if let (Some(waveform), Some(duration)) = (waveform.as_ref(), duration) {
                    let min_span = min_view_span(Some(waveform.pcm().sample_rate), track_width);
                    let view = load_view(ui, edit.tag_key, &clip.id, duration, min_span);
                    let around =
                        loaded.map_or(view.start + view.span / 2.0, |playback| playback.position);
                    let mut zoomed = None;
                    if ui.button(ZOOM_OUT_ICON).on_hover_text("Zoom out").clicked() {
                        zoomed = Some(view.zoomed(0.5, around, duration, min_span));
                    }
                    if ui
                        .button("+")
                        .on_hover_text("Zoom in (Ctrl/Cmd + wheel)")
                        .clicked()
                    {
                        zoomed = Some(view.zoomed(2.0, around, duration, min_span));
                    }
                    if ui
                        .add_enabled(!view.whole(duration), egui::Button::new("Fit"))
                        .on_hover_text("Show the whole sound")
                        .clicked()
                    {
                        zoomed = Some(View::fit(duration));
                    }
                    if let Some(view) = zoomed {
                        store_view(ui, edit.tag_key, &clip.id, view, duration);
                    }
                }
            }
            // Read after Stop, which clears it.
            if let Some((start, end)) = stored_region(ui, edit.tag_key, &clip.id) {
                ui.label(
                    RichText::new(format!(
                        "{} \u{2013} {} ({})",
                        format_play_time(start),
                        format_play_time(end),
                        format_play_time(end - start)
                    ))
                    .monospace()
                    .color(foundation_blue()),
                )
                .on_hover_text(
                    "The region played; Loop repeats it. Esc or a click outside clears it.",
                );
            }
            ui.add_space(8.0);
            if in_header {
                draw_sound_status(ui, edit);
            } else {
                draw_sound_output_controls(ui, edit, languages, true);
            }
        });
    }
    draw_sound_errors(ui, edit);

    // Space plays or pauses and Enter stops, in the focused tab, when no text
    // field has the keyboard.
    if edit.sound_has_focus && !keyboard_busy && !ui.ctx().egui_wants_keyboard_input() {
        let (space, enter) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::Space),
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        if space {
            toggle_or_play(edit, clips, selected, loaded, play);
        }
        if enter {
            stop(ui, edit, &clips[selected].id);
        }
    }
    selected
}

/// A card player's clips, each with the play it starts, for the mini player
/// to skip and shuffle through while the tab is out of sight.
pub(super) struct PlayerDeck {
    /// Where the tab's player keeps its selected clip, which a skip moves.
    pub(super) selection_id: egui::Id,
    /// Where it keeps its region, which belongs to the clip it was drawn on.
    pub(super) region_id: egui::Id,
    /// Clip indices in the order the player lists them.
    pub(super) order: Vec<usize>,
    /// Each clip's id and the play it starts, if it has one of its own. A
    /// referenced sound's play stays deferred, so building the deck reads no
    /// other tag.
    pub(super) clips: Vec<(String, Option<DeckPlay>)>,
    language: Option<String>,
    /// The document it was built from: see `FieldEditContext::document_revision`.
    document_revision: (u64, u64),
    /// The workspace of the tab that built it. The deck is kept by tag key,
    /// which another workspace can share; a pane only replaces or drops its
    /// own workspace's deck, and the mini player only reads its sound's.
    pub(super) kit: Option<crate::app::kits::kit::KitId>,
}

impl PlayerDeck {
    /// Whether this deck was built by the tab of `kit`.
    pub(super) fn belongs_to(&self, kit: Option<crate::app::kits::kit::KitId>) -> bool {
        self.kit == kit
    }
}

pub(super) fn deck_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("sound_player_deck", tag_key))
}

/// Keep the tab's [`PlayerDeck`] while its sound is the one loaded: built
/// once per clip list, language and document revision (so a reimport or an
/// edit rebuilds it), and dropped once another sound is or the tab closes.
/// It holds every clip's play, inline audio included, for the one sound
/// loaded at a time.
fn publish_deck(
    ui: &Ui,
    card: bool,
    edit: &FieldEditContext<'_>,
    id_salt: &str,
    clips: &[PlayerClip],
    order: &[usize],
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    if !card {
        return;
    }
    let id = deck_id(edit.tag_key);
    if edit.sound_playback.is_none() {
        // Only this workspace's deck: a same-named tab in another workspace
        // may be the one playing.
        ui.data_mut(|data| {
            if data.get_temp::<std::sync::Arc<PlayerDeck>>(id).is_some_and(|deck| deck.belongs_to(edit.kit)) {
                data.remove::<std::sync::Arc<PlayerDeck>>(id);
            }
        });
        return;
    }
    let fresh = ui
        .data(|data| data.get_temp::<std::sync::Arc<PlayerDeck>>(id))
        .is_some_and(|deck| {
            deck.belongs_to(edit.kit)
                && deck.language.as_deref() == edit.sound_language
                && deck.document_revision == edit.document_revision
                && deck.clips.len() == clips.len()
                && deck.clips.iter().zip(clips).all(|((id, _), clip)| *id == clip.id)
        });
    if fresh {
        return;
    }
    let deck = PlayerDeck {
        selection_id: clip_selection_id(id_salt, edit.tag_key),
        region_id: clip_region_id(edit.tag_key),
        order: order.to_vec(),
        clips: clips
            .iter()
            .enumerate()
            .map(|(index, clip)| {
                let action = match play(index) {
                    Some(ClipPlay::Action(action)) => Some(DeckPlay::Ready(action)),
                    Some(ClipPlay::Deferred(read)) => Some(DeckPlay::Deferred(read)),
                    _ => None,
                };
                (clip.id.clone(), action)
            })
            .collect(),
        language: edit.sound_language.map(str::to_owned),
        document_revision: edit.document_revision,
        kit: edit.kit,
    };
    ui.data_mut(|data| data.insert_temp(id, std::sync::Arc::new(deck)));
}

/// About how wide the header's time, speed, volume and zoom are, with their
/// gaps.
const HEADER_TAIL_WIDTH: f32 =
    TIME_BOX_WIDTH + 150.0 + VOLUME_CONTROL_WIDTH + ZOOM_BUTTON_WIDTH + 2.0 * 8.0 + 3.0 * 16.0;

/// The header's Shuffle, Skip Back, Play, Stop, Skip Forward and Loop.
const TRANSPORT_WIDTH: f32 = 6.0 * ICON_BUTTON_SIZE.x + 5.0 * 4.0;

/// The header's time readout, wide enough for minutes past ten.
const TIME_BOX_WIDTH: f32 = 164.0;

/// The Zoom menu's button.
const ZOOM_BUTTON_WIDTH: f32 = 44.0;

/// The header's time in a read-only cell: where the playhead is, in the
/// playhead's colour, then how long the clip is. In `rect`, or the next
/// place along.
fn draw_play_time_box(ui: &mut Ui, rect: Option<egui::Rect>, position: f64, duration: Option<f64>) {
    let rect = rect.unwrap_or_else(|| {
        ui.allocate_exact_size(Vec2::new(TIME_BOX_WIDTH, ICON_BUTTON_SIZE.y), Sense::hover()).0
    });
    ui.painter().rect(
        rect,
        crate::app::ui_kit::INPUT_CORNER_RADIUS,
        crate::app::ui_kit::style::foundation_input(),
        egui::Stroke::new(1.0_f32, crate::app::ui_kit::style::foundation_input_edge()),
        egui::StrokeKind::Inside,
    );
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &format_play_time(position),
        0.0,
        egui::TextFormat::simple(font.clone(), crate::app::ui_kit::style::playhead()),
    );
    job.append(
        &format!(" / {}", duration.map_or_else(|| "-:--.---".to_owned(), format_play_time)),
        0.0,
        egui::TextFormat::simple(font, text_dark()),
    );
    ui.put(rect, egui::Label::new(job).selectable(false));
}

/// Where the playhead is, and how long the clip is.
fn draw_play_time(ui: &mut Ui, position: f64, duration: Option<f64>) {
    ui.label(
        RichText::new(format!(
            "{} / {}",
            format_play_time(position),
            duration.map_or_else(|| "-:--.---".to_owned(), format_play_time)
        ))
        .monospace()
        .color(text_dark()),
    );
}

/// The Zoom menu: Fit, then a slider from the whole sound to the closest
/// view, with zoom out and in at its ends. Greyed out until there is a
/// waveform to zoom.
fn draw_zoom_menu(
    ui: &mut Ui,
    edit: &FieldEditContext<'_>,
    clip_id: &str,
    duration: Option<f64>,
    waveform: Option<&crate::app::audio::Waveform>,
    track_width: f32,
    loaded: Option<&PlaybackView>,
) {
    let (Some(duration), Some(waveform)) = (duration.filter(|duration| *duration > 0.0), waveform)
    else {
        ui.add_enabled_ui(false, |ui| {
            icon_dropdown_button(ui, ButtonIcon::Find, "Zoom", |_| {});
        });
        return;
    };
    let min_span = min_view_span(Some(waveform.pcm().sample_rate), track_width).min(duration);
    let view = load_view(ui, edit.tag_key, clip_id, duration, min_span);
    let around = loaded.map_or(view.start + view.span / 2.0, |playback| playback.position);
    let whole = view.whole(duration);
    let closest = view.span <= min_span + 1e-9;
    let mut zoomed = None;
    icon_dropdown_button(ui, ButtonIcon::Find, "Zoom (Ctrl/Cmd + wheel)", |ui| {
        ui.horizontal(|ui| {
            // Buttons as they look outside a menu, which flattens them.
            ui.style_mut().visuals.widgets = ui.ctx().global_style().visuals.widgets.clone();
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui
                .add_enabled(!whole, egui::Button::new("Fit").min_size(ICON_BUTTON_SIZE))
                .on_hover_text("Show the whole sound")
                .clicked()
            {
                zoomed = Some(View::fit(duration));
            }
            if ui
                .add_enabled(!whole, egui::Button::new(ZOOM_OUT_ICON).min_size(ICON_BUTTON_SIZE))
                .on_hover_text("Zoom out")
                .clicked()
            {
                zoomed = Some(view.zoomed(0.5, around, duration, min_span));
            }
            // In doublings of the whole sound, so each step looks alike.
            let deepest = (duration / min_span).max(1.0).log2();
            let mut level = (duration / view.span.max(1e-9)).max(1.0).log2();
            ui.spacing_mut().slider_width = 140.0;
            let background = ui.visuals().window_fill;
            if plain_railed_slider(
                ui,
                egui::Slider::new(&mut level, 0.0..=deepest.max(f64::EPSILON)).show_value(false),
                deepest > 0.0,
                background,
            )
            .changed()
            {
                let span = duration / 2f64.powf(level);
                let centre = view.start + view.span / 2.0;
                zoomed = Some(
                    View {
                        start: centre - span / 2.0,
                        span,
                        follow: false,
                    }
                    .clamped(duration, min_span),
                );
            }
            if ui
                .add_enabled(!closest, egui::Button::new("+").min_size(ICON_BUTTON_SIZE))
                .on_hover_text("Zoom in")
                .clicked()
            {
                zoomed = Some(view.zoomed(2.0, around, duration, min_span));
            }
        });
    });
    if let Some(view) = zoomed {
        store_view(ui, edit.tag_key, clip_id, view, duration);
    }
}

/// Play (Pause while playing) and Stop.
fn draw_play_and_stop(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    clips: &[PlayerClip],
    selected: usize,
    loaded: Option<&PlaybackView>,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    let (icon, glyph, hover) = if loaded.is_some_and(|playback| playback.playing) {
        (ButtonIcon::Pause, "\u{23F8}", "Pause (Space)")
    } else {
        (ButtonIcon::Play, "\u{25B6}", "Play (Space)")
    };
    let toggle = icon_button(ui, icon, hover, true, text_dark());
    mark_button(ui, glyph, toggle.rect);
    if toggle.clicked() {
        toggle_or_play(edit, clips, selected, loaded, play);
    }
    let stop_button = icon_button(
        ui,
        ButtonIcon::Stop,
        "Stop, rewind and clear the region (Enter)",
        true,
        text_dark(),
    );
    mark_button(ui, "\u{25A0}", stop_button.rect);
    if stop_button.clicked() {
        stop(ui, edit, &clips[selected].id);
    }
}

fn draw_loop_button(ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
    let looping = edit.sound_looping;
    if selectable_icon_button(ui, ButtonIcon::Loop, "Loop", looping, true).clicked() {
        edit.sound_play_request
            .push_back(SoundAction::SetLooping(!looping));
    }
}

/// Under test, where an icon button of the player was drawn, by the glyph
/// it showed before it had an icon, so the tests find it as painted text.
#[cfg(test)]
fn mark_button(ui: &Ui, glyph: &str, rect: egui::Rect) {
    ui.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(egui::Id::unique("player_button_marks"))
            .push((glyph.to_owned(), rect));
    });
}

#[cfg(not(test))]
fn mark_button(_: &Ui, _: &str, _: egui::Rect) {}

/// The buttons [`mark_button`] marked since this was last asked.
#[cfg(test)]
pub(in crate::app::editor) fn take_button_marks(ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    ctx.data_mut(|data| {
        data.remove_temp::<Vec<(String, egui::Rect)>>(egui::Id::unique("player_button_marks"))
            .unwrap_or_default()
    })
}

/// Where a tab's player keeps the id of its selected clip. Not tied to the
/// widget's place in the layout: the tab and the player are what it belongs to.
pub(in crate::app::editor) fn clip_selection_id(id_salt: &str, tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_selection", id_salt, tag_key))
}

/// Select clip `index` in the player `id_salt` of this tab and play it — for a
/// list beside the player (the dialogue overview) whose rows play through it.
pub(super) fn play_clip_now(
    ctx: &egui::Context,
    edit: &mut FieldEditContext<'_>,
    id_salt: &str,
    clips: &[PlayerClip],
    index: usize,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    let Some(clip) = clips.get(index) else {
        return;
    };
    ctx.data_mut(|data| {
        data.insert_temp(clip_selection_id(id_salt, edit.tag_key), clip.id.clone())
    });
    queue_play(edit, clips, index, play);
}

/// The order clips are listed in: each group where it first appears, and
/// within a group by [`natural_cmp`] on the name.
fn display_order(clips: &[PlayerClip]) -> Vec<usize> {
    let mut groups: Vec<Option<&str>> = Vec::new();
    for clip in clips {
        if !groups.contains(&clip.group.as_deref()) {
            groups.push(clip.group.as_deref());
        }
    }
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by(|&a, &b| {
        let group = |index: usize| {
            groups
                .iter()
                .position(|g| *g == clips[index].group.as_deref())
        };
        group(a)
            .cmp(&group(b))
            .then_with(|| natural_cmp(&clips[a].name, &clips[b].name))
    });
    order
}

/// Compare names the way people count: runs of digits by their value, the
/// rest case-insensitively, so `2` comes before `10` and `pain2` before
/// `pain10`. Names that only differ in case or leading zeros fall back to
/// plain order, so the result is total.
pub(super) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let ordering = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(c), Some(d)) => {
                let ordering = c.to_lowercase().cmp(d.to_lowercase());
                if ordering != Ordering::Equal {
                    return ordering;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// The clip a stored selection names, and whether by its exact id. Every
/// player ends a clip's id with the language it plays in (`pr:perm:lang`,
/// `event:i:name:lang`, `ref:…:lang`), so a language change gives the same
/// clip a new id; without a match by id, the clip whose id differs only in
/// that last part is the one. The selection used to fall back to the first
/// clip, and Play then queued that one rather than pausing the one playing.
fn stored_clip_index(clips: &[PlayerClip], stored: &str) -> Option<(usize, bool)> {
    let stem = |id: &str| id.rsplit_once(':').map_or(id, |(stem, _)| stem).to_owned();
    if let Some(index) = clips.iter().position(|clip| clip.id == stored) {
        return Some((index, true));
    }
    let stored = stem(stored);
    clips.iter().position(|clip| stem(&clip.id) == stored).map(|index| (index, false))
}

/// `group ▸ name`, or the name alone.
fn clip_title(clip: &PlayerClip) -> String {
    match &clip.group {
        Some(group) => format!("{group} \u{25B8} {}", clip.name),
        None => clip.name.clone(),
    }
}

/// Stop and rewind, clearing the region on `clip`: a stop starts over.
fn stop(ui: &Ui, edit: &mut FieldEditContext<'_>, clip: &str) {
    if stored_region(ui, edit.tag_key, clip).is_some() {
        ui.data_mut(|data| data.remove::<(String, f64, f64)>(clip_region_id(edit.tag_key)));
        edit.sound_play_request
            .push_for_clip(SoundAction::SetRegion(None), clip.to_owned());
    }
    edit.sound_play_request.push_back(SoundAction::Stop);
}

/// Pause or resume the selected clip if it is the one loaded, else play it.
fn toggle_or_play(
    edit: &mut FieldEditContext<'_>,
    clips: &[PlayerClip],
    selected: usize,
    loaded: Option<&PlaybackView>,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    if loaded.is_some() {
        edit.sound_play_request.push_back(SoundAction::TogglePause);
    } else {
        queue_play(edit, clips, selected, play);
    }
}

fn queue_play(
    edit: &mut FieldEditContext<'_>,
    clips: &[PlayerClip],
    index: usize,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    match resolve_deferred(play(index)) {
        Some(ClipPlay::Action(action)) => edit
            .sound_play_request
            .play_clip(action, clips[index].id.clone()),
        Some(ClipPlay::CeRef(mut request)) => {
            request.clip = Some(clips[index].id.clone());
            *edit.ce_sound_ref_request = Some(request);
        }
        Some(ClipPlay::Deferred(_)) | None => {}
    }
}

/// Ask for clip `index` to be decoded for its preview. A clip with nothing to
/// play is remembered, so it is not asked for again every frame.
fn request_preview(
    ui: &Ui,
    edit: &mut FieldEditContext<'_>,
    clips: &[PlayerClip],
    index: usize,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    let id = clips[index].id.clone();
    let nothing = nothing_to_preview_id(edit.tag_key);
    let revision = edit.document_revision;
    // What had nothing to preview holds only for the document revision it
    // was found in: a reimport that adds samples, or an edit, asks again.
    // Read in place: the set is asked every frame a clip waits for its
    // preview, and copying it out each time was the cost.
    let known = ui.data_mut(|data| {
        let (seen, clips) = data.get_temp_mut_or_default::<NothingToPreview>(nothing);
        *seen == revision && clips.contains(&id)
    });
    if known {
        return;
    }
    match resolve_deferred(play(index)) {
        Some(ClipPlay::Action(action)) => edit.sound_play_request.preview_clip(action, id),
        Some(ClipPlay::CeRef(mut request)) => {
            // One reference request a frame; a click's play wins it.
            if edit.ce_sound_ref_request.is_none() {
                request.clip = Some(id);
                request.preview = true;
                *edit.ce_sound_ref_request = Some(request);
            }
        }
        Some(ClipPlay::Deferred(_)) | None => ui.data_mut(|data| {
            let (seen, clips) = data.get_temp_mut_or_default::<NothingToPreview>(nothing);
            if *seen != revision {
                *seen = revision;
                clips.clear();
            }
            clips.insert(id);
        }),
    }
}

/// Whether a play for `index` was already queued this frame (by Random).
fn queued_play_for(edit: &FieldEditContext<'_>, clips: &[PlayerClip], index: usize) -> bool {
    let id = clips[index].id.as_str();
    edit.sound_play_request.queued_clip(id)
        || edit
            .ce_sound_ref_request
            .as_ref()
            .is_some_and(|request| request.clip.as_deref() == Some(id))
}

/// Another index than `current` out of `len`, at random.
pub(super) fn random_other(current: usize, len: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    if len < 2 {
        return current;
    }
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos()),
    );
    let step = 1 + (hasher.finish() % (len as u64 - 1)) as usize;
    (current + step) % len
}

/// Half the playhead's head, which sits in the ruler over its line.
const PLAYHEAD_HALF_WIDTH: f32 = 6.0;

/// The timeline: a ruler and a track with the playhead. A click jumps there
/// and a drag scrubs, the sound carrying on from wherever the playhead is
/// put; on a clip that is not loaded yet, a click plays it.
fn draw_timeline(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    clips: &[PlayerClip],
    selected: usize,
    loaded: Option<&PlaybackView>,
    preview: Option<&Preview>,
    play: &mut dyn FnMut(usize) -> Option<ClipPlay>,
) {
    let previewed = match preview.map(|preview| &preview.state) {
        Some(PreviewState::Ready(waveform)) => Some(waveform),
        _ => None,
    };
    let duration = loaded
        .map(|playback| playback.duration)
        .or(previewed.map(|waveform| waveform.duration_secs()))
        .or(clips[selected].duration)
        .unwrap_or(0.0);
    let position = loaded.map_or(0.0, |playback| playback.position);
    // The loaded sound's, else the preview's: unplayed, the playhead at 0.
    let waveform = loaded.map(|playback| &playback.waveform).or(previewed);
    let size = Vec2::new(
        ui.available_width().max(120.0),
        RULER_HEIGHT + track_height(waveform.map(|waveform| waveform.channels())),
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let track =
        egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + RULER_HEIGHT), rect.max);
    painter.rect(
        track,
        3.0,
        foundation_input(),
        egui::Stroke::new(1.0, foundation_input_edge()),
        egui::StrokeKind::Middle,
    );

    // The part of the clip shown: all of it until zoomed. While playing it
    // pages along with the playhead, unless panned or zoomed by hand.
    let clip_id = clips[selected].id.clone();
    let min_span = min_view_span(
        waveform.map(|waveform| waveform.pcm().sample_rate),
        track.width(),
    );
    let mut view = load_view(ui, edit.tag_key, &clip_id, duration, min_span);
    let playing = loaded.is_some_and(|playback| playback.playing);
    let was_playing_id = was_playing_id(edit.tag_key);
    if playing
        && !ui
            .data(|data| data.get_temp::<bool>(was_playing_id))
            .unwrap_or(false)
    {
        view.follow = true;
    }
    ui.data_mut(|data| data.insert_temp(was_playing_id, playing));
    if playing
        && view.follow
        && !view.whole(duration)
        && (position < view.start || position > view.start + view.span)
    {
        view.start = position - view.span * 0.05;
        view = view.clamped(duration, min_span);
    }

    let x_of = |seconds: f64| {
        if view.span > 0.0 {
            track.left() + ((seconds - view.start) / view.span) as f32 * track.width()
        } else {
            track.left()
        }
    };

    // Ruler: a tick every "nice" step that leaves room for its label.
    if duration > 0.0 && view.span > 0.0 {
        let step = ruler_step(view.span, track.width());
        let mut tick = (view.start / step).ceil() * step;
        while tick <= view.start + view.span + 1e-9 {
            let x = x_of(tick);
            painter.line_segment(
                [
                    egui::pos2(x, rect.top() + RULER_HEIGHT - 4.0),
                    egui::pos2(x, rect.top() + RULER_HEIGHT),
                ],
                egui::Stroke::new(1.0, grid_line()),
            );
            painter.text(
                egui::pos2(x + 2.0, rect.top()),
                egui::Align2::LEFT_TOP,
                format_ruler_time(tick, step),
                egui::FontId::proportional(10.0),
                subtle_dark(),
            );
            tick += step;
        }
    }

    // The waveform, then the playhead over it.
    let head = x_of(position);
    match waveform {
        Some(waveform) => draw_lanes(ui, &painter, track, waveform, head, view),
        None => {
            let note = match preview.map(|preview| &preview.state) {
                Some(PreviewState::Pending) => "Loading waveform\u{2026}".to_owned(),
                Some(PreviewState::Failed(reason)) => reason.clone(),
                _ => "Play to see the waveform".to_owned(),
            };
            painter.text(
                track.center(),
                egui::Align2::CENTER_CENTER,
                note,
                egui::FontId::proportional(11.0),
                subtle_dark(),
            );
        }
    }
    // The region: a band over the lanes, its edges marked.
    let region_id = clip_region_id(edit.tag_key);
    let mut region = stored_region(ui, edit.tag_key, &clip_id);
    if let Some((start, end)) = region {
        let band = egui::Rect::from_min_max(
            egui::pos2(x_of(start), track.top()),
            egui::pos2(x_of(end), track.bottom()),
        );
        painter.rect_filled(band, 0.0, foundation_blue().gamma_multiply(0.18));
        for x in [band.left(), band.right()] {
            painter.line_segment(
                [egui::pos2(x, track.top()), egui::pos2(x, track.bottom())],
                egui::Stroke::new(1.5, foundation_blue()),
            );
        }
    }

    let head_color = playhead();
    // Unclipped, so the head's half before the start still shows.
    let painter = ui.painter_at(rect.expand2(Vec2::new(PLAYHEAD_HALF_WIDTH, 0.0)));
    painter.line_segment(
        [
            egui::pos2(head, track.top()),
            egui::pos2(head, track.bottom()),
        ],
        egui::Stroke::new(2.0, head_color),
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(head - PLAYHEAD_HALF_WIDTH, track.top() - 13.0),
            egui::pos2(head + PLAYHEAD_HALF_WIDTH, track.top() - 13.0),
            egui::pos2(head + PLAYHEAD_HALF_WIDTH, track.top() - 5.0),
            egui::pos2(head, track.top() + 1.0),
            egui::pos2(head - PLAYHEAD_HALF_WIDTH, track.top() - 5.0),
        ],
        head_color,
        egui::Stroke::NONE,
    ));

    // Hover: where a click would land.
    if let Some(pointer) = response.hover_pos().filter(|_| duration > 0.0) {
        let x = pointer.x.clamp(track.left(), track.right());
        painter.line_segment(
            [egui::pos2(x, track.top()), egui::pos2(x, track.bottom())],
            egui::Stroke::new(1.0, text_dark().gamma_multiply(0.4)),
        );
    }

    let time_at = |x: f32| {
        view.start + (((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64) * view.span
    };
    let edge_grab = 5.0;
    let near = |x: f32, seconds: f64| (x - x_of(seconds)).abs() <= edge_grab;
    // The ruler (and the playhead's head) scrub; the lanes select.
    let in_ruler = |pointer: egui::Pos2| {
        pointer.y < track.top() || (pointer.x - head).abs() <= PLAYHEAD_HALF_WIDTH
    };
    let (pressed, moved, origin) = ui.input(|input| {
        (
            input.pointer.any_pressed(),
            input.pointer.delta() != Vec2::ZERO,
            input.pointer.press_origin(),
        )
    });
    let set_region = |edit: &mut FieldEditContext<'_>, region: Option<(f64, f64)>| {
        match region {
            Some((start, end)) => {
                ui.data_mut(|data| data.insert_temp(region_id, (clip_id.clone(), start, end)));
            }
            None => ui.data_mut(|data| data.remove::<(String, f64, f64)>(region_id)),
        }
        edit.sound_play_request
            .push_for_clip(SoundAction::SetRegion(region), clip_id.clone());
    };

    // Whether a press scrubs or selects is decided once, as it goes down:
    // the playhead moves with every seek, so asking again each frame turned
    // a scrub of the head off a few points into the drag, and turned a
    // region drag into a scrub once the head passed under its start.
    let gesture_id = scrub_gesture_id(edit.tag_key);
    if pressed
        && response.is_pointer_button_down_on()
        && let Some(origin) = origin
    {
        ui.data_mut(|data| data.insert_temp(gesture_id, in_ruler(origin)));
    }
    let gesture = ui.data(|data| data.get_temp::<bool>(gesture_id));
    let scrub_gesture = |origin: egui::Pos2| gesture.unwrap_or_else(|| in_ruler(origin));

    // Scrubbing: seek when the button goes down on the ruler and whenever the
    // pointer moves while it is held — not again on release, which would pull
    // a playing sound back by the time the click took.
    let scrubbing = origin.is_some_and(scrub_gesture);
    if let Some(pointer) = response.interact_pointer_pos()
        && scrubbing
        && loaded.is_some()
        && response.is_pointer_button_down_on()
        && (pressed || moved)
    {
        edit.sound_play_request
            .push_back(SoundAction::Seek(time_at(pointer.x)));
    }

    // Selecting: a drag across the lanes draws a region from where it began,
    // or moves the edge it began on.
    let drag_id = drag_anchor_id(edit.tag_key);
    if response.drag_started()
        && let Some(origin) = origin.filter(|origin| !scrub_gesture(*origin))
        && duration > 0.0
    {
        let anchor = match region {
            Some((start, end)) if near(origin.x, start) => end,
            Some((start, end)) if near(origin.x, end) => start,
            _ => time_at(origin.x),
        };
        ui.data_mut(|data| data.insert_temp(drag_id, anchor));
    }
    // A press egui calls a drag (held past the click time, or moved up or
    // down) draws nothing until it has gone a few points across: one that
    // never does is a click, which keeps the region it lands in and seeks,
    // rather than a zero-width region that replaced it.
    let widened_id = drag_widened_id(edit.tag_key);
    let mut lanes_click = None;
    if let Some(anchor) = ui.data(|data| data.get_temp::<f64>(drag_id)) {
        let mut widened = ui.data(|data| data.get_temp::<bool>(widened_id)).unwrap_or(false);
        if let Some(pointer) = response.interact_pointer_pos()
            && response.dragged()
        {
            let other = time_at(pointer.x);
            if !widened && (x_of(other) - x_of(anchor)).abs() >= 3.0 {
                widened = true;
                ui.data_mut(|data| data.insert_temp(widened_id, true));
            }
            let drawn = (anchor.min(other), anchor.max(other));
            if widened && region != Some(drawn) {
                region = Some(drawn);
                set_region(edit, region);
            }
        }
        if response.drag_stopped() {
            ui.data_mut(|data| {
                data.remove::<f64>(drag_id);
                data.remove::<bool>(widened_id);
            });
            if widened {
                // Drawn, then brought back to almost nothing: no region.
                if let Some((start, end)) = region
                    && x_of(end) - x_of(start) < 3.0
                {
                    region = None;
                    set_region(edit, None);
                }
            } else if let Some(pointer) = response.interact_pointer_pos() {
                lanes_click = Some(pointer);
            }
        }
    }
    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && !in_ruler(pointer)
    {
        lanes_click = Some(pointer);
    }

    if !response.is_pointer_button_down_on() && gesture.is_some() {
        ui.data_mut(|data| data.remove::<bool>(gesture_id));
    }

    // A click on the lanes: off the region clears it; then seek there, or
    // play from there.
    if let Some(pointer) = lanes_click {
        let seconds = time_at(pointer.x);
        if region.is_some_and(|(start, end)| seconds < start || seconds > end) {
            region = None;
            set_region(edit, None);
        }
        if loaded.is_some() {
            edit.sound_play_request
                .push_back(SoundAction::Seek(seconds));
        } else {
            queue_play(edit, clips, selected, play);
            // A previewed clip plays at once, so it can start where clicked.
            // A referenced sound's play is resolved after every pane has
            // drawn, so it carries the start itself: a seek queued now
            // would reach the audio before the play and be lost.
            if previewed.is_some() {
                match edit.ce_sound_ref_request.as_mut().filter(|request| !request.preview) {
                    Some(request) => request.start = Some(seconds),
                    None => edit.sound_play_request.push_back(SoundAction::Seek(seconds)),
                }
            }
        }
    } else if response.clicked() && loaded.is_none() {
        queue_play(edit, clips, selected, play);
    }

    // Escape clears the region, in the focused tab.
    if region.is_some()
        && edit.sound_has_focus
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        set_region(edit, None);
    }

    if let Some(pointer) = response.hover_pos()
        && let Some((start, end)) = region
        && !in_ruler(pointer)
        && (near(pointer.x, start) || near(pointer.x, end))
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    // Ctrl/Cmd + wheel (or a pinch) zooms around the pointer; a sideways
    // scroll (Shift + wheel) pans. A plain wheel is left to the page.
    if let Some(pointer) = response.hover_pos()
        && duration > 0.0
    {
        let (zoom, pan) = ui.input(|input| (input.zoom_delta(), input.smooth_scroll_delta.x));
        if zoom != 1.0 {
            view = view.zoomed(f64::from(zoom), time_at(pointer.x), duration, min_span);
        }
        if pan != 0.0 && !view.whole(duration) {
            view.start -= f64::from(pan / track.width()) * view.span;
            view.follow = false;
            view = view.clamped(duration, min_span);
        }
    }
    store_view(ui, edit.tag_key, &clip_id, view, duration);
    if let Some(waveform) = waveform.filter(|_| !view.whole(duration))
        && let Some(moved) = draw_overview(ui, waveform, duration, view)
    {
        store_view(
            ui,
            edit.tag_key,
            &clip_id,
            moved.clamped(duration, min_span),
            duration,
        );
    }

    response.on_hover_text(if loaded.is_some() || previewed.is_some() {
        "Click to jump \u{00B7} drag to select a region \u{00B7} drag the ruler to scrub \u{00B7} \
         Ctrl/Cmd + wheel zooms, Shift + wheel scrolls"
    } else {
        "Click to play"
    });
}

/// The part of a clip the timeline shows, in seconds. `follow` pages it
/// along with the playhead while playing; panning or zooming by hand turns
/// it off until playing starts again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub(super) start: f64,
    pub(super) span: f64,
    pub(super) follow: bool,
}

impl View {
    fn fit(duration: f64) -> Self {
        Self {
            start: 0.0,
            span: duration.max(0.0),
            follow: true,
        }
    }

    /// Kept within the clip and between `min_span` and the whole of it.
    fn clamped(self, duration: f64, min_span: f64) -> Self {
        let span = self.span.clamp(min_span.min(duration), duration.max(0.0));
        Self {
            start: self.start.clamp(0.0, (duration - span).max(0.0)),
            span,
            follow: self.follow,
        }
    }

    fn zoomed(self, factor: f64, around: f64, duration: f64, min_span: f64) -> Self {
        let fraction = if self.span > 0.0 {
            ((around - self.start) / self.span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let span = (self.span / factor).clamp(min_span.min(duration), duration);
        Self {
            start: around - fraction * span,
            span,
            follow: false,
        }
        .clamped(duration, min_span)
    }

    fn whole(&self, duration: f64) -> bool {
        self.span >= duration - 1e-9
    }
}

/// The clips of a tab found to have nothing to preview, with the document
/// revision they were found in.
type NothingToPreview = ((u64, u64), HashSet<String>);

fn nothing_to_preview_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_nothing_to_preview", tag_key))
}

/// Forget, for every open player, which clips had nothing to preview. The
/// set holds for one document revision, but a looping or dialogue clip reads
/// another `.sound`, which can appear or change on disk while this document
/// stays as it was; the index refresh that sees the files change calls this,
/// so those clips ask again instead of waiting for the tab to reopen.
pub(in crate::app) fn forget_unplayable_previews(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let tag_keys: Vec<String> = data
            .get_temp_mut_or_default::<HashSet<(String, String)>>(players_id())
            .iter()
            .map(|(_, tag_key)| tag_key.clone())
            .collect();
        for tag_key in &tag_keys {
            data.remove::<NothingToPreview>(nothing_to_preview_id(tag_key));
        }
    });
}

fn was_playing_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_was_playing", tag_key))
}

fn drag_anchor_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_drag_anchor", tag_key))
}

/// Whether the lanes drag under way has gone far enough across to draw a
/// region.
fn drag_widened_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_drag_widened", tag_key))
}

/// Whether the press held on the timeline scrubs (`true`) or selects.
fn scrub_gesture_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_scrub_gesture", tag_key))
}

/// Every player drawn, as (player, tab), so a closed tab's can be forgotten.
fn players_id() -> egui::Id {
    egui::Id::unique("clip_players")
}

fn register_player(ctx: &egui::Context, id_salt: &str, tag_key: &str) {
    ctx.data_mut(|data| {
        // Looked up by borrowed names: this runs for every player drawn,
        // every frame, and is almost always already there.
        let players = data.get_temp_mut_or_default::<HashSet<(String, String)>>(players_id());
        if !players.iter().any(|(salt, key)| salt == id_salt && key == tag_key) {
            players.insert((id_salt.to_owned(), tag_key.to_owned()));
        }
    });
}

/// Forget what each closed tab's player kept — its selection, region, view
/// and the rest — once `is_open` says the tab is gone. Run every frame,
/// like the audio state's own check, so every way a tab closes counts.
pub(in crate::app) fn forget_closed_players(ctx: &egui::Context, is_open: impl Fn(&str) -> bool) {
    // Only the closed ones are copied out, not the whole set every frame.
    // `is_open` reads the app's kits, never the context, so it is safe to
    // call while the context's data is locked.
    let closed: Vec<(String, String)> = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<HashSet<(String, String)>>(players_id())
            .iter()
            .filter(|(_, tag_key)| !is_open(tag_key))
            .cloned()
            .collect()
    });
    if closed.is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        for (id_salt, tag_key) in &closed {
            data.remove::<String>(clip_selection_id(id_salt, tag_key));
            data.remove::<(String, f64, f64)>(clip_region_id(tag_key));
            data.remove::<(String, View)>(clip_view_id(tag_key));
            data.remove::<NothingToPreview>(nothing_to_preview_id(tag_key));
            data.remove::<bool>(was_playing_id(tag_key));
            data.remove::<f64>(drag_anchor_id(tag_key));
            data.remove::<bool>(scrub_gesture_id(tag_key));
            data.remove::<bool>(drag_widened_id(tag_key));
            data.remove::<std::sync::Arc<PlayerDeck>>(deck_id(tag_key));
        }
        let players = data.get_temp_mut_or_default::<HashSet<(String, String)>>(players_id());
        for player in &closed {
            players.remove(player);
        }
    });
}

fn clip_view_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_view", tag_key))
}

/// The view a tab's player has on `clip`: the whole clip until zoomed.
pub(super) fn load_view(ui: &Ui, tag_key: &str, clip: &str, duration: f64, min_span: f64) -> View {
    ui.data(|data| data.get_temp::<(String, View)>(clip_view_id(tag_key)))
        .filter(|(view_clip, _)| view_clip == clip)
        .map(|(_, view)| view.clamped(duration, min_span))
        .unwrap_or_else(|| View::fit(duration))
}

/// Keep a zoomed or scrolled view. The whole clip is not kept: it is what a
/// clip shows by default, and a length not known yet (a referenced sound
/// before its preview decodes) would otherwise be kept as a zero-length view
/// that the real length later clamps to the narrowest zoom.
fn store_view(ui: &Ui, tag_key: &str, clip: &str, view: View, duration: f64) {
    ui.data_mut(|data| {
        if duration <= 0.0 || view.whole(duration) {
            data.remove::<(String, View)>(clip_view_id(tag_key));
        } else {
            data.insert_temp(clip_view_id(tag_key), (clip.to_owned(), view));
        }
    });
}

/// The narrowest view: about eight points a sample, or a millisecond when
/// the rate is not known yet.
fn min_view_span(sample_rate: Option<u32>, width: f32) -> f64 {
    match sample_rate {
        Some(rate) if rate > 0 => f64::from(width.max(1.0) / 8.0) / f64::from(rate),
        _ => 0.001,
    }
}

/// Where a tab's player keeps its region: the clip it is on, and its start
/// and end in seconds.
fn clip_region_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("clip_player_region", tag_key))
}

/// The region a tab's player has on `clip`, if any.
fn stored_region(ui: &Ui, tag_key: &str, clip: &str) -> Option<(f64, f64)> {
    ui.data(|data| data.get_temp::<(String, f64, f64)>(clip_region_id(tag_key)))
        .filter(|(region_clip, _, _)| region_clip == clip)
        .map(|(_, start, end)| (start, end))
}

/// One lane per channel across `track`: for each physical pixel column, a
/// bar from the column's lowest to highest sample and a brighter core of its
/// RMS, played columns (left of `head`) in the accent and the rest muted.
fn draw_lanes(
    ui: &Ui,
    painter: &egui::Painter,
    track: egui::Rect,
    waveform: &crate::app::audio::Waveform,
    head: f32,
    view: View,
) {
    let channels = waveform.channels().max(1);
    let lane_height = track.height() / f32::from(channels);
    let pixels_per_point = ui.ctx().pixels_per_point();
    let columns = (track.width() * pixels_per_point).floor().max(1.0) as usize;
    let column_width = track.width() / columns as f32;
    let rate = f64::from(waveform.pcm().sample_rate.max(1));
    let first = view.start * rate;
    let last = ((view.start + view.span) * rate).min(waveform.frames() as f64);
    let frames_per_column = (last - first).max(0.0) / columns as f64;
    let labels = crate::app::audio::channel_labels(channels);
    let played = foundation_blue();
    let unplayed = subtle_dark().gamma_multiply(0.55);
    let mut mesh = egui::Mesh::default();
    for channel in 0..channels as usize {
        let lane = egui::Rect::from_min_size(
            egui::pos2(track.left(), track.top() + lane_height * channel as f32),
            Vec2::new(track.width(), lane_height),
        );
        let middle = lane.center().y;
        let half = lane_height * 0.45;
        painter.line_segment(
            [
                egui::pos2(lane.left(), middle),
                egui::pos2(lane.right(), middle),
            ],
            egui::Stroke::new(1.0, grid_line().gamma_multiply(0.6)),
        );
        if channel > 0 {
            painter.line_segment(
                [
                    egui::pos2(lane.left(), lane.top()),
                    egui::pos2(lane.right(), lane.top()),
                ],
                egui::Stroke::new(1.0, grid_line()),
            );
        }
        if frames_per_column < 1.0 {
            // Closer than a sample a pixel: a line through the samples, and
            // a dot on each once they are far enough apart to tell.
            draw_samples(painter, waveform, channel, track, lane, first, last, head);
            continue;
        }
        for column in 0..columns {
            let start = (first + column as f64 * frames_per_column) as u64;
            let end = ((first + (column + 1) as f64 * frames_per_column) as u64).max(start + 1);
            let Some(peak) = waveform.peak(channel, start, end) else {
                break;
            };
            let left = track.left() + column as f32 * column_width;
            let y = |sample: f32| middle - sample / 32768.0 * half;
            let color = if left < head { played } else { unplayed };
            mesh.add_colored_rect(
                egui::Rect::from_min_max(
                    egui::pos2(left, y(f32::from(peak.max))),
                    egui::pos2(
                        left + column_width,
                        y(f32::from(peak.min)).max(y(f32::from(peak.max)) + 1.0 / pixels_per_point),
                    ),
                ),
                color.gamma_multiply(0.55),
            );
            let rms = peak.rms() * 32768.0;
            if rms > 0.0 {
                mesh.add_colored_rect(
                    egui::Rect::from_min_max(
                        egui::pos2(left, y(rms.min(f32::from(peak.max).max(0.0)))),
                        egui::pos2(
                            left + column_width,
                            y(-rms.min(-f32::from(peak.min).max(0.0))),
                        ),
                    ),
                    color,
                );
            }
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    // Labels last, over the waveform.
    if channels > 1 {
        for (channel, label) in labels.iter().enumerate() {
            painter.text(
                egui::pos2(
                    track.left() + 4.0,
                    track.top() + lane_height * channel as f32 + 1.0,
                ),
                egui::Align2::LEFT_TOP,
                label,
                egui::FontId::proportional(9.0),
                subtle_dark(),
            );
        }
    }
}

/// One channel's samples from frame `first` to `last` as a line across
/// `track`, in `lane`; past six points a sample, with a dot on each.
#[allow(clippy::too_many_arguments)]
fn draw_samples(
    painter: &egui::Painter,
    waveform: &crate::app::audio::Waveform,
    channel: usize,
    track: egui::Rect,
    lane: egui::Rect,
    first: f64,
    last: f64,
    head: f32,
) {
    let pcm = waveform.pcm();
    let channels = pcm.channels as usize;
    let span = (last - first).max(1e-9);
    let middle = lane.center().y;
    let half = lane.height() * 0.45;
    let point = |frame: u64| {
        let sample = pcm.samples[frame as usize * channels + channel];
        egui::pos2(
            track.left() + ((frame as f64 - first) / span) as f32 * track.width(),
            middle - f32::from(sample) / 32768.0 * half,
        )
    };
    let from = first.floor().max(0.0) as u64;
    let to = (last.ceil() as u64 + 1).min(waveform.frames());
    let color = |x: f32| {
        if x < head {
            foundation_blue()
        } else {
            subtle_dark()
        }
    };
    let dots = track.width() as f64 / span >= 6.0;
    let mut previous: Option<egui::Pos2> = None;
    for frame in from..to {
        let here = point(frame);
        if let Some(previous) = previous {
            painter.line_segment([previous, here], egui::Stroke::new(1.5, color(here.x)));
        }
        if dots {
            painter.circle_filled(here, 2.0, color(here.x));
        }
        previous = Some(here);
    }
}

/// The whole clip in a strip under the lanes, with the part shown boxed:
/// drag the box to scroll, click elsewhere to centre the view there. The
/// view the strip moved to, if it did.
fn draw_overview(
    ui: &mut Ui,
    waveform: &crate::app::audio::Waveform,
    duration: f64,
    view: View,
) -> Option<View> {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(120.0), OVERVIEW_HEIGHT),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, foundation_input());
    let columns = rect.width().max(1.0) as usize;
    let frames_per_column = waveform.frames() as f64 / columns as f64;
    let mut mesh = egui::Mesh::default();
    for column in 0..columns {
        let start = (column as f64 * frames_per_column) as u64;
        let end = (((column + 1) as f64 * frames_per_column) as u64).max(start + 1);
        let loudest = (0..waveform.channels() as usize)
            .filter_map(|channel| waveform.peak(channel, start, end))
            .map(|peak| f32::from(peak.max).max(-f32::from(peak.min)) / 32768.0)
            .fold(0.0, f32::max);
        let x = rect.left() + column as f32;
        let half = rect.height() * 0.45 * loudest;
        mesh.add_colored_rect(
            egui::Rect::from_min_max(
                egui::pos2(x, rect.center().y - half),
                egui::pos2(x + 1.0, rect.center().y + half.max(0.5)),
            ),
            subtle_dark().gamma_multiply(0.55),
        );
    }
    painter.add(egui::Shape::mesh(mesh));
    let x_of = |seconds: f64| rect.left() + (seconds / duration) as f32 * rect.width();
    let shown = egui::Rect::from_min_max(
        egui::pos2(x_of(view.start), rect.top()),
        egui::pos2(
            x_of(view.start + view.span).max(x_of(view.start) + 3.0),
            rect.bottom(),
        ),
    );
    painter.rect(
        shown,
        2.0,
        foundation_blue().gamma_multiply(0.2),
        egui::Stroke::new(1.0, foundation_blue()),
        egui::StrokeKind::Middle,
    );
    let response =
        response.on_hover_text("The whole sound: drag the box to scroll, click to centre");
    let mut moved = None;
    if response.dragged() {
        let shift = f64::from(response.drag_delta().x / rect.width()) * duration;
        moved = Some(View {
            start: view.start + shift,
            follow: false,
            ..view
        });
    } else if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let at = f64::from((pointer.x - rect.left()) / rect.width()) * duration;
        moved = Some(View {
            start: at - view.span / 2.0,
            follow: false,
            ..view
        });
    }
    moved
}

/// The ruler's tick spacing: the smallest of a set of round steps that
/// keeps ticks at least ~70 points apart.
pub(super) fn ruler_step(duration: f64, width: f32) -> f64 {
    // Round steps up to an hour, so even a long piece of music in a narrow
    // track is ruled at whole minutes rather than at a fraction of its length.
    const STEPS: [f64; 23] = [
        0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0,
        30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0,
    ];
    let ticks = (width / 70.0).max(1.0) as f64;
    STEPS
        .into_iter()
        .find(|step| duration / step <= ticks)
        .unwrap_or(duration / ticks)
}

/// A ruler label: seconds with as many decimals as the step needs, written
/// `m:ss` past a minute with the same decimals, so ticks a tenth apart past
/// a minute still read apart.
fn format_ruler_time(seconds: f64, step: f64) -> String {
    // The fewest decimals that write the step exactly, so a quarter-second
    // step labels its ticks 0.25, 0.75, not 0.2, 0.8.
    let decimals = (0..3usize)
        .find(|&places| {
            let scaled = step * 10f64.powi(places as i32);
            (scaled - scaled.round()).abs() < 1e-6
        })
        .unwrap_or(3);
    if seconds < 60.0 {
        return format!("{seconds:.decimals$}");
    }
    // Rounded to the shown precision before it is split, so 119.96 s reads
    // 2:00.0 rather than 1:60.0.
    let scale = 10u64.pow(decimals as u32);
    let units = (seconds * scale as f64).round() as u64;
    let minutes = units / (60 * scale);
    let whole = (units / scale) % 60;
    if decimals == 0 {
        format!("{minutes}:{whole:02}")
    } else {
        format!("{minutes}:{whole:02}.{:0decimals$}", units % scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A language change gives every clip a new id; the clip picked stays
    /// picked rather than jumping back to the first.
    #[test]
    fn a_language_change_keeps_the_picked_clip() {
        let clip = |id: &str| PlayerClip { id: id.to_owned(), name: id.to_owned(), group: None, duration: None };
        let clips = [clip("0:0:english"), clip("0:1:english"), clip("0:2:english")];
        assert_eq!(stored_clip_index(&clips, "0:1:english"), Some((1, true)));
        assert_eq!(stored_clip_index(&clips, "0:2:"), Some((2, false)), "from no language");
        assert_eq!(stored_clip_index(&clips, "0:1:french"), Some((1, false)));
        assert_eq!(stored_clip_index(&clips, "0:7:english"), None);
    }

    /// A disk change forgets which clips had nothing to preview, for every
    /// open player, so a clip whose referenced sound has since appeared is
    /// asked for again without its document changing.
    #[test]
    fn a_disk_change_forgets_the_clips_with_nothing_to_preview() {
        let ctx = egui::Context::default();
        register_player(&ctx, "salt", r"sound\a");
        ctx.data_mut(|data| {
            let (_, clips) = data.get_temp_mut_or_default::<NothingToPreview>(nothing_to_preview_id(r"sound\a"));
            clips.insert(r"ref:0:sound\b:english".to_owned());
        });
        forget_unplayable_previews(&ctx);
        let left = ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<NothingToPreview>(nothing_to_preview_id(r"sound\a")).1.len()
        });
        assert_eq!(left, 0);
    }

    /// Past a minute a ruler label keeps the decimals its step needs.
    #[test]
    fn ruler_labels_past_a_minute_keep_the_steps_decimals() {
        assert_eq!(format_ruler_time(61.1, 0.1), "1:01.1");
        assert_eq!(format_ruler_time(61.2, 0.1), "1:01.2");
        assert_eq!(format_ruler_time(119.96, 0.1), "2:00.0");
        assert_eq!(format_ruler_time(75.0, 5.0), "1:15");
        assert_eq!(format_ruler_time(1.5, 0.5), "1.5");
        assert_eq!(format_ruler_time(0.75, 0.25), "0.75");
        assert_eq!(format_ruler_time(0.002, 0.001), "0.002");
    }

    /// A long view is ruled at a round step, not at its length over the ticks.
    #[test]
    fn a_long_view_is_ruled_at_whole_minutes() {
        let step = ruler_step(20.0 * 60.0, 1000.0);
        assert_eq!(step % 60.0, 0.0, "{step}");
    }
    use crate::app::audio::{SoundOwner, SoundRequest, SoundRequests};
    use std::collections::VecDeque;

    #[test]
    fn sound_picker_search_keeps_groups_counts_and_original_indices() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let clips = vec![
            PlayerClip {
                id: "a".to_owned(),
                name: "sound10".to_owned(),
                group: Some("weapons".to_owned()),
                duration: None,
            },
            PlayerClip {
                id: "b".to_owned(),
                name: "sound2".to_owned(),
                group: Some("vehicles".to_owned()),
                duration: None,
            },
            PlayerClip {
                id: "c".to_owned(),
                name: "sound1".to_owned(),
                group: Some("weapons".to_owned()),
                duration: None,
            },
        ];
        let order = display_order(&clips);
        let frame = |events| {
            let mut result = None;
            let output = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        result =
                            draw_clip_selector(ui, "sound_test", "tag", &clips, &order, 0, 240.0);
                    });
                },
            );
            (result, output)
        };
        let pos = egui::pos2(80.0, 18.0);
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(Vec::new());
        frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        frame(vec![pointer(pos, false)]);
        frame(Vec::new());
        let (_, output) = frame(vec![egui::Event::Text("SOUND2".to_owned())]);
        let text_shape = |text: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape),
                    _ => None,
                })
        };
        assert!(text_shape("vehicles").is_some());
        assert!(text_shape("weapons").is_none());
        assert!(
            text_shape("(3)").is_some(),
            "show the total, not the filtered count"
        );
        let row = text_shape("sound2").expect("case-insensitive sound search");
        let row_pos = row.pos + row.galley.size() * 0.5;
        frame(vec![
            egui::Event::PointerMoved(row_pos),
            pointer(row_pos, true),
        ]);
        let (selection, _) = frame(vec![pointer(row_pos, false)]);
        assert_eq!(selection, Some(1));
    }

    fn clips_of(duration: Option<f64>) -> Vec<PlayerClip> {
        ["a", "b", "c"]
            .into_iter()
            .map(|name| PlayerClip {
                id: format!("id-{name}"),
                name: name.to_owned(),
                group: None,
                duration,
            })
            .collect()
    }

    fn owner() -> SoundOwner {
        SoundOwner {
            kit: crate::app::kits::kit::KitId(1),
            key: "test".to_owned(),
        }
    }

    /// What the player draws and queues over a few frames.
    struct Harness {
        ctx: egui::Context,
        playback: Option<PlaybackView>,
        focused: bool,
        queued: VecDeque<SoundRequest>,
        /// Painted text and where, from the last frame.
        texts: Vec<(String, egui::Rect)>,
        /// The waveform's bars from the last frame: each rect and its colour.
        bars: Vec<(egui::Rect, egui::Color32)>,
        /// Filled rects from the last frame, with their fill.
        fills: Vec<(egui::Rect, egui::Color32)>,
        /// Line segments painted in the last frame.
        segments: usize,
        /// The vertical ones among them, as their x and y range.
        verticals: Vec<(f32, f32, f32)>,
        /// The input clock: a 60th of a second a frame, so a hover tooltip
        /// waits its delay as it would for a real pointer.
        time: f64,
        /// The clips previews were asked for, in order.
        previewed: Vec<String>,
        /// The tab's preview, as the audio state would hand it over.
        preview: Option<Preview>,
        /// Playback speed, as the audio state would hand it over.
        speed: f32,
        /// Whether the clips' lengths are known before they decode (a
        /// sound's permutations) or not (a dialogue's referenced sounds).
        lengths_known: bool,
        timeline: egui::Rect,
        /// Plays resolve as a referenced sound on a Campaign Evolved mount
        /// does: a reference request for after the frame.
        reference_plays: bool,
        /// The last reference request a frame left, if any.
        reference: Option<CeSoundRefRequest>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                playback: None,
                focused: true,
                queued: VecDeque::new(),
                texts: Vec::new(),
                bars: Vec::new(),
                fills: Vec::new(),
                segments: 0,
                verticals: Vec::new(),
                time: 0.0,
                previewed: Vec::new(),
                preview: None,
                speed: 1.0,
                lengths_known: true,
                timeline: egui::Rect::NOTHING,
                reference_plays: false,
                reference: None,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let time = self.time;
            let clips = clips_of(self.lengths_known.then_some(2.0));
            let mut sinks = EditSinks::default();
            let playback = self.playback.clone();
            let preview = self.preview.clone();
            let speed = self.speed;
            let focused = self.focused;
            let reference_plays = self.reference_plays;
            let mut reference = None;
            let queued = &mut self.queued;
            let timeline = &mut self.timeline;
            let output = crate::app::run_ui_test(
                &self.ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 400.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                        edit.sound_play_request = SoundRequests::new(queued, Some(owner()));
                        edit.sound_playback = playback.clone();
                        edit.sound_preview = preview.clone();
                        edit.sound_speed = speed;
                        edit.sound_has_focus = focused;
                        draw_clip_player(ui, None, &mut edit, "test", &clips, &[], &mut |index| {
                            if reference_plays {
                                return Some(ClipPlay::CeRef(CeSoundRefRequest {
                                    group_tag: u32::from_be_bytes(*b"snd!"),
                                    reference: clips[index].name.clone(),
                                    label: clips[index].name.clone(),
                                    extract: false,
                                    clip: None,
                                    preview: false,
                                    start: None,
                                }));
                            }
                            Some(ClipPlay::Action(SoundAction::PlayEvent {
                                event_name: clips[index].name.clone(),
                                label: clips[index].name.clone(),
                                tags_root: None,
                            }))
                        });
                        reference = edit.ce_sound_ref_request.take();
                    });
                },
            );
            if reference.is_some() {
                self.reference = reference;
            }
            self.bars = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .flat_map(|mesh| {
                    // `add_colored_rect` adds four vertices per rect.
                    mesh.vertices
                        .chunks(4)
                        .map(|quad| {
                            let rect = egui::Rect::from_points(
                                &quad.iter().map(|v| v.pos).collect::<Vec<_>>(),
                            );
                            (rect, quad[0].color)
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            self.verticals = output
                .shapes
                .iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::LineSegment { points: [a, b], .. } if a.x == b.x => {
                        Some((a.x, a.y.min(b.y), a.y.max(b.y)))
                    }
                    _ => None,
                })
                .collect();
            self.segments = output
                .shapes
                .iter()
                .filter(|clipped| matches!(clipped.shape, egui::Shape::LineSegment { .. }))
                .count();
            self.fills = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect) => Some((rect.rect, rect.fill)),
                    _ => None,
                })
                .collect();
            self.texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .chain(take_button_marks(&self.ctx))
                .collect();
            // The track is the widest stroke-filled rect: find it through the
            // ruler's first label, which sits on its left edge.
            if let Some((_, zero)) = self
                .texts
                .iter()
                .find(|(text, _)| text == "0.0" || text == "0.00" || text == "0")
            {
                *timeline = egui::Rect::from_min_max(
                    egui::pos2(zero.left() - 2.0, zero.top() + RULER_HEIGHT),
                    egui::pos2(800.0 - 8.0, zero.top() + RULER_HEIGHT + TRACK_HEIGHT),
                );
            }
        }

        /// The `nth` (top to bottom, left to right) painted text equal to `text`.
        fn find(&self, text: &str, nth: usize) -> egui::Pos2 {
            let mut found: Vec<egui::Rect> = self
                .texts
                .iter()
                .filter(|(shown, _)| shown == text)
                .map(|(_, rect)| *rect)
                .collect();
            found.sort_by(|a, b| {
                a.top()
                    .total_cmp(&b.top())
                    .then(a.left().total_cmp(&b.left()))
            });
            found
                .get(nth)
                .unwrap_or_else(|| panic!("no {nth}th {text:?} in {:?}", self.texts))
                .center()
        }

        fn click(&mut self, pos: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            // Slide onto the target over a few frames, as a real pointer
            // does: egui hit-tests a press against where the pointer was, and
            // counts a single jump as no movement at all — which shows a
            // widget's hover tooltip at once, and the press then lands on it.
            for offset in [6.0, 3.0, 0.0] {
                self.frame(vec![egui::Event::PointerMoved(
                    pos - egui::vec2(offset, 0.0),
                )]);
            }
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
        }

        /// Press at `from`, move to `to` over a few frames, release there.
        fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
            for step in 1..=4 {
                let pos = from + (to - from) * (step as f32 / 4.0);
                self.frame(vec![egui::Event::PointerMoved(pos)]);
            }
            self.frame(vec![button(to, false)]);
            self.frame(Vec::new());
        }

        /// A point `fraction` of the way along the track, on the lanes.
        fn lanes_at(&self, fraction: f32) -> egui::Pos2 {
            let track = self.timeline;
            egui::pos2(track.left() + track.width() * fraction, track.center().y)
        }

        /// A point `fraction` of the way along the ruler.
        fn ruler_at(&self, fraction: f32) -> egui::Pos2 {
            let track = self.timeline;
            egui::pos2(
                track.left() + track.width() * fraction,
                track.top() - RULER_HEIGHT / 2.0,
            )
        }

        /// Click into the value box at `at`, replace its text with `text`
        /// and press Enter.
        fn type_into(&mut self, at: egui::Pos2, text: &str) {
            self.click(at);
            let key = |key, modifiers| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            self.frame(vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
            self.frame(vec![egui::Event::Text(text.to_owned())]);
            self.frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
            self.frame(Vec::new());
        }

        fn key(&mut self, key: egui::Key) {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![event(true), event(false)]);
        }

        /// The plays and transport actions queued since the last call;
        /// previews are counted apart, by [`Self::previews`].
        fn take(&mut self) -> Vec<(Option<String>, String)> {
            let (previews, rest): (Vec<_>, Vec<_>) =
                self.queued.drain(..).partition(|request| request.preview);
            self.previewed
                .extend(previews.into_iter().filter_map(|request| request.clip));
            rest.into_iter()
                .map(|request| {
                    let action = match request.action {
                        SoundAction::PlayEvent { event_name, .. } => format!("play {event_name}"),
                        SoundAction::TogglePause => "toggle".to_owned(),
                        SoundAction::Stop => "stop".to_owned(),
                        SoundAction::Seek(seconds) => format!("seek {seconds:.1}"),
                        SoundAction::SetRegion(Some((start, end))) => {
                            format!("region {start:.1}-{end:.1}")
                        }
                        SoundAction::SetRegion(None) => "region none".to_owned(),
                        SoundAction::SetSpeed(speed) => format!("speed {speed:.2}"),
                        SoundAction::SetVolume(volume) => format!("volume {volume:.2}"),
                        _ => "other".to_owned(),
                    };
                    (request.clip, action)
                })
                .collect()
        }
    }

    /// `channels` channels of `frames` frames at 1 kHz, channel `c` holding
    /// `sample(c, frame)`.
    fn sound(channels: u16, frames: usize, sample: impl Fn(usize, usize) -> i16) -> PlaybackView {
        PlaybackView {
            duration: frames as f64 / 1000.0,
            waveform: std::sync::Arc::new(crate::app::audio::Waveform::new(std::sync::Arc::new(
                blam_tags::audio::DecodedPcm {
                    samples: (0..frames)
                        .flat_map(|f| (0..channels as usize).map(move |c| (f, c)))
                        .map(|(f, c)| sample(c, f))
                        .collect(),
                    channels,
                    sample_rate: 1000,
                },
            ))),
            ..loaded("id-a", false)
        }
    }

    fn loaded(clip: &str, playing: bool) -> PlaybackView {
        PlaybackView {
            label: clip.to_owned(),
            clip: Some(clip.to_owned()),
            position: 0.0,
            duration: 2.0,
            playing,
            looping: false,
            waveform: std::sync::Arc::new(crate::app::audio::Waveform::new(std::sync::Arc::new(
                blam_tags::audio::DecodedPcm {
                    samples: vec![0; 2 * 1000],
                    channels: 2,
                    sample_rate: 1000,
                },
            ))),
        }
    }

    #[test]
    fn play_plays_the_selected_clip_and_toggles_it_once_loaded() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        h.frame(Vec::new());
        // "▶" is Next on the clip row, then Play on the transport row.
        let play = h.find("\u{25B6}", 1);
        h.click(play);
        assert_eq!(h.take(), [(Some("id-a".to_owned()), "play a".to_owned())]);

        h.playback = Some(loaded("id-a", true));
        h.frame(Vec::new());
        let pause = h.find("\u{23F8}", 0);
        h.click(pause);
        assert_eq!(h.take(), [(None, "toggle".to_owned())]);
    }

    #[test]
    fn next_switches_playback_while_playing_and_only_selects_when_not() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        h.frame(Vec::new());
        let next = h.find("\u{25B6}", 0);
        h.click(next);
        assert!(h.take().is_empty(), "nothing playing: Next only selects");
        h.frame(Vec::new());
        assert!(h.texts.iter().any(|(text, _)| text == "b"), "b is selected");

        h.playback = Some(loaded("id-b", true));
        h.frame(Vec::new());
        h.click(next);
        assert_eq!(h.take(), [(Some("id-c".to_owned()), "play c".to_owned())]);
    }

    #[test]
    fn random_plays_another_clip() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        h.frame(Vec::new());
        let random = h.find(RANDOM_ICON, 0);
        h.click(random);
        let queued = h.take();
        assert_eq!(queued.len(), 1, "{queued:?}");
        assert_ne!(
            queued[0].0.as_deref(),
            Some("id-a"),
            "random picked the current clip"
        );
    }

    /// A click on the lanes seeks once; dragging the ruler scrubs, seeking
    /// on every frame it moves.
    #[test]
    fn the_lanes_seek_on_a_click_and_the_ruler_scrubs() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", true));
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(
            h.timeline.width() > 100.0,
            "timeline not found: {:?}",
            h.timeline
        );
        h.click(h.lanes_at(0.5));
        assert_eq!(h.take(), [(None, "seek 1.0".to_owned())]);

        let press = egui::Event::PointerButton {
            pos: h.ruler_at(0.25),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![egui::Event::PointerMoved(h.ruler_at(0.25)), press]);
        h.playback = Some(PlaybackView {
            position: 0.5,
            ..loaded("id-a", true)
        });
        let to = h.ruler_at(0.75);
        h.frame(vec![egui::Event::PointerMoved(to)]);
        let seeks: Vec<String> = h.take().into_iter().map(|(_, action)| action).collect();
        assert_eq!(seeks, ["seek 0.5", "seek 1.5"]);
    }

    /// A press that moves up or down but never across (or is held past the
    /// click time) is a click: the region it lands in stays, and it seeks,
    /// rather than a zero-width region replacing it.
    #[test]
    fn a_drag_that_never_goes_across_is_a_click_that_keeps_the_region() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", false));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        h.take();
        let at = h.lanes_at(0.5);
        h.drag(at, at + egui::vec2(0.0, 12.0));
        assert_eq!(h.take(), [(None, "seek 1.0".to_owned())]);
    }

    /// Grabbing the playhead in the lanes scrubs for the whole drag, though
    /// each seek moves the head away from where the press began.
    #[test]
    fn grabbing_the_playhead_in_the_lanes_scrubs_for_the_whole_drag() {
        let mut h = Harness::new();
        h.playback = Some(PlaybackView {
            position: 0.5,
            ..loaded("id-a", true)
        });
        h.frame(Vec::new());
        h.frame(Vec::new());
        let from = h.lanes_at(0.25);
        let press = egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![egui::Event::PointerMoved(from), press]);
        for (fraction, position) in [(0.5, 1.0), (0.75, 1.5)] {
            let to = h.lanes_at(fraction);
            h.frame(vec![egui::Event::PointerMoved(to)]);
            h.playback = Some(PlaybackView {
                position,
                ..loaded("id-a", true)
            });
        }
        let actions: Vec<String> = h.take().into_iter().map(|(_, action)| action).collect();
        assert_eq!(actions, ["seek 0.5", "seek 1.0", "seek 1.5"]);
    }

    /// A drag across the lanes selects a region of this clip, drawn and read
    /// out; a drag too narrow to mean anything is a click.
    #[test]
    fn dragging_the_lanes_selects_a_region() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", false));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        let queued = h.take();
        assert_eq!(
            queued.last(),
            Some(&(Some("id-a".to_owned()), "region 0.5-1.5".to_owned())),
            "{queued:?}"
        );
        assert!(
            h.texts
                .iter()
                .any(|(text, _)| text == "0:00.500 \u{2013} 0:01.500 (0:01.000)")
        );
        let band = foundation_blue().gamma_multiply(0.18);
        let drawn = h
            .fills
            .iter()
            .find(|(_, fill)| *fill == band)
            .map(|(rect, _)| *rect)
            .expect("no region band drawn");
        assert!(
            (drawn.left() - h.lanes_at(0.25).x).abs() < 2.0
                && (drawn.right() - h.lanes_at(0.75).x).abs() < 2.0,
            "the band does not cover the region: {drawn:?}"
        );

        // Grabbing an edge moves that edge.
        h.drag(h.lanes_at(0.75), h.lanes_at(0.5));
        assert_eq!(
            h.take().last().map(|(_, action)| action.as_str()),
            Some("region 0.5-1.0")
        );

        // A click outside clears it and seeks.
        h.click(h.lanes_at(0.9));
        assert_eq!(
            h.take(),
            [
                (Some("id-a".to_owned()), "region none".to_owned()),
                (None, "seek 1.8".to_owned()),
            ]
        );
    }

    /// Escape clears the region in the focused tab, and so does picking
    /// another clip: a region belongs to the clip it was drawn on.
    #[test]
    fn escape_and_another_clip_clear_the_region() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", false));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        h.take();
        h.key(egui::Key::Escape);
        assert_eq!(
            h.take(),
            [(Some("id-a".to_owned()), "region none".to_owned())]
        );

        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        h.take();
        let next = h.find("\u{25B6}", 0);
        h.click(next);
        assert_eq!(
            h.take(),
            [(Some("id-a".to_owned()), "region none".to_owned())]
        );
    }

    #[test]
    fn space_toggles_only_in_the_focused_tab() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", true));
        h.frame(Vec::new());
        h.key(egui::Key::Space);
        assert_eq!(h.take(), [(None, "toggle".to_owned())]);

        h.focused = false;
        h.key(egui::Key::Space);
        assert!(h.take().is_empty(), "an unfocused tab took Space");

        h.focused = true;
        h.key(egui::Key::Enter);
        assert_eq!(h.take(), [(None, "stop".to_owned())]);
    }

    fn lane_labels(h: &Harness) -> Vec<String> {
        let mut labels: Vec<(f32, String)> = h
            .texts
            .iter()
            .filter(|(text, _)| ["M", "L", "R", "C", "LFE", "Ls", "Rs"].contains(&text.as_str()))
            .map(|(text, rect)| (rect.top(), text.clone()))
            .collect();
        labels.sort_by(|a, b| a.0.total_cmp(&b.0));
        labels.into_iter().map(|(_, text)| text).collect()
    }

    /// One lane per channel, labelled in WAVE order; mono is one unlabelled
    /// lane, and 5.1 gets six shorter ones.
    #[test]
    fn the_track_has_a_lane_per_channel() {
        for (channels, labels) in [
            (1, vec![]),
            (2, vec!["L", "R"]),
            (6, vec!["L", "R", "C", "LFE", "Ls", "Rs"]),
        ] {
            let mut h = Harness::new();
            h.playback = Some(sound(channels, 2000, |_, _| 8000));
            h.frame(Vec::new());
            h.frame(Vec::new());
            assert_eq!(lane_labels(&h), labels, "{channels} channel(s)");
            // With no bars the span below is negative and passes; the track
            // must draw its waveform for the bound to mean anything.
            assert!(!h.bars.is_empty(), "{channels}: the track drew no waveform");
            let tallest = h
                .bars
                .iter()
                .map(|(rect, _)| rect.bottom())
                .fold(0.0, f32::max);
            let shortest = h
                .bars
                .iter()
                .map(|(rect, _)| rect.top())
                .fold(f32::MAX, f32::min);
            let expected = if channels > 2 {
                16.0 * f32::from(channels)
            } else {
                64.0
            };
            assert!(
                tallest - shortest > 0.0 && tallest - shortest <= expected,
                "{channels}: bars span {}",
                tallest - shortest
            );
        }
    }

    /// Each lane draws its own channel: silence stays flat while a full-scale
    /// channel fills its lane, and the bars left of the playhead are drawn
    /// played.
    #[test]
    fn each_lane_draws_its_channel_and_the_played_part() {
        let mut h = Harness::new();
        // Left silent, right a full-scale square wave.
        let mut view = sound(2, 2000, |c, f| {
            if c == 0 {
                0
            } else if f % 2 == 0 {
                30000
            } else {
                -30000
            }
        });
        view.position = 1.0; // halfway through the 2 s
        h.playback = Some(view);
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(!h.bars.is_empty(), "no waveform drawn");
        let labels: Vec<&(String, egui::Rect)> = h
            .texts
            .iter()
            .filter(|(text, _)| text == "L" || text == "R")
            .collect();
        let lane_split = labels.iter().find(|(text, _)| text == "R").unwrap().1.top() - 1.0;
        let height = |upper: bool| {
            h.bars
                .iter()
                .filter(|(rect, _)| (rect.center().y < lane_split) == upper)
                .map(|(rect, _)| rect.height())
                .fold(0.0, f32::max)
        };
        assert!(
            height(true) < 2.0,
            "the silent left lane drew {}",
            height(true)
        );
        assert!(
            height(false) > 20.0,
            "the loud right lane drew only {}",
            height(false)
        );

        let middle =
            h.bars.iter().map(|(rect, _)| rect.center().x).sum::<f32>() / h.bars.len() as f32;
        let played = foundation_blue();
        let is_played =
            |color: &egui::Color32| *color == played || *color == played.gamma_multiply(0.55);
        let left_played = h
            .bars
            .iter()
            .filter(|(rect, _)| rect.right() < middle - 20.0)
            .all(|(_, color)| is_played(color));
        let right_unplayed = h
            .bars
            .iter()
            .filter(|(rect, _)| rect.left() > middle + 20.0)
            .all(|(_, color)| !is_played(color));
        assert!(left_played, "bars before the playhead are not drawn played");
        assert!(right_unplayed, "bars after the playhead are drawn played");
    }

    /// A glyph the fonts lack draws as an empty box; ⤨ did.
    ///
    /// This compares what each glyph draws with what a character no font has
    /// draws, rather than asking `Fonts::has_glyphs`: egui 0.36 answers that
    /// by checking that the face owning the character is not the face of the
    /// replacement box, so every glyph of the emoji font that also supplies
    /// the box (◀ ▶ 🔀 🌐 🔊 among them) is reported missing though it draws.
    #[test]
    fn every_player_glyph_is_in_the_app_s_fonts() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |_| {});
        // Where in the font atlas each glyph of `text` comes from.
        let drawn = |text: &str| -> Vec<([u16; 2], [u16; 2])> {
            let galley = ctx.fonts_mut(|fonts| {
                fonts.layout_no_wrap(
                    text.to_owned(),
                    egui::FontId::proportional(14.0),
                    egui::Color32::WHITE,
                )
            });
            galley
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter())
                .map(|glyph| (glyph.uv_rect.min, glyph.uv_rect.max))
                .collect()
        };
        // U+0378 and U+0379 are unassigned, so no font has them: both draw
        // the replacement box, and the check below must call them missing.
        let replacement = drawn("\u{378}");
        assert_eq!(replacement.len(), 1);
        assert_eq!(drawn("\u{379}"), replacement);
        let is_missing = |glyph: &str| drawn(glyph).iter().any(|uv| *uv == replacement[0]);
        assert!(is_missing("\u{379}"), "the check sees a missing glyph");
        let missing: Vec<&str> = PLAYER_GLYPHS
            .into_iter()
            .filter(|glyph| is_missing(glyph))
            .collect();
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }

    #[test]
    fn names_sort_the_way_people_count() {
        let mut names = vec![
            "10", "2", "1", "15", "11", "pain10", "pain2", "Pain3", "a", "01",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "01", "1", "2", "10", "11", "15", "a", "pain2", "Pain3", "pain10"
            ]
        );
    }

    /// The dropdown lists 1, 2 … 10, and Previous/Next step through that
    /// order; groups keep the order the tag gives them.
    #[test]
    fn the_dropdown_and_next_follow_natural_order() {
        let clip = |name: &str, group: &str| PlayerClip {
            id: format!("{group}/{name}"),
            name: name.to_owned(),
            group: Some(group.to_owned()),
            duration: None,
        };
        let clips = [
            clip("1", "b"),
            clip("10", "b"),
            clip("11", "b"),
            clip("2", "b"),
            clip("x", "a"),
        ];
        let names: Vec<&str> = display_order(&clips)
            .into_iter()
            .map(|index| clips[index].name.as_str())
            .collect();
        assert_eq!(names, ["1", "2", "10", "11", "x"]);
    }

    fn ready_preview(view: PlaybackView) -> Preview {
        Preview {
            clip: "id-a".to_owned(),
            state: PreviewState::Ready(view.waveform),
        }
    }

    /// An idle player asks for its selected clip's preview, and only until
    /// one is on its way; a loaded clip needs none.
    #[test]
    fn an_idle_player_asks_for_its_selected_clip_s_preview_once() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        h.take();
        assert_eq!(h.previewed, ["id-a"]);

        h.preview = Some(Preview {
            clip: "id-a".to_owned(),
            state: PreviewState::Pending,
        });
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.take();
        assert_eq!(h.previewed, ["id-a"], "asked again while one was pending");

        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", false));
        h.frame(Vec::new());
        h.take();
        assert!(h.previewed.is_empty(), "a loaded clip was previewed");
    }

    /// The preview's waveform shows before anything plays, unplayed; while
    /// it decodes, and if it cannot, the track says so.
    #[test]
    fn the_preview_s_waveform_shows_before_playing() {
        let mut h = Harness::new();
        h.preview = Some(ready_preview(sound(2, 2000, |_, f| {
            if f % 2 == 0 { 20000 } else { -20000 }
        })));
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(!h.bars.is_empty(), "no waveform before playing");
        assert!(
            h.bars.iter().all(|(_, color)| *color != foundation_blue()
                && *color != foundation_blue().gamma_multiply(0.55)),
            "an unplayed preview is drawn as played"
        );

        h.preview = Some(Preview {
            clip: "id-a".to_owned(),
            state: PreviewState::Pending,
        });
        h.frame(Vec::new());
        assert!(
            h.texts
                .iter()
                .any(|(text, _)| text == "Loading waveform\u{2026}")
        );

        h.preview = Some(Preview {
            clip: "id-a".to_owned(),
            state: PreviewState::Failed("no source loaded".to_owned()),
        });
        h.frame(Vec::new());
        assert!(h.texts.iter().any(|(text, _)| text == "no source loaded"));
    }

    /// On a Campaign Evolved mount a referenced sound's play is resolved
    /// after the frame, so a click on its previewed timeline carries where to
    /// start with the play, not as a seek that would reach the audio first.
    #[test]
    fn clicking_a_previewed_reference_carries_its_start_with_the_play() {
        let mut h = Harness::new();
        h.reference_plays = true;
        h.preview = Some(ready_preview(sound(1, 2000, |_, _| 1000)));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.take();
        h.reference = None;
        h.click(h.lanes_at(0.75));
        let request = h.reference.take().expect("the click made no reference request");
        assert!(!request.preview);
        assert_eq!(request.start, Some(1.5));
        assert!(
            h.take().iter().all(|(_, action)| !action.starts_with("seek")),
            "a seek was queued apart from the play"
        );
    }

    /// A previewed clip plays from where its timeline is clicked.
    #[test]
    fn clicking_a_previewed_timeline_plays_from_there() {
        let mut h = Harness::new();
        h.preview = Some(ready_preview(sound(1, 2000, |_, _| 1000)));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.take();
        let track = h.timeline;
        let at = egui::pos2(track.left() + track.width() * 0.75, track.center().y);
        h.click(at);
        assert_eq!(
            h.take(),
            [
                (Some("id-a".to_owned()), "play a".to_owned()),
                (None, "seek 1.5".to_owned()),
            ]
        );
    }

    fn stored_view(h: &Harness) -> Option<View> {
        h.ctx
            .data(|data| data.get_temp::<(String, View)>(clip_view_id("test")))
            .map(|(_, view)| view)
    }

    #[test]
    fn zooming_keeps_the_time_under_the_pointer() {
        let whole = View::fit(10.0);
        let zoomed = whole.zoomed(4.0, 5.0, 10.0, 0.01);
        assert!((zoomed.span - 2.5).abs() < 1e-9);
        // 5 s was halfway across, and still is.
        assert!(((5.0 - zoomed.start) / zoomed.span - 0.5).abs() < 1e-9);
        assert!(!zoomed.follow, "a zoom by hand stops following");
        // Near the end, the view stays inside the clip.
        let end = whole.zoomed(4.0, 9.9, 10.0, 0.01);
        assert!(end.start + end.span <= 10.0 + 1e-9);
        // Never narrower than the narrowest, never wider than the clip.
        assert!((whole.zoomed(1e9, 5.0, 10.0, 0.01).span - 0.01).abs() < 1e-9);
        assert!((zoomed.zoomed(1e-9, 5.0, 10.0, 0.01).span - 10.0).abs() < 1e-9);
    }

    fn wheel(delta: egui::Vec2, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
            phase: egui::TouchPhase::Move,
            unit: egui::MouseWheelUnit::Point,
            delta,
            modifiers,
        }
    }

    /// A pinch zooms around the pointer, and the ruler and clicks follow the
    /// view; a plain wheel is left to the page; Shift + wheel pans; the
    /// overview strip shows only while zoomed in.
    #[test]
    fn the_timeline_zooms_and_pans() {
        let mut h = Harness::new();
        h.playback = Some(sound(1, 2000, |_, f| (f % 100) as i16 * 100));
        h.frame(Vec::new());
        h.frame(Vec::new());
        let middle = h.lanes_at(0.5);

        // A plain wheel scrolls the page, not the view.
        h.frame(vec![
            egui::Event::PointerMoved(middle),
            wheel(egui::vec2(0.0, -40.0), egui::Modifiers::NONE),
        ]);
        h.frame(Vec::new());
        // Nothing kept is the whole clip.
        assert!(
            stored_view(&h).is_none(),
            "a plain wheel zoomed: {:?}",
            stored_view(&h)
        );

        // Pinch-zoom by 4 around the middle: 0.75 s – 1.25 s.
        h.frame(vec![
            egui::Event::PointerMoved(middle),
            egui::Event::Zoom(4.0),
        ]);
        h.frame(Vec::new());
        let view = stored_view(&h).expect("no view stored");
        assert!(
            (view.span - 0.5).abs() < 1e-6 && (view.start - 0.75).abs() < 1e-6,
            "{view:?}"
        );
        assert!(
            h.texts.iter().any(|(text, _)| text == "0.80"),
            "the ruler did not follow: {:?}",
            h.texts
        );

        // A click at the track's quarter point is a quarter of the way into the view.
        h.take();
        h.click(h.lanes_at(0.25));
        let seeks: Vec<String> = h.take().into_iter().map(|(_, action)| action).collect();
        assert_eq!(seeks, ["seek 0.9"]);

        // Shift + wheel pans later in the clip.
        for _ in 0..8 {
            h.frame(vec![
                egui::Event::PointerMoved(middle),
                wheel(egui::vec2(0.0, -40.0), egui::Modifiers::SHIFT),
            ]);
        }
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        let panned = stored_view(&h).unwrap();
        assert!(
            panned.start != view.start,
            "Shift + wheel did not pan: {panned:?}"
        );
        assert!(
            (panned.span - view.span).abs() < 1e-9,
            "panning changed the zoom"
        );
    }

    /// The overview strip appears once zoomed in, and dragging its box
    /// scrolls the view.
    #[test]
    fn the_overview_strip_scrolls_a_zoomed_view() {
        let mut h = Harness::new();
        h.playback = Some(sound(1, 2000, |_, f| (f % 100) as i16 * 100));
        h.frame(Vec::new());
        h.frame(Vec::new());
        let strip = |h: &Harness| {
            h.fills
                .iter()
                .find(|(rect, fill)| {
                    rect.height() == OVERVIEW_HEIGHT && *fill == foundation_input()
                })
                .map(|(rect, _)| *rect)
        };
        assert!(strip(&h).is_none(), "an overview strip on an unzoomed view");
        h.ctx.data_mut(|data| {
            data.insert_temp(
                clip_view_id("test"),
                (
                    "id-a".to_owned(),
                    View {
                        start: 0.0,
                        span: 0.5,
                        follow: false,
                    },
                ),
            )
        });
        h.frame(Vec::new());
        h.frame(Vec::new());
        let strip = strip(&h).expect("no overview strip while zoomed");
        // The box covers the first quarter; drag it right by a quarter.
        let from = egui::pos2(strip.left() + strip.width() * 0.125, strip.center().y);
        let to = egui::pos2(strip.left() + strip.width() * 0.375, strip.center().y);
        h.drag(from, to);
        let view = stored_view(&h).unwrap();
        assert!((view.start - 0.5).abs() < 0.05, "{view:?}");
    }

    /// While playing, the view pages along with the playhead; once panned by
    /// hand it stays put.
    #[test]
    fn a_zoomed_view_follows_the_playhead_until_panned() {
        let mut h = Harness::new();
        let mut view = sound(1, 2000, |_, _| 1000);
        view.playing = true;
        view.position = 1.6;
        h.playback = Some(view);
        h.ctx.data_mut(|data| {
            data.insert_temp(
                clip_view_id("test"),
                (
                    "id-a".to_owned(),
                    View {
                        start: 0.0,
                        span: 0.5,
                        follow: true,
                    },
                ),
            )
        });
        h.frame(Vec::new());
        let followed = stored_view(&h).unwrap();
        assert!(
            followed.start <= 1.6 && 1.6 <= followed.start + followed.span,
            "{followed:?}"
        );

        h.ctx.data_mut(|data| {
            data.insert_temp(
                clip_view_id("test"),
                (
                    "id-a".to_owned(),
                    View {
                        start: 0.0,
                        span: 0.5,
                        follow: false,
                    },
                ),
            )
        });
        h.frame(Vec::new());
        assert_eq!(
            stored_view(&h).unwrap().start,
            0.0,
            "a panned view followed"
        );
    }

    /// Closer than a sample a pixel, the lanes draw the samples as a line.
    #[test]
    fn a_close_zoom_draws_the_samples() {
        let mut h = Harness::new();
        h.playback = Some(sound(1, 2000, |_, f| if f % 2 == 0 { 8000 } else { -8000 }));
        h.ctx.data_mut(|data| {
            data.insert_temp(
                clip_view_id("test"),
                (
                    "id-a".to_owned(),
                    View {
                        start: 1.0,
                        span: 0.02,
                        follow: false,
                    },
                ),
            )
        });
        h.frame(Vec::new());
        h.frame(Vec::new());
        // (The overview strip under the track still draws its own bars.)
        let track = h.timeline;
        assert!(
            !h.bars.iter().any(|(rect, _)| track.contains(rect.center())),
            "bars in the track at a close zoom"
        );
        assert!(h.segments >= 19, "only {} sample segments", h.segments);
    }

    /// Ctrl/Cmd + wheel zooms (egui turns it into a zoom, as it does a pinch).
    #[test]
    fn command_wheel_zooms() {
        let mut h = Harness::new();
        h.playback = Some(sound(1, 2000, |_, f| (f % 100) as i16 * 100));
        h.frame(Vec::new());
        h.frame(Vec::new());
        let middle = h.lanes_at(0.5);
        for _ in 0..3 {
            h.frame(vec![
                egui::Event::PointerMoved(middle),
                wheel(egui::vec2(0.0, 40.0), egui::Modifiers::COMMAND),
            ]);
        }
        let view = stored_view(&h).expect("no view stored");
        assert!(view.span < 2.0, "Ctrl/Cmd + wheel did not zoom: {view:?}");
    }

    /// Closing a tab forgets what its player kept; another tab's stays.
    #[test]
    fn closing_a_tab_forgets_its_player() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", false));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        let next = h.find("\u{25B6}", 0);
        h.click(next);
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        let kept = |h: &Harness| {
            h.ctx.data(|data| {
                (
                    data.get_temp::<String>(clip_selection_id("test", "test"))
                        .is_some(),
                    data.get_temp::<(String, f64, f64)>(clip_region_id("test"))
                        .is_some(),
                )
            })
        };
        assert_eq!(kept(&h), (true, true), "nothing was kept to forget");

        forget_closed_players(&h.ctx, |tag_key| tag_key == "test");
        assert_eq!(kept(&h), (true, true), "an open tab's player was forgotten");

        forget_closed_players(&h.ctx, |_| false);
        assert_eq!(kept(&h), (false, false), "a closed tab's player was kept");
    }

    /// Stop clears the region as well as rewinding, from the button or Enter.
    #[test]
    fn stop_clears_the_region() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", true));
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        h.take();
        let stop = h.find("\u{25A0}", 0);
        h.click(stop);
        assert_eq!(
            h.take(),
            [
                (Some("id-a".to_owned()), "region none".to_owned()),
                (None, "stop".to_owned()),
            ]
        );
        assert!(
            !h.texts.iter().any(|(text, _)| text.contains('\u{2013}')),
            "the region is still read out"
        );

        h.drag(h.lanes_at(0.25), h.lanes_at(0.75));
        h.take();
        h.key(egui::Key::Enter);
        assert_eq!(
            h.take(),
            [
                (Some("id-a".to_owned()), "region none".to_owned()),
                (None, "stop".to_owned()),
            ]
        );

        // With no region, Stop only stops.
        h.click(stop);
        assert_eq!(h.take(), [(None, "stop".to_owned())]);
    }

    /// The speed slider reads out a percentage, and a double-click puts it
    /// back to 100%.
    #[test]
    fn the_speed_slider_shows_a_percentage_and_resets() {
        let mut h = Harness::new();
        h.speed = 2.5;
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(
            h.texts.iter().any(|(text, _)| text == SPEED_ICON),
            "no speed slider"
        );
        let value = h.find("250%", 0);
        h.take();
        // Double-click the slider's track, just left of its value.
        let track = value - egui::vec2(60.0, 0.0);
        for offset in [6.0, 3.0, 0.0] {
            h.frame(vec![egui::Event::PointerMoved(
                track - egui::vec2(offset, 0.0),
            )]);
        }
        let button = |pressed| egui::Event::PointerButton {
            pos: track,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![button(true)]);
        h.frame(vec![button(false)]);
        h.frame(vec![button(true)]);
        h.frame(vec![button(false)]);
        let speeds: Vec<String> = h
            .take()
            .into_iter()
            .map(|(_, action)| action)
            .filter(|action| action.starts_with("speed"))
            .collect();
        assert_eq!(
            speeds.last().map(String::as_str),
            Some("speed 1.00"),
            "{speeds:?}"
        );
    }

    /// Volume and speed are parted by a divider, so each slider's icon (drawn
    /// after its value) reads as its own; without languages there is no
    /// second one.
    #[test]
    fn a_divider_parts_volume_from_speed() {
        let mut h = Harness::new();
        h.frame(Vec::new());
        h.frame(Vec::new());
        let volume_icon = h.find("\u{1F50A}", 0);
        let speed_icon = h.find(SPEED_ICON, 0);
        let between: Vec<f32> = h
            .verticals
            .iter()
            .filter(|(x, top, bottom)| {
                *x > volume_icon.x
                    && *x < speed_icon.x
                    && *top <= volume_icon.y
                    && *bottom >= volume_icon.y
            })
            .map(|(x, _, _)| *x)
            .collect();
        // The speed slider sits between them too; only its divider is a
        // full-height vertical line in that row.
        assert_eq!(
            between.len(),
            1,
            "dividers between volume and speed: {between:?}"
        );
        let after_speed = h
            .verticals
            .iter()
            .filter(|(x, top, bottom)| {
                *x > speed_icon.x && *top <= speed_icon.y && *bottom >= speed_icon.y
            })
            .count();
        assert_eq!(
            after_speed, 0,
            "a divider before a language picker that is not there"
        );
    }

    /// A clip whose length is unknown until its preview decodes (a dialogue's
    /// referenced sound) opens showing all of it, not the narrowest zoom.
    #[test]
    fn a_clip_of_unknown_length_opens_unzoomed() {
        let mut h = Harness::new();
        h.lengths_known = false;
        h.preview = Some(Preview {
            clip: "id-a".to_owned(),
            state: PreviewState::Pending,
        });
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.preview = Some(ready_preview(sound(1, 2000, |_, f| (f % 100) as i16 * 100)));
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(
            stored_view(&h).is_none(),
            "a view was kept: {:?}",
            stored_view(&h)
        );
        assert!(
            h.texts.iter().any(|(text, _)| text == "2.0"),
            "the ruler does not reach the end: {:?}",
            h.texts.iter().map(|(text, _)| text).collect::<Vec<_>>()
        );
    }

    /// A percentage typed into the volume or speed box is taken as a
    /// percentage, may go past the slider's end, and Enter confirming it
    /// does not reach the player's Enter (stop).
    #[test]
    fn typed_percentages_stand_and_enter_does_not_stop() {
        let mut h = Harness::new();
        h.playback = Some(loaded("id-a", true));
        h.frame(Vec::new());
        h.frame(Vec::new());
        let volume = h.find("100%", 0);
        let speed = h.find("100%", 1);
        h.take();

        h.type_into(volume, "50");
        let queued = h.take();
        assert_eq!(
            queued.last().map(|(_, action)| action.as_str()),
            Some("volume 0.50"),
            "{queued:?}"
        );
        assert!(
            !queued.iter().any(|(_, action)| action == "stop"),
            "Enter stopped playback: {queued:?}"
        );

        h.type_into(volume, "250");
        let queued = h.take();
        assert_eq!(
            queued.last().map(|(_, action)| action.as_str()),
            Some("volume 2.50"),
            "{queued:?}"
        );

        h.type_into(speed, "750%");
        let queued = h.take();
        assert_eq!(
            queued.last().map(|(_, action)| action.as_str()),
            Some("speed 7.50"),
            "{queued:?}"
        );
        assert!(
            !queued.iter().any(|(_, action)| action == "stop"),
            "Enter stopped playback: {queued:?}"
        );
    }

    /// Dragging the speed slider stays within its range, whatever was typed.
    #[test]
    fn dragging_the_speed_slider_stops_at_its_end() {
        let mut h = Harness::new();
        h.speed = 7.5;
        h.frame(Vec::new());
        h.frame(Vec::new());
        let value = h.find("750%", 0);
        h.take();
        // From the slider's track, left of the value box, far past its end.
        let track = value - egui::vec2(60.0, 0.0);
        h.drag(
            track - egui::vec2(20.0, 0.0),
            track + egui::vec2(300.0, 0.0),
        );
        let speeds: Vec<f32> = h
            .take()
            .into_iter()
            .filter_map(|(_, action)| action.strip_prefix("speed ").map(|v| v.parse().unwrap()))
            .collect();
        assert!(!speeds.is_empty(), "the drag set no speed");
        assert!(speeds.iter().all(|speed| *speed <= 5.0), "{speeds:?}");
        assert_eq!(speeds.last(), Some(&5.0));
    }

    // The reference players — a looping sound's components, a dialogue tag's
    // vocalizations — play through the clip player: one selection, one
    // playhead, and plays stamped with the clip they are for.
    //
    // Kit-gated: set `BLAM_TEST_H3EK` to the Halo 3 kit's `tags` folder.

    /// The plays among queued requests. The language selector also commits
    /// the language it shows (`SetLanguage`) whenever it is drawn, and an idle
    /// player asks for its waveform preview; neither is what these tests are
    /// about.
    fn plays(queued: &VecDeque<SoundRequest>) -> Vec<&SoundRequest> {
        queued
            .iter()
            .filter(|request| {
                !request.preview
                    && !matches!(
                        request.action,
                        crate::app::audio::SoundAction::SetLanguage(_)
                    )
            })
            .collect()
    }

    fn h3_tag(rel: &str) -> Option<(std::path::PathBuf, TagFile)> {
        let root = crate::core::test_kits::h3ek_tags();
        let path = root.join(rel);
        if !path.is_file() {
            eprintln!("skipping: {rel} not present under {}", root.display());
            return None;
        }
        Some((root, TagFile::read(&path).expect("read H3 tag")))
    }

    /// Draw `draw` for a few frames, clicking each of `clicks` (the `nth` painted
    /// text starting with `text`, top to bottom) in turn; what it painted and
    /// what it queued.
    fn run(
        root: &std::path::Path,
        clicks: &[(&str, usize)],
        draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
    ) -> (Vec<String>, VecDeque<SoundRequest>, egui::Context) {
        let ctx = egui::Context::default();
        let mut queued = VecDeque::new();
        let frame = |events: Vec<egui::Event>, queued: &mut VecDeque<SoundRequest>| {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut sinks = EditSinks::default();
                        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                        edit.game = Some(GameId::Halo3);
                        edit.tags_root = Some(root);
                        edit.sound_play_request = SoundRequests::new(
                            queued,
                            Some(SoundOwner {
                                kit: crate::app::kits::kit::KitId(1),
                                key: "test".to_owned(),
                            }),
                        );
                        draw(ui, &mut edit);
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .chain(take_button_marks(&ctx))
                .collect::<Vec<_>>()
        };
        frame(Vec::new(), &mut queued);
        let mut texts = frame(Vec::new(), &mut queued);
        for &(text, nth) in clicks {
            let mut found: Vec<egui::Rect> = texts
                .iter()
                .filter(|(shown, _)| shown.starts_with(text))
                .map(|(_, rect)| *rect)
                .collect();
            found.sort_by(|a, b| {
                a.top()
                    .total_cmp(&b.top())
                    .then(a.left().total_cmp(&b.left()))
            });
            let pos = found
                .get(nth)
                .unwrap_or_else(|| panic!("no {nth}th {text:?}"))
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                vec![egui::Event::PointerMoved(pos), button(true)],
                &mut queued,
            );
            frame(vec![button(false)], &mut queued);
            texts = frame(Vec::new(), &mut queued);
        }
        (
            texts.into_iter().map(|(text, _)| text).collect(),
            queued,
            ctx,
        )
    }

    /// A looping sound lists its component sounds under their tracks, and Play
    /// plays the selected one — its first permutation, from the FMOD banks —
    /// stamped with its clip.
    #[test]
    fn a_looping_sound_plays_its_components_through_the_clip_player() {
        let rel = "sound/game_sfx/ui/main_menu_music/main_menu_music.sound_looping";
        let Some((root, tag)) = h3_tag(rel) else {
            return;
        };
        let draw =
            |ui: &mut Ui, edit: &mut FieldEditContext<'_>| draw_sound_looping_player(ui, &tag, edit);
        let (painted, queued, _) = run(&root, &[], &draw);
        assert!(
            painted
                .iter()
                .any(|text| text == "delta_menu \u{25B8} in \u{00B7} in"),
            "the first component is not selected under its track: {painted:?}"
        );
        assert!(plays(&queued).is_empty(), "drawing alone played something");

        // The transport's first "▶" is Play; its second is Next.
        let (_, queued, _) = run(&root, &[("\u{25B6}", 0)], &draw);
        let request = *plays(&queued).first().expect("Play queued nothing");
        assert!(
            request
                .clip
                .as_deref()
                .is_some_and(|clip| clip.starts_with("ref:0:")),
            "{:?}",
            request.clip
        );
        assert!(
            matches!(request.action, crate::app::audio::SoundAction::Play { .. }),
            "an H3 component plays from the banks"
        );
    }

    /// The dialogue overview's ▶ selects that sound in the player and plays it,
    /// under the same clip the player's dropdown has for it.
    #[test]
    fn a_dialogue_row_plays_through_the_player() {
        let Some((root, tag)) = h3_tag("sound/dialog/combat/arbiter.dialogue") else {
            return;
        };
        let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| draw_dialogue_summary(ui, &tag, edit);
        // Open the table, then: ▶ number 0 is Next and 1 is Play; 2 is the
        // first row's.
        let (painted, queued, ctx) = run(&root, &[("Vocalizations (", 0), ("\u{25B6}", 2)], &draw);
        assert!(
            painted
                .iter()
                .any(|text| text.starts_with("Vocalizations (")),
            "the player is not shown above a closed table: {painted:?}"
        );
        let request = *plays(&queued).first().expect("the row's ▶ queued nothing");
        let clip = request.clip.clone().expect("the row's play names no clip");
        assert!(clip.starts_with("ref:0:0:"), "{clip}");
        let selected = ctx.data(|data| data.get_temp::<String>(clip_selection_id("dialogue", "test")));
        assert_eq!(
            selected.as_deref(),
            Some(clip.as_str()),
            "the player did not select the row's sound"
        );
    }

    /// A player lists every referenced sound, and the mini player's deck holds
    /// a play for each: listing them reads none of them from disk.
    #[test]
    fn a_referenced_sound_is_read_only_when_it_is_played() {
        let root = std::env::temp_dir().join("baboon-no-such-tags-folder");
        let play = referenced_clip_play(
            u32::from_be_bytes(*b"snd!"),
            "sound\\dialog\\x\\missing",
            None,
            Some(root.as_path()),
            None,
            None,
            false,
        );
        let Some(ClipPlay::Deferred(read)) = play else {
            panic!("listing a referenced sound must not read it");
        };
        let deck = DeckPlay::Deferred(read);
        // The tag is missing, so reading it when skipped to finds nothing.
        assert!(deck.action().is_none());
    }

    /// On a Campaign Evolved mount a referenced sound resolves after the frame, so
    /// its play is a reference request — and it carries the clip along.
    #[test]
    fn a_campaign_evolved_reference_carries_its_clip() {
        let path = "sound\\dialog\\x\\line";
        let play = referenced_clip_play(
            u32::from_be_bytes(*b"snd!"),
            path,
            None,
            None,
            None,
            None,
            true,
        );
        assert!(matches!(play, Some(ClipPlay::CeRef(_))));

        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        let clips = [referenced_clip(
            "ref:0:x".to_owned(),
            None,
            "line".to_owned(),
        )];
        play_clip_now(
            &egui::Context::default(),
            &mut edit,
            "dialogue",
            &clips,
            0,
            &mut |_| {
                referenced_clip_play(
                    u32::from_be_bytes(*b"snd!"),
                    path,
                    None,
                    None,
                    None,
                    None,
                    true,
                )
            },
        );
        let request = edit
            .ce_sound_ref_request
            .as_ref()
            .expect("no reference request");
        assert_eq!(request.clip.as_deref(), Some("ref:0:x"));
        assert_eq!(request.reference, path);
        assert!(!request.extract);
    }

    /// Opening a looping sound previews its selected component: the request the
    /// player makes resolves through the real FMOD banks to a decoded waveform,
    /// with nothing played.
    #[test]
    fn opening_a_sound_previews_its_waveform_from_the_banks() {
        let rel = "sound/game_sfx/ui/main_menu_music/main_menu_music.sound_looping";
        let Some((root, tag)) = h3_tag(rel) else {
            return;
        };
        let draw =
            |ui: &mut Ui, edit: &mut FieldEditContext<'_>| draw_sound_looping_player(ui, &tag, edit);
        let (_, queued, _) = run(&root, &[], &draw);
        let mut audio = crate::app::audio::AudioState::default();
        let previews: Vec<SoundRequest> = queued
            .into_iter()
            .filter(|request| request.preview)
            .collect();
        assert!(!previews.is_empty(), "opening the player previewed nothing");
        let owner = previews[0].owner.clone().unwrap();
        audio.pending.extend(previews);
        let ctx = egui::Context::default();
        while !audio.pending.is_empty() {
            audio.process(&ctx);
        }
        audio.wait_for_audio_jobs();
        match &audio.preview_for(&owner).expect("no preview").state {
            crate::app::audio::PreviewState::Ready(waveform) => {
                assert!(waveform.frames() > 1000, "{} frames", waveform.frames());
            }
            crate::app::audio::PreviewState::Failed(reason) => panic!("preview failed: {reason}"),
            crate::app::audio::PreviewState::Pending => panic!("preview never landed"),
        }
        assert!(
            audio.playback(Some(&owner)).is_none(),
            "previewing played the sound"
        );
    }
}
