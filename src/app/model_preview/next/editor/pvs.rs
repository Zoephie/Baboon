//! Scenario > Generate PVS data (Sapien's "recomputing zone set (%d) pvs"):
//! each chosen zone set's PVS built from its BSPs' portals and written into a
//! copy of the document by the engine
//! ([`blam_sim::scenario::scenario_pvs_generate::zone_sets_pvs_generate`]),
//! and handed back as the ops that make the document equal that copy: each
//! written `zone set pvs` element replaced (or pasted at the block's end when
//! new) and a changed `pvs index` set. One batch, so one undo step. Halo CE
//! and Halo 2 keep their PVS in each BSP (structure import): nothing is
//! generated for them.

use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_pvs_generate::{zone_set_pvs_index as pvs_index, zone_sets_pvs_generate};
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::{TagFile, TagReadList};
use blam_tags::game::GameId;
use eframe::egui;

use super::sync::ShownLevel;
use crate::app::editor::field_edit_ops;
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockEdit, BlockOp};

/// How many zone sets there are to generate for.
pub(in crate::app) fn zone_set_count(shown: &ShownLevel) -> usize {
    shown.level.scenario.zone_sets.len()
}

/// Why the menu item is off for `game`, if it is.
pub fn why_not_offered(game: Option<GameId>) -> Option<&'static str> {
    match game {
        Some(GameId::HaloCe | GameId::Halo2) => Some("Halo CE and Halo 2 keep the PVS in each BSP (structure import)"),
        None => Some("the tab's game is not known"),
        Some(
            GameId::Halo2Amp | GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4 | GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest,
        ) => None,
    }
}

/// What one generation made: the ops and, per zone set, what the log says.
pub struct GeneratedPvs {
    pub ops: DeferredOps,
    pub notes: Vec<String>,
    reads: TagReadList,
}

impl GeneratedPvs {
    /// The worker checked every source before returning. At receipt, also
    /// check the versions the level has observed since that answer.
    pub(in crate::app) fn matches_observed(&self, current: &TagReadList) -> bool {
        self.reads.iter().all(|(key, version)| current.get(key).is_none_or(|current| current.same(version)))
    }
}

/// Generate the PVS of each of `zone_sets` on a thread, from the scenario as
/// `tags` has it, open documents first. Portal floods over a large zone set
/// take seconds.
pub(in crate::app) fn generate_pvs(ctx: &egui::Context, shown: &ShownLevel, tags: &TagKit, zone_sets: Vec<usize>) -> LoadJob<GeneratedPvs> {
    let scenario = &shown.level.scenario;
    let layer = scenario.layer(PlacementSource::Scenario);
    let (game, key, version) = (scenario.game, layer.key.clone(), layer.version.clone());
    let tags = tags.clone();
    LoadJob::start(ctx, JobKind::Small, true, move |job| {
        job.cancel.check()?;
        let tags = tags.tags();
        job.cancel.watch(tags.view());
        let document = tags.raw(&key)?;
        if !document.version.same(&version) {
            return Err(LoadError::Failed("the scenario changed before PVS generation; ask again".to_owned()));
        }
        let mut generated = generate_pvs_ops(&document, game, &tags, &zone_sets).map_err(LoadError::Failed)?;
        generated.reads = tags.finish();
        if !generated.reads.stale(tags.view().store()).is_empty() {
            return Err(LoadError::Failed("the scenario or a BSP changed during PVS generation; ask again".to_owned()));
        }
        job.cancel.check()?;
        Ok(generated)
    })
}

/// The PVS of each of `zone_sets` generated from `document` and its BSPs, as
/// ops on the document. Refused (nothing generated) for a game without a
/// zone-set PVS, a zone set past the block, or one whose BSPs would not read.
fn generate_pvs_ops(document: &TagFile, game: GameId, tags: &Tags, zone_sets: &[usize]) -> Result<GeneratedPvs, String> {
    if let Some(why) = why_not_offered(Some(game)) {
        return Err(why.to_owned());
    }
    let generated = zone_sets_pvs_generate(document, game, tags, zone_sets)?;
    let (written, original_len) = (&generated.written, generated.original_len);
    let mut ops = DeferredOps::default();
    let copied = generated.copy.root();
    let block = copied.field("zone set pvs").and_then(|f| f.as_block()).ok_or("the scenario has no zone set pvs block")?;
    let element = |index| block.element_snapshot(index).ok_or_else(|| format!("zone set pvs[{index}] did not copy"));
    let new = written.iter().copied().filter(|&i| i >= original_len).map(&element).collect::<Result<Vec<_>, _>>()?;
    for &index in written.iter().filter(|&&i| i < original_len) {
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockEdit::ReplaceElement { at: index, elements: Arc::from([element(index)?]) } });
    }
    if !new.is_empty() {
        ops.block_ops.push(BlockOp { path: "zone set pvs".to_owned(), kind: BlockEdit::Paste { at: original_len, elements: Arc::from(new) } });
    }
    for &zone_set in zone_sets {
        let (before, after) = (pvs_index(document.root(), zone_set), pvs_index(copied, zone_set));
        if before != after
            && let Some(after) = after
        {
            ops.pending.extend(field_edit_ops(&format!("zone sets[{zone_set}]/pvs index"), &after.to_string()).pending);
        }
    }
    Ok(GeneratedPvs { ops, notes: generated.notes, reads: TagReadList::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::game::game_rules::GameRules;
    use blam_sim::scenario::scenario_constants::BspIndex;
    use blam_sim::scenario::scenario_pvs::{PvsValidity, ZoneSetPvs, zone_set_pvs_validity};
    use blam_sim::structures::structures::StructureBspModel;
    use blam_sim::tag_files::test_kits;
    use blam_sim::visibility::structure_visibility::{StructureVisibility, portal_graph};

    #[test]
    fn a_generated_result_rejects_newly_observed_bsp_content() {
        let kit = test_kits::documents(GameId::Halo3, Vec::new());
        let key = kit.tags().key((b"sbsp", "levels\\test\\bsp")).expect("BSP key");
        let mut reads = TagReadList::default();
        reads.set(&key, blam_tags::TagVersion::Document { id: 5, revision: 1 });
        let result = GeneratedPvs { ops: DeferredOps::default(), notes: Vec::new(), reads: reads.clone() };
        assert!(result.matches_observed(&reads));
        reads.set(&key, blam_tags::TagVersion::Document { id: 5, revision: 2 });
        assert!(!result.matches_observed(&reads));
    }

    fn apply(tag: TagFile, game: GameId, mut ops: DeferredOps) -> TagFile {
        let mut doc = crate::core::document::TagDocument::clean(tag);
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(game), false));
        let applied = crate::core::document::apply::apply_deferred_ops(&mut doc, ops, "test", Some(game));
        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
        assert!(applied.failure.is_none(), "{:?}", applied.failure);
        doc.tag().clone()
    }

    /// The validity of zone set `zs`'s stored PVS in `tag`, against its BSPs.
    fn validity(tag: &TagFile, game: GameId, tags: &Tags, zs: usize) -> PvsValidity {
        let index = pvs_index(tag.root(), zs).filter(|&i| i >= 0).expect("a pvs index") as usize;
        let stored = ZoneSetPvs::read(&tag.root(), game).get(index).cloned().expect("a stored PVS");
        let bsps: Vec<(BspIndex, Arc<StructureBspModel>)> = stored
            .mask
            .iter()
            .map(|i| {
                let path = tag.root().field("structure bsps").and_then(|f| f.as_block()).and_then(|b| b.element(usize::from(i))).and_then(|e| e.read_tag_ref_path("structure bsp")).expect("a BSP");
                (i, tags.runtime::<StructureBspModel>(("scenario_structure_bsp", path.as_str()), &()).expect("the BSP"))
            })
            .collect();
        let parts: Vec<(BspIndex, &StructureVisibility)> = bsps.iter().map(|(i, bsp)| (*i, &*bsp.parts.visibility)).collect();
        let graph = portal_graph(GameRules::of(Some(game)).visibility, &parts, None, None);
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
        let Some(kit) = test_kits::kit(game) else { return };
        let file = test_kits::kit_tags(game).join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let tags = kit.tags();
        let tag = TagFile::clone(&tags.raw(("scenario", "levels\\multi\\riverworld\\riverworld")).expect("riverworld").tag);
        let before = validity(&tag, game, &tags, 0);
        println!("riverworld zone set 0 before: {before:?}");
        assert_ne!(before, PvsValidity::Valid, "the stored PVS is stale");
        let generated = generate_pvs_ops(&tag, game, &tags, &[0]).expect("generated");
        for note in &generated.notes {
            println!("{note}");
        }
        assert!(generated.ops.pending.is_empty(), "the pvs index stays");
        let after = apply(tag.clone(), game, generated.ops);
        assert_eq!(validity(&after, game, &tags, 0), PvsValidity::Valid);

        // A zone set with no PVS element gets a new one at the block's end.
        let len = tag.root().field("zone set pvs").and_then(|f| f.as_block()).map_or(0, |b| b.len());
        let cleared = apply(tag, game, DeferredOps { pending: field_edit_ops("zone sets[0]/pvs index", "-1").pending, ..DeferredOps::default() });
        assert_eq!(pvs_index(cleared.root(), 0), Some(-1));
        let generated = generate_pvs_ops(&cleared, game, &tags, &[0]).expect("generated");
        let after = apply(cleared, game, generated.ops);
        assert_eq!(pvs_index(after.root(), 0), Some(len as i16), "the zone set names the new element");
        assert_eq!(validity(&after, game, &tags, 0), PvsValidity::Valid);

        let refused = generate_pvs_ops(&after, GameId::Halo2, &tags, &[0]).err().expect("Halo 2 refused");
        assert!(refused.contains("structure import"), "{refused}");
    }
}
