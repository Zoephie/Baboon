//! Reach's and Halo 4's detail levels: up to four render models a set swaps
//! between with distance, cross-faded through a screen-door stipple in the
//! stencil, the nearest thinned by decimation.
//!
//! The game picks a level per cull block, a patch of the set's decorators
//! (`render_decorators`), and draws it through `c_decorator_lod_renderer`.
//! Reach and Halo 4 measure the distance and the cross-fade differently; both
//! come from their 360 tag builds, checked against MCC's `reach_tag_test` and
//! `halo4_tag_test`. See `docs/decorator-preview-plan.md`.

use crate::app::model_preview::common::math::length;
use super::Placement;
use crate::core::game::GameId;

/// How a game picks and fades its levels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LodRule {
    #[default]
    Reach,
    Halo4,
}

impl LodRule {
    /// The game's rule, or none where it draws a set's first level alone.
    /// Halo 2 Anniversary's multiplayer has Halo 4's tag layout and
    /// postprocess, but its `render_decorators` (`halo2a_tag_test`
    /// 0x1408F6A60, MCC Sapien 0x140BEC5C0) keeps no detail-level renderer
    /// and draws no placed decorator in a level (the level view draws none:
    /// `halo4_compose::draws_placed_decorators`). Its one draw is Sapien's
    /// decorator-brush overlay (explicit 240, one draw per placement near
    /// the brush), so a set opened on its own shows its first level.
    pub(crate) fn of(game: Option<GameId>) -> Option<Self> {
        match game {
            Some(GameId::HaloReach) => Some(Self::Reach),
            Some(GameId::Halo4) => Some(Self::Halo4),
            _ => None,
        }
    }
}

/// Whether `game`'s decorator sets have Reach's layout rather than Halo 3's:
/// four render model slots, `Base` to `Lod4`, in place of one `render model`;
/// `render shader` options that open with `billboard + wind + dynamic
/// lights`; and types placed by `place_randomized_decorator`, which reads
/// `align random`. Halo 2 Anniversary's multiplayer builds its sets from
/// Halo 4's `decorator_tag_definitions.cpp` (its postprocess,
/// `halo2a_tag_test` 0x140881230, is Halo 4's line for line).
pub(crate) fn has_four_levels(game: Option<GameId>) -> bool {
    matches!(
        game,
        Some(GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp)
    )
}

/// One of the four `Base` to `Lod4` slots, after the postprocess: the model it
/// draws (an index into the set's levels, the base 0) and its cross-fade to
/// the next.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Slot {
    pub model: Option<usize>,
    pub start: f32,
    pub end: f32,
    /// `scale0` to `scale3` and `offset0` to `offset3`: `distance · scale +
    /// offset` is 1 at `start` and 0 at `end`.
    pub scale: f32,
    pub offset: f32,
}

/// `decimation start` and `end`, and Halo 4's own hidden decimation fields.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Decimation {
    /// `Use decimation method for random structured decorators`.
    pub on: bool,
    /// From `decimation start` and `end`: 1 at the start, 0 at the end.
    pub scale: f32,
    pub offset: f32,
    /// Halo 4's `decimation speed`, `decimation start distance` and
    /// `decimate to`, which its postprocess leaves as the tag has them.
    pub speed: f32,
    pub start_distance: f32,
    pub decimate_to: f32,
}

/// A set's levels and how the game picks between them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DetailLevels {
    pub rule: LodRule,
    pub slots: [Slot; 4],
    /// `max valid lod`: the last slot the postprocess filled.
    pub last: usize,
    pub decimation: Decimation,
    /// `early cull`, which only Halo 4 reads.
    pub early_cull: f32,
    /// `cull block size`, clamped as the game's build clamps it.
    pub block_size: f32,
    /// The rasterizer globals' default performance throttles' first
    /// element's `decorator fade dist scale`: 0 draws no decorators at all.
    pub throttle: f32,
    /// Each level's render model, nearest first.
    pub models: Vec<String>,
}

/// `cull block size`'s range (`[0.5-100]world units`), which the game's
/// build clamps it to.
pub(crate) const BLOCK_SIZE: [f32; 2] = [0.5, 100.0];

/// `s_decorator_set::postprocess`'s levels: `models` says which of the four
/// slots name a render model that loads, `ranges` each slot's `start point`
/// and `end point`. The valid slots are moved down together, each taking its
/// range; then each end at or short of the one before becomes that end + 8,
/// each start short of the end before or past its own end becomes a quarter
/// of the way from the end before to its own, and each range becomes a scale
/// and offset. `None` where no slot is valid.
pub(crate) fn postprocess(models: [bool; 4], ranges: [[f32; 2]; 4]) -> Option<([Slot; 4], usize)> {
    // Which slot's model each slot now holds, by its own first index.
    let mut holds: [Option<usize>; 4] = std::array::from_fn(|slot| models[slot].then_some(slot));
    let mut slots = ranges.map(|[start, end]| Slot {
        start,
        end,
        ..Default::default()
    });
    let mut compacted = [None; 4];
    let mut last: Option<usize> = None;
    for slot in 0..4 {
        if !models[slot] {
            continue;
        }
        let at = last.map_or(0, |last| last + 1);
        last = Some(at);
        compacted[slot] = Some(at);
        if at != slot {
            holds[at] = holds[slot];
            slots[at] = slots[slot];
        }
    }
    let last = last?;
    for (slot, held) in slots.iter_mut().zip(holds) {
        slot.model = held.and_then(|first| compacted[first]);
    }
    let mut end_before = 0.0;
    for slot in &mut slots[..=last] {
        if slot.end <= end_before {
            slot.end = end_before + 8.0;
        }
        end_before = slot.end;
    }
    let mut end_before = 0.0;
    for slot in &mut slots[..=last] {
        if slot.start < end_before || slot.start > slot.end {
            slot.start = (end_before + 3.0 * slot.end) * 0.25;
        }
        end_before = slot.end;
    }
    for slot in &mut slots[..=last] {
        slot.scale = -1.0 / (slot.end - slot.start).max(0.0001);
        slot.offset = 1.0 - slot.start * slot.scale;
    }
    slots[last].end = slots[last].end.max(0.0);
    Some((slots, last))
}

/// `decimation start` and `end` as the postprocess leaves them: a scale and
/// offset that is 1 at the start and 0 at the end.
pub(crate) fn decimation_terms(start: f32, end: f32) -> (f32, f32) {
    let scale = -1.0 / (end - start).max(0.0001);
    (scale, -end * scale)
}

/// A cull block: the placements the game culls and picks a level for
/// together, and the sphere it measures them by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Block {
    pub center: [f32; 3],
    pub radius: f32,
}

/// Each placement's block, and the blocks: a grid of `size` on the ground,
/// each cell's sphere around its placements. The game's own blocks come
/// from a level's build; the preview grids its patch the same size.
pub(crate) fn blocks(placements: &[Placement], size: f32) -> (Vec<usize>, Vec<Block>) {
    let size = size.clamp(BLOCK_SIZE[0], BLOCK_SIZE[1]);
    let mut cells: std::collections::BTreeMap<(i64, i64), usize> = Default::default();
    let mut bounds: Vec<([f32; 3], [f32; 3])> = Vec::new();
    let of: Vec<usize> = placements
        .iter()
        .map(|placement| {
            let [x, y, _] = placement.position;
            let cell = ((x / size).floor() as i64, (y / size).floor() as i64);
            let index = *cells.entry(cell).or_insert_with(|| {
                bounds.push(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
                bounds.len() - 1
            });
            let (low, high) = &mut bounds[index];
            for axis in 0..3 {
                low[axis] = low[axis].min(placement.position[axis]);
                high[axis] = high[axis].max(placement.position[axis]);
            }
            index
        })
        .collect();
    let blocks = bounds
        .into_iter()
        .map(|(low, high)| {
            let center = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
            let radius = length(std::array::from_fn(|axis| (high[axis] - low[axis]) * 0.5));
            Block { center, radius }
        })
        .collect();
    (of, blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo 2 Anniversary's sets name four levels as Halo 4's do, but its
    /// tools draw only the first, so no rule picks between them.
    #[test]
    fn halo_2_anniversary_sets_name_four_levels_and_draw_the_first() {
        assert!(has_four_levels(Some(GameId::Halo2Amp)));
        assert!(has_four_levels(Some(GameId::HaloReach)) && has_four_levels(Some(GameId::Halo4)));
        assert!(!has_four_levels(Some(GameId::Halo3)) && !has_four_levels(None));
        assert_eq!(LodRule::of(Some(GameId::Halo2Amp)), None);
    }

    /// The postprocess's repairs: an end at or short of the last becomes it
    /// + 8, a start out of range a quarter of the way from the last end.
    #[test]
    fn the_postprocess_repairs_each_range() {
        let (slots, last) = postprocess(
            [true, true, true, false],
            [[3.0, 5.0], [0.0, 0.0], [50.0, 40.0], [0.0; 2]],
        )
        .unwrap();
        assert_eq!(last, 2);
        assert_eq!(
            (slots[1].start, slots[1].end),
            ((5.0 + 3.0 * 13.0) * 0.25, 13.0)
        );
        assert_eq!(
            (slots[2].start, slots[2].end),
            ((13.0 + 3.0 * 40.0) * 0.25, 40.0)
        );
        let at = |slot: &Slot, distance: f32| distance * slot.scale + slot.offset;
        assert!((at(&slots[0], 3.0) - 1.0).abs() < 1e-5 && at(&slots[0], 5.0).abs() < 1e-5);
        assert_eq!(slots[3].model, None);
    }

    /// A slot with no model is skipped: the next valid one moves down with
    /// its range, and a slot left past them keeps the model it named.
    #[test]
    fn the_postprocess_moves_valid_slots_down() {
        let (slots, last) = postprocess(
            [false, true, false, true],
            [[0.0; 2], [2.0, 4.0], [0.0; 2], [6.0, 9.0]],
        )
        .unwrap();
        assert_eq!(last, 1);
        assert_eq!(
            (slots[0].model, slots[0].start, slots[0].end),
            (Some(0), 2.0, 4.0)
        );
        assert_eq!(
            (slots[1].model, slots[1].start, slots[1].end),
            (Some(1), 6.0, 9.0)
        );
        assert_eq!(
            slots[3].model,
            Some(1),
            "Lod4's model is the second valid one"
        );
        assert!(postprocess([false; 4], [[0.0; 2]; 4]).is_none());
    }

    /// Blocks grid the ground by the block size, each with a sphere around
    /// its placements.
    #[test]
    fn blocks_grid_the_ground() {
        let at = |x: f32, y: f32| Placement {
            type_index: 0,
            position: [x, y, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
            motion: 0.0,
            tint: [1.0; 3],
            ground_tint: 0.0,
        };
        let (of, blocks) = blocks(&[at(1.0, 1.0), at(3.0, 1.0), at(12.0, 1.0)], 10.0);
        assert_eq!(of, [0, 0, 1]);
        assert_eq!(
            blocks[0],
            Block {
                center: [2.0, 1.0, 0.0],
                radius: 1.0
            }
        );
        assert_eq!(blocks[1].radius, 0.0);
    }
}
