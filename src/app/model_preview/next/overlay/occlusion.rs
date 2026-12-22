//! Projects the pane's labels once and matches the renderer's depth answers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use blam_render::render::render_debug_label_occlusion::{ProbeRequest, anchor_key};
use blam_render::render::views::render_view_frame::ViewFeedback;
use blam_sim::render::render_view::View;

use super::labels::{MAX_LABELS, project_labels};
use super::{FrameOverlay, OverlayCx, OverlayTab, WorldLabel};
use crate::app::model_preview::next::editor::selection::project_with_matrix;

pub(super) struct Placed {
    pub piece: usize,
    pub index: usize,
    pub pixel: [f32; 2],
    distance: f32,
}

#[derive(Default)]
pub(super) struct LabelPane {
    pub view: Option<View>,
    pub parts: Vec<Arc<[WorldLabel]>>,
    pub placed: Vec<Placed>,
    generation: Option<u64>,
    see_through: bool,
    request: Option<Arc<ProbeRequest>>,
    previous: Option<u64>,
    answers: HashMap<[u32; 3], bool>,
}

impl LabelPane {
    pub fn matches(&self, frame: &FrameOverlay) -> bool {
        let mut parts = frame.kept.iter().filter(|part| !part.labels.is_empty());
        self.parts.iter().all(|labels| parts.next().is_some_and(|part| Arc::ptr_eq(labels, &part.labels))) && parts.next().is_none()
    }

    pub fn visible(&self, at: [f32; 3]) -> bool {
        self.answers.get(&anchor_key(at)).copied().unwrap_or(false)
    }
}

pub fn label_request(tab: &mut OverlayTab, cx: &OverlayCx<'_>, frame: &FrameOverlay, feedback: &ViewFeedback) -> Option<Arc<ProbeRequest>> {
    let pane = &mut tab.panes.entry(cx.view_id).or_default().labels;
    if !frame.labels {
        *pane = LabelPane::default();
        return None;
    }
    if pane.generation != Some(cx.shown.generation) || pane.see_through != tab.state.see_through {
        *pane = LabelPane { generation: Some(cx.shown.generation), see_through: tab.state.see_through, ..LabelPane::default() };
    }
    if !pane.see_through {
        feedback.read(|report| {
            for answer in &report.labels {
                if pane.request.as_ref().is_some_and(|request| request.key == answer.key) || pane.previous == Some(answer.key) {
                    pane.answers.extend(answer.anchors.iter().zip(&answer.visible).map(|(&at, &visible)| (anchor_key(at), visible)));
                }
            }
        });
    }
    if pane.view.as_ref() != Some(cx.view) || !pane.matches(frame) {
        let matrix = cx.view.view_projection();
        pane.parts = frame.kept.iter().filter(|part| !part.labels.is_empty()).map(|part| part.labels.clone()).collect();
        let mut placed = Vec::new();
        for (piece, labels) in pane.parts.iter().enumerate() {
            placed.extend(project_labels(cx.view, labels, |at| project_with_matrix(&matrix, cx.view.size, at)).map(|label| {
                Placed { piece, index: label.index, pixel: label.pixel, distance: label.distance }
            }));
        }
        placed.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        placed.truncate(MAX_LABELS);
        pane.view = Some(*cx.view);
        pane.placed = placed;
        let mut seen = HashSet::new();
        let anchors: Vec<_> = pane.placed.iter().map(|p| pane.parts[p.piece][p.index].at).filter(|&at| seen.insert(anchor_key(at))).collect();
        pane.answers.retain(|at, _| seen.contains(at));
        pane.previous = pane.request.as_ref().map(|request| request.key);
        pane.request = if pane.see_through || anchors.is_empty() {
            pane.previous = None;
            pane.answers.clear();
            None
        } else {
            tab.revision = tab.revision.wrapping_add(1);
            Some(Arc::new(ProbeRequest { anchors, key: tab.revision }))
        };
    }
    pane.request.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_without_an_answer_are_hidden() {
        let mut pane = LabelPane::default();
        let at = [1.0, 2.0, 3.0];
        assert!(!pane.visible(at));
        pane.answers.insert(anchor_key(at), true);
        assert!(pane.visible(at));
        assert!(!pane.visible([1.0, 2.0, 4.0]));
    }
}
