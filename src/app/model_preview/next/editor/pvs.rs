//! Scenario > Generate PVS data (P3-G's engine port, Sapien's "recomputing
//! zone set (%d) pvs"): each chosen zone set's PVS built from its BSPs'
//! portals and written into a copy of the document by the engine
//! (`blam_sim::scenario::scenario_pvs_generate::zone_sets_pvs_generate`), and handed back as the ops that make the
//! document equal that copy: each written `zone set pvs` element replaced
//! (or pasted at the block's end when new) and a changed `pvs index` set.
//! One batch, so one undo step. Halo CE and Halo 2 keep their PVS in each
//! BSP (structure import): nothing is generated for them.

use blam_sim::scenario::scenario_pvs_generate::{zone_set_pvs_index as pvs_index, zone_sets_pvs_generate};
use blam_sim::tag_files::BackendTags;
use blam_tags::TagFile;
use blam_tags::game::GameId;

use crate::app::editor::field_edit_ops;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockEdit};

pub use blam_sim::scenario::scenario_pvs_generate::zone_set_count;

/// Why the menu item is off for `game`, if it is.
pub fn why_not_offered(game: Option<GameId>) -> Option<&'static str> {
    match game {
        Some(GameId::HaloCe | GameId::Halo2) => Some("Halo CE and Halo 2 keep the PVS in each BSP (structure import)"),
        None => Some("the tab's game is not known"),
        _ => None,
    }
}

/// What one generation made: the ops and, per zone set, what the log says.
pub struct GeneratedPvs {
    pub ops: DeferredOps,
    pub notes: Vec<String>,
}

/// The PVS of each of `zone_sets` generated from `document` (the editor's
/// copy) and its BSPs read through `provider`, as ops on the document.
/// Refused (nothing generated) for a game without a zone-set PVS, a zone
/// set past the block, or one whose BSPs would not read.
pub fn generate_pvs_ops(document: &TagFile, game: GameId, provider: &BackendTags, zone_sets: &[usize]) -> Result<GeneratedPvs, String> {
    if let Some(why) = why_not_offered(Some(game)) {
        return Err(why.to_owned());
    }
    let generated = zone_sets_pvs_generate(document, game, provider, zone_sets)?;
    let (written, original_len) = (&generated.written, generated.original_len);
    let mut ops = DeferredOps::default();
    let copied = generated.copy.root();
    let block = copied.field("zone set pvs").and_then(|f| f.as_block()).ok_or("the scenario has no zone set pvs block")?;
    let new: Vec<_> = written.iter().filter(|&&i| i >= original_len).filter_map(|&i| block.element_snapshot(i)).collect();
    for &index in written.iter().filter(|&&i| i < original_len) {
        let element = block.element_snapshot(index).ok_or_else(|| format!("zone set pvs[{index}] did not copy"))?;
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockEdit::ReplaceElement { at: index, elements: std::sync::Arc::from(vec![element]) } });
    }
    if !new.is_empty() {
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockEdit::Paste { at: original_len, elements: std::sync::Arc::from(new) } });
    }
    for &zone_set in zone_sets {
        let (before, after) = (pvs_index(document.root(), zone_set), pvs_index(copied, zone_set));
        if before != after
            && let Some(after) = after
        {
            ops.pending.extend(field_edit_ops(&format!("zone sets[{zone_set}]/pvs index"), &after.to_string()).pending);
        }
    }
    Ok(GeneratedPvs { ops, notes: generated.notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_constants::BspIndex;
    use blam_sim::visibility::visibility_collection::portal_graph_build_with;
    use blam_tags::TagStruct;
    use blam_sim::scenario::scenario_pvs::{PvsValidity, zone_set_pvs_read, zone_set_pvs_validity};

    fn apply(tag: TagFile, game: GameId, mut ops: DeferredOps) -> TagFile {
        let mut doc = crate::core::document::TagDocument::clean(tag);
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(game), false));
        let applied = crate::core::document::apply::apply_deferred_ops(&mut doc, ops, "test", Some(game));
        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
        assert!(applied.status.as_deref().is_none_or(|status| !status.contains("failed")), "{:?}", applied.status);
        doc.tag().clone()
    }

    /// The validity of zone set `zs`'s stored PVS in `tag`, against its BSPs.
    fn validity(tag: &TagFile, game: GameId, provider: &BackendTags, zs: usize) -> PvsValidity {
        let index = pvs_index(tag.root(), zs).filter(|&i| i >= 0).expect("a pvs index") as usize;
        let stored = zone_set_pvs_read(tag.root(), game).get(index).cloned().expect("a stored PVS");
        let mut bsps = Vec::new();
        for i in stored.mask.iter() {
            let path = tag.root().field("structure bsps").and_then(|f| f.as_block()).and_then(|b| b.element(usize::from(i))).and_then(|e| e.read_tag_ref_path("structure bsp")).expect("a BSP");
            bsps.push((i, provider.read_tag("scenario_structure_bsp", &path).expect("the BSP")));
        }
        let roots: Vec<(BspIndex, TagStruct<'_>, &[blam_tags::math::RealPlane3d])> = bsps.iter().map(|(i, t)| (*i, t.root(), &[][..])).collect();
        let graph = portal_graph_build_with(game, &roots, None, None);
        let checksums: Vec<(BspIndex, Option<i32>)> = graph.bsps.iter().map(|b| (b.index, b.import_checksum)).collect();
        zone_set_pvs_validity(game, &stored, &checksums)
    }

    /// Riverworld's stale PVS: the generated ops, applied, leave zone set 0's
    /// PVS valid, as one batch; the stored one before is not (the control).
    /// With its `pvs index` cleared, the ops paste a new element and point the
    /// zone set at it. Halo 2 is refused by name.
    #[test]
    fn riverworld_generates_a_valid_pvs_in_one_batch() {
        let game = GameId::Halo3;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let tag = provider.read_tag("scenario", "levels\\multi\\riverworld\\riverworld").expect("riverworld");
        let before = validity(&tag, game, &provider, 0);
        println!("riverworld zone set 0 before: {before:?}");
        assert_ne!(before, PvsValidity::Valid, "the stored PVS is stale");
        let generated = generate_pvs_ops(&tag, game, &provider, &[0]).expect("generated");
        for note in &generated.notes {
            println!("{note}");
        }
        assert!(generated.ops.pending.is_empty(), "the pvs index stays");
        let after = apply(tag.clone(), game, generated.ops);
        assert_eq!(validity(&after, game, &provider, 0), PvsValidity::Valid);

        // A zone set with no PVS element gets a new one at the block's end.
        let len = tag.root().field("zone set pvs").and_then(|f| f.as_block()).map_or(0, |b| b.len());
        let cleared = apply(tag, game, DeferredOps { pending: field_edit_ops("zone sets[0]/pvs index", "-1").pending, ..DeferredOps::default() });
        assert_eq!(pvs_index(cleared.root(), 0), Some(-1));
        let generated = generate_pvs_ops(&cleared, game, &provider, &[0]).expect("generated");
        let after = apply(cleared, game, generated.ops);
        assert_eq!(pvs_index(after.root(), 0), Some(len as i16), "the zone set names the new element");
        assert_eq!(validity(&after, game, &provider, 0), PvsValidity::Valid);

        let refused = generate_pvs_ops(&after, GameId::Halo2, &provider, &[0]).err().expect("Halo 2 refused");
        assert!(refused.contains("structure import"), "{refused}");
    }
}
