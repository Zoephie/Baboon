//! The clip player: one sound out of a tag's several, picked from a dropdown,
//! played and scrubbed on a timeline.
//! It owns presentation and the clip selection; playback belongs to `audio`.

use super::*;

use std::collections::HashSet;

use crate::app::audio::{PlaybackView, Preview, PreviewState, SoundAction};

mod transport;
use transport::*;
pub(super) use transport::{play_clip_now, random_other};
#[cfg(test)]
pub(in crate::app::editor) use transport::{clip_selection_id, take_button_marks};
mod timeline;
use timeline::*;
mod view;
use view::*;
pub(super) use view::{View, load_view};
pub(in crate::app) use view::{forget_closed_players, forget_unplayable_previews};
mod lanes;
use lanes::*;
pub(super) use lanes::ruler_step;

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

/// The random-pick button's test marker: the button paints
/// `ButtonIcon::Shuffle`, and `mark_button` records this text only in tests.
const RANDOM_ICON: &str = "\u{1F500}";

/// The playback speed slider's label.
pub(super) const SPEED_ICON: &str = "\u{23E9}";

/// The zoom-out button: a minus sign, matching the plus beside it.
const ZOOM_OUT_ICON: &str = "\u{2212}";

/// Every glyph the player paints as text, which the tests check the app's
/// fonts have. The transport buttons paint `ButtonIcon`s; the glyphs
/// `mark_button` records for them are test markers and are not drawn.
#[cfg(test)]
const PLAYER_GLYPHS: [&str; 6] = [
    SPEED_ICON,
    ZOOM_OUT_ICON,
    // The dialogue overview's Play and Extract buttons.
    "\u{25B6}",
    "\u{2B07}",
    // A grouped clip's title.
    "\u{25B8}",
    // The volume slider.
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
    let title = clips
        .get(selected)
        .map(clip_title)
        .unwrap_or_else(|| "<None>".to_owned());
    searchable_picker(
        ui,
        PickerButton {
            popup_id,
            label: &title,
            count: Some(clips.len()),
            width,
            foreground: text_dark(),
            enabled: !clips.is_empty(),
        },
        PickerSearch {
            salt: "entry_search",
            hint: "search sounds…",
            max_height: 300.0,
            empty: "No sounds match.",
            clear_on_open: false,
        },
        |ui, rows| {
            let mut group: Option<&str> = None;
            let mut selection = None;
            let mut shown = 0;
            for &index in order {
                let clip = &clips[index];
                if !rows.matches(&clip_title(clip)) {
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
                if rows.pick(ui, &row, index == selected) {
                    selection = Some(index);
                }
            }
            (selection, shown)
        },
    )
    .choice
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

    let playback = edit.sound.playback.clone();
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
            edit.sound.requests
                .push_for_clip(SoundAction::SetRegion(None), clips[selected].id.clone());
        }
        select_clip(ui.ctx(), &mut edit.sound.requests, selection_id, &clips[index].id);
        if playing && !queued_play_for(edit, clips, index) {
            queue_play(edit, clips, index, play);
        }
        selected = index;
    }
    let clip = &clips[selected];
    let loaded = loaded.filter(|playback| playback.clip.as_deref() == Some(clip.id.as_str()));

    // Decode the selected clip for its waveform before anything plays.
    let preview = edit
        .sound
        .preview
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
    if !in_header || has_region || edit.sound.status.is_some() {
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
                draw_sound_output_controls(ui, edit, languages);
            }
        });
    }
    draw_sound_errors(ui, edit);

    // Space plays or pauses and Enter stops, in the focused tab, when no text
    // field has the keyboard.
    if edit.sound.has_focus && !keyboard_busy && !ui.ctx().egui_wants_keyboard_input() {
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

/// Publish a user selection even if reading the new clip fails. Otherwise
/// a pending decode for the previous selection can still start playing.
pub(super) fn select_clip(
    ctx: &egui::Context,
    requests: &mut crate::app::audio::SoundRequests<'_>,
    selection: egui::Id,
    clip: &str,
) {
    ctx.data_mut(|data| data.insert_temp(selection, clip.to_owned()));
    requests.push_for_clip(SoundAction::SelectClip, clip.to_owned());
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
    if edit.sound.playback.is_none() {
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
                && deck.language.as_deref() == edit.sound.language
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
        language: edit.sound.language.map(str::to_owned),
        document_revision: edit.document_revision,
        kit: edit.kit,
    };
    ui.data_mut(|data| data.insert_temp(id, std::sync::Arc::new(deck)));
}

#[cfg(test)]
mod tests;
