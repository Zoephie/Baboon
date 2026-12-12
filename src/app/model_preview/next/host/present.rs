//! POP-IN: a view is shown only once its picture is whole.
//!
//! Pipelines build on workers and textures decode on workers, so a frame
//! drawn before they land leaves out the draws that wait on them (and a
//! full-screen stage draws with the pipeline it last had). The app showed
//! those frames: the level appeared layer by layer, material by material,
//! over seconds. Sapien and the game show nothing of a level until it is
//! loaded, then the whole of it; the view does the same here. Until a
//! frame leaves nothing out the view shows its loading card (what is still
//! building), and its first picture is the one drawn with everything
//! built.
//!
//! While a level waits, each frame also asks for what its every cluster
//! draws ([`gated_level_frame`]'s `warm` set: the level walked with All
//! clusters, drawn into small targets of its own), so turning or walking
//! after it is shown reveals nothing that
//! still has to build. A new level (another zone set or BSP is another
//! load) waits again.

use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::scene::{Scene, VisibleSet};
use crate::app::model_preview::next::stages::{FrameDesc, FrameStats, run_frame};

/// The warm-up's target size: small (it is drawn over nothing anyone
/// sees), its own so its frame targets are not the view's.
pub const WARM_SIZE: [u32; 2] = [256, 144];

/// How a gated view stands after its last frame: the panel's loading card
/// reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GateReport {
    /// The view's picture is shown: a frame of its level left nothing out.
    pub shown: bool,
    /// Frames drawn while it waited.
    pub frames: u32,
    /// What the last waiting frame (and its warm-up) left out: draws and
    /// copies on their pipelines, full-screen stages on theirs, draws on
    /// their textures.
    pub pipelines: u32,
    pub screens: u32,
    pub textures: u32,
    /// Pipeline requests not yet built, textures not yet decoded, over the
    /// whole cache.
    pub pipelines_pending: u32,
    pub textures_pending: u32,
}

impl GateReport {
    /// The loading card's line.
    pub fn line(&self) -> String {
        format!(
            "Building the view: {} shaders and {} textures to go",
            self.pipelines_pending.max(self.pipelines + self.screens),
            self.textures_pending.max(self.textures),
        )
    }
}

/// A view's gate: which level it is for and whether it is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PresentGate {
    /// The level (its scene's address) the gate is for; another level
    /// starts it again.
    level: usize,
    report: GateReport,
    /// Whether a warm-up was drawn for this level: the first asks for
    /// everything; another is drawn only once nothing is pending, to see
    /// that it left nothing out.
    warm_asked: bool,
}
impl PresentGate {
    /// Whether the view's picture is shown.
    pub fn shown(&self) -> bool {
        self.report.shown
    }

    pub fn report(&self) -> GateReport {
        self.report
    }

    /// Start `level`'s frame: another level than the last starts the gate
    /// again.
    fn begin(&mut self, level: usize) {
        if self.level != level {
            *self = Self { level, ..Self::default() };
        }
    }

    /// Note a frame of `level` that left out what `stats` say, its warm-up
    /// (if drawn) what `warm` says, `warm_whole` whether the warm-up is
    /// satisfied (none wanted, or one drawn this frame left nothing out),
    /// with `pipelines_pending` and `textures_pending` still building: once
    /// a frame leaves nothing out, the view is shown, and stays shown until
    /// another level is drawn.
    pub fn note(&mut self, level: usize, stats: &FrameStats, warm: Option<&FrameStats>, warm_whole: bool, pipelines_pending: usize, textures_pending: usize) -> GateReport {
        self.begin(level);
        if self.report.shown {
            return self.report;
        }
        let whole = stats.draws_waiting == 0 && warm_whole;
        let sum = |f: fn(&FrameStats) -> u32| f(stats) + warm.map_or(0, f);
        self.report = GateReport {
            shown: whole,
            frames: self.report.frames + u32::from(!whole),
            pipelines: sum(|s| s.waiting_pipelines),
            screens: sum(|s| s.waiting_screens),
            textures: sum(|s| s.waiting_textures),
            pipelines_pending: pipelines_pending as u32,
            textures_pending: textures_pending as u32,
        };
        self.report
    }
}

/// Draw a level's frame for a gated view: while the gate waits, first the
/// `warm` set (every cluster's), which asks for everything the level draws
/// into `warm_targets` (small, the view's formats: its own frame targets
/// too, so a warm-up never touches what the view's frames keep from one to
/// the next, such as Halo 3's exposure history); then the frame. `between` runs
/// after the warm-up (the viewport submits it: each frame writes the shared
/// uniform ring and instance records from offset 0, landing at the next
/// submit). Notes both in `gate` and returns the frame's stats.
#[allow(clippy::too_many_arguments, reason = "run_frame's inputs and the gate")]
pub fn gated_level_frame(
    gpu: &Gpu,
    frame: &FrameDesc,
    scene: &Scene,
    visible: &VisibleSet,
    warm: Option<&VisibleSet>,
    caches: &mut ResourceCaches,
    view: &View,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
    warm_targets: &SceneTargets,
    level: usize,
    gate: &mut PresentGate,
    between: impl FnOnce(&Gpu, &mut wgpu::CommandEncoder),
) -> FrameStats {
    gate.begin(level);
    // The first warm-up asks for everything every cluster draws; later
    // frames draw the view alone (a warm-up of a big level costs as much
    // as the rest of the frame) until nothing is pending, then one more
    // warm-up sees whether it left anything out.
    let idle = caches.pipelines.pending() == 0 && caches.textures.pending() == 0;
    let warm_now = warm.filter(|_| !gate.shown() && (!gate.warm_asked || idle));
    let warm_stats = warm_now.map(|warm| {
        let stats = run_frame(gpu, frame, scene, warm, caches, view, encoder, warm_targets);
        between(gpu, encoder);
        stats
    });
    if warm_stats.is_some() {
        gate.warm_asked = true;
    }
    let stats = run_frame(gpu, frame, scene, visible, caches, view, encoder, targets);
    let warm_whole = warm.is_none() || warm_stats.as_ref().is_some_and(|w| w.draws_waiting == 0);
    gate.note(level, &stats, warm_stats.as_ref(), warm_whole, caches.pipelines.pending(), caches.textures.pending());
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(pipelines: u32, screens: u32, textures: u32) -> FrameStats {
        FrameStats {
            draws_waiting: pipelines + screens + textures,
            waiting_pipelines: pipelines,
            waiting_screens: screens,
            waiting_textures: textures,
            ..FrameStats::default()
        }
    }

    /// The gate opens on the first frame that leaves nothing out, its
    /// warm-up included, stays open for that level, and closes for the
    /// next. Controls: a frame waiting on any one kind keeps it shut.
    #[test]
    fn the_gate_opens_on_the_first_whole_frame_of_each_level() {
        let mut gate = PresentGate::default();
        for (p, s, t) in [(3, 0, 0), (0, 1, 0), (0, 0, 2)] {
            assert!(!gate.note(1, &waiting(p, s, t), None, true, 4, 2).shown, "waiting on {p} pipelines, {s} screens, {t} textures");
        }
        assert!(!gate.note(1, &waiting(0, 0, 0), Some(&waiting(1, 0, 0)), false, 1, 0).shown, "the warm-up still waits");
        assert!(!gate.note(1, &waiting(0, 0, 0), None, false, 1, 0).shown, "no warm-up drawn this frame: not yet seen whole");
        let opened = gate.note(1, &waiting(0, 0, 0), Some(&waiting(0, 0, 0)), true, 0, 0);
        assert!(opened.shown);
        assert_eq!(opened.frames, 5, "five frames waited");
        assert!(gate.note(1, &waiting(5, 0, 0), None, true, 5, 0).shown, "shown, it stays shown");
        assert!(!gate.note(2, &waiting(0, 0, 1), None, true, 0, 1).shown, "another level waits again");
        assert!(gate.note(2, &waiting(0, 0, 0), None, true, 0, 0).shown);
    }
}
