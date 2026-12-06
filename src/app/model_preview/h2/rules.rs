//! Halo 2's load rules.

use crate::app::model_preview::load::GameRules;
use crate::app::model_preview::particles::{OwnParticleSystem, ParticleRules};

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    unit_weapons: true,
    particles: ParticleRules {
        own_system: Some(OwnParticleSystem {
            read: super::particles::read_h2_system_parts,
            baked_lod: super::particles::h2_baked_lod_of,
        }),
        ..ParticleRules::DEFAULT
    },
    textures: true,
    ..GameRules::DEFAULT
};
