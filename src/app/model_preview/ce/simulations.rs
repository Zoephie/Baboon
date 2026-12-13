//! What Halo CE keeps running for each of the renderer's slots: its effects'
//! and widgets' simulations.

/// Halo CE's simulations for one slot, which run on from frame to frame.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeSimulations {
    pub(in crate::app::model_preview) contrails: super::contrails::CeContrailField,
    pub(in crate::app::model_preview) glows: super::widgets::CeGlowField,
    pub(in crate::app::model_preview) flags: super::flags::CeFlagField,
    /// The effects' particles, systems and lights.
    pub(in crate::app::model_preview) particles: super::effects::CeParticleField,
    /// The attached particle systems.
    pub(in crate::app::model_preview) pctl: super::particle_systems::CeParticleSystemField,
}

impl CeSimulations {
}
