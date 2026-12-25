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
use crate::app::audio::{AudioState, SoundOwner, SoundRequest, SoundRequests, Waveform};
use crate::app::editor::sound::tests::support::click_and_capture;
use crate::app::kits::kit::KitId;
use blam_audio::media::{Clip, Pcm};
use blam_sim::sound::sound_ids::MediaId;
use blam_sim::sound::sound_media::MediaSource;
use std::collections::VecDeque;
use std::sync::Arc;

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
                        draw_clip_selector(ui, "sound_test", (None, "tag"), &clips, &order, 0, 240.0);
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

const PLAYER_KEY: PlayerKey<'static> = (Some(KitId(1)), "test");

fn owner() -> SoundOwner {
    SoundOwner {
        kit: PLAYER_KEY.0.unwrap(),
        key: PLAYER_KEY.1.to_owned(),
    }
}

/// A start that only its label tells from another: no audio is wanted of it.
fn start(label: &str) -> ClipStart {
    ClipStart { source: ClipSource::Nothing(label.into()), label: label.to_owned() }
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
    /// The document drawn, as its id and edit revision.
    revision: (u64, u64),
    can_start: bool,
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
            revision: (1, 1),
            can_start: true,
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
        let revision = self.revision;
        let can_start = self.can_start;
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
                    edit.kit = PLAYER_KEY.0;
                    edit.sound.requests = SoundRequests::new(queued, Some(owner()));
                    edit.sound.playback = playback.clone();
                    edit.sound.preview = preview.clone();
                    edit.sound.speed = speed;
                    edit.sound.has_focus = focused;
                    edit.document_revision = revision;
                    draw_clip_player(ui, None, &mut edit, "test", &clips, &[], &mut |index| {
                        can_start.then(|| start(&clips[index].name))
                    });
                });
            },
        );
        self.bars = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => Some(mesh),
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
    /// selection notices are internal, and previews are counted apart.
    fn take(&mut self) -> Vec<(Option<String>, String)> {
        let (previews, rest): (Vec<_>, Vec<_>) =
            self.queued.drain(..).partition(|request| request.preview);
        self.previewed
            .extend(previews.into_iter().filter_map(|request| request.clip));
        rest.into_iter()
            .filter(|request| !matches!(request.action, SoundAction::SelectClip))
            .map(|request| {
                let action = match request.action {
                    SoundAction::Play { label, .. } => format!("play {label}"),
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

/// A decoded recording at 1 kHz, `samples` interleaved by channel.
fn waveform(channels: u16, samples: Vec<i16>) -> Arc<Waveform> {
    Arc::new(Waveform::new(Arc::new(Clip {
        media: MediaId::default(),
        channels,
        sample_rate: 1000,
        frames: samples.len() as u64 / u64::from(channels),
        samples: Arc::new(Pcm::from(samples)),
        loop_span: None,
        seek_anchors: None,
        markers: Vec::new(),
        reach_chunks: Vec::new(),
        vorbis_lap: None,
        bank: None,
        notes: Vec::new(),
    })))
}

/// `channels` channels of `frames` frames at 1 kHz, channel `c` holding
/// `sample(c, frame)`.
fn sound(channels: u16, frames: usize, sample: impl Fn(usize, usize) -> i16) -> PlaybackView {
    PlaybackView {
        duration: frames as f64 / 1000.0,
        waveform: waveform(
            channels,
            (0..frames)
                .flat_map(|f| (0..channels as usize).map(move |c| (f, c)))
                .map(|(f, c)| sample(c, f))
                .collect(),
        ),
        ..loaded("id-a", false)
    }
}

fn loaded(clip: &str, playing: bool) -> PlaybackView {
    PlaybackView {
        label: clip.into(),
        clip: Some(clip.into()),
        position: 0.0,
        duration: 2.0,
        playing,
        looping: false,
        waveform: waveform(2, vec![0; 2 * 1000]),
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
fn rapid_selection_notifies_audio_even_when_the_next_variant_has_a_preview() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    h.frame(Vec::new());
    let next = h.find("\u{25B6}", 0);
    h.queued.clear();
    h.preview = Some(Preview { clip: "id-b".to_owned(), state: PreviewState::Pending });
    h.click(next);
    assert!(!h.queued.iter().any(|request| request.preview && request.clip.as_deref() == Some("id-b")));
    h.preview = Some(Preview { clip: "id-c".to_owned(), state: PreviewState::Pending });
    h.click(next);
    let selected: Vec<_> = h.queued.iter()
        .filter(|request| matches!(request.action, SoundAction::SelectClip))
        .map(|request| (request.owner.as_ref(), request.clip.as_deref()))
        .collect();
    let owner = owner();
    assert_eq!(selected, [(Some(&owner), Some("id-b")), (Some(&owner), Some("id-c"))]);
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

/// A preview that failed stands, until the tag is edited or the kit's files
/// change: a line's `.sound` can appear while its dialogue stays as it was.
/// Then it is asked for once more, not every frame.
#[test]
fn a_failed_preview_is_asked_for_again_once_something_changed() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    h.preview = Some(Preview {
        clip: "id-a".to_owned(),
        state: PreviewState::Failed("no such sound".to_owned()),
    });
    let asked = |h: &mut Harness| {
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.take();
        std::mem::take(&mut h.previewed)
    };
    assert_eq!(asked(&mut h), ["id-a"], "only the request made before it failed");

    forget_unplayable_previews(&h.ctx);
    assert_eq!(asked(&mut h), ["id-a"], "the kit's files changed");
    assert!(asked(&mut h).is_empty(), "asked again with nothing changed");

    h.revision.1 += 1;
    assert_eq!(asked(&mut h), ["id-a"], "the tag was edited");
    assert!(asked(&mut h).is_empty(), "asked again with nothing changed");

    h.preview = Some(ready_preview(sound(1, 2000, |_, _| 1000)));
    forget_unplayable_previews(&h.ctx);
    assert!(asked(&mut h).is_empty(), "a preview that is there was asked for again");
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
            (Some("id-a".to_owned()), "seek 1.5".to_owned()),
        ]
    );
}

#[test]
fn clicking_an_old_preview_with_no_source_does_not_seek() {
    let mut h = Harness::new();
    h.preview = Some(ready_preview(sound(1, 2000, |_, _| 1000)));
    h.can_start = false;
    h.frame(Vec::new());
    h.frame(Vec::new());
    h.take();
    h.click(h.lanes_at(0.75));
    assert!(h.take().is_empty());
}

#[test]
fn closing_a_tab_forgets_its_pending_waveform() {
    use blam_audio::media::{ClipState, ForeignRead};
    use blam_sim::sound::sound_media::{MediaRef, PlannedMedia};

    let ctx = egui::Context::default();
    let library = crate::app::audio::scene::library(&ctx);
    // Occupy both decoders before submitting the preview, so closing the tab
    // cannot race a fast synthetic decode.
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let blocked = Arc::new(std::sync::Mutex::new(blocked));
    for key in [1, 2] {
        let blocked = blocked.clone();
        let read: ForeignRead = Box::new(move || {
            blocked.lock().expect("decode barrier").recv().map_err(|error| error.to_string())?;
            Err("finished test request".to_owned())
        });
        assert!(matches!(library.clip_from(key, read, None), ClipState::Pending));
    }
    let owner = owner();
    let mut audio = AudioState::default();
    let source = ClipSource::Media(PlannedMedia {
        media: Arc::new(MediaRef::synthetic("preview", 480, 1, 48_000, 440.0)),
        localized: None,
    });
    SoundRequests::new(&mut audio.pending, Some(owner.clone()))
        .preview_clip(SoundAction::Play { source, label: "Preview".to_owned() }, "id-a".to_owned());
    audio.process(&ctx);
    assert!(matches!(audio.preview_for(&owner).map(|preview| &preview.state), Some(PreviewState::Pending)));
    audio.follow_tabs(|_| false);
    assert!(audio.preview_for(&owner).is_none());
    // Dropping the sender releases both workers, including on assertion failure.
    drop(release);
}

fn stored_view(h: &Harness) -> Option<View> {
    h.ctx
        .data(|data| data.get_temp::<(String, View)>(clip_view_id(PLAYER_KEY)))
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
            clip_view_id(PLAYER_KEY),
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
            clip_view_id(PLAYER_KEY),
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
            clip_view_id(PLAYER_KEY),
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
            clip_view_id(PLAYER_KEY),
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

/// Closing a tab forgets what its player kept, even when another kit has
/// the same tag open.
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
                data.get_temp::<String>(selection_id_for("test", PLAYER_KEY))
                    .is_some(),
                data.get_temp::<(String, f64, f64)>(clip_region_id(PLAYER_KEY))
                    .is_some(),
            )
        })
    };
    assert_eq!(kept(&h), (true, true), "nothing was kept to forget");
    let other = (Some(KitId(2)), "test");
    register_player(&h.ctx, "test", other);
    let deck = |key| Arc::new(PlayerDeck {
        selection_id: selection_id_for("test", key),
        region_id: clip_region_id(key),
        order: Vec::new(),
        clips: Vec::new(),
        language: None,
        document_revision: (1, 1),
        tags: None,
        kit: key.0,
    });
    h.ctx.data_mut(|data| {
        data.insert_temp(selection_id_for("test", other), "other clip".to_owned());
        data.insert_temp(clip_region_id(other), ("other clip".to_owned(), 0.25, 0.75));
        data.insert_temp(deck_id(PLAYER_KEY), deck(PLAYER_KEY));
        data.insert_temp(deck_id(other), deck(other));
    });
    let other_kept = |h: &Harness| {
        h.ctx.data(|data| {
            (
                data.get_temp::<String>(selection_id_for("test", other)).as_deref() == Some("other clip"),
                data.get_temp::<(String, f64, f64)>(clip_region_id(other))
                    == Some(("other clip".to_owned(), 0.25, 0.75)),
            )
        })
    };

    forget_closed_players(&h.ctx, |_, _| true);
    assert_eq!(kept(&h), (true, true), "an open tab's player was forgotten");
    assert_eq!(other_kept(&h), (true, true), "another open tab's player was forgotten");

    forget_closed_players(&h.ctx, |kit, tag| (kit, tag) == other);
    assert_eq!(kept(&h), (false, false), "a closed tab's player was kept");
    assert_eq!(other_kept(&h), (true, true), "closing one tab forgot another tab's player");
    h.ctx.data(|data| {
        assert!(data.get_temp::<Arc<PlayerDeck>>(deck_id(PLAYER_KEY)).is_none());
        assert!(data.get_temp::<Arc<PlayerDeck>>(deck_id(other)).is_some());
    });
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
/// the language it shows (`FallbackLanguage`) on redraw, and an idle
/// player asks for its waveform preview; neither is what these tests are
/// about.
fn plays(queued: &VecDeque<SoundRequest>) -> Vec<&SoundRequest> {
    queued
        .iter()
        .filter(|request| {
            !request.preview
                && !matches!(
                    request.action,
                    SoundAction::SetLanguage(_) | SoundAction::FallbackLanguage(_) | SoundAction::SelectClip
                )
        })
        .collect()
}

/// The reader of the kit at `root`, as a page has it. Leaked: the drawing
/// closures are called with a context of any lifetime.
fn kit_reader(root: &std::path::Path, game: GameId) -> &'static TagKit {
    let definitions = crate::core::bundled::locate_definitions_root();
    Box::leak(Box::new(crate::core::source::store::loose_tags(root, game, &definitions).kit().clone()))
}

fn h3_tag(rel: &str) -> Option<(std::path::PathBuf, &'static TagKit, TagFile)> {
    let root = crate::core::test_kits::h3ek_tags();
    let path = root.join(rel);
    if !path.is_file() {
        crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &path);
        return None;
    }
    let kit = kit_reader(&root, GameId::Halo3);
    Some((root, kit, TagFile::read(&path).expect("read H3 tag")))
}

/// Hand `request` to the audio state and wait for its workers' answer.
fn decoded_preview(audio: &mut AudioState, request: SoundRequest) -> PreviewState {
    let owner = request.owner.clone().expect("a preview belongs to a tab");
    audio.pending.push_back(request);
    let ctx = egui::Context::default();
    while !audio.pending.is_empty() {
        audio.process(&ctx);
    }
    loop {
        let state = audio.preview_for(&owner).expect("no preview").state.clone();
        if !matches!(state, PreviewState::Pending) {
            return state;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        audio.process(&ctx);
    }
}

const H3_MENU_LOOP: &str = "sound/game_sfx/ui/main_menu_music/main_menu_music.sound_looping";

/// Draw `draw` as Halo 3 over the kit at `root` for a few frames; see
/// [`click_and_capture`].
fn run(
    root: &std::path::Path,
    clicks: &[(&str, usize)],
    draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
) -> (Vec<String>, VecDeque<SoundRequest>, egui::Context) {
    click_and_capture(Some(GameId::Halo3), Some(root), clicks, draw)
}

/// A looping sound lists its component sounds under their tracks, and Play
/// plays the selected one — by name, so that no page reads the `.sound` —
/// stamped with its clip.
#[test]
fn a_looping_sound_plays_its_components_through_the_clip_player() {
    let Some((root, kit, tag)) = h3_tag(H3_MENU_LOOP) else {
        return;
    };
    let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
        edit.tags = Some(kit);
        draw_sound_looping_player(ui, &tag, edit);
    };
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
        matches!(&request.action, SoundAction::Play { source: ClipSource::Named { sound, .. }, .. }
            if sound.group == Some(u32::from_be_bytes(*b"snd!"))),
        "a component plays the sound its track names"
    );
}

/// The dialogue overview's ▶ selects that sound in the player and plays it,
/// under the same clip the player's dropdown has for it.
#[test]
fn a_dialogue_row_plays_through_the_player() {
    let Some((root, kit, tag)) = h3_tag("sound/dialog/combat/arbiter.dialogue") else {
        return;
    };
    let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
        edit.tags = Some(kit);
        draw_dialogue_summary(ui, &tag, edit);
    };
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

/// A clip without audio can still be picked: from the dialogue's rows or the
/// mini player it is selected and nothing plays, so a decode under way for
/// the clip before it cannot start afterwards.
#[test]
fn a_clip_without_audio_still_supersedes_a_play_from_the_dialogue_or_mini_player() {
    let ctx = egui::Context::default();
    let selection_id = selection_id_for("dialogue", PLAYER_KEY);
    let silent = "ref:1:silent";
    let deck = PlayerDeck {
        selection_id,
        region_id: clip_region_id(PLAYER_KEY),
        order: vec![0, 1],
        clips: vec![("ref:0:old".to_owned(), Some(start("old"))), (silent.to_owned(), None)],
        language: None,
        document_revision: (1, 1),
        tags: None,
        kit: Some(owner().kit),
    };
    for mini in [true, false] {
        let mut queued = VecDeque::new();
        ctx.data_mut(|data| data.insert_temp(selection_id, "ref:0:old".to_owned()));
        let mut requests = SoundRequests::new(&mut queued, Some(owner()));
        if mini {
            super::super::mini_player::skip_to(&ctx, &mut requests, &deck, Some(0), 1);
        } else {
            let mut sinks = EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
            edit.kit = PLAYER_KEY.0;
            edit.sound.requests = requests;
            let clips =
                [PlayerClip { id: silent.to_owned(), name: "silent".to_owned(), group: None, duration: None }];
            play_clip_now(&ctx, &mut edit, "dialogue", &clips, 0, &mut |_| None);
        }
        assert_eq!(ctx.data(|data| data.get_temp::<String>(selection_id)).as_deref(), Some(silent));
        assert_eq!(queued.len(), 1, "select the silent clip without starting playback");
        let request = queued.front().unwrap();
        assert_eq!(request.owner, Some(owner()));
        assert_eq!(request.clip.as_deref(), Some(silent));
        assert!(!request.preview && matches!(request.action, SoundAction::SelectClip));
    }
}

/// Skipping to a clip with audio selects it, then plays it as that clip.
#[test]
fn the_mini_player_plays_the_clip_it_skips_to() {
    let ctx = egui::Context::default();
    let selection_id = selection_id_for("sound", PLAYER_KEY);
    let deck = PlayerDeck {
        selection_id,
        region_id: clip_region_id(PLAYER_KEY),
        order: vec![0, 1],
        clips: vec![("a".to_owned(), Some(start("first"))), ("b".to_owned(), Some(start("second")))],
        language: None,
        document_revision: (1, 1),
        tags: None,
        kit: Some(owner().kit),
    };
    let mut queued = VecDeque::new();
    let mut requests = SoundRequests::new(&mut queued, Some(owner()));
    super::super::mini_player::skip_to(&ctx, &mut requests, &deck, Some(0), 1);
    let queued: Vec<_> = queued
        .iter()
        .map(|request| {
            let label = match &request.action {
                SoundAction::SelectClip => "select",
                SoundAction::Play { label, .. } => label.as_str(),
                _ => "other",
            };
            (request.clip.as_deref(), label)
        })
        .collect();
    assert_eq!(queued, [(Some("b"), "select"), (Some("b"), "second")]);
}

/// A deck's clips name the recordings of the source its page was drawn from:
/// one loaded or mounted again is another source, the same one drawn again is
/// not.
#[test]
fn a_deck_is_of_the_source_it_was_built_from() {
    let root = crate::core::test_kits::guarded_temp_dir("deck-of-source");
    let kit = kit_reader(&root, GameId::Halo3);
    let again = kit_reader(&root, GameId::Halo3);
    let deck = PlayerDeck {
        selection_id: selection_id_for("sound", PLAYER_KEY),
        region_id: clip_region_id(PLAYER_KEY),
        order: Vec::new(),
        clips: Vec::new(),
        language: None,
        document_revision: (1, 1),
        tags: Some(kit.clone()),
        kit: Some(owner().kit),
    };
    assert!(deck.is_of_source(Some(&kit.clone())));
    assert!(!deck.is_of_source(Some(again)));
    assert!(!deck.is_of_source(None));
}

/// Opening a looping sound previews its selected component: the request the
/// player makes resolves through the real FMOD banks to a decoded waveform,
/// with nothing played.
#[test]
fn opening_a_sound_previews_its_waveform_from_the_banks() {
    let Some((root, kit, tag)) = h3_tag(H3_MENU_LOOP) else {
        return;
    };
    let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
        edit.tags = Some(kit);
        draw_sound_looping_player(ui, &tag, edit);
    };
    let (_, queued, _) = run(&root, &[], &draw);
    assert!(plays(&queued).is_empty());
    let request = queued.into_iter().find(|request| request.preview).expect("opening the player previewed nothing");
    let owner = request.owner.clone().unwrap();
    let mut audio = AudioState::default();
    match decoded_preview(&mut audio, request) {
        PreviewState::Ready(waveform) => {
            assert!(waveform.frames() > 1000, "{} frames", waveform.frames());
        }
        PreviewState::Failed(reason) => panic!("preview failed: {reason}"),
        PreviewState::Pending => panic!("preview never landed"),
    }
    assert!(
        audio.playback(Some(&owner)).is_none(),
        "previewing played the sound"
    );
}

/// Exercise the real tag card and the worker. A preview decodes to memory
/// without opening an audio device.
#[test]
#[ignore = "read-only Halo 4 English Wwise kit; set BLAM_TEST_H4EK"]
fn opening_a_halo4_external_voice_previews_the_bound_variant() {
    let game = GameId::Halo4;
    let root = crate::core::test_kits::kit_tags(game);
    let path = root.join("sound/dialog/combat/masterchief/default/09_involuntary/ass_grabbed.sound");
    let tag = TagFile::read(&path).expect("read the Halo 4 external voice tag");
    let kit = kit_reader(&root, game);
    let draw = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
        edit.tags = Some(kit);
        edit.sound.language = Some("english(us)");
        draw_sound_player(ui, &tag, edit);
    };
    let (_, queued, _) = click_and_capture(Some(game), Some(&root), &[], &draw);
    assert!(plays(&queued).is_empty());
    let preview = queued.into_iter().find(|r| r.preview).expect("a voice waveform request");
    let owner = preview.owner.clone().unwrap();
    let voice = |action: &SoundAction| {
        let SoundAction::Play { source: ClipSource::Media(planned), .. } = action else { return None };
        match &planned.media.source {
            MediaSource::WwiseEvent { event, language, external: Some(binding), .. } => {
                Some((event.to_string(), language.as_deref().map(str::to_owned), binding.variant, binding.file_id))
            }
            _ => None,
        }
    };
    assert_eq!(
        voice(&preview.action),
        Some(("play_euv61_masterchief3d".to_owned(), Some("english(us)".to_owned()), 0, 3_999_326_682)),
    );
    let mut audio = AudioState::default();
    audio.pending.push_back(SoundAction::SetLanguage(Some("english(us)".to_owned())).into());
    match decoded_preview(&mut audio, preview) {
        PreviewState::Ready(waveform) => assert_eq!(waveform.frames(), 20_072),
        PreviewState::Failed(reason) => panic!("voice preview failed: {reason}"),
        PreviewState::Pending => panic!("voice preview did not complete"),
    }
    assert!(audio.playback(Some(&owner)).is_none());

    let (_, next, _) = click_and_capture(Some(game), Some(&root), &[("\u{25B6}", 1)], &draw);
    assert!(
        next.iter()
            .filter_map(|request| voice(&request.action))
            .any(|(_, _, variant, file_id)| variant == 1 && file_id != 3_999_326_682),
        "Next selects another authored recording"
    );
}

/// Two language pickers drawn together at rest -- a Halo 2 sound, whose
/// choices spell English `None`, beside an FMOD sound, whose choices spell
/// it `"english"`, as in a split view -- commit nothing, whichever way the
/// shared choice spells English: one committing its spelling every frame
/// made the other commit its own back, and each commit reset the audio
/// layer's banks. A language one of them lacks is
/// committed, so the other half of the test disagrees.
#[test]
fn two_language_pickers_at_rest_commit_nothing() {
    let choice = |value: Option<&str>, label: &str| LanguageChoice {
        value: value.map(str::to_owned),
        label: label.to_owned(),
        available: true,
        unavailable_reason: None,
    };
    let halo2 = [choice(None, "English"), choice(Some("french"), "French")];
    let fmod = [choice(Some("english"), "english"), choice(Some("german"), "german")];
    let wwise = [choice(Some("english(us)"), "English (US)"), choice(Some("german"), "German")];
    let commits = |shared: Option<&'static str>| {
        let (_, queued, _) = run(std::path::Path::new("/no/kit/tags"), &[], &|ui, edit| {
            edit.sound.language = shared;
            ui.push_id("halo2", |ui| draw_sound_language_picker(ui, edit, &halo2));
            ui.push_id("fmod", |ui| draw_sound_language_picker(ui, edit, &fmod));
            ui.push_id("wwise", |ui| draw_sound_language_picker(ui, edit, &wwise));
        });
        queued
            .iter()
            .filter_map(|request| match &request.action {
                SoundAction::FallbackLanguage(language) => Some(language.clone()),
                SoundAction::SetLanguage(_) => panic!("an idle picker impersonated a user selection"),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for shared in [None, Some("english"), Some("English"), Some("english(us)")] {
        assert_eq!(commits(shared), Vec::<Option<String>>::new(), "shared choice {shared:?}");
        assert_eq!(player_language(Some(GameId::Halo4), shared, &wwise), Some("english(us)"));
        assert_eq!(player_language(Some(GameId::Halo3), shared, &fmod), Some("english"));
    }
    // French is only Halo 2's: the FMOD picker shows its default instead,
    // and commits it so the missing bank is not opened.
    let changes = commits(Some("french"));
    assert!(
        changes.contains(&Some("english".to_owned())) && changes.contains(&Some("english(us)".to_owned())),
        "a fallback to another language must still be committed"
    );
}

/// A picker that knows of no installed bank shows the first language of its
/// list, but commits nothing: the shared choice still plays in other kits.
#[test]
fn a_picker_without_a_bank_leaves_the_shared_language() {
    let missing = [LanguageChoice {
        value: Some("english".to_owned()),
        label: "English".to_owned(),
        available: false,
        unavailable_reason: Some("not installed".to_owned()),
    }];
    let (painted, queued, _) = run(std::path::Path::new("/no/kit/tags"), &[], &|ui, edit| {
        edit.sound.language = Some("french");
        draw_sound_language_picker(ui, edit, &missing);
    });
    assert!(painted.iter().any(|text| text == "English"), "{painted:?}");
    assert!(queued.is_empty(), "a language that cannot play replaced the shared one");
}
