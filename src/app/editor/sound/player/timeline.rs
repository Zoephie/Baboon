//! The player's timeline: the ruler, track and playhead, clicking and scrubbing.

use super::*;

/// Half the playhead's head, which sits in the ruler over its line.
pub(super) const PLAYHEAD_HALF_WIDTH: f32 = 6.0;

/// The timeline: a ruler and a track with the playhead. A click jumps there
/// and a drag scrubs, the sound carrying on from wherever the playhead is
/// put; on a clip that is not loaded yet, a click plays it.
pub(super) fn draw_timeline(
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
        && edit.sound.has_focus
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
