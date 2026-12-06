//! The timeline's painting: sample lanes, the overview strip and the ruler's ticks.

use super::*;

/// One lane per channel across `track`: for each physical pixel column, a
/// bar from the column's lowest to highest sample and a brighter core of its
/// RMS, played columns (left of `head`) in the accent and the rest muted.
pub(super) fn draw_lanes(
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
            draw_samples(painter, waveform, channel, lane, TrackFrames { track, first, last, head });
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

/// The timeline's track, the frames from `first` to `last` it shows across
/// its width, and the play head's x.
#[derive(Clone, Copy)]
pub(super) struct TrackFrames {
    pub(super) track: egui::Rect,
    pub(super) first: f64,
    pub(super) last: f64,
    pub(super) head: f32,
}

/// One channel's samples from frame `first` to `last` as a line across
/// `track`, in `lane`; past six points a sample, with a dot on each.
pub(super) fn draw_samples(
    painter: &egui::Painter,
    waveform: &crate::app::audio::Waveform,
    channel: usize,
    lane: egui::Rect,
    frames: TrackFrames,
) {
    let TrackFrames { track, first, last, head } = frames;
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
pub(super) fn draw_overview(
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
pub(in crate::app::editor::sound) fn ruler_step(duration: f64, width: f32) -> f64 {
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
pub(super) fn format_ruler_time(seconds: f64, step: f64) -> String {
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
