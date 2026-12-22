//! The scenario editor's clipboard: copied elements (placements, markers,
//! volumes, AI points) with what a paste needs to place them again.
//!
//! - **One slot, app-wide** (egui temp data), so a copy in one scenario tab
//!   pastes into another scenario of the same game. A paste across games is
//!   refused: two games' scenario layouts differ even where a block keeps
//!   its name, and the engine's paste also refuses a layout whose struct tree
//!   differs (`TagBlockMut::paste_element`).
//! - **What an entry holds**: the element's owned snapshot
//!   (`TagBlock::element_snapshot`), the tag and place it came from (the
//!   parents say which squad a spawn point came from), its position (a "Paste
//!   here" centers the copies on the point), and what decides which tag a copy
//!   goes to: its category and the BSP it is bound to.
//! - **The tags they came from** are kept as they were at the copy. An
//!   element's numbers (palette, names, folders, BSPs) mean nothing outside
//!   its own tag, and a cut has taken the element out of it by the time of the
//!   paste.
//! - Sapien's own clipboards (Halo CE's hierarchy, Reach's and Halo 4's Cut,
//!   Copy and Paste) have no format that is known, so this format is Baboon's.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::scenario::scenario::{PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_edit::{TagRole, WriteTarget, subject_paths};
use blam_sim::scenario::scenario_layers::Category;
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, SubjectRef, block_key};
use blam_tags::game::GameId;
use blam_tags::math::RealPoint3d;
use blam_tags::{TagBlockElement, TagFile, TagKey};
use blam_tags_definitions::runtime::TagReference;
use eframe::egui;

use super::facts::SubjectLookup;

/// Where a copy came from: the tab and the open document (a paste back into
/// the same document keeps the numbers as they are).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipSource {
    pub tab_key: String,
    /// `TagDocument::id` of the scenario copied from.
    pub document_id: u64,
}

/// One copied element.
#[derive(Debug, Clone)]
pub struct ClipEntry {
    pub block: SubjectBlockId,
    pub category: Category,
    /// The tag of the scenario that held it.
    pub source: PlacementSource,
    /// Its index there when copied (one per hop): a nested element pastes
    /// under the same parents.
    pub index: ElementIndex,
    pub element: TagBlockElement,
    /// Its position as stored, when its row has one.
    pub position: Option<RealPoint3d>,
    /// The BSP it is bound to (Halo 3, ODST), as its scenario counts them.
    pub editing_bsp: Option<BspIndex>,
    /// The same BSP by reference, since a different scenario numbers it differently.
    pub(super) editing_bsp_reference: Option<TagReference>,
    /// The tag its palette entry names.
    pub palette_reference: Option<TagReference>,
    /// Its object name. A name names one object, so a paste gives it to the
    /// copy only while no other has it, as after a cut.
    pub name: Option<String>,
}

/// One tag that entries came from, as it was then.
#[derive(Debug, Clone)]
struct ClipTag {
    source: PlacementSource,
    key: TagKey,
    tag: Arc<TagFile>,
}

/// The copied elements, in selection order.
#[derive(Debug, Clone)]
pub struct ScenarioClipboard {
    pub game: GameId,
    pub source: ClipSource,
    pub entries: Vec<ClipEntry>,
    scenario: TagKey,
    tags: Vec<ClipTag>,
}

impl ScenarioClipboard {
    /// The copies' center: the mean of the positions they have.
    pub fn centre(&self) -> Option<RealPoint3d> {
        let positions: Vec<RealPoint3d> = self.entries.iter().filter_map(|e| e.position).collect();
        if positions.is_empty() {
            return None;
        }
        let n = positions.len() as f32;
        let sum = positions.iter().fold([0.0f32; 3], |s, p| [s[0] + p.x, s[1] + p.y, s[2] + p.z]);
        Some(RealPoint3d { x: sum[0] / n, y: sum[1] / n, z: sum[2] / n })
    }

    /// The tag that `entry` came from, as it was at the copy.
    pub(super) fn tag_of(&self, entry: &ClipEntry) -> Option<(&TagKey, &TagFile)> {
        self.tags.iter().find(|tag| tag.source == entry.source).map(|tag| (&tag.key, &*tag.tag))
    }

    pub(super) fn scenario_key(&self) -> &TagKey {
        &self.scenario
    }

    /// One line per entry for the system clipboard, so the platform's paste
    /// key reaches the viewport (egui sends a paste only when the system
    /// clipboard holds text), and so a copy says what it holds.
    pub fn summary_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            let _ = write!(out, "{}[", block_key(entry.block));
            for (k, i) in entry.index.as_slice().iter().enumerate() {
                if k > 0 {
                    out.push('/');
                }
                let _ = write!(out, "{i}");
            }
            out.push(']');
            if let Some(definition) = &entry.palette_reference {
                let _ = write!(out, " {}", definition.path);
            }
            if let Some(p) = entry.position {
                let _ = write!(out, " {} {} {}", p.x, p.y, p.z);
            }
            out.push('\n');
        }
        out
    }
}

fn slot() -> egui::Id {
    egui::Id::unique("scenario-editor-clipboard")
}

/// What is on the clipboard.
pub fn get(ctx: &egui::Context) -> Option<Arc<ScenarioClipboard>> {
    ctx.data(|data| data.get_temp::<Arc<ScenarioClipboard>>(slot()))
}

/// Put `clip` on the clipboard, replacing what was there, with its summary
/// on the system clipboard.
pub fn set(ctx: &egui::Context, clip: ScenarioClipboard) {
    ctx.copy_text(clip.summary_text());
    ctx.data_mut(|data| data.insert_temp(slot(), Arc::new(clip)));
}

/// The path of the block that holds element `index` of `block`, in a tag of
/// `role`: `squads[3]/spawn points`.
pub(super) fn block_path(game: GameId, block: SubjectBlockId, role: TagRole, index: &ElementIndex) -> Option<String> {
    let paths = subject_paths(game, block, role)?;
    if index.as_slice().len() != paths.row.depth() {
        return None;
    }
    let mut path = paths.element_path(index);
    path.truncate(path.rfind('[')?);
    Some(path)
}

/// The copies of `subjects` out of the tags of `scenario`, in order. What no
/// tag of it holds is left out and named in the second list.
pub(super) fn copy<'a>(
    scenario: &ScenarioModel, mut tag: impl FnMut(&WriteTarget) -> Option<&'a TagFile>, source: ClipSource, subjects: &[SubjectRef],
) -> (ScenarioClipboard, Vec<String>) {
    let mut clip = ScenarioClipboard {
        game: scenario.game, source, entries: Vec::with_capacity(subjects.len()),
        scenario: scenario.layer(PlacementSource::Scenario).key.clone(), tags: Vec::new(),
    };
    let mut skipped = Vec::new();
    let mut lookup = SubjectLookup::of(scenario, subjects.iter().copied());
    let mut seen = HashSet::new();
    for subject in subjects.iter().filter(|subject| seen.insert(**subject)) {
        match copy_one(scenario, &mut tag, &mut lookup, &mut clip.tags, subject) {
            Ok(entry) => clip.entries.push(entry),
            Err(why) => skipped.push(why),
        }
    }
    (clip, skipped)
}

fn copy_one<'a>(
    scenario: &ScenarioModel, tag: &mut impl FnMut(&WriteTarget) -> Option<&'a TagFile>,
    lookup: &mut SubjectLookup<'_>, held: &mut Vec<ClipTag>, subject: &SubjectRef,
) -> Result<ClipEntry, String> {
    let (Some(target), Some(block), Some(index)) = (lookup.target(subject), subject.block_id(), subject.element_index()) else {
        return Err(lookup.why_not_written(subject));
    };
    let at = match held.iter().position(|tag| tag.source == target.source) {
        Some(at) => at,
        None => {
            let read = tag(&target).ok_or_else(|| format!("{}: its document is not open", subject.label()))?;
            held.push(ClipTag { source: target.source, key: target.key, tag: Arc::new(read.clone()) });
            held.len() - 1
        }
    };
    let element = block_path(scenario.game, block, target.role, &index)
        .and_then(|path| held[at].tag.root().field_path(&path))
        .and_then(|field| field.as_block())
        .and_then(|rows| rows.element_snapshot(index.own() as usize))
        .ok_or_else(|| format!("{}: no longer in the scenario", subject.label()))?;
    let (placement, read) = (lookup.placement(subject), lookup.element(subject));
    let stored_position = subject_paths(scenario.game, block, target.role).is_some_and(|paths| paths.row.position.is_some());
    let editing_bsp = lookup.editing_bsp(subject);
    Ok(ClipEntry {
        block,
        category: Category::of_block(block),
        source: target.source,
        index,
        element,
        position: placement.map(|placement| placement.position).or_else(|| read.map(|element| element.position)).filter(|_| stored_position),
        editing_bsp,
        editing_bsp_reference: editing_bsp.and_then(|bsp| scenario.bsps.get(usize::from(bsp))?.structure.clone()),
        palette_reference: placement.map_or_else(|| read.and_then(|element| element.definition.clone()), |placement| placement.definition.clone()),
        name: lookup.object_name(subject).map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::tag_files::test_kits::documents;
    use blam_tags::TagFieldData;

    use super::*;
    use crate::core::bundled::locate_definitions_root;

    const PATH: &str = "levels\\test\\clip\\clip";

    fn scenery(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    /// A copy holds the element, its position and the tag it came from;
    /// control: one past the end and a structure cluster are left out, each
    /// with its reason.
    #[test]
    fn a_copy_holds_the_elements_of_the_scenario_only() {
        let mut tag = TagFile::new(locate_definitions_root().join("halo3_mcc/scenario.json")).unwrap();
        {
            let mut root = tag.root_mut();
            let mut field = root.field_mut("scenery").unwrap();
            let mut block = field.as_block_mut().unwrap();
            block.add_element();
            block.add_element();
        }
        tag.root_mut()
            .field_path_mut("scenery[1]/object data/position")
            .unwrap()
            .set(TagFieldData::RealPoint3d(RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }))
            .unwrap();
        let tags = documents(GameId::Halo3, vec![(b"scnr", PATH, tag.clone())]).tags();
        let scenario = ScenarioModel::load(&tags, PATH).unwrap();
        let source = ClipSource { tab_key: "t".to_owned(), document_id: 1 };
        let cluster = SubjectRef::Cluster { bsp: 0, cluster: 3 };
        let (clip, skipped) = copy(&scenario, |_| Some(&tag), source, &[scenery(1), cluster, scenery(7)]);
        let [entry] = clip.entries.as_slice() else { panic!("{} entries", clip.entries.len()) };
        assert_eq!(entry.position, Some(RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }));
        assert_eq!((entry.category, entry.source, entry.editing_bsp), (Category::Scenery, PlacementSource::Scenario, None));
        assert_eq!(clip.centre(), Some(RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }));
        assert_eq!(clip.tag_of(entry).map(|(key, _)| key), Some(&scenario.layers[0].key));
        assert_eq!(skipped.len(), 2, "{skipped:?}");
        assert!(skipped[0].contains("not an element") && skipped[1].contains("no longer"), "{skipped:?}");
    }

    /// The block of an element, at the root under the name its tag has for it
    /// and nested under its parents; control: an index with the wrong number
    /// of hops resolves to nothing.
    #[test]
    fn a_block_path_is_that_of_the_tag_and_names_the_parents() {
        let scenery = |role| block_path(GameId::Halo3, SubjectBlockId::Object(ObjectType::Scenery), role, &ElementIndex::new(&[1]));
        assert_eq!(scenery(TagRole::Scenario).as_deref(), Some("scenery"));
        assert_eq!(scenery(TagRole::Resource("scenario_scenery_resource")).as_deref(), Some("scenerys"));
        assert_eq!(scenery(TagRole::Resource("scenario_bipeds_resource")), None);

        let (game, block) = (GameId::Halo3Odst, SubjectBlockId::SquadSpawnPoint);
        let hops = subject_paths(game, block, TagRole::Scenario).expect("ODST has spawn points").row.block;
        assert_eq!(block_path(game, block, TagRole::Scenario, &ElementIndex::new(&[3, 1])), Some(format!("{}[3]/{}", hops[0], hops[1])));
        assert_eq!(block_path(game, block, TagRole::Scenario, &ElementIndex::new(&[3])), None);
    }
}
