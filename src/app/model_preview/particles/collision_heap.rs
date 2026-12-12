//! Reach's particle collision budget (REACH-FX-AUDIT): one heap for the
//! whole level, which decides the few particles a frame's colliders test.
//!
//! `update_particles_collider` (the 360's 0x82EDF348) scores every
//! particle its collider moves with `get_particle_priority` (0x82EDFCE0)
//! and inserts it into `c_particle_system::x_particle_collision_heap`
//! (`s_particle_heap::insert`, 0x82EDF7F8), which keeps the [`HEAP_SIZE`]
//! highest. The next frame `c_particle_system::frame_advance_all`
//! (0x82ECF880) flags those (particle flag 0x20) and clears the heap; only a
//! flagged particle runs `collide_particle` (0x82EDE3B8). The score reads
//! the render camera, so each view of a level keeps a heap of its own, and
//! every set of the level steps in lockstep with it
//! (`next::effects::systems::advance_sets_lockstep`), so every particle's
//! score is in before a frame picks.
//!
//! A particle is keyed by its field's load and its own id.

use std::collections::HashSet;
use std::sync::Mutex;

/// `s_particle_heap`'s room: `insert` keeps 7.
pub(in crate::app::model_preview) const HEAP_SIZE: usize = 7;

/// `get_particle_priority`'s multipliers (0x85271644–0x8527164C): ×10 for a
/// particle due to hit within the frame, ×0.01 for one not due to hit
/// within it, or one that found nothing ahead longer than a frame ago.
pub(in crate::app::model_preview) const COLLISION_PRIORITY_INCREASE: f32 = 10.0;
pub(in crate::app::model_preview) const NO_COLLISION_PRIORITY_REDUCTION: f32 = 0.01;

/// The render camera a frame scores by, in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct HeapCamera {
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) forward: [f32; 3],
    /// `render_camera::vertical_field_of_view` (radians).
    pub(in crate::app::model_preview) vertical_fov: f32,
    /// `render_camera::field_of_view_scale`.
    pub(in crate::app::model_preview) fov_scale: f32,
}

#[derive(Debug, Default)]
struct HeapState {
    /// This frame's best, highest first: `(score, key)`.
    best: Vec<(f32, (u64, u64))>,
    /// Last frame's picks: flagged to collide this frame.
    picked: HashSet<(u64, u64)>,
    camera: Option<HeapCamera>,
}

/// One view's collision heap.
#[derive(Debug, Default)]
pub(in crate::app::model_preview) struct CollisionHeap {
    state: Mutex<HeapState>,
}

impl CollisionHeap {
    fn lock(&self) -> std::sync::MutexGuard<'_, HeapState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `frame_advance_all`'s start: last frame's heap becomes this frame's
    /// picks, and the heap empties; `camera` scores this frame.
    pub(in crate::app::model_preview) fn begin_frame(&self, camera: HeapCamera) {
        let mut state = self.lock();
        state.picked = state.best.drain(..).map(|(_, key)| key).collect();
        state.camera = Some(camera);
    }

    /// The camera this frame scores by.
    pub(in crate::app::model_preview) fn camera(&self) -> Option<HeapCamera> {
        self.lock().camera
    }

    /// Whether particle `key` was picked to collide this frame.
    pub(in crate::app::model_preview) fn picked(&self, key: (u64, u64)) -> bool {
        self.lock().picked.contains(&key)
    }

    /// `s_particle_heap::insert`: kept while among the [`HEAP_SIZE`] best (a
    /// score must beat the worst kept to enter a full heap).
    pub(in crate::app::model_preview) fn insert(&self, score: f32, key: (u64, u64)) {
        let mut state = self.lock();
        if state.best.len() >= HEAP_SIZE {
            let worst = state.best.last().map_or(f32::MIN, |(score, _)| *score);
            if score <= worst {
                return;
            }
            state.best.pop();
        }
        let at = state.best.partition_point(|(kept, _)| *kept >= score);
        state.best.insert(at, (score, key));
    }

    /// This frame's best so far, highest first (for tests).
    #[cfg(test)]
    pub(in crate::app::model_preview) fn best(&self) -> Vec<(u64, u64)> {
        self.lock().best.iter().map(|(_, key)| *key).collect()
    }
}

/// `get_particle_priority` for a particle at `position` (world) whose
/// time-to-hit is `wait` (`+27`; above 0 a hit is due in that long, below 0
/// nothing was found ahead that long ago), the collider's constant
/// parameters `params` (2: base, 3: off-view factor, 5 and 6: the distance
/// ramp's near and far), its base `1` (`+26`, 1 at spawn), and the frame's
/// `dt`. 0 where the ramp's far is not past its near.
pub(in crate::app::model_preview) fn particle_priority(position: [f32; 3], wait: f32, params: &[f32; 9], camera: &HeapCamera, dt: f32) -> f32 {
    let mut score = params[2] * 1.0;
    let (near, far) = (params[5], params[6]);
    if far <= near {
        return score;
    }
    let to = [position[0] - camera.position[0], position[1] - camera.position[1], position[2] - camera.position[2]];
    let distance = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    let unit = if distance > 0.0 { to.map(|axis| axis / distance) } else { [0.0; 3] };
    let ramp = ((far - distance * camera.fov_scale) / (far - near)).clamp(0.0, 1.0);
    score *= ramp;
    let facing = unit[0] * camera.forward[0] + unit[1] * camera.forward[1] + unit[2] * camera.forward[2];
    let in_view = (camera.vertical_fov * 0.5).cos() * 0.7;
    score *= if facing >= in_view { 1.0 } else { params[3] };
    if wait > 0.0 {
        score *= if wait <= dt { COLLISION_PRIORITY_INCREASE } else { NO_COLLISION_PRIORITY_REDUCTION };
    } else if wait < 0.0 && -wait > dt {
        score *= NO_COLLISION_PRIORITY_REDUCTION;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> HeapCamera {
        HeapCamera { position: [0.0; 3], forward: [1.0, 0.0, 0.0], vertical_fov: 1.0, fov_scale: 1.0 }
    }

    /// The heap keeps the 7 best; an 8th that does not beat the worst stays
    /// out, one that does pushes the worst out. Next frame the 7 are the
    /// picks and the heap is empty. Control: a key never inserted is not picked.
    #[test]
    fn the_heap_keeps_seven_and_they_collide_next_frame() {
        let heap = CollisionHeap::default();
        heap.begin_frame(camera());
        for at in 0..8u64 {
            heap.insert(at as f32 + 1.0, (0, at));
        }
        let best = heap.best();
        assert_eq!(best.len(), HEAP_SIZE);
        assert!(!best.contains(&(0, 0)), "the lowest of eight is out");
        heap.insert(0.5, (1, 99));
        assert!(!heap.best().contains(&(1, 99)), "below the worst: out");
        heap.begin_frame(camera());
        assert!((1..8).all(|at| heap.picked((0, at))));
        assert!(!heap.picked((0, 0)) && !heap.picked((1, 99)), "the control: never kept, never picked");
        assert!(heap.best().is_empty());
    }

    /// The defaults (2: 1, 3: 0, near 0, far 10): a particle 5 ahead in view
    /// scores 0.5, one due to hit within the frame ×10, one behind the
    /// camera 0 (off-view factor 0). Control: one at the far distance scores 0.
    #[test]
    fn priority_ramps_with_distance_view_and_the_hit_ahead() {
        let params = [0.0, 1.0, 1.0, 0.0, 0.7, 0.0, 10.0, 0.0, 2.0];
        let dt = 1.0 / 30.0;
        assert!((particle_priority([5.0, 0.0, 0.0], 0.0, &params, &camera(), dt) - 0.5).abs() < 1e-6);
        assert!((particle_priority([5.0, 0.0, 0.0], 0.01, &params, &camera(), dt) - 5.0).abs() < 1e-5);
        assert_eq!(particle_priority([-5.0, 0.0, 0.0], 0.0, &params, &camera(), dt), 0.0);
        assert_eq!(particle_priority([10.0, 0.0, 0.0], 0.0, &params, &camera(), dt), 0.0, "the control: at the far end");
    }
}
