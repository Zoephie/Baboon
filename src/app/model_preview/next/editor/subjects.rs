//! What the editor selects: a [`SubjectRef`] names one placed object, one
//! element of another scenario block (a marker, volume, AI point, comment;
//! nested ones too, such as a squad's spawn point) or one structure
//! cluster, by where it is stored rather than by what the scene built from
//! it (PLAN §3.1). Owned by P1-C.
//!
//! Element blocks are the engine's subject table's
//! (`blam_sim::scenario::scenario_subjects`, P1-E): its [`SubjectBlockId`]
//! and [`ElementIndex`] (one index per block hop, outermost first). A
//! placement is the table's `SubjectBlockId::Object(kind)` with a one-hop
//! index; [`SubjectRef::element`] folds that case into
//! [`SubjectRef::Placement`], so the two spellings compare equal.
//!
//! A reference is its block and its index in that block, so an edit that
//! deletes or inserts before it moves it: [`SubjectRef::after_delete`],
//! [`SubjectRef::after_insert`] and, for a delete named by block path (a
//! parent such as a squad, which is no subject itself),
//! [`SubjectRef::after_block_delete`] are the remap the block op applies,
//! which the edit session runs over the selection and the history.

use std::fmt::Write as _;

#[allow(unused_imports)]
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario::{Placement, PlacementSource};
use blam_sim::scenario::scenario_constants::BspIndex;
#[allow(unused_imports)]
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId};
#[cfg(test)]
use blam_sim::scenario::scenario_subjects::{row, subject_rows};
#[cfg(test)]
use blam_tags::game::GameId;

/// Where an element is stored: the scenario tag's own block, or a resource
/// tag or child scenario merged into the level (an index into the level's
/// `MergeLog::sources`). [`PlacementSource`] with the traits a key needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SubjectSource {
    #[default]
    Scenario,
    Merged(u16),
}

impl From<PlacementSource> for SubjectSource {
    fn from(source: PlacementSource) -> Self {
        match source {
            PlacementSource::Scenario => Self::Scenario,
            PlacementSource::Merged(index) => Self::Merged(index),
        }
    }
}

impl From<SubjectSource> for PlacementSource {
    fn from(source: SubjectSource) -> Self {
        match source {
            SubjectSource::Scenario => Self::Scenario,
            SubjectSource::Merged(index) => Self::Merged(index),
        }
    }
}

impl SubjectSource {
    /// The scenario's own block: the tab's document holds it.
    pub fn is_scenario(self) -> bool {
        self == Self::Scenario
    }
}

/// One selectable thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubjectRef {
    /// A placed object: its block (by object type) and index in it.
    Placement { source: SubjectSource, kind: ObjectType, block_index: u32 },
    /// An element of another subject block: the table's row and the
    /// element's index per hop. Never `SubjectBlockId::Object` with one hop
    /// when built through [`SubjectRef::element`].
    Element { source: SubjectSource, block: SubjectBlockId, index: ElementIndex },
    /// A structure cluster (C14).
    Cluster { bsp: BspIndex, cluster: u16 },
}

/// Every object type, in [`ObjectType`]'s declaration order.
#[cfg(test)]
pub const OBJECT_TYPES: [ObjectType; 17] = [
    ObjectType::Biped,
    ObjectType::Vehicle,
    ObjectType::Weapon,
    ObjectType::Equipment,
    ObjectType::Scenery,
    ObjectType::Machine,
    ObjectType::Control,
    ObjectType::Terminal,
    ObjectType::SoundScenery,
    ObjectType::Crate,
    ObjectType::Creature,
    ObjectType::Giant,
    ObjectType::EffectScenery,
    ObjectType::LightFixture,
    ObjectType::ArgDevice,
    ObjectType::Dispenser,
    ObjectType::Spawner,
];

/// The type's key in labels and environment specs.
pub fn object_type_key(kind: ObjectType) -> &'static str {
    match kind {
        ObjectType::Biped => "biped",
        ObjectType::Vehicle => "vehicle",
        ObjectType::Weapon => "weapon",
        ObjectType::Equipment => "equipment",
        ObjectType::Scenery => "scenery",
        ObjectType::Machine => "machine",
        ObjectType::Control => "control",
        ObjectType::Terminal => "terminal",
        ObjectType::SoundScenery => "sound_scenery",
        ObjectType::Crate => "crate",
        ObjectType::Creature => "creature",
        ObjectType::Giant => "giant",
        ObjectType::EffectScenery => "effect_scenery",
        ObjectType::LightFixture => "light_fixture",
        ObjectType::ArgDevice => "arg_device",
        ObjectType::Dispenser => "dispenser",
        ObjectType::Spawner => "spawner",
    }
}

/// The type a key names, case ignored.
#[cfg(test)]
pub fn object_type_from_key(key: &str) -> Option<ObjectType> {
    OBJECT_TYPES.into_iter().find(|&kind| object_type_key(kind).eq_ignore_ascii_case(key.trim()))
}

/// A block id's key in labels: the variant's name (`TriggerVolume`); an
/// object row's is its type's key.
pub fn block_key(block: SubjectBlockId) -> String {
    match block {
        SubjectBlockId::Object(kind) => object_type_key(kind).to_owned(),
        other => format!("{other:?}"),
    }
}

/// The block id a key names (see [`block_key`]), case ignored.
#[cfg(test)]
pub fn block_from_key(key: &str) -> Option<SubjectBlockId> {
    if let Some(kind) = object_type_from_key(key) {
        return Some(SubjectBlockId::Object(kind));
    }
    subject_rows().iter().map(|r| r.id).find(|&id| block_key(id).eq_ignore_ascii_case(key.trim()))
}

impl SubjectRef {
    /// The placement's reference: its type's block, its own index as
    /// stored, where it was read from.
    pub fn of_placement(p: &Placement) -> SubjectRef {
        SubjectRef::Placement { source: p.source.into(), kind: p.kind, block_index: p.block_index }
    }

    /// An element of the table's `block` at `index`; a one-hop object row
    /// is the [`SubjectRef::Placement`] it names.
    pub fn element(source: SubjectSource, block: SubjectBlockId, index: ElementIndex) -> SubjectRef {
        match (block, index.as_slice()) {
            (SubjectBlockId::Object(kind), &[block_index]) => SubjectRef::Placement { source, kind, block_index },
            _ => SubjectRef::Element { source, block, index },
        }
    }

    /// Its table row id; `None` for a cluster.
    pub fn block_id(&self) -> Option<SubjectBlockId> {
        match *self {
            SubjectRef::Placement { kind, .. } => Some(SubjectBlockId::Object(kind)),
            SubjectRef::Element { block, .. } => Some(block),
            SubjectRef::Cluster { .. } => None,
        }
    }

    /// Its index per hop; `None` for a cluster.
    pub fn element_index(&self) -> Option<ElementIndex> {
        match *self {
            SubjectRef::Placement { block_index, .. } => Some(ElementIndex::new(&[block_index])),
            SubjectRef::Element { index, .. } => Some(index),
            SubjectRef::Cluster { .. } => None,
        }
    }

    /// Its index in its own block; `None` for a cluster.
    pub fn index(&self) -> Option<u32> {
        self.element_index().map(|i| i.own())
    }

    /// Where it is stored; `None` for a cluster.
    pub fn source(&self) -> Option<SubjectSource> {
        match *self {
            SubjectRef::Placement { source, .. } | SubjectRef::Element { source, .. } => Some(source),
            SubjectRef::Cluster { .. } => None,
        }
    }

    /// Whether both are elements of one block instance: one row, one
    /// source, the same parents (`squads[3]/spawn points` is not
    /// `squads[4]/spawn points`).
    pub fn same_block(&self, other: &SubjectRef) -> bool {
        match (self.block_id(), other.block_id(), self.element_index(), other.element_index()) {
            (Some(a), Some(b), Some(i), Some(j)) => a == b && self.source() == other.source() && i.parents() == j.parents(),
            _ => false,
        }
    }

    /// This reference with its own index replaced.
    fn with_own(self, own: u32) -> SubjectRef {
        self.with_hop(None, own)
    }

    /// This reference with the index at `hop` (its own when `None`)
    /// replaced.
    fn with_hop(self, hop: Option<usize>, value: u32) -> SubjectRef {
        let (Some(source), Some(block), Some(index)) = (self.source(), self.block_id(), self.element_index()) else { return self };
        let mut indices = index.as_slice().to_vec();
        let at = hop.unwrap_or(indices.len().saturating_sub(1));
        if let Some(slot) = indices.get_mut(at) {
            *slot = value;
        }
        SubjectRef::element(source, block, ElementIndex::new(&indices))
    }

    /// Where this reference points once `deleted` is removed from its block:
    /// `None` when it is the one removed, one lower when it lay above it in
    /// the same block, else unchanged.
    pub fn after_delete(self, deleted: &SubjectRef) -> Option<SubjectRef> {
        if !self.same_block(deleted) {
            return Some(self);
        }
        match (self.index(), deleted.index()) {
            (Some(mine), Some(gone)) if mine == gone => None,
            (Some(mine), Some(gone)) if mine > gone => Some(self.with_own(mine - 1)),
            _ => Some(self),
        }
    }

    /// Where this reference points once an element is inserted at
    /// `inserted`'s index of its block: one higher at or above it.
    #[cfg(test)]
    pub fn after_insert(self, inserted: &SubjectRef) -> SubjectRef {
        if !self.same_block(inserted) {
            return self;
        }
        match (self.index(), inserted.index()) {
            (Some(mine), Some(at)) if mine >= at => self.with_own(mine + 1),
            _ => self,
        }
    }

    /// The block hops from the scenario root to its element (the table
    /// row's `block`) in `game`.
    #[cfg(test)]
    fn hops(&self, game: GameId) -> Option<&'static [&'static str]> {
        row(game, self.block_id()?).map(|r| r.block)
    }

    /// Where this reference points once the element at `indices` (one per
    /// hop of `hops`, outermost first: the block op's path, which need not
    /// be a subject block, such as `["squads"]`) is deleted from `source`'s
    /// tag in `game`: `None` when it is that element or lies inside it, the
    /// index at that hop one lower when it lies inside a later sibling,
    /// else unchanged.
    #[cfg(test)]
    pub fn after_block_delete(self, game: GameId, source: SubjectSource, hops: &[&str], indices: &[u32]) -> Option<SubjectRef> {
        let Some(at) = self.shared_hop(game, source, hops, indices) else { return Some(self) };
        let mine = self.element_index()?.as_slice()[at];
        let gone = indices[at];
        match mine.cmp(&gone) {
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(self.with_hop(Some(at), mine - 1)),
            std::cmp::Ordering::Less => Some(self),
        }
    }

    /// The mirror of [`Self::after_block_delete`] for an element inserted
    /// at `indices`: the index at that hop one higher at or after it.
    #[cfg(test)]
    pub fn after_block_insert(self, game: GameId, source: SubjectSource, hops: &[&str], indices: &[u32]) -> SubjectRef {
        let Some(at) = self.shared_hop(game, source, hops, indices) else { return self };
        let Some(index) = self.element_index() else { return self };
        let mine = index.as_slice()[at];
        if mine >= indices[at] { self.with_hop(Some(at), mine + 1) } else { self }
    }

    /// The hop the op's block is, when this reference lies in that block
    /// of the same tag under the same parents.
    #[cfg(test)]
    fn shared_hop(&self, game: GameId, source: SubjectSource, hops: &[&str], indices: &[u32]) -> Option<usize> {
        if self.source()? != source || hops.is_empty() || hops.len() != indices.len() {
            return None;
        }
        let mine = self.hops(game)?;
        let index = self.element_index()?;
        let at = hops.len() - 1;
        let inside = mine.len() >= hops.len()
            && index.as_slice().len() == mine.len()
            && mine.iter().zip(hops).all(|(a, b)| a.eq_ignore_ascii_case(b))
            && index.as_slice()[..at] == indices[..at];
        inside.then_some(at)
    }

    /// Whether the tab's own document stores it (a merged element lives in
    /// another tag).
    pub fn is_editable_here(&self) -> bool {
        self.source().is_none_or(SubjectSource::is_scenario)
    }

    /// `scenery[12]`, `scenery@2[12]` (merged source 2),
    /// `SquadSpawnPoint[3/1]` (nested), `cluster 0:5`: what the log and
    /// readouts show, and what [`SubjectRef::parse`] reads.
    pub fn label(&self) -> String {
        let (Some(block), Some(source), Some(index)) = (self.block_id(), self.source(), self.element_index()) else {
            return match *self {
                SubjectRef::Cluster { bsp, cluster } => format!("cluster {bsp}:{cluster}"),
                _ => String::new(),
            };
        };
        let mut out = block_key(block);
        if let SubjectSource::Merged(m) = source {
            let _ = write!(out, "@{m}");
        }
        out.push('[');
        for (k, i) in index.as_slice().iter().enumerate() {
            if k > 0 {
                out.push('/');
            }
            let _ = write!(out, "{i}");
        }
        out.push(']');
        out
    }

    /// A reference from its [`label`](SubjectRef::label), or the shorter
    /// `scenery:12` / `scenery@2:12`.
    #[cfg(test)]
    pub fn parse(spec: &str) -> Result<SubjectRef, String> {
        let spec = spec.trim();
        if let Some(rest) = spec.strip_prefix("cluster") {
            let (bsp, cluster) = rest.trim().split_once(':').ok_or_else(|| format!("{spec:?}: cluster <bsp>:<cluster>"))?;
            let bsp = bsp.trim().parse().map_err(|_| format!("{spec:?}: bad bsp"))?;
            let cluster = cluster.trim().parse().map_err(|_| format!("{spec:?}: bad cluster"))?;
            return Ok(SubjectRef::Cluster { bsp, cluster });
        }
        let (head, index) = if let Some(open) = spec.find('[') {
            let close = spec.rfind(']').filter(|&c| c > open).ok_or_else(|| format!("{spec:?}: unclosed ["))?;
            (&spec[..open], &spec[open + 1..close])
        } else {
            spec.rsplit_once(':').ok_or_else(|| format!("{spec:?}: <block>[<index>] or <block>:<index>"))?
        };
        let indices: Vec<u32> = index.split('/').map(|i| i.trim().parse()).collect::<Result<_, _>>().map_err(|_| format!("{spec:?}: bad index"))?;
        if indices.is_empty() {
            return Err(format!("{spec:?}: no index"));
        }
        let (name, source) = match head.split_once('@') {
            Some((name, merged)) => (name, SubjectSource::Merged(merged.trim().parse().map_err(|_| format!("{spec:?}: bad source"))?)),
            None => (head, SubjectSource::Scenario),
        };
        let block = block_from_key(name).ok_or_else(|| format!("{spec:?}: no object type or subject block {name:?}"))?;
        Ok(SubjectRef::element(source, block, ElementIndex::new(&indices)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenery(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    fn spawn_point(squad: u32, point: u32) -> SubjectRef {
        SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::SquadSpawnPoint, ElementIndex::new(&[squad, point]))
    }

    /// A delete at 2 removes 2 and shifts 5 to 4; below it and other blocks
    /// stay. Control: the same index in another block (a biped, a merged
    /// scenery, an element, a spawn point of another squad) is untouched.
    #[test]
    fn a_delete_removes_its_own_and_shifts_only_those_above_in_its_block() {
        let gone = scenery(2);
        assert_eq!(scenery(2).after_delete(&gone), None);
        assert_eq!(scenery(5).after_delete(&gone), Some(scenery(4)));
        assert_eq!(scenery(1).after_delete(&gone), Some(scenery(1)));
        let biped = SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Biped, block_index: 5 };
        let merged = SubjectRef::Placement { source: SubjectSource::Merged(0), kind: ObjectType::Scenery, block_index: 5 };
        let element = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[5]));
        for other in [biped, merged, element] {
            assert_eq!(other.after_delete(&gone), Some(other), "{other:?}");
            assert_eq!(other.after_insert(&gone), other, "{other:?}");
        }
        assert_eq!(scenery(2).after_insert(&gone), scenery(3), "at the insert point it moves up");
        assert_eq!(scenery(1).after_insert(&gone), scenery(1));
        // Nested: only the same squad's points move.
        assert_eq!(spawn_point(3, 4).after_delete(&spawn_point(3, 1)), Some(spawn_point(3, 3)));
        assert_eq!(spawn_point(4, 4).after_delete(&spawn_point(3, 1)), Some(spawn_point(4, 4)), "another squad's points stay");
    }

    /// Deleting squad 3 by its block path drops its spawn points and moves
    /// squad 5's down to squad 4; control: a delete in another block path
    /// or another tag leaves them.
    #[test]
    fn a_parent_delete_by_path_removes_its_children_and_shifts_later_ones() {
        let game = GameId::Halo3Odst;
        let Some(hops) = row(game, SubjectBlockId::SquadSpawnPoint).map(|r| r.block) else {
            eprintln!("skip: the subject table has no ODST spawn point row");
            return;
        };
        let squads = &hops[..1];
        let source = SubjectSource::Scenario;
        assert_eq!(spawn_point(3, 1).after_block_delete(game, source, squads, &[3]), None);
        assert_eq!(spawn_point(5, 1).after_block_delete(game, source, squads, &[3]), Some(spawn_point(4, 1)));
        assert_eq!(spawn_point(2, 1).after_block_delete(game, source, squads, &[3]), Some(spawn_point(2, 1)));
        assert_eq!(spawn_point(5, 1).after_block_insert(game, source, squads, &[3]), spawn_point(6, 1));
        assert_eq!(spawn_point(5, 1).after_block_delete(game, source, &["zones"], &[3]), Some(spawn_point(5, 1)));
        assert_eq!(spawn_point(5, 1).after_block_delete(game, SubjectSource::Merged(0), squads, &[3]), Some(spawn_point(5, 1)));
    }

    #[test]
    fn labels_parse_back_and_unknown_names_are_refused() {
        let cases = [
            scenery(12),
            SubjectRef::Placement { source: SubjectSource::Merged(2), kind: ObjectType::SoundScenery, block_index: 0 },
            SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[3])),
            spawn_point(3, 1),
            SubjectRef::Cluster { bsp: 1, cluster: 40 },
        ];
        for case in cases {
            assert_eq!(SubjectRef::parse(&case.label()), Ok(case), "{}", case.label());
        }
        assert_eq!(SubjectRef::parse("Scenery:7"), Ok(scenery(7)));
        assert!(SubjectRef::parse("dispensers[1]").is_err(), "control: no such block");
        assert!(SubjectRef::parse("scenery").is_err());
        for kind in OBJECT_TYPES {
            assert_eq!(object_type_from_key(object_type_key(kind)), Some(kind));
        }
        // The two spellings of a placement are one reference.
        assert_eq!(SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::Object(ObjectType::Scenery), ElementIndex::new(&[12])), scenery(12));
    }
}
