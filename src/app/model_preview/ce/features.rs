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
impl Feature for blam_sim::objects::antennas::antenna_halo1::CeAntenna {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::objects::lights_halo1::CeLight {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::objects::widgets_halo1::CeLightVolume {
    const SPRITE: bool = true;
}

impl Feature for blam_sim::effects::effects_halo1::CeEffectAt {
    const SPRITE: bool = true;

    /// An event's effect runs only when played, and asks for frames then.
    fn moves(&self) -> bool {
        self.event.is_none()
    }
}

impl Feature for blam_sim::effects::contrails_halo1::CeContrailAt {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::objects::widgets_halo1::CeLightning {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::objects::widgets_halo1::CeGlow {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::objects::flags_halo1::CeFlagAt {
    fn moves(&self) -> bool {
        true
    }
}

impl Feature for blam_sim::effects::particle_systems_halo1::CeParticleSystemAt {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}
