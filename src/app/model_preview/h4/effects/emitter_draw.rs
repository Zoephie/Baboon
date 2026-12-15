//! One Halo 4 emitter's draw: its live particles packed as the card holds them.

use crate::app::model_preview::particles::LiveEmitter;
use crate::app::model_preview::h4::effects::particles::pack_particle_state;

/// One Halo 4 emitter's draw: its particles packed as the card holds them,
/// and the matrix from their space to the world.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct H4EmitterDraw {
    /// `vs_emitter_to_world_matrix`: forward, left, up and position.
    pub(in crate::app::model_preview) to_world: [[f32; 3]; 4],
    pub(in crate::app::model_preview) states: Vec<[u32; 20]>,
    /// `near fade range` and its cutoff.
    pub(in crate::app::model_preview) near: [f32; 2],
    /// `psBlackOrWhitePointEnabled`.
    pub(in crate::app::model_preview) black_or_white: bool,
}

impl H4EmitterDraw {
    /// An emitter's live particles, each packed as `pack_particle_state`
    /// writes it.
    pub(in crate::app::model_preview) fn packed(live: &LiveEmitter) -> Self {
        Self {
            to_world: live.to_world,
            states: live.particles.iter().map(pack_particle_state).collect(),
            near: live.near,
            black_or_white: live.black_or_white,
        }
    }
}
