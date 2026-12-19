//! Prove placement remaps against the layouts of the accepted and incoming levels.

use std::collections::HashMap;

use blam_sim::scenario::scenario::ScenarioModel;
use blam_sim::scenario::scenario_subjects::SubjectSource;
use blam_sim::sound::sound_scene::ObjectTypeKey;
use blam_sim::sound::sound_world::RowEdit;
use blam_tags_definitions::runtime::TagReference;

type DocumentStamp = (u64, u64);

pub(in crate::app) struct LevelRowTransition {
    pub(in crate::app) before: DocumentStamp,
    pub(in crate::app) after: DocumentStamp,
    pub(in crate::app) edits: Vec<RowEdit>,
}

#[derive(Clone, PartialEq, Eq)]
struct PlacementIdentity {
    definition: Option<TagReference>,
    variant: Option<String>,
    unique_id: u32,
}

pub(super) struct LevelRows {
    document: DocumentStamp,
    scenario: String,
    blocks: HashMap<ObjectTypeKey, Vec<(u32, PlacementIdentity)>>,
}

impl LevelRows {
    pub(super) fn capture(document: DocumentStamp, scenario: &ScenarioModel) -> Self {
        let mut blocks: HashMap<_, Vec<_>> = HashMap::new();
        for placement in &scenario.placements {
            if SubjectSource::from(placement.source).is_scenario() {
                blocks.entry(placement.kind.into()).or_default().push((
                    placement.block_index,
                    PlacementIdentity {
                        definition: placement.definition.clone(),
                        variant: placement.variant.clone(),
                        unique_id: placement.unique_id,
                    },
                ));
            }
        }
        for block in blocks.values_mut() {
            block.sort_by_key(|(index, _)| *index);
        }
        Self {
            document,
            scenario: scenario.path.clone(),
            blocks,
        }
    }

    /// Resolve from the plan that actually landed, even when intermediate
    /// loads or sound plans were superseded. A gap proves no remap.
    pub(super) fn edits_to(&self, next: &Self, history: &[LevelRowTransition]) -> Vec<RowEdit> {
        if self.document == next.document || !self.scenario.eq_ignore_ascii_case(&next.scenario) {
            return Vec::new();
        }
        let mut document = self.document;
        let mut edits: Vec<&RowEdit> = Vec::new();
        for transition in history {
            if transition.before != document {
                continue;
            }
            document = transition.after;
            edits.extend(&transition.edits);
            if document == next.document {
                break;
            }
        }
        if document != next.document {
            return Vec::new();
        }

        let mut by_block = HashMap::<_, Vec<_>>::new();
        for edit in &edits {
            let (source, kind) = block(edit);
            if source.eq_ignore_ascii_case(&self.scenario) {
                by_block.entry(kind).or_default().push(*edit);
            }
        }
        by_block.retain(|kind, edits| {
            let before = self.blocks.get(kind).map_or(&[][..], Vec::as_slice);
            let after = next.blocks.get(kind).map_or(&[][..], Vec::as_slice);
            verifies_block(before, after, edits)
        });
        edits
            .into_iter()
            .filter(|edit| {
                let (source, kind) = block(edit);
                source.eq_ignore_ascii_case(&self.scenario) && by_block.contains_key(&kind)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
impl LevelRows {
    pub(super) fn test_bipeds(document: DocumentStamp, ids: &[u32]) -> Self {
        use blam_sim::objects::object_placement::ObjectType;

        let rows = ids
            .iter()
            .enumerate()
            .map(|(index, &id)| {
                (
                    index as u32,
                    PlacementIdentity {
                        definition: Some(TagReference {
                            group: Some(u32::from_be_bytes(*b"bipd")),
                            path: "unit".into(),
                        }),
                        variant: None,
                        unique_id: id,
                    },
                )
            })
            .collect();
        Self {
            document,
            scenario: "scenario".into(),
            blocks: HashMap::from([(ObjectType::Biped.into(), rows)]),
        }
    }
}

fn block(edit: &RowEdit) -> (&str, ObjectTypeKey) {
    match edit {
        RowEdit::Deleted { source, kind, .. }
        | RowEdit::Inserted { source, kind, .. }
        | RowEdit::Replaced { source, kind, .. } => (source, *kind),
    }
}

fn verifies_block(
    before: &[(u32, PlacementIdentity)],
    after: &[(u32, PlacementIdentity)],
    edits: &[&RowEdit],
) -> bool {
    let dense = |rows: &[(u32, PlacementIdentity)]| {
        rows.iter()
            .enumerate()
            .all(|(index, (row, _))| index == *row as usize)
    };
    if !dense(before) || !dense(after) {
        return false;
    }
    // An inserted row has no previous owner; only compare survivors.
    let mut expected: Vec<_> = before.iter().map(|(_, identity)| Some(identity)).collect();
    for edit in edits {
        match edit {
            RowEdit::Deleted { block_index, .. } if (*block_index as usize) < expected.len() => {
                expected.remove(*block_index as usize);
            }
            RowEdit::Inserted { block_index, .. } if (*block_index as usize) <= expected.len() => {
                expected.insert(*block_index as usize, None)
            }
            RowEdit::Replaced { block_index, .. } if (*block_index as usize) < expected.len() => {
                expected[*block_index as usize] = None
            }
            _ => return false,
        }
    }
    expected.len() == after.len()
        && expected
            .iter()
            .zip(after)
            .all(|(old, (_, new))| old.is_none_or(|old| old == new))
}
