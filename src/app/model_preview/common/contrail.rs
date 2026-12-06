//! What Halo CE's `contrail` and its Halo 2 descendant share: the root
//! `scale flags`, the bitmap's frames and how a contrail steps through its
//! sequences, the countdown to its next point, how a frame's new points
//! spread from the last one to the marker, how the done tail lets go, and
//! `contrail_fade`. Both games' tags name these fields and options alike.

use std::collections::VecDeque;
use std::sync::Arc;

use blam_tags::TagStruct;

use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::ce::options::{FadeMode, TransitionFunction};
use crate::app::model_preview::ce::transition::transition_evaluate;
use crate::app::model_preview::materials::decode_image;
use super::fields::{elements, has_flag};
use super::image::Image;
use super::math::dot;
use crate::core::shader_translate::SamplerKind;

/// What a contrail's root `scale flags` scale by its function value (Halo
/// CE: its density), by name; ranges as their lower bound and delta.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app::model_preview) struct ContrailScales {
    pub(in crate::app::model_preview) rate: bool,
    pub(in crate::app::model_preview) velocity: [bool; 2],
    pub(in crate::app::model_preview) cone: bool,
    pub(in crate::app::model_preview) animation_rate: bool,
    pub(in crate::app::model_preview) repeats: [bool; 2],
    pub(in crate::app::model_preview) scroll: [bool; 2],
}

impl ContrailScales {
    pub(in crate::app::model_preview) fn read(root: TagStruct<'_>) -> Self {
        let set = |option: &str| has_flag(root, "scale flags", option);
        Self {
            rate: set("point generation rate"),
            velocity: [set("point velocity"), set("point velocity delta")],
            cone: set("point velocity cone angle"),
            animation_rate: set("sequence animation rate"),
            repeats: [set("texture scale u"), set("texture scale v")],
            scroll: [set("texture animation u"), set("texture animation v")],
        }
    }
}

/// `value`, times `scale` when `scaled`: `contrail_scale_value`.
pub(in crate::app::model_preview) fn scaled_by(value: f32, scaled: bool, scale: f32) -> f32 {
    value * if scaled { scale } else { 1.0 }
}

/// A contrail's `bitmap`: each of its sequences as first image and count,
/// and every image, by index. Nothing for no bitmap or one that will not load.
pub(in crate::app::model_preview) fn contrail_frames(
    reader: &TagReader,
    root: TagStruct<'_>,
) -> (Vec<[usize; 2]>, Vec<Option<Arc<Image>>>) {
    let Some(path) = root
        .read_tag_ref_path("bitmap")
        .filter(|path| !path.is_empty())
    else {
        return (Vec::new(), Vec::new());
    };
    let Ok(bitmap) = reader.load(&path, "bitmap", *b"bitm") else {
        return (Vec::new(), Vec::new());
    };
    let sequences = crate::app::model_preview::ce::contrails::sequence_ranges(&bitmap);
    let count = elements(bitmap.root(), "bitmaps").len();
    let images = (0..count)
        .map(|index| decode_image(reader, &path, SamplerKind::Texture2D, index).map(Arc::new))
        .collect();
    (sequences, images)
}

/// Which frame of its bitmap a contrail shows, and how long it has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct ContrailSequence {
    pub(in crate::app::model_preview) sequence: i32,
    pub(in crate::app::model_preview) frame: i32,
    pub(in crate::app::model_preview) frame_time: f32,
}

impl Default for ContrailSequence {
    /// None yet: the first [`Self::next_frame`] picks one.
    fn default() -> Self {
        Self {
            sequence: -1,
            frame: 0,
            frame_time: 0.0,
        }
    }
}

impl ContrailSequence {
    /// `contrail_next_frame`: the next frame of the sequence, or past its
    /// last (or with none yet) frame 0 of a random sequence of the tag's
    /// `first` and `count`; `random` is asked only then.
    pub(in crate::app::model_preview) fn next_frame(
        &mut self,
        sequences: &[[usize; 2]],
        first: i32,
        count: i32,
        random: impl FnOnce() -> f32,
    ) {
        self.frame_time = 0.0;
        self.frame += 1;
        let frames = usize::try_from(self.sequence)
            .ok()
            .and_then(|at| sequences.get(at))
            .map_or(0, |sequence| sequence[1]);
        if self.sequence < 0 || self.frame < 0 || self.frame as usize >= frames {
            self.sequence = first + (random() * count as f32) as i32;
            self.frame = 0;
        }
    }

    /// `step` seconds at `rate` frames a second: nothing at no rate.
    pub(in crate::app::model_preview) fn advance(
        &mut self,
        rate: f32,
        step: f32,
        sequences: &[[usize; 2]],
        first: i32,
        count: i32,
        mut random: impl FnMut() -> f32,
    ) {
        if rate <= 0.0 {
            return;
        }
        let mut left = step;
        loop {
            let span = 1.0 / rate - self.frame_time;
            if span > left {
                self.frame_time += left;
                break;
            }
            self.next_frame(sequences, first, count, &mut random);
            // A frame shorter than `left`'s precision would never use it up.
            if left - span == left {
                break;
            }
            left -= span;
            if left <= 0.0 {
                break;
            }
        }
    }

    /// The image of `sequences` it shows: image 0 with no sequence.
    pub(in crate::app::model_preview) fn image(&self, sequences: &[[usize; 2]]) -> usize {
        usize::try_from(self.sequence)
            .ok()
            .and_then(|at| sequences.get(at))
            .map_or(0, |[first, _]| first + self.frame.max(0) as usize)
    }
}

/// `contrail_compute_new_point_count`: how many points come due over `step`
/// at `rate` a second, `until_next` the time left to the next; at most
/// `most` and one.
pub(in crate::app::model_preview) fn points_due(
    until_next: &mut f32,
    rate: f32,
    step: f32,
    most: usize,
) -> usize {
    let period = if rate != 0.0 { 1.0 / rate } else { f32::MAX };
    let mut count = 0;
    let mut left = step;
    while *until_next <= left {
        left -= *until_next;
        *until_next = period;
        count += 1;
        if left == 0.0 || count > most {
            break;
        }
    }
    *until_next -= left.max(0.0).min(*until_next);
    count
}

/// Where point `added` of the `count` a frame lets go lands: on the way from
/// the line's head (its place, velocity and density) to the new one, the
/// last on the new one; with no head, the new one.
pub(in crate::app::model_preview) fn spread_point(
    head: Option<([f32; 3], [f32; 3], f32)>,
    new: ([f32; 3], [f32; 3], f32),
    added: usize,
    count: usize,
) -> ([f32; 3], [f32; 3], f32) {
    match head.filter(|_| added < count) {
        Some((from, from_velocity, from_density)) => {
            let t = added as f32 / count as f32;
            let lerp = |from: [f32; 3], to: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|axis| from[axis] * (1.0 - t) + to[axis] * t)
            };
            (
                lerp(from, new.0),
                lerp(from_velocity, new.1),
                from_density * (1.0 - t) + new.2 * t,
            )
        }
        None => new,
    }
}

/// `contrail_update_points`' trim: the tail lets go only once the point
/// before it is done too, so a done point anchors the tail; a lone done
/// point goes.
pub(in crate::app::model_preview) fn trim_done_tail<P>(
    line: &mut VecDeque<P>,
    done: impl Fn(&P) -> bool,
) {
    while line.len() > 1 && done(&line[line.len() - 1]) && done(&line[line.len() - 2]) {
        line.pop_back();
    }
    if line.len() == 1 && done(&line[0]) {
        line.clear();
    }
}

/// `contrail_fade`: how much of a point's alpha shows for how its `normal`
/// sits against `to_eye` (the eye from the point), under the tag's
/// `framebuffer fade mode` and `edge effect fades slowly`.
pub(in crate::app::model_preview) fn contrail_fade(
    mode: FadeMode,
    edge_fades_slowly: bool,
    normal: [f32; 3],
    to_eye: [f32; 3],
) -> f32 {
    if mode == FadeMode::None {
        return 1.0;
    }
    let distance = dot(to_eye, to_eye).sqrt().max(0.0001);
    let mut fade = (dot(normal, to_eye) / distance).abs();
    if edge_fades_slowly {
        fade = transition_evaluate(TransitionFunction::VeryEarly, fade);
    }
    if mode == FadeMode::WhenParallel {
        fade = 1.0 - fade;
    }
    fade
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP15-a-S7-01: a done tail goes only behind another done point, so an
    /// oldest done point whose neighbour still runs keeps the line whole.
    #[test]
    fn a_done_tail_goes_only_behind_another_done_point() {
        // Newest first.
        let mut line = VecDeque::from([false, false, true]);
        trim_done_tail(&mut line, |done| *done);
        assert_eq!(line.len(), 3, "the oldest is done, the middle not: all three kept");
        let mut line = VecDeque::from([false, true, true, true]);
        trim_done_tail(&mut line, |done| *done);
        assert_eq!(line, VecDeque::from([false, true]));
        let mut line = VecDeque::from([true]);
        trim_done_tail(&mut line, |done| *done);
        assert!(line.is_empty());
    }

    /// WP15-a-S7-03: a frame's points spread from the head to the marker,
    /// the last on the marker; with no head, the marker.
    #[test]
    fn a_frames_points_spread_from_the_head_to_the_marker() {
        let head = Some(([0.0; 3], [0.0; 3], 0.0));
        let new = ([1.0, 0.0, 0.0], [2.0, 0.0, 0.0], 1.0);
        assert_eq!(spread_point(head, new, 1, 2), ([0.5, 0.0, 0.0], [1.0, 0.0, 0.0], 0.5));
        assert_eq!(spread_point(head, new, 2, 2), new);
        assert_eq!(spread_point(None, new, 1, 2), new);
    }

    /// A countdown lets one point go a period, and keeps what is left over.
    #[test]
    fn points_come_due_one_a_period() {
        let mut until_next = 0.0;
        assert_eq!(points_due(&mut until_next, 4.0, 0.375, 256), 2);
        assert_eq!(until_next, 0.125);
        assert_eq!(points_due(&mut until_next, 4.0, 0.375, 256), 2);
        let mut until_next = 0.0;
        assert_eq!(points_due(&mut until_next, 0.0, 1.0, 256), 1, "the first, then never");
        assert_eq!(points_due(&mut until_next, 0.0, 1.0, 256), 0);
    }

    /// `contrail_fade`: none fades nothing; perpendicular fades a point seen
    /// edge on, parallel one seen face on.
    #[test]
    fn a_fade_follows_its_mode() {
        let normal = [0.0, 0.0, 1.0];
        let face_on = [0.0, 0.0, 5.0];
        let edge_on = [5.0, 0.0, 0.0];
        assert_eq!(contrail_fade(FadeMode::None, false, normal, edge_on), 1.0);
        assert_eq!(contrail_fade(FadeMode::WhenPerpendicular, false, normal, face_on), 1.0);
        assert_eq!(contrail_fade(FadeMode::WhenPerpendicular, false, normal, edge_on), 0.0);
        assert_eq!(contrail_fade(FadeMode::WhenParallel, false, normal, face_on), 0.0);
        assert_eq!(contrail_fade(FadeMode::WhenParallel, false, normal, edge_on), 1.0);
    }

    /// A sequence picks a random one of the tag's range at frame 0, steps a
    /// frame a period, and picks again past its last.
    #[test]
    fn a_sequence_steps_and_picks_again_past_its_last() {
        let sequences = [[0, 2], [2, 3]];
        let mut at = ContrailSequence::default();
        at.next_frame(&sequences, 1, 1, || 0.0);
        assert_eq!((at.sequence, at.frame), (1, 0));
        assert_eq!(at.image(&sequences), 2);
        at.advance(10.0, 0.25, &sequences, 1, 1, || 0.0);
        assert_eq!((at.sequence, at.frame), (1, 2));
        assert_eq!(at.image(&sequences), 4);
        at.advance(10.0, 0.1, &sequences, 0, 1, || 0.0);
        assert_eq!((at.sequence, at.frame), (0, 0), "past its last, a new pick");
        at.advance(0.0, 10.0, &sequences, 0, 1, || 0.0);
        assert_eq!((at.sequence, at.frame), (0, 0), "no rate, no step");
    }
}
