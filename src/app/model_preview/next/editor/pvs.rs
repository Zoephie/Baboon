//! Scenario > Generate PVS data (P3-G's engine port, Sapien's "recomputing
//! zone set (%d) pvs"): each chosen zone set's PVS built from its BSPs'
//! portals by `scenario_pvs_generate`, written into a copy of the document
//! by `zone_set_pvs_write`, and handed back as the ops that make the
//! document equal that copy: each written `zone set pvs` element replaced
//! (or pasted at the block's end when new) and a changed `pvs index` set.
//! One batch, so one undo step. Halo CE and Halo 2 keep their PVS in each
//! BSP (structure import): nothing is generated for them.

use blam_sim::physics::collisions::{BspCollision, LevelCollision};
use blam_sim::scenario::scenario_constants::{BspIndex, BspMask};
use blam_sim::scenario::scenario_pvs::CutsceneFlagInput;
use blam_sim::scenario::scenario_pvs_generate::{PvsBuildContext, PvsGenerateInputs, portal_plane_indices, zone_set_pvs_generate, zone_set_pvs_write};
use blam_sim::tag_files::TagProvider;
use blam_sim::visibility::visibility_collection::portal_graph_build_with;
use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};

use crate::app::editor::field_edit_ops;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockOpKind};

/// Why the menu item is off for `game`, if it is.
pub fn why_not_offered(game: Option<GameId>) -> Option<&'static str> {
    match game {
        Some(GameId::HaloCe | GameId::Halo2) => Some("Halo CE and Halo 2 keep the PVS in each BSP (structure import)"),
        None => Some("the tab's game is not known"),
        _ => None,
    }
}

/// The zone sets of `document`.
pub fn zone_set_count(document: &TagFile) -> usize {
    document.root().field("zone sets").and_then(|f| f.as_block()).map_or(0, |b| b.len())
}

/// Zone set `zone_set`'s `pvs index` (negative: none).
fn pvs_index(root: TagStruct<'_>, zone_set: usize) -> Option<i16> {
    root.field("zone sets")?.as_block()?.element(zone_set).map(|e| e.read_block_index("pvs index"))
}

/// The BSPs zone set `zone_set` loads.
fn zone_set_mask(root: TagStruct<'_>, zone_set: usize) -> Option<BspMask> {
    let e = root.field("zone sets")?.as_block()?.element(zone_set)?;
    Some(BspMask(e.read_int_any("bsp zone flags")? as u32))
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
pub fn generate_pvs_ops(document: &TagFile, game: GameId, provider: &mut dyn TagProvider, zone_sets: &[usize]) -> Result<GeneratedPvs, String> {
    if let Some(why) = why_not_offered(Some(game)) {
        return Err(why.to_owned());
    }
    let root = document.root();
    let count = zone_set_count(document);
    let bsp_paths: Vec<Option<(String, String)>> = root
        .field("structure bsps")
        .and_then(|f| f.as_block())
        .map(|b| {
            b.iter()
                .map(|e| e.read_tag_ref_path("structure bsp").filter(|p| !p.is_empty()).map(|p| ("scenario_structure_bsp".to_owned(), p)))
                .collect()
        })
        .unwrap_or_default();
    let sky_count = root.field("skies").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let default_skies: Vec<(BspIndex, Option<i16>)> = root
        .field("structure bsps")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().enumerate().map(|(i, e)| (i as BspIndex, e.field("default sky").map(|_| e.read_block_index("default sky")).filter(|&s| s >= 0))).collect())
        .unwrap_or_default();
    let cutscene_flags: Vec<CutsceneFlagInput> = root
        .field("cutscene flags")
        .and_then(|f| f.as_block())
        .map(|b| {
            b.iter()
                .map(|e| CutsceneFlagInput { name: e.read_string_id("name").or_else(|| e.read_string("name")).unwrap_or_default(), position: e.read_point3d("position") })
                .collect()
        })
        .unwrap_or_default();
    let original_len = root.field("zone set pvs").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let mut copy = document.clone();
    let mut written: Vec<usize> = Vec::new();
    let mut notes = Vec::new();
    for &zone_set in zone_sets {
        if zone_set >= count {
            return Err(format!("zone set {zone_set} is past the scenario's {count}"));
        }
        let mask = zone_set_mask(document.root(), zone_set).ok_or_else(|| format!("zone set {zone_set} names no BSPs"))?;
        let mut bsps: Vec<(BspIndex, TagFile)> = Vec::new();
        let mut collision = LevelCollision::default();
        for (i, path) in bsp_paths.iter().enumerate() {
            let i = i as BspIndex;
            if !mask.contains(i) {
                continue;
            }
            let Some((group, path)) = path else { continue };
            let tag = provider.read_tag(group, path).map_err(|e| format!("zone set {zone_set}: BSP {i} {path}: {e}"))?;
            let bsp = BspCollision::from_structure_bsp(i, tag.root(), game).map_err(|e| format!("zone set {zone_set}: BSP {i} {path}: {e:?}"))?;
            collision.insert(bsp);
            bsps.push((i, tag));
        }
        if bsps.is_empty() {
            return Err(format!("zone set {zone_set} loads no BSP"));
        }
        let planes = |i: BspIndex| collision.bsp(i).map_or(&[][..], |b| b.structure.planes.as_slice());
        let graph_inputs: Vec<(BspIndex, TagStruct<'_>, &[blam_tags::math::RealPlane3d])> = bsps.iter().map(|(i, t)| (*i, t.root(), planes(*i))).collect();
        let graph = portal_graph_build_with(game, &graph_inputs, None, None);
        let inputs = PvsGenerateInputs {
            game: Some(game),
            plane_indices: bsps.iter().map(|(i, t)| (*i, portal_plane_indices(game, t.root()))).collect(),
            sky_count,
            default_skies: default_skies.clone(),
            cutscene_flags: cutscene_flags.clone(),
            context: PvsBuildContext::Game,
        };
        let generated = zone_set_pvs_generate(&graph, &inputs, Some(&collision)).ok_or_else(|| format!("{game:?} has no zone-set PVS"))?;
        let clusters: usize = generated.pvs.bsps.iter().map(|b| b.cluster_pvs.len()).sum();
        let index = zone_set_pvs_write(&mut copy.root_mut(), zone_set, &generated.pvs).map_err(|e| format!("zone set {zone_set}: {e:?}"))?;
        notes.push(format!("recomputing zone set ({zone_set}) pvs: {clusters} clusters over {} BSPs, written to zone set pvs[{index}]", bsps.len()));
        if !written.contains(&index) {
            written.push(index);
        }
    }
    written.sort_unstable();
    let mut ops = DeferredOps::default();
    let copied = copy.root();
    let block = copied.field("zone set pvs").and_then(|f| f.as_block()).ok_or("the scenario has no zone set pvs block")?;
    let new: Vec<_> = written.iter().filter(|&&i| i >= original_len).filter_map(|&i| block.element_snapshot(i)).collect();
    for &index in written.iter().filter(|&&i| i < original_len) {
        let element = block.element_snapshot(index).ok_or_else(|| format!("zone set pvs[{index}] did not copy"))?;
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockOpKind::ReplaceElement { at: index, elements: std::sync::Arc::from(vec![element]) } });
    }
    if !new.is_empty() {
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockOpKind::Paste { at: original_len, elements: std::sync::Arc::from(new) } });
    }
    for &zone_set in zone_sets {
        let (before, after) = (pvs_index(document.root(), zone_set), pvs_index(copied, zone_set));
        if before != after
            && let Some(after) = after
        {
            ops.pending.extend(field_edit_ops(&format!("zone sets[{zone_set}]/pvs index"), &after.to_string()).pending);
        }
    }
    Ok(GeneratedPvs { ops, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn validity(tag: &TagFile, game: GameId, provider: &mut dyn TagProvider, zs: usize) -> PvsValidity {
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
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let tag = provider.read_tag("scenario", "levels\\multi\\riverworld\\riverworld").expect("riverworld");
        let before = validity(&tag, game, &mut provider, 0);
        println!("riverworld zone set 0 before: {before:?}");
        assert_ne!(before, PvsValidity::Valid, "the stored PVS is stale");
        let generated = generate_pvs_ops(&tag, game, &mut provider, &[0]).expect("generated");
        for note in &generated.notes {
            println!("{note}");
        }
        assert!(generated.ops.pending.is_empty(), "the pvs index stays");
        let after = apply(tag.clone(), game, generated.ops);
        assert_eq!(validity(&after, game, &mut provider, 0), PvsValidity::Valid);

        // A zone set with no PVS element gets a new one at the block's end.
        let len = tag.root().field("zone set pvs").and_then(|f| f.as_block()).map_or(0, |b| b.len());
        let cleared = apply(tag, game, DeferredOps { pending: field_edit_ops("zone sets[0]/pvs index", "-1").pending, ..DeferredOps::default() });
        assert_eq!(pvs_index(cleared.root(), 0), Some(-1));
        let generated = generate_pvs_ops(&cleared, game, &mut provider, &[0]).expect("generated");
        let after = apply(cleared, game, generated.ops);
        assert_eq!(pvs_index(after.root(), 0), Some(len as i16), "the zone set names the new element");
        assert_eq!(validity(&after, game, &mut provider, 0), PvsValidity::Valid);

        let refused = generate_pvs_ops(&after, GameId::Halo2, &mut provider, &[0]).err().expect("Halo 2 refused");
        assert!(refused.contains("structure import"), "{refused}");
    }
}
