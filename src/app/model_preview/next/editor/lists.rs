//! Layer-aware lists for scenario cards and edit dialogs.

use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_sim::scenario::scenario::{PlacementSource, ScenarioLayer, ScenarioModel};
use blam_sim::scenario::scenario_layers::Category;
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, SubjectRef};
use blam_sim::tag_files::{LoadedTag, TagKit, Tags};
use blam_tags::{TagFieldData, TagStruct};
use eframe::egui;

use super::sync::ShownLevel;
use crate::app::model_preview::load::job::{JobKind, LoadJob};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LevelList {
    Objectives,
    Cinematics,
    PlayerStarts,
    NetgameFlags,
    Squads,
    Zones,
    PointSets,
    Performances,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListRow {
    pub subject: Option<SubjectRef>,
    pub name: Arc<str>,
    pub detail: Arc<str>,
    pub parent: Option<u32>,
    pub source: PlacementSource,
    /// The row in its own tag's block.
    pub index: u32,
}

pub fn list_rows(ctx: &egui::Context, shown: &ShownLevel, list: LevelList, tags: &TagKit) -> LoadJob<Arc<[ListRow]>> {
    let scenario = Arc::clone(&shown.level.scenario);
    let kit = tags.clone();
    LoadJob::start(ctx, JobKind::Small, true, move |job| {
        let tags = kit.tags();
        job.cancel.watch(tags.view());
        job.cancel.check()?;
        collect_rows(&scenario, list, &tags, || job.cancel.is_set()).map(Arc::from)
    })
}

fn collect_rows(scenario: &ScenarioModel, list: LevelList, tags: &Tags, cancelled: impl Fn() -> bool) -> Result<Vec<ListRow>, LoadError> {
    let (category, path) = match list {
        LevelList::PlayerStarts => return Ok(subject_rows(scenario, SubjectBlockId::PlayerStartingLocation, "start")),
        LevelList::NetgameFlags => return Ok(subject_rows(scenario, SubjectBlockId::NetgameFlag, "flag")),
        LevelList::Zones => return Ok(scenario.ai.zones.iter().map(|zone| {
            list_row(zone.source, zone.index, Some(zone.name.clone()), "")
        }).collect()),
        LevelList::Objectives => (Category::Ai, "ai objectives"),
        LevelList::Cinematics => (Category::Cinematics, "cinematics"),
        LevelList::Squads => (Category::Ai, "squads"),
        LevelList::PointSets => (Category::Ai, "scripting data[0]/point sets"),
        LevelList::Performances => (Category::Performances, "thespian"),
    };
    let mut rows = Vec::new();
    let mut remaining = None;
    for layer in scenario.layers.iter().filter(|layer| layer.categories.contains(&category)) {
        if cancelled() {
            return Err(LoadError::Cancelled);
        }
        let tag = read_layer(tags, layer)?;
        let Some(block) = tag.root().field_path(path).and_then(|field| field.as_block()) else { continue };
        // The destination in the merged H4 tag has the first layout's limit
        // (Sapien 0x1408E2740). Point sets stay in each tag's scripting data.
        let mut count = block.len();
        if list != LevelList::PointSets && blam_tags::game::GameSet::H4.contains(scenario.game) {
            let limit = remaining.get_or_insert(block.definition().max_count() as usize);
            count = count.min(*limit);
            *limit -= count;
        }
        rows.extend(block.iter().take(count).enumerate().map(|(index, element)| document_row(list, layer.source, index as u32, element)));
    }
    Ok(rows)
}

fn subject_rows(model: &ScenarioModel, block: SubjectBlockId, label: &str) -> Vec<ListRow> {
    model.subjects.blocks.iter().filter(|rows| rows.row.id == block).flat_map(|rows| {
        rows.elements.iter().map(move |element| ListRow {
            subject: Some(SubjectRef::element(element.source, block, element.index)),
            name: element.name.as_deref().filter(|name| !name.is_empty()).map(Arc::from)
                .unwrap_or_else(|| Arc::from(format!("{label} {}", element.index.own()))),
            detail: Arc::from(""),
            parent: element.index.parents().last().copied(),
            source: element.source,
            index: element.index.own(),
        })
    }).collect()
}

fn document_row(list: LevelList, source: PlacementSource, index: u32, element: TagStruct<'_>) -> ListRow {
    let mut row = list_row(source, index, element_name(element), "");
    if list == LevelList::Objectives {
        let tasks = element.field("tasks").and_then(|field| field.as_block()).map_or(0, |tasks| tasks.len());
        row.detail = Arc::from(tasks.to_string());
    }
    row
}

fn list_row(source: PlacementSource, index: u32, name: Option<String>, detail: &str) -> ListRow {
    ListRow {
        subject: None,
        name: Arc::from(name.filter(|name| !name.is_empty()).unwrap_or_else(|| format!("#{index}"))),
        detail: Arc::from(detail),
        parent: None,
        source,
        index,
    }
}

pub(in crate::app::model_preview::next) fn element_name(element: TagStruct<'_>) -> Option<String> {
    let field = element.field("name")?;
    let text = match field.value()? {
        TagFieldData::String(text) | TagFieldData::LongString(text) => text,
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => id.string,
        TagFieldData::TagReference(reference) => reference.group_tag_and_name?.1,
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// Guard against rows from a new edit being paired with the older picture.
pub(in crate::app::model_preview::next) fn read_layer(tags: &Tags, layer: &ScenarioLayer) -> Result<LoadedTag, LoadError> {
    let tag = tags.tag(&layer.key).map_err(|error| LoadError::Failed(format!("{}: {error}", layer.key.name.as_str())))?;
    if !tag.version().same(&layer.version) {
        return Err(LoadError::Failed(format!("{} changed before its rows were read", layer.key.name.as_str())));
    }
    Ok(tag)
}

/// Walk the unselectable catalog rows, which have no engine subject table entry.
pub(in crate::app::model_preview::next) fn each_element<'a>(
    root: TagStruct<'a>,
    path: &str,
    mut visit: impl FnMut(ElementIndex, TagStruct<'a>),
) {
    fn walk<'a>(at: TagStruct<'a>, path: &str, indices: &mut Vec<u32>, visit: &mut impl FnMut(ElementIndex, TagStruct<'a>)) {
        let (field, rest) = path.split_once('/').map_or((path, None), |(field, rest)| (field, Some(rest)));
        let Some(field) = at.field(field) else { return };
        if let Some(block) = field.as_block() {
            for (index, element) in block.iter().enumerate() {
                indices.push(index as u32);
                match rest {
                    Some(rest) => walk(element, rest, indices, visit),
                    None => visit(ElementIndex::new(indices), element),
                }
                indices.pop();
            }
        } else if let (Some(inner), Some(rest)) = (field.as_struct(), rest) {
            walk(inner, rest, indices, visit);
        }
    }
    walk(root, path, &mut Vec::new(), &mut visit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::test_kits::{definitions_root, documents};
    use blam_tags::game::GameId;
    use blam_tags::{TagFile, TagReferenceData};

    fn fresh(game: GameId, group: &str) -> TagFile {
        TagFile::new(definitions_root().join(game.as_str()).join(format!("{group}.json"))).expect("tag definition")
    }

    fn append(tag: &mut TagFile, path: &str) {
        tag.root_mut().field_path_mut(path).expect("block field").as_block_mut().expect("block").add_element();
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        tag.root_mut().field_path_mut(path).expect("field").set(value).expect("matching field type");
    }

    fn reference(group: &[u8; 4], path: &str) -> TagFieldData {
        TagFieldData::TagReference(TagReferenceData { group_tag_and_name: Some((u32::from_be_bytes(*group), path.to_owned())) })
    }

    #[test]
    fn child_cinematics_follow_tree_order_and_keep_local_indices() {
        let game = GameId::Halo4;
        let titled = |name| {
            let mut tag = fresh(game, "scenario");
            append(&mut tag, "cinematics");
            set(&mut tag, "cinematics[0]/name", reference(b"cine", name));
            tag
        };
        let add_child = |tag: &mut TagFile, index, name| {
            append(tag, "child scenarios");
            set(tag, &format!("child scenarios[{index}]/tag"), reference(b"scnr", name));
        };
        let mut root = titled("root_title");
        add_child(&mut root, 0, "first");
        add_child(&mut root, 1, "second");
        let mut first = titled("first_title");
        add_child(&mut first, 0, "grandchild");
        let tags = documents(game, vec![
            (b"scnr", "root", root), (b"scnr", "first", first),
            (b"scnr", "second", titled("second_title")), (b"scnr", "grandchild", titled("grandchild_title")),
        ]).tags();
        let model = ScenarioModel::load(&tags, "root").expect("scenario model");
        let rows = collect_rows(&model, LevelList::Cinematics, &tags, || false).expect("cinematic rows");
        let rows: Vec<_> = rows.iter().map(|row| (row.name.as_ref(), row.source, row.index)).collect();
        assert_eq!(rows, [
            ("root_title", PlacementSource::Scenario, 0), ("first_title", PlacementSource::Merged(0), 0),
            ("grandchild_title", PlacementSource::Merged(1), 0), ("second_title", PlacementSource::Merged(2), 0),
        ]);
    }

    #[test]
    fn halo2_lists_point_sets_from_the_ai_resource_instead_of_the_root_copy() {
        let game = GameId::Halo2;
        let point_sets = |group, name: &str| {
            let mut tag = fresh(game, group);
            append(&mut tag, "scripting data");
            append(&mut tag, "scripting data[0]/point sets");
            set(&mut tag, "scripting data[0]/point sets[0]/name", TagFieldData::String(name.to_owned()));
            tag
        };
        let mut root = point_sets("scenario", "stale");
        append(&mut root, "scenario resources");
        append(&mut root, "scenario resources[0]/ai resources");
        set(&mut root, "scenario resources[0]/ai resources[0]/reference", reference(b"ai**", "owner"));
        let tags = documents(game, vec![(b"scnr", "root", root), (b"ai**", "owner", point_sets("scenario_ai_resource", "live"))]).tags();
        let model = ScenarioModel::load(&tags, "root").expect("scenario model");
        let rows = collect_rows(&model, LevelList::PointSets, &tags, || false).expect("point sets");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name.as_ref(), "live");
        assert_eq!(rows[0].source, PlacementSource::Merged(0));
        assert_eq!(rows[0].index, 0);
    }

    #[test]
    fn child_title_edits_publish_the_new_layer_version_without_a_world_edit() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::level_edit::LevelUpdate;
        use blam_sim::scenario::scenario_zone_state::{LevelInputs, LoadedLevel};
        use blam_tags::{ChangeCause, ChangedParts, TagChange, TagFieldPath};

        let game = GameId::Halo4;
        let mut root = fresh(game, "scenario");
        append(&mut root, "child scenarios");
        set(&mut root, "child scenarios[0]/tag", reference(b"scnr", "child"));
        let mut child = fresh(game, "scenario");
        append(&mut child, "cinematics");
        set(&mut child, "cinematics[0]/name", reference(b"cine", "before"));
        let tags = documents(game, vec![(b"scnr", "root", root.clone()), (b"scnr", "child", child.clone())]).tags();
        let level = LoadedLevel::load(&tags, &LevelInputs {
            scenario: "root", selection: None, creation: CreationOptions::default(), previous: None, threads: 1,
        }).expect("level");
        set(&mut child, "cinematics[0]/name", reference(b"cine", "after"));
        let tags = documents(game, vec![(b"scnr", "root", root), (b"scnr", "child", child)]).tags();
        let layer = level.scenario.layer(PlacementSource::Merged(0));
        let now = tags.raw(&layer.key).expect("edited child").version;
        let change = TagChange {
            tag: layer.key.clone(), from: layer.version.clone(), to: now, settled: true,
            parts: ChangedParts::Fields([TagFieldPath::parse("cinematics[0]/name")].into_iter().collect()),
            cause: ChangeCause::Edit,
        };
        let edited = level.edited(&tags, &[change], 1).expect("title edit");
        assert!(matches!(edited.update, LevelUpdate::Data));
        let rows = collect_rows(&edited.level.scenario, LevelList::Cinematics, &tags, || false).expect("current cinematic rows");
        assert_eq!(rows[0].name.as_ref(), "after");
    }
}
