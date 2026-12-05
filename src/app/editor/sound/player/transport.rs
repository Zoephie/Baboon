//! The player's header: its transport buttons, time readout and zoom menu, and the play, stop and preview requests they queue.

use super::*;

/// About how wide the header's time, speed, volume and zoom are, with their
/// gaps.
pub(super) const HEADER_TAIL_WIDTH: f32 =
    TIME_BOX_WIDTH + 150.0 + VOLUME_CONTROL_WIDTH + ZOOM_BUTTON_WIDTH + 2.0 * 8.0 + 3.0 * 16.0;

/// The header's Shuffle, Skip Back, Play, Stop, Skip Forward and Loop.
pub(super) const TRANSPORT_WIDTH: f32 = 6.0 * ICON_BUTTON_SIZE.x + 5.0 * 4.0;

/// The header's time readout, wide enough for minutes past ten.
pub(super) const TIME_BOX_WIDTH: f32 = 164.0;

/// The Zoom menu's button.
pub(super) const ZOOM_BUTTON_WIDTH: f32 = 44.0;

/// The header's time in a read-only cell: where the playhead is, in the
/// playhead's colour, then how long the clip is. In `rect`, or the next
/// place along.
pub(super) fn draw_play_time_box(ui: &mut Ui, rect: Option<egui::Rect>, position: f64, duration: Option<f64>) {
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
pub(super) fn draw_play_time(ui: &mut Ui, position: f64, duration: Option<f64>) {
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
pub(super) fn draw_zoom_menu(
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
pub(super) fn draw_play_and_stop(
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

pub(super) fn draw_loop_button(ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
    let looping = edit.sound_looping;
    if selectable_icon_button(ui, ButtonIcon::Loop, "Loop", looping, true).clicked() {
        edit.sound_play_request
            .push_back(SoundAction::SetLooping(!looping));
    }
}

/// Under test, where an icon button of the player was drawn, by the glyph
/// it showed before it had an icon, so the tests find it as painted text.
#[cfg(test)]
pub(super) fn mark_button(ui: &Ui, glyph: &str, rect: egui::Rect) {
    ui.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(egui::Id::unique("player_button_marks"))
            .push((glyph.to_owned(), rect));
    });
}

#[cfg(not(test))]
pub(super) fn mark_button(_: &Ui, _: &str, _: egui::Rect) {}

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
pub(in crate::app::editor::sound) fn play_clip_now(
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
pub(super) fn display_order(clips: &[PlayerClip]) -> Vec<usize> {
    // Each clip's group rank (the order groups first appear in), worked out
    // once: looking it up inside the comparator cost O(groups) per compare,
    // and a dialogue tag gives nearly every clip its own group.
    let mut ranks: std::collections::HashMap<Option<&str>, usize> = std::collections::HashMap::new();
    let rank: Vec<usize> = clips
        .iter()
        .map(|clip| {
            let next = ranks.len();
            *ranks.entry(clip.group.as_deref()).or_insert(next)
        })
        .collect();
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by(|&a, &b| rank[a].cmp(&rank[b]).then_with(|| natural_cmp(&clips[a].name, &clips[b].name)));
    order
}

/// Compare names the way people count: runs of digits by their value, the
/// rest case-insensitively, so `2` comes before `10` and `pain2` before
/// `pain10`. Names that only differ in case or leading zeros fall back to
/// plain order, so the result is total.
pub(in crate::app::editor::sound) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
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
pub(super) fn stored_clip_index(clips: &[PlayerClip], stored: &str) -> Option<(usize, bool)> {
    let stem = |id: &str| id.rsplit_once(':').map_or(id, |(stem, _)| stem).to_owned();
    if let Some(index) = clips.iter().position(|clip| clip.id == stored) {
        return Some((index, true));
    }
    let stored = stem(stored);
    clips.iter().position(|clip| stem(&clip.id) == stored).map(|index| (index, false))
}

/// `group ▸ name`, or the name alone.
pub(super) fn clip_title(clip: &PlayerClip) -> String {
    match &clip.group {
        Some(group) => format!("{group} \u{25B8} {}", clip.name),
        None => clip.name.clone(),
    }
}

/// Stop and rewind, clearing the region on `clip`: a stop starts over.
pub(super) fn stop(ui: &Ui, edit: &mut FieldEditContext<'_>, clip: &str) {
    if stored_region(ui, edit.tag_key, clip).is_some() {
        ui.data_mut(|data| data.remove::<(String, f64, f64)>(clip_region_id(edit.tag_key)));
        edit.sound_play_request
            .push_for_clip(SoundAction::SetRegion(None), clip.to_owned());
    }
    edit.sound_play_request.push_back(SoundAction::Stop);
}

/// Pause or resume the selected clip if it is the one loaded, else play it.
pub(super) fn toggle_or_play(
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

pub(super) fn queue_play(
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
pub(super) fn request_preview(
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
pub(super) fn queued_play_for(edit: &FieldEditContext<'_>, clips: &[PlayerClip], index: usize) -> bool {
    let id = clips[index].id.as_str();
    edit.sound_play_request.queued_clip(id)
        || edit
            .ce_sound_ref_request
            .as_ref()
            .is_some_and(|request| request.clip.as_deref() == Some(id))
}

/// Another index than `current` out of `len`, at random.
pub(in crate::app::editor::sound) fn random_other(current: usize, len: usize) -> usize {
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
