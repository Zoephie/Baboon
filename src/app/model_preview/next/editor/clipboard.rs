//! The scenario editor's clipboard: copied elements (placements, markers,
//! volumes, AI points) with what a paste needs to place them again. Owned by
//! P3-B.
//!
//! - **One slot, app-wide** (egui temp data), so a copy in one scenario tab
//!   pastes into another scenario of the same game. A paste across games is
//!   refused: two games' scenario layouts differ even where a block keeps
//!   its name, and the engine's paste also refuses a layout whose struct tree
//!   differs (`TagBlockMut::paste_element`).
//! - **What an entry holds**: the element's owned snapshot
//!   (`TagBlock::element_snapshot`), its subject block and index (the parents
//!   say which squad a spawn point came from), its position (a "Paste here"
//!   centres the copies on the point), and, for a placement, the tag its
//!   palette entry names: a paste into another document maps the palette
//!   index through it, since the index means nothing outside its own tag.
//! - Sapien's own clipboards (CE hierarchy accelerators A243, Reach / Halo 4
//!   Cut / Copy / Paste) are census rows without a decoded format, so this
//!   format is Baboon's.

use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::scenario::scenario_subjects::{ElementIndex, NameField, SubjectBlockId, row};
use blam_tags::game::GameId;
use blam_tags::math::RealPoint3d;
use blam_tags::{TagBlockElement, TagFieldData, TagFile};
use eframe::egui;

use blam_sim::scenario::scenario_subjects::{SubjectRef, block_key};

/// Where a copy came from: the tab and the open document (a paste back into
/// the same document keeps palette indices and object names as they are).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipSource {
    pub tab_key: String,
    /// `TagDocument::id` of the document copied from.
    pub document_id: u64,
}

/// One copied element.
#[derive(Debug, Clone)]
pub struct ClipEntry {
    pub block: SubjectBlockId,
    /// Its index when copied (one per hop): a nested element pastes under
    /// the same parents.
    pub index: ElementIndex,
    pub element: TagBlockElement,
    /// Its position as stored, when its row has one.
    pub position: Option<RealPoint3d>,
    /// The `(group tag, path)` its palette entry names, for a placement.
    pub palette_reference: Option<(u32, String)>,
    /// Its object-names index as stored, for an element whose row names it
    /// by index (a paste back into the same document keeps a name no other
    /// object uses, as after a cut).
    pub name_index: Option<i32>,
}

/// The copied elements, in selection order.
#[derive(Debug, Clone)]
pub struct ScenarioClipboard {
    pub game: GameId,
    pub source: ClipSource,
    pub entries: Vec<ClipEntry>,
}

impl ScenarioClipboard {
    /// The copies' centre: the mean of the positions they have.
    pub fn centre(&self) -> Option<RealPoint3d> {
        let positions: Vec<RealPoint3d> = self.entries.iter().filter_map(|e| e.position).collect();
        if positions.is_empty() {
            return None;
        }
        let n = positions.len() as f32;
        let sum = positions.iter().fold([0.0f32; 3], |s, p| [s[0] + p.x, s[1] + p.y, s[2] + p.z]);
        Some(RealPoint3d { x: sum[0] / n, y: sum[1] / n, z: sum[2] / n })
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

/// The element path's block (`squads[3]/spawn points`) of `subject` in
/// `game`'s scenario.
pub fn block_path(game: GameId, block: SubjectBlockId, index: &ElementIndex) -> Option<String> {
    let row = row(game, block)?;
    if index.as_slice().len() != row.block.len() {
        return None;
    }
    let mut out = String::new();
    for (k, hop) in row.block.iter().enumerate() {
        if k > 0 {
            out.push('/');
        }
        out.push_str(hop);
        if k + 1 < row.block.len() {
            let _ = write!(out, "[{}]", index.as_slice()[k]);
        }
    }
    Some(out)
}

/// The tag a placement's palette entry names: `(group tag, path)`.
pub fn palette_reference(tag: &TagFile, game: GameId, subject: &SubjectRef) -> Option<(u32, String)> {
    let block = subject.block_id()?;
    let index = subject.element_index()?;
    let palette = row(game, block)?.palette?;
    let root = tag.root();
    let entry = match root.field_path(&row(game, block)?.field_path(&index, palette.index))?.value()? {
        TagFieldData::CharBlockIndex(i) | TagFieldData::CustomCharBlockIndex(i) => i32::from(i),
        TagFieldData::ShortBlockIndex(i) | TagFieldData::CustomShortBlockIndex(i) => i32::from(i),
        TagFieldData::ShortInteger(i) => i32::from(i),
        TagFieldData::LongBlockIndex(i) | TagFieldData::CustomLongBlockIndex(i) => i,
        _ => return None,
    };
    if entry < 0 {
        return None;
    }
    match root.field_path(&format!("{}[{entry}]/{}", palette.block, palette.reference))?.value()? {
        TagFieldData::TagReference(reference) => reference.group_tag_and_name,
        _ => None,
    }
}

/// The palette entry of `palette_block` naming `reference` in `tag`.
pub fn palette_index_of(tag: &TagFile, palette_block: &str, reference_field: &str, reference: &(u32, String)) -> Option<usize> {
    let root = tag.root();
    let block = root.field_path(palette_block)?.as_block()?;
    (0..block.len()).find(|&i| {
        block.element(i).and_then(|e| e.field_path(reference_field)).and_then(|f| f.value()).is_some_and(|value| match value {
            TagFieldData::TagReference(r) => {
                r.group_tag_and_name.as_ref().is_some_and(|(group, path)| *group == reference.0 && path.eq_ignore_ascii_case(&reference.1))
            }
            _ => false,
        })
    })
}

/// The copies of `subjects` from `tag` (`game`'s scenario), in order; an
/// element that is not in the document (merged, a cluster, past the end) is
/// left out and named in the second list.
pub fn copy(tag: &TagFile, game: GameId, source: ClipSource, subjects: &[SubjectRef]) -> (ScenarioClipboard, Vec<String>) {
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let root = tag.root();
    for subject in subjects {
        let (Some(block), Some(index)) = (subject.block_id(), subject.element_index()) else {
            skipped.push(format!("{}: not an element", subject.label()));
            continue;
        };
        if !subject.is_editable_here() {
            skipped.push(format!("{}: lives in another tag", subject.label()));
            continue;
        }
        let snapshot = block_path(game, block, &index)
            .and_then(|path| root.field_path(&path))
            .and_then(|field| field.as_block())
            .and_then(|b| b.element_snapshot(index.own() as usize));
        let Some(element) = snapshot else {
            skipped.push(format!("{}: no longer in the scenario", subject.label()));
            continue;
        };
        let position = row(game, block)
            .and_then(|r| r.position.map(|p| r.field_path(&index, p)))
            .and_then(|path| root.field_path(&path))
            .and_then(|f| f.value())
            .and_then(|value| match value {
                TagFieldData::RealPoint3d(p) => Some(p),
                TagFieldData::RealVector3d(v) => Some(RealPoint3d { x: v.i, y: v.j, z: v.k }),
                _ => None,
            });
        let name_index = row(game, block)
            .and_then(|r| match r.name {
                Some(NameField::ObjectName(field)) => Some(r.field_path(&index, field)),
                _ => None,
            })
            .and_then(|path| root.field_path(&path))
            .and_then(|f| f.value())
            .and_then(|value| match value {
                TagFieldData::CharBlockIndex(i) | TagFieldData::CustomCharBlockIndex(i) => Some(i32::from(i)),
                TagFieldData::ShortBlockIndex(i) | TagFieldData::CustomShortBlockIndex(i) => Some(i32::from(i)),
                TagFieldData::LongBlockIndex(i) | TagFieldData::CustomLongBlockIndex(i) => Some(i),
                _ => None,
            });
        entries.push(ClipEntry { block, index, element, position, palette_reference: palette_reference(tag, game, subject), name_index });
    }
    (ScenarioClipboard { game, source, entries }, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario_subjects::SubjectSource;
    use crate::core::bundled::locate_definitions_root;

    fn scenario() -> TagFile {
        TagFile::new(locate_definitions_root().join("halo3_mcc/scenario.json")).unwrap()
    }

    fn scenery(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    /// A copy holds the element and its position; control: a merged
    /// placement and one past the end are left out, each with its reason.
    #[test]
    fn a_copy_holds_the_elements_in_the_document_only() {
        let mut tag = scenario();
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
        let merged = SubjectRef::Placement { source: SubjectSource::Merged(0), kind: ObjectType::Scenery, block_index: 0 };
        let source = ClipSource { tab_key: "t".to_owned(), document_id: 1 };
        let (clip, skipped) = copy(&tag, GameId::Halo3, source, &[scenery(1), merged, scenery(7)]);
        assert_eq!(clip.entries.len(), 1);
        assert_eq!(clip.entries[0].position, Some(RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }));
        assert_eq!(clip.centre(), Some(RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }));
        assert_eq!(skipped.len(), 2, "{skipped:?}");
        assert!(skipped[0].contains("another tag") && skipped[1].contains("no longer"), "{skipped:?}");
        assert_eq!(block_path(GameId::Halo3, SubjectBlockId::Object(ObjectType::Scenery), &ElementIndex::new(&[1])).as_deref(), Some("scenery"));
    }

    /// A nested element's block path keeps its parents' indices; control: an
    /// index with the wrong number of hops resolves to nothing.
    #[test]
    fn a_nested_block_path_names_its_parents() {
        let game = GameId::Halo3Odst;
        let Some(hops) = row(game, SubjectBlockId::SquadSpawnPoint).map(|r| r.block) else {
            eprintln!("skip: no ODST spawn point row");
            return;
        };
        let path = block_path(game, SubjectBlockId::SquadSpawnPoint, &ElementIndex::new(&[3, 1])).unwrap();
        assert_eq!(path, format!("{}[3]/{}", hops[0], hops[1]));
        assert_eq!(block_path(game, SubjectBlockId::SquadSpawnPoint, &ElementIndex::new(&[3])), None);
    }
}
