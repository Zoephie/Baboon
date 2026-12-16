//! Tests of `crate::app::model_preview::h4::shadow` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::object_block;
#[allow(unused_imports)]
use blam_tags::math::real_math::cross;
#[allow(unused_imports)]
use blam_tags::math::real_math::dot;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_or_unchanged;

#[allow(unused_imports)]
use blam_sim::render::render_lightmap_shadows_halo4::*;
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

/// The Chief casts as a biped; the assault rifle, a weapon left at
/// `default`, casts the blob shadow.
#[test]
fn the_kits_chief_and_rifle_cast() {
    use crate::app::export::geometry::load_referenced_tag_from_source;
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let load = |path: &str, extension: &str, group: &[u8; 4]| {
        load_referenced_tag_from_source(&source, path, extension, *group).unwrap()
    };
    let chief = load(
        "objects\\characters\\storm_masterchief\\storm_masterchief",
        "biped",
        b"bipd",
    );
    assert_eq!(
        h4_shadow_caster(&chief),
        Some(H4ShadowCaster { blob: false })
    );
    let rifle = load(
        "objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle",
        "weapon",
        b"weap",
    );
    assert_eq!(
        h4_shadow_caster(&rifle),
        Some(H4ShadowCaster { blob: true })
    );
}
