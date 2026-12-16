//! Tests of `crate::app::model_preview::h2::particles` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::bitmap::BitmapDefinition;
#[allow(unused_imports)]
use blam_tags::TagStruct;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_tags::render_method::AlphaBlendMode;
#[allow(unused_imports)]
use blam_sim::effects::particles::AlbedoConstants;
#[allow(unused_imports)]
use blam_sim::effects::particles::Billboard;
#[allow(unused_imports)]
use blam_sim::effects::particles::EmissionShape;
#[allow(unused_imports)]
use blam_sim::effects::particles::Emitter;
#[allow(unused_imports)]
use blam_sim::effects::particles::MOST_FRAMES;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleAlbedo;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleAxis;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleController;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleLook;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleProperty;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleTrigger;
#[allow(unused_imports)]
use blam_sim::effects::particles::ParticleUpdate;
#[allow(unused_imports)]
use blam_sim::effects::particles::SeedAllocator;
#[allow(unused_imports)]
use blam_sim::effects::particles::SpriteShader;
#[allow(unused_imports)]
use blam_sim::effects::particles::plate_aspect;
#[allow(unused_imports)]
use blam_sim::effects::particles::read_collider_of;
#[allow(unused_imports)]
use blam_sim::effects::particles::read_h2_flock;
#[allow(unused_imports)]
use blam_sim::effects::particles::read_movement;
#[allow(unused_imports)]
use blam_sim::effects::particles::sprite_corner;
#[allow(unused_imports)]
use blam_sim::effects::particles::sprite_frame;
#[allow(unused_imports)]
use blam_sim::effects::particles::H2_LOD;
#[allow(unused_imports)]
use blam_sim::effects::particles::baked_lod_with;
#[allow(unused_imports)]
use blam_tags::bitmap::SamplerKind;
#[allow(unused_imports)]
use std::sync::Arc;

use blam_sim::effects::particles::lod_amount;
#[allow(unused_imports)]
use blam_sim::effects::particles_halo2::*;

/// H2-FX-AUDIT, kit: `particle_physics\default` (flags physics, collide
/// with structure, swarm, wind) runs physics, the collider and the swarm,
/// in that order (tool's postprocess sorts by type), its swarm read with
/// its parameters; wind is left out. Control: `leaf_falling` (physics,
/// collide with structure and media, wind; no swarm), whose template is
/// `default`, swarms not: the postprocess reads the tag's own flags.
#[test]
fn halo2_movements_follow_their_own_flags_in_type_order() {
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    let Some(source) = kit_source(GameId::Halo2) else { return };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let read = |path: &str| {
        let tag = reader.load(path, "particle_physics", *b"pmov").expect("the kit has it");
        let mut seeds = SeedAllocator::default();
        (h2_controllers(tag.root()), read_h2_flock(&reader, tag.root(), &mut seeds).is_some())
    };
    use ParticleController::{Collider, Flock, Physics, Wind};
    assert_eq!(read("effects\\particle_physics\\default"), (vec![Physics, Collider, Flock, Wind], true));
    assert_eq!(read("effects\\particle_physics\\leaf_falling"), (vec![Physics, Collider, Wind], false), "control: no swarm of its own");
}

#[test]
fn halo_2_passes_come_from_their_templates_and_distortion_reads_the_frame() {
    let pass = |name: &str| {
        h2_particle_pass(&format!("shaders\\shader_templates\\transparent\\{name}"))
    };
    assert_eq!(
        pass("particle_additive"),
        Some((
            ParticleAlbedo::Diffuse,
            AlphaBlendMode::AddSrcTimesSrcAlpha,
            false
        ))
    );
    assert_eq!(
        pass("particle_alpha_blend_tint"),
        Some((ParticleAlbedo::BrightTint, AlphaBlendMode::AlphaBlend, false))
    );
    assert_eq!(
        pass("particle_alpha_multiply_add"),
        Some((ParticleAlbedo::MultiplyAdd, AlphaBlendMode::PreMultipliedAlpha, false))
    );
    assert_eq!(
        pass("particle_alpha_blend_distortion"),
        Some((
            ParticleAlbedo::FrameDistortion,
            AlphaBlendMode::AlphaBlend,
            false
        ))
    );
}

#[test]
fn a_halo_2_lod_fades_in_near_the_camera_only_when_shown_in_any_camera_mode() {
    assert_eq!(
        h2_baked_lod([0.0; 4], true, [].into_iter()),
        [0.0, 30.0, 1.0, 10.0]
    );
    assert_eq!(
        h2_baked_lod([0.0; 4], true, [150.0].into_iter()),
        [-0.1, 30.0, 3.0, 10.0]
    );
    assert_eq!(
        h2_baked_lod([0.0; 4], false, [150.0].into_iter()),
        [0.0, 30.0, 0.0, 10.0],
        "not for one camera"
    );
    assert_eq!(
        h2_baked_lod([1.0, 5.0, 2.0, 3.0], true, [150.0].into_iter()),
        [1.0, 5.0, 2.0, 3.0]
    );
    // The SMG's muzzle burst, a hand's length from the eye.
    let one_camera = Some(h2_baked_lod([0.0; 4], false, [30.0].into_iter()));
    assert_eq!(lod_amount(one_camera, 0.8), 1.0);
    let any_camera = Some(h2_baked_lod([0.0; 4], true, [30.0].into_iter()));
    assert!((lod_amount(any_camera, 0.8) - 0.8).abs() < 1e-6);
}
