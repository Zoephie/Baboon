//! Labels hidden behind the level: with see-through overlays off, a label
//! whose anchor the frame's depth covers is not drawn, as its marker's lines
//! are not (`stages::overlay`'s visible pass, `GreaterEqual` on reversed
//! depth). With see-through on every label draws, as Sapien draws its label
//! text with no depth test.
//!
//! The labels are egui text painted over the view, so the test is made on
//! the GPU after the frame and read back a frame or more late, as the Halo 3
//! exposure meter reads its surface (`games::halo3::exposure`): the view
//! asks ([`request`]) for the anchors its labels sit at, the paint callback
//! records one texel per anchor against the frame's depth
//! (`blam_render::render::render_debug_label_occlusion::LabelProbe`) and
//! hands what has come back to the view, which hides the labels found covered
//! ([`LabelOcclusion::hidden`]). Each view has its own probe (the host keeps
//! it with the view's targets), and a read-back buffer is mapped only once
//! the commands copying into it are submitted
//! (`CommandEncoder::map_buffer_on_submit`): mapped any earlier, while
//! another view's frame is still being recorded on the same encoder, the
//! submit fails (`Buffer ... is still mapped`). An anchor not yet answered
//! stays hidden until its answer comes (a label does not pop up over a wall for a frame
//! as the view turns to it); an answer from an earlier view holds until the
//! next one lands (labels do not flicker while panning).

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, Mutex};

use blam_render::render::render_debug_label_occlusion::{LabelAnswers, ProbeRequest, anchor_key};
use eframe::egui;

use super::FrameOverlay;
use super::labels::{MAX_LABELS, place_labels};
use blam_sim::render::render_view::View;

/// While the view's answer is for another request, it repaints this soon...
const PENDING_REPAINT: std::time::Duration = std::time::Duration::from_millis(30);
/// ...at most this many times for one request (a view that never draws its
/// level never answers).
const MAX_PENDING_REPAINTS: u32 = 30;

/// Anchors remembered across answers before the memory starts again (a level
/// has far fewer labels; a level change leaves the old ones behind).
const MAX_REMEMBERED: usize = 8192;

/// What the view knows of its labels' anchors, shared between the view
/// (which reads it) and the paint callback (which answers into it).
#[derive(Default)]
pub struct LabelOcclusion {
    inner: Mutex<Answer>,
}

#[derive(Default)]
struct Answer {
    /// The last answer: each anchor's visibility.
    visible: HashMap<[u32; 3], bool>,
    /// The request it answered.
    answered: Option<u64>,
    /// The last request and the repaints asked for it.
    pending: Option<(u64, u32)>,
}

impl LabelOcclusion {
    /// Whether the anchor `at` is hidden: its latest answer found it covered
    /// by the level, or it has had no answer yet.
    pub fn hidden(&self, at: [f32; 3]) -> bool {
        self.inner.lock().map_or(true, |answer| answer.visible.get(&anchor_key(at)) != Some(&true))
    }

    /// Record the answer to request `key`: `visible[i]` for `anchors[i]`.
    pub fn answer(&self, key: u64, anchors: &[[f32; 3]], visible: &[bool]) {
        if let Ok(mut answer) = self.inner.lock() {
            // Answers merge: an anchor this one did not test keeps its last.
            if answer.visible.len() + anchors.len() > MAX_REMEMBERED {
                answer.visible.clear();
            }
            answer.visible.extend(anchors.iter().zip(visible).map(|(&at, &v)| (anchor_key(at), v)));
            answer.answered = Some(key);
        }
    }

    /// Note request `key`; whether the view should repaint to collect its
    /// answer (not yet answered, and not asked too often).
    fn note_request(&self, key: u64) -> bool {
        let Ok(mut answer) = self.inner.lock() else { return false };
        if answer.answered == Some(key) {
            return false;
        }
        let count = match answer.pending {
            Some((pending, count)) if pending == key => count + 1,
            _ => 1,
        };
        answer.pending = Some((key, count));
        count <= MAX_PENDING_REPAINTS
    }
}

impl LabelAnswers for LabelOcclusion {
    fn answer(&self, key: u64, anchors: &[[f32; 3]], visible: &[bool]) {
        LabelOcclusion::answer(self, key, anchors, visible);
    }
}

/// The view `id`'s occlusion answers (kept in the context's memory).
pub fn occlusion(ctx: &egui::Context, id: egui::Id) -> Arc<LabelOcclusion> {
    ctx.data_mut(|data| Arc::clone(data.get_temp_mut_or_default::<Arc<LabelOcclusion>>(id.with("label occlusion"))))
}

/// The distinct anchors of the labels `view` places, nearest first.
pub fn anchors(view: &View, frame: &FrameOverlay) -> Vec<[f32; 3]> {
    let mut seen = std::collections::HashSet::new();
    place_labels(view, &frame.out.labels).iter().map(|placed| placed.label.at).filter(|&at| seen.insert(anchor_key(at))).take(MAX_LABELS).collect()
}

/// The request view `id` hands its paint callback this frame: `None` while
/// labels are off, see-through is on (labels then draw regardless), or no
/// label is placed. Asks for a repaint while its answer has not come.
pub fn request(ctx: &egui::Context, id: egui::Id, view: &View, frame: &FrameOverlay) -> Option<Arc<ProbeRequest>> {
    if !frame.labels || frame.see_through || frame.out.labels.is_empty() {
        return None;
    }
    let anchors = anchors(view, frame);
    if anchors.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    view.view_projection().iter().flatten().for_each(|v| v.to_bits().hash(&mut hasher));
    view.size.hash(&mut hasher);
    anchors.iter().for_each(|at| anchor_key(*at).hash(&mut hasher));
    let key = hasher.finish();
    let sink = occlusion(ctx, id);
    if sink.note_request(key) {
        ctx.request_repaint_after(PENDING_REPAINT);
    }
    Some(Arc::new(ProbeRequest { anchors, key, sink: sink as Arc<dyn LabelAnswers> }))
}

#[cfg(test)]
mod tests {
    use super::super::labels::shown_labels;
    use super::super::{LabelRole, OverlayOut, WorldLabel};
    use super::*;
    use blam_render::harness::device;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::render::render_debug_label_occlusion::{LabelProbe, ROW};
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::render::render_view::DepthConvention;
use blam_render::harness::device;
    use blam_tags::math::RealPoint3d;

    const SIZE: [u32; 2] = [320, 240];

    fn label(at: [f32; 3], text: &str) -> WorldLabel {
        WorldLabel { at, text: text.to_owned(), colour: [255; 4], role: LabelRole::Name, subject: None }
    }

    /// Clear `targets`' depth to `depth` (reversed: 0 far, 1 near).
    fn clear_depth(gpu: &Gpu, targets: &SceneTargets, depth: f32) {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion test clear") });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("occlusion test clear"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth.view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(depth), store: wgpu::StoreOp::Store }),
                    stencil_ops: targets.depth.format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// A wall across the whole view 5 units ahead (the depth a point there
    /// writes): a label 10 ahead is behind it, one 3 ahead in open view.
    /// With see-through off the one behind the wall is hidden and the open
    /// one shown (the control); with it on both show, as Sapien draws them.
    /// Through the live path: request, probe, collect until answered.
    #[test]
    fn a_label_behind_a_wall_hides_unless_overlays_are_see_through() {
        let Some(gpu) = device::gpu_for("label occlusion") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let clip = view.clip([5.0, 0.0, 0.0]);
        let mut wall = clip[2] / clip[3];
        if view.depth == DepthConvention::GlFixup {
            wall = (clip[2] + clip[3]) * 0.5 / clip[3];
        }
        clear_depth(gpu, &targets, wall);
        let behind = label([10.0, 0.5, 0.2], "behind");
        let open = label([3.0, -0.5, 0.2], "open");
        let frame = FrameOverlay { out: OverlayOut { labels: vec![behind.clone(), open.clone()], ..Default::default() }, see_through: false, labels: true };

        let ctx = egui::Context::default();
        let id = egui::Id::unique("occlusion test view");
        let request = request(&ctx, id, &view, &frame).expect("see-through off asks");
        assert_eq!(request.anchors.len(), 2);
        let names = |see_through: bool| -> Vec<String> {
            let frame = FrameOverlay { see_through, ..frame.clone() };
            shown_labels(&view, &frame, &occlusion(&ctx, id)).iter().map(|p| p.label.text.clone()).collect()
        };
        assert!(names(false).is_empty(), "before their answer, new anchors are hidden (no pop-up over the wall)");
        assert_eq!(names(true), ["open", "behind"], "control: see-through on draws them unanswered");
        let mut probe = LabelProbe::new(gpu);
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion test") });
        probe.probe(gpu, &mut encoder, &targets, &view, &request);
        gpu.queue.submit([encoder.finish()]);
        let sink = occlusion(&ctx, id);
        for _ in 0..100 {
            probe.collect(gpu);
            if sink.inner.lock().unwrap().answered == Some(request.key) {
                break;
            }
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(5)) });
        }
        assert_eq!(sink.inner.lock().unwrap().answered, Some(request.key), "the answer came back");
        assert!(sink.hidden(behind.at), "the wall covers the far label's anchor");
        assert!(!sink.hidden(open.at), "control: the near one is in open view");

        assert_eq!(names(false), ["open"], "see-through off: the label behind the wall is hidden");
        assert_eq!(names(true), ["open", "behind"], "see-through on: both, as Sapien draws label text");
        assert!(request_none_when_see_through(&ctx, id, &view, &frame), "see-through on asks nothing");
    }

    /// Two views on one encoder, as egui records every paint callback's
    /// prepare before one submit (the user's split of a30 and 010_jungle:
    /// "Buffer with 'label occlusion read-back' label is still mapped").
    /// Each view's probe is its own, and a collect between one view's copy
    /// and the submit maps nothing, so every submit is clean and each view
    /// gets its own answer: view A's label behind its wall hidden, view B's
    /// (no wall) shown. Also one probe shared by both views (the old shape)
    /// over two frames, a copy of the first still mapping when the second
    /// is recorded: clean. The control: the old order (a copy recorded,
    /// mapped before its submit) does fail the submit, so the error scope
    /// sees this error.
    #[test]
    fn two_views_on_one_encoder_never_submit_a_mapped_read_back() {
        let Some(gpu) = device::gpu_for("label occlusion, two views") else { return };
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let clip = view.clip([5.0, 0.0, 0.0]);
        let mut wall = clip[2] / clip[3];
        if view.depth == DepthConvention::GlFixup {
            wall = (clip[2] + clip[3]) * 0.5 / clip[3];
        }
        let walled = SceneTargets::new(gpu, SIZE);
        clear_depth(gpu, &walled, wall);
        let open = SceneTargets::new(gpu, SIZE);
        clear_depth(gpu, &open, 0.0);
        let far = label([10.0, 0.5, 0.2], "far");
        let frame = FrameOverlay { out: OverlayOut { labels: vec![far.clone()], ..Default::default() }, see_through: false, labels: true };
        let ctx = egui::Context::default();
        let (a, b) = (egui::Id::unique("occlusion view a"), egui::Id::unique("occlusion view b"));
        let request_a = request(&ctx, a, &view, &frame).expect("view a asks");
        let request_b = request(&ctx, b, &view, &frame).expect("view b asks");
        let mut probe_a = LabelProbe::new(gpu);
        let mut probe_b = LabelProbe::new(gpu);
        let answered = |id: egui::Id, key: u64| occlusion(&ctx, id).inner.lock().unwrap().answered == Some(key);
        for frame_nr in 0..6 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion two views") });
            let submitted = blam_render::rasterizer::rasterizer_errors::with_error_scope(gpu, || {
                probe_a.collect(gpu);
                probe_a.probe(gpu, &mut encoder, &walled, &view, &request_a);
                probe_b.collect(gpu);
                probe_b.probe(gpu, &mut encoder, &open, &view, &request_b);
                gpu.queue.submit([encoder.finish()]);
            });
            assert!(submitted.is_ok(), "frame {frame_nr}: {submitted:?}");
            if answered(a, request_a.key) && answered(b, request_b.key) {
                break;
            }
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(5)) });
        }
        assert!(answered(a, request_a.key) && answered(b, request_b.key), "both views were answered");
        assert!(occlusion(&ctx, a).hidden(far.at), "view a: its wall covers the label");
        assert!(!occlusion(&ctx, b).hidden(far.at), "control: view b has no wall, its answer is its own");

        // One probe for both views, copies still mapping across frames.
        let mut shared = LabelProbe::new(gpu);
        for frame_nr in 0..3 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion shared probe") });
            let submitted = blam_render::rasterizer::rasterizer_errors::with_error_scope(gpu, || {
                shared.collect(gpu);
                shared.probe(gpu, &mut encoder, &walled, &view, &request_a);
                shared.collect(gpu);
                shared.probe(gpu, &mut encoder, &open, &view, &request_b);
                gpu.queue.submit([encoder.finish()]);
            });
            assert!(submitted.is_ok(), "shared probe, frame {frame_nr}: {submitted:?}");
        }

        // Control: mapped before its copy is submitted, the submit fails.
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("occlusion control"), size: ROW, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion control") });
        shared.record(gpu, &mut encoder, &walled, &view, &request_a.anchors, &buffer);
        let failed = blam_render::rasterizer::rasterizer_errors::with_error_scope(gpu, || {
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            gpu.queue.submit([encoder.finish()]);
        });
        assert!(failed.is_err(), "control: a copy into a buffer mapped before its submit fails the submit");
    }

    fn request_none_when_see_through(ctx: &egui::Context, id: egui::Id, view: &View, frame: &FrameOverlay) -> bool {
        request(ctx, id, view, &FrameOverlay { see_through: true, ..frame.clone() }).is_none()
    }

    /// A new anchor is hidden until its answer, shown after a visible one;
    /// an anchor a later answer did not test keeps its last answer (no
    /// flicker while panning); a newer answer overrides.
    #[test]
    fn unanswered_anchors_stay_hidden_and_stale_answers_hold() {
        let sink = LabelOcclusion::default();
        assert!(sink.hidden([1.0, 2.0, 3.0]), "no answer yet: hidden");
        sink.answer(1, &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]], &[false, true]);
        assert!(sink.hidden([1.0, 2.0, 3.0]), "covered");
        assert!(!sink.hidden([4.0, 5.0, 6.0]), "control: a visible answer shows it");
        sink.answer(2, &[[7.0, 8.0, 9.0]], &[true]);
        assert!(!sink.hidden([4.0, 5.0, 6.0]), "not in the new answer: its last answer holds");
        assert!(sink.hidden([1.0, 2.0, 3.0]), "control: so does a covered one's");
        sink.answer(3, &[[4.0, 5.0, 6.0]], &[false]);
        assert!(sink.hidden([4.0, 5.0, 6.0]), "a newer answer overrides");
        assert!(sink.note_request(4), "a new request repaints");
        sink.answer(4, &[], &[]);
        assert!(!sink.note_request(4), "control: an answered one does not");
        assert!(sink.hidden([4.0, 5.0, 6.0]), "an empty answer keeps the last ones");
    }
}
