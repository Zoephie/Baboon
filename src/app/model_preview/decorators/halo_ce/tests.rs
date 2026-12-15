//! Kit tests: Halo CE's detail object collections read, laid out and built.

use crate::app::model_preview::harness::kit::{kit_preview, kit_root, sweep};
use crate::app::model_preview::load::TagReader;
use blam_sim::structures::detail_object_tool_handler_halo1::LATTICE;
use crate::core::game::GameId;

/// With `BLAM_TEST_HCEEK`: the grass field reads its types and plate, stands
/// every instance on Sapien's lattice at the collection's z offset, its frame
/// one of its sequence's, and builds a batch per type.
#[test]
fn a_halo_ce_collection_stands_its_sprites_on_the_lattice() {
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let data = kit_preview(
        &root,
        GameId::HaloCe,
        "effects\\detail_objects\\grass_field\\grass_field",
        "detail_object_collection",
        *b"dobc",
    );
    let set = data
        .preview
        .decorators
        .as_ref()
        .expect("the collection it was drawn from");
    let collection = set.halo_ce.as_ref().expect("a Halo CE collection");
    assert!(!collection.types.is_empty() && !collection.instances.is_empty());
    for instance in &collection.instances {
        for coordinate in &instance.position[..2] {
            let steps = coordinate / LATTICE;
            assert!((steps - steps.round()).abs() < 1e-3, "{steps}");
        }
        assert_eq!(instance.position[2], collection.z_offset);
        let sprites =
            collection.plate.sequences[collection.types[instance.type_index].sequence].len();
        assert!(instance.frame < sprites.max(1));
    }
    assert!(!data.preview.batches.is_empty());
    let placed: usize = (0..set.types.len()).map(|index| set.placed(index)).sum();
    assert_eq!(placed, collection.instances.len());
    assert_eq!(set.placed_total(), collection.instances.len());
    let each: Vec<usize> = (0..set.types.len()).map(|index| set.placed(index)).collect();
    assert_eq!(set.placed_counts(), each, "one pass counts as a pass per type does");
}

/// With `BLAM_TEST_HCEEK`: every kit collection reads and builds without a
/// panic.
#[test]
#[ignore = "reads every Halo CE detail object collection; run by hand"]
fn every_halo_ce_collection_reads() {
    sweep(GameId::HaloCe, "detail_object_collection", |source, reference| {
        let read = (|| {
            let reader = TagReader::with_game_shaders(source, false);
            let tag = reader
                .load(reference, "detail_object_collection", *b"dobc")
                .map_err(|error| error.to_string())?;
            let mut collection = blam_sim::structures::detail_object_definitions_halo1::read_halo_ce_collection(&tag, Some(&reader))?;
            collection.instances = blam_sim::structures::detail_object_tool_handler_halo1::scatter_halo_ce(&collection, Default::default());
            let built = blam_sim::structures::structure_detail_objects_halo1::bake_halo_ce(&collection, Default::default());
            if !collection.instances.is_empty() && built.batches.is_empty() {
                return Err("stood instances but built no batch".to_owned());
            }
            Ok(())
        })();
        read.err().into_iter().collect()
    });
}

/// A patch as wide as the size field allows has more lattice points than an
/// i64 can count; laying it out still stands what was asked for.
#[test]
fn a_patch_past_what_an_i64_counts_still_lays_out() {
    let collection = blam_sim::structures::detail_object_definitions_halo1::HaloCeCollection {
        types: vec![blam_sim::structures::detail_object_definitions_halo1::DetailType::default()],
        ..Default::default()
    };
    let layout = crate::app::model_preview::decorators::Layout {
        size: f32::MAX,
        count: 3,
        ..Default::default()
    };
    let instances = blam_sim::structures::detail_object_tool_handler_halo1::scatter_halo_ce(&collection, layout);
    assert_eq!(instances.len(), 3);
}
