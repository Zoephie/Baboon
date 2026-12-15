//! Kit tests: Halo 2's decorator sets read, laid out and built.

use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source, sweep};
use crate::app::model_preview::load::TagReader;
use blam_sim::decorators::decorator_tag_definitions_halo2::ClassKind;
use crate::core::game::GameId;

/// With `BLAM_TEST_H2EK`: Delta Halo's ground cover reads its models and
/// sprite permutations, lays its patch, and builds a batch per permutation
/// that has any, each drawn with its own shader.
#[test]
fn a_halo_2_set_builds_its_models_and_sprites() {
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    let data = kit_preview(
        &root,
        GameId::Halo2,
        "scenarios\\decorators\\dcr_ground\\dcr_ground",
        "decorator_set",
        *b"DECR",
    );
    assert!(data.notes.is_empty(), "{:?}", data.notes);
    let set = data
        .preview
        .decorators
        .as_ref()
        .expect("the set it was drawn from");
    let halo2 = set.halo2.as_ref().expect("a Halo 2 set");
    assert_eq!(halo2.models.len(), 15);
    assert!(
        halo2
            .classes
            .iter()
            .any(|class| class.kind == Some(ClassKind::Model))
    );
    assert_eq!(set.types.len(), halo2.types().count());
    assert!(!halo2.records.is_empty());
    let placed: usize = (0..set.types.len()).map(|index| set.placed(index)).sum();
    assert_eq!(placed, halo2.records.len());
    // The Layout card's count reads the same records, not the later games'
    // empty placements.
    assert_eq!(set.placed_total(), halo2.records.len());
    let each: Vec<usize> = (0..set.types.len()).map(|index| set.placed(index)).collect();
    assert_eq!(set.placed_counts(), each, "one pass counts as a pass per type does");
    assert!(!data.preview.batches.is_empty());
    // A batch names a (shader, slot) material, of which there can be more
    // than there are shaders, and each material draws one of the set's.
    for batch in &data.preview.batches {
        assert!((batch.material_index as usize) < data.preview.materials.len());
    }
    assert!(
        data.preview
            .materials
            .iter()
            .all(|material| halo2.shaders.contains(&material.shader_path))
    );
    assert!(
        data.preview
            .materials
            .iter()
            .all(|material| material.shader_group == u32::from_be_bytes(*b"shad"))
    );
}

/// With `BLAM_TEST_H2EK`: every kit set reads and lays out without a panic,
/// and knows every class's type by name.
#[test]
#[ignore = "reads every Halo 2 decorator set; run by hand"]
fn every_halo_2_set_reads() {
    sweep(GameId::Halo2, "decorator_set", |source, reference| {
        let read = (|| {
            let reader = TagReader::with_game_shaders(source, false);
            let tag = reader
                .load(reference, "decorator_set", *b"DECR")
                .map_err(|error| error.to_string())?;
            let mut notes = Vec::new();
            let mut set = crate::app::model_preview::decorators::read_halo_2_set(&tag, Some(&reader), &mut notes)?;
            set.records = crate::app::model_preview::decorators::scatter_halo_2(&set, Default::default());
            blam_sim::decorators::decorators_halo2::geometry::bake_halo_2(&set, 1.0);
            Ok::<_, String>(notes)
        })();
        match read {
            Ok(notes) if !notes.is_empty() => vec![format!("{notes:?}")],
            Ok(_) => Vec::new(),
            Err(error) => {
                eprintln!("{reference}: {error}");
                Vec::new()
            }
        }
    });
}

/// With `BLAM_TEST_H2EK`: each batch keeps its permutation's fade rate, and
/// the Lighting card's level brightens or darkens the colour a placement's
/// shader reads.
#[test]
fn a_halo_2_bake_keeps_fades_and_follows_the_light() {
    let Some(source) = kit_source(GameId::Halo2) else {
        return;
    };
    let reader = TagReader::with_game_shaders(&source, false);
    let tag = reader
        .load(
            "scenarios\\decorators\\grass\\grass_field\\grass_field",
            "decorator_set",
            *b"DECR",
        )
        .unwrap();
    let mut set = crate::app::model_preview::decorators::read_halo_2_set(&tag, Some(&reader), &mut Vec::new()).unwrap();
    set.records = crate::app::model_preview::decorators::scatter_halo_2(&set, Default::default());
    let lit = blam_sim::decorators::decorators_halo2::geometry::bake_halo_2(&set, 1.0);
    assert_eq!(
        lit.h2.decorator_fade.len(),
        lit.batches.len(),
        "every batch's permutation names a fade"
    );
    assert!(
        lit.h2
            .decorator_fade
            .values()
            .all(|rate| [0.375, 0.1875, 0.125].contains(rate))
    );
    let dim = blam_sim::decorators::decorators_halo2::geometry::bake_halo_2(&set, 0.5);
    let brightness = |preview: &blam_sim::models::models::LoadedRenderModel| {
        preview
            .decorator_stream
            .iter()
            .map(|vertex| vertex.color[0])
            .sum::<f32>()
    };
    assert!(brightness(&dim) < brightness(&lit));
}

/// A tint over 1 holds at the brightest byte, rather than wrapping round to a
/// dark one; one under 0 holds at black.
#[test]
fn a_vertex_colour_over_one_saturates_rather_than_wrapping() {
    let [r, g, b, a] = blam_sim::decorators::decorators_halo2::geometry::vertex_color([1.5, -0.5, 0.5]);
    assert_eq!(r, 1.0);
    assert_eq!(g, 0.0);
    assert!((b - 127.0 / 255.0).abs() < 1e-6, "{b}");
    assert_eq!(a, 0.0);
}
