//! Which of the preview's features are Halo CE's own, by the path the load gate names, and how each
//! moves and what it reads.

use crate::app::model_preview::common::features::{Feature, features};

features!(super::CeFeatures {
    lights => "ce.lights",
    antennas => "ce.antennas",
    effects => "ce.effects",
    contrails => "ce.contrails",
    light_volumes => "ce.light_volumes",
    lightning => "ce.lightning",
    glows => "ce.glows",
    flags => "ce.flags",
    particle_systems => "ce.particle_systems";
    skip firing
});

// Halo CE's features take their inputs from the object's A to D outputs, not
// from Halo 2's function names; an effect runs at rest only when no event
// plays it.
impl Feature for blam_sim::effects::halo1::antennas::CeAntenna {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::effects::halo1::lights::CeLight {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::effects::halo1::widgets::CeLightVolume {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::effects::halo1::effects::CeEffectAt {
    const SPRITE: bool = true;

    /// An event's effect runs only when played, and asks for frames then.
    fn moves(&self) -> bool {
        self.event.is_none()
    }
}

impl Feature for blam_sim::effects::halo1::contrails::CeContrailAt {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::effects::halo1::widgets::CeLightning {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::effects::halo1::widgets::CeGlow {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::effects::halo1::flags::CeFlagAt {
    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::effects::halo1::particle_systems::CeParticleSystemAt {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}
