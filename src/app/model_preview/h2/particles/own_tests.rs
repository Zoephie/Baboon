//! Tests of `crate::app::model_preview::h2::particles` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::bitmap::BitmapDefinition;
#[allow(unused_imports)]
use blam_tags::TagStruct;
#[allow(unused_imports)]
use crate::app::model_preview::common::fields::{elements, has_flag};
#[allow(unused_imports)]
use crate::app::model_preview::gen3::shaders::Gen3Blend;
#[allow(unused_imports)]
use crate::app::model_preview::particles::{
    AlbedoConstants, Billboard, EmissionShape, Emitter, MOST_FRAMES, ParticleAlbedo, ParticleAxis,
    ParticleController, ParticleLook, ParticleProperty, ParticleTrigger, ParticleUpdate,
    SeedAllocator, SpriteShader, plate_aspect, read_collider_of, read_h2_flock, read_movement, sprite_corner,
    sprite_frame,
};
#[allow(unused_imports)]
use crate::app::model_preview::particles::{H2_LOD, baked_lod_with};
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;
#[allow(unused_imports)]
use std::sync::Arc;

use crate::app::model_preview::particles::lod_amount;
#[allow(unused_imports)]
use crate::app::model_preview::h2::particles::*;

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
            Gen3Blend::AddSrcTimesSrcAlpha,
            false
        ))
    );
    assert_eq!(
        pass("particle_alpha_blend_tint"),
        Some((ParticleAlbedo::BrightTint, Gen3Blend::AlphaBlend, false))
    );
    assert_eq!(
        pass("particle_alpha_multiply_add"),
        Some((ParticleAlbedo::MultiplyAdd, Gen3Blend::PreMultiplied, false))
    );
    assert_eq!(
        pass("particle_alpha_blend_distortion"),
        Some((
            ParticleAlbedo::FrameDistortion,
            Gen3Blend::AlphaBlend,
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
