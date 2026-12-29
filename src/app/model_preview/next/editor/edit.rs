//! Build and submit one labelled undo step across the documents that own an edit.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario::{PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_edit::{IdAlloc, MassTransform, NewPlacement, PlacementTransform, TagRole, TransformEdit, UniqueIdContext, WriteTarget, copy_fixups, editor_unique_id, join_block_rows, mass_point, mass_rotation, new_placement_element, placement_paths, point_text, target_for_new, transform_edits};
use blam_sim::scenario::scenario_layers::{BlockNames, Category, LayerKind};
use blam_sim::scenario::scenario_structure_objects_halo2::euler_of_quaternion;
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlock, SubjectBlockId, SubjectOrientation, SubjectRef, row, rows_for};
use blam_tags::game::GameId;
use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealQuaternion};
use blam_tags::paths::group_tag_to_extension;
use blam_tags::{TagBlockElement, TagFieldData, TagFile, TagKey, TagReferenceData};
use eframe::egui;

use super::clipboard::{self, ClipEntry, ScenarioClipboard, block_path};
use super::facts::SubjectLookup;
use super::selection::Selection;
use super::sync::ShownLevel;
use crate::app::editor::{FieldEditContext, LabelledStep};
use crate::app::editor::shader::{OpenDocument, OpenTagLookup};
use crate::app::model_preview::next::host::input::bindings::Chord;
use crate::app::model_preview::next::host::sidebar::{CardCx, LogLevel};
use crate::core::document::LayoutStamp;
use crate::core::document::apply::{DeferredOps, apply_field_edit_in_game};
use crate::core::document::ops::{BlockEdit, BlockOp, PendingFieldEdit};

/// Sapien's Rename Selected Objects (dialog 292: base name, prefix, suffix,
/// numbered with a base number and step, remove the first N characters;
/// `halo4.md` §3.6, `haloreach.md` §3.5). How Sapien joins the parts is not
/// in the census: here the name is prefix, then the base name (or the
/// current name less its first N characters when the base is empty), then
/// the suffix, then the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameScheme {
    pub base: String,
    pub prefix: String,
    pub suffix: String,
    pub numbered: bool,
    pub base_number: i32,
    pub step: i32,
    pub strip_first: usize,
}

impl Default for RenameScheme {
    fn default() -> Self {
        RenameScheme { base: String::new(), prefix: String::new(), suffix: String::new(), numbered: false, base_number: 0, step: 1, strip_first: 0 }
    }
}

impl RenameScheme {
    /// The `k`th renamed object's name, from its `current` name.
    pub fn apply(&self, current: &str, k: usize) -> String {
        let stem: String = if self.base.is_empty() { current.chars().skip(self.strip_first).collect() } else { self.base.clone() };
        let mut out = format!("{}{stem}{}", self.prefix, self.suffix);
        if self.numbered {
            let _ = write!(out, "{}", i64::from(self.base_number) + k as i64 * i64::from(self.step));
        }
        out
    }
}

/// The AI blocks that move with a mass transform (dialogs 20029–20031,
/// `sapien_transform_pick_ai_blocks` Reach 0x140151740): indices of zones,
/// point sets and squads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiPicks {
    pub zones: Vec<(PlacementSource, u32)>,
    pub point_sets: Vec<(PlacementSource, u32)>,
    pub squads: Vec<(PlacementSource, u32)>,
}

/// One editing action: one batch, one undo step.
#[derive(Debug, Clone, PartialEq)]
pub enum EditAction {
    /// Gizmo release, nudge, typed value, drop to ground, snap to normal.
    SetTransforms { label: &'static str, edits: Vec<TransformEdit> },
    /// One new placement of `kind` with palette entry `palette_index`.
    Create { kind: ObjectType, palette_index: u16, position: RealPoint3d, rotation: RealEulerAngles3d, origin_bsp: Option<u8> },
    /// A tag dragged from this kit's library onto the owner's palette.
    AddPaletteTag { owner: TagKey, kind: ObjectType, input: String, file: Option<std::path::PathBuf> },
    Delete(Vec<SubjectRef>),
    Duplicate(Vec<SubjectRef>),
    /// The clipboard takes them, then one delete step.
    Cut(Vec<SubjectRef>),
    /// The clipboard's elements; `at`: centred on that point.
    Paste { at: Option<RealPoint3d> },
    /// The tab's copied transform onto these (Ctrl+L).
    ApplyTransform(Vec<SubjectRef>),
    Rename { targets: Vec<SubjectRef>, scheme: RenameScheme },
    /// Halo CE (and Halo 2): one `kind` at every active structure marker
    /// whose name holds `substring`.
    DropAtMarkers { kind: ObjectType, palette_index: u16, substring: String },
    /// Every placement (of BSP `bsp` when given) and the picked AI points.
    MassTransform { op: MassTransform, bsp: Option<u8>, ai: AiPicks },
    /// ODST: copies of every placement whose origin BSP is `from`, given `to`.
    DuplicateBetweenBsps { from: u8, to: u8 },
}

impl EditAction {
    /// Its undo label.
    pub fn label(&self) -> &'static str {
        match self {
            EditAction::SetTransforms { label, .. } => label,
            EditAction::Create { .. } => "Create object",
            EditAction::AddPaletteTag { .. } => "Add palette tag",
            EditAction::Delete(_) => "Delete",
            EditAction::Duplicate(_) => "Duplicate",
            EditAction::Cut(_) => "Cut",
            EditAction::Paste { .. } => "Paste",
            EditAction::ApplyTransform(_) => "Apply transform",
            EditAction::Rename { .. } => "Rename objects",
            EditAction::DropAtMarkers { .. } => "Drop objects",
            EditAction::MassTransform { op: MassTransform::Translate { .. }, .. } => "Mass Transform",
            EditAction::MassTransform { op: MassTransform::Rotate { .. }, .. } => "Mass Rotate",
            EditAction::MassTransform { op: MassTransform::Mirror { .. }, .. } => "Mass Reflect",
            EditAction::DuplicateBetweenBsps { .. } => "Duplicate between BSPs",
        }
    }

    /// Whether it changes block counts (refused while the structure is
    /// locked).
    pub fn structural(&self) -> bool {
        !matches!(self, EditAction::SetTransforms { .. } | EditAction::ApplyTransform(_) | EditAction::MassTransform { .. })
    }
}

/// The copied transform (Ctrl+K): the orientation, and the position too in
/// Halo 4 / H2AMP (`halo4.md` §2 pass 2: vt+0x40 and vt+0x48).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CopiedTransform {
    pub game: GameId,
    pub position: Option<RealPoint3d>,
    pub rotation: RealEulerAngles3d,
}

/// Whether Ctrl+K copies the position as well as the orientation.
pub fn copy_includes_position(game: GameId) -> bool {
    matches!(game, GameId::Halo4 | GameId::Halo2Amp)
}

/// An active structure marker, for Drop objects.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkerSpot {
    pub name: String,
    pub position: RealPoint3d,
    pub rotation: RealQuaternion,
    pub bsp: u8,
}

/// Every active BSP's structure markers.
pub(in crate::app) fn markers_of(shown: &ShownLevel) -> Vec<MarkerSpot> {
    shown
        .level
        .bsps
        .iter()
        .flat_map(|bsp| {
            bsp.structure.markers.iter().map(move |m| MarkerSpot { name: m.name.clone(), position: m.position, rotation: m.rotation, bsp: bsp.index })
        })
        .collect()
}


/// The documents an action can read or write, in scenario layer order.
pub(in crate::app) struct EditDocuments<'a> {
    rows: Vec<(PlacementSource, TagKey, LayoutStamp, &'a TagFile)>,
}

impl<'a> EditDocuments<'a> {
    pub(in crate::app) fn of(scenario: &ScenarioModel, targets: &[WriteTarget], open: &'a dyn OpenTagLookup) -> Result<Self, Vec<TagKey>> {
        let wanted: HashSet<_> = targets.iter().map(|target| &target.key).collect();
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for (layer, key) in scenario.layers.iter().zip(scenario.tags()) {
            if !wanted.contains(key) {
                continue;
            }
            match open_document(open, key) {
                Some(doc) => rows.push((layer.source, key.clone(), doc.layout, doc.tag)),
                None => missing.push(key.clone()),
            }
        }
        if missing.is_empty() { Ok(Self { rows }) } else { Err(missing) }
    }

    pub(in crate::app) fn tag(&self, source: PlacementSource) -> Option<&'a TagFile> {
        self.rows.iter().find(|row| row.0 == source).map(|row| row.3)
    }
}

fn open_document<'a>(open: &'a dyn OpenTagLookup, key: &TagKey) -> Option<OpenDocument<'a>> {
    open.open_document(group_tag_to_extension(key.group)?, key.name.as_str())
}

pub(in crate::app) struct EditEnv<'a> {
    pub level: &'a ShownLevel,
    pub documents: EditDocuments<'a>,
    pub game: GameId,
    pub structure_locked: Option<&'static str>,
    pub clipboard: Option<&'a ScenarioClipboard>,
    pub copied: Option<CopiedTransform>,
    pub markers: &'a [MarkerSpot],
    pub active_layer: PlacementSource,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SelectionAfter {
    Keep,
    /// Live sync follows the surviving rows after the commit.
    Deleted(Vec<SubjectRef>),
    Select(Vec<SubjectRef>),
}

pub(in crate::app) struct EditBatch {
    pub label: &'static str,
    pub message: String,
    pub after: SelectionAfter,
    pub skipped: Vec<String>,
    pub steps: Vec<(TagKey, LayoutStamp, DeferredOps)>,
}

pub const STRUCTURE_LOCKED: &str = "this tag's writer can only patch values in place: its block counts are fixed";

const ROOT: PlacementSource = PlacementSource::Scenario;

fn root_target(scenario: &ScenarioModel) -> WriteTarget {
    WriteTarget { source: ROOT, key: scenario.layer(ROOT).key.clone(), role: TagRole::Scenario, editing_bsp: None }
}

fn new_target(scenario: &ScenarioModel, kind: ObjectType, active: PlacementSource) -> WriteTarget {
    target_for_new(scenario, Category::of_object(kind), None, active)
}

fn copy_target(scenario: &ScenarioModel, category: Category, bsp: Option<BspIndex>, active: PlacementSource, origin: &TagKey) -> WriteTarget {
    let active = scenario.layer_of(origin).filter(|layer| layer.kind == LayerKind::Child).map_or(active, |layer| layer.source);
    target_for_new(scenario, category, bsp, active)
}

fn paste_bsp(scenario: &ScenarioModel, clip: &ScenarioClipboard, entry: &ClipEntry) -> Option<BspIndex> {
    let original = entry.editing_bsp_reference.as_ref();
    let by_reference = original.and_then(|original| {
        scenario.bsps.iter().position(|bsp| {
            bsp.structure.as_ref().is_some_and(|reference| reference.group == original.group && reference.path.eq_ignore_ascii_case(&original.path))
        })
    });
    by_reference.and_then(|index| BspIndex::try_from(index).ok()).or_else(|| {
        let same_level = clip.scenario_key() == &scenario.layer(ROOT).key;
        same_level.then_some(entry.editing_bsp).flatten()
    })
}

fn for_mass_rows(scenario: &ScenarioModel, bsp: Option<BspIndex>, ai: &AiPicks, mut f: impl FnMut(SubjectRef, RealPoint3d, Option<RealEulerAngles3d>)) {
    for (_, p) in scenario.placements.living().filter(|(_, p)| bsp.is_none_or(|b| p.origin_bsp == Some(b))) {
        f(SubjectRef::of_placement(p), p.position, Some(p.rotation));
    }
    for block in scenario.subjects.blocks.iter().filter(|b| AI_ROWS.contains(&b.row.id)) {
        for e in &block.elements {
            if ai_picked(block.row, e.source, &e.index, ai) {
                f(SubjectRef::element(e.source, block.row.id, e.index), e.position, None);
            }
        }
    }
}

fn in_bsp(scenario: &ScenarioModel, bsp: BspIndex) -> impl Iterator<Item = SubjectRef> + '_ {
    scenario.placements.living().filter(move |(_, p)| {
        // Halo 3 compares the editor binding (0x1404363B0). ODST's
        // duplicate dialog has only been observed to choose two BSPs.
        let source = if scenario.game == GameId::Halo3 { p.editing_bsp } else { p.origin_bsp };
        source == Some(bsp)
    }).map(|(_, p)| SubjectRef::of_placement(p))
}

pub(in crate::app) fn targets_of(level: &ShownLevel, action: &EditAction, clipboard: Option<&ScenarioClipboard>, active_layer: PlacementSource) -> Vec<WriteTarget> {
    let scenario = &level.level.scenario;
    let mut targets = BTreeMap::new();
    let mut add = |target: WriteTarget| { targets.entry(target.source).or_insert(target); };
    let originals = |subjects: &[SubjectRef], copying: bool, to: Option<BspIndex>, add: &mut dyn FnMut(WriteTarget)| {
        let mut lookup = SubjectLookup::of(scenario, subjects.iter().copied());
        for subject in subjects {
            if let Some(target) = lookup.target(subject) {
                if copying && let Some(block) = subject.block_id() {
                    add(copy_target(scenario, Category::of_block(block), to.or_else(|| lookup.editing_bsp(subject)), active_layer, &target.key));
                }
                add(target);
            }
        }
    };
    match action {
        EditAction::Create { kind, .. } | EditAction::DropAtMarkers { kind, .. } => add(new_target(scenario, *kind, active_layer)),
        EditAction::AddPaletteTag { owner, kind, .. } => {
            let target = new_target(scenario, *kind, active_layer);
            if target.key == *owner && scenario.layer(target.source).categories.contains(&Category::of_object(*kind)) {
                add(target);
            }
        }
        EditAction::SetTransforms { edits, .. } => originals(&edits.iter().map(|edit| edit.subject).collect::<Vec<_>>(), false, None, &mut add),
        EditAction::Delete(subjects) | EditAction::Cut(subjects) | EditAction::ApplyTransform(subjects) | EditAction::Rename { targets: subjects, .. } => {
            originals(subjects, false, None, &mut add);
        }
        EditAction::Duplicate(subjects) => originals(subjects, true, None, &mut add),
        EditAction::DuplicateBetweenBsps { from, to } => originals(&in_bsp(scenario, *from).collect::<Vec<_>>(), true, Some(*to), &mut add),
        EditAction::MassTransform { bsp, ai, .. } => {
            let mut subjects = Vec::new();
            for_mass_rows(scenario, *bsp, ai, |subject, _, _| subjects.push(subject));
            originals(&subjects, false, None, &mut add);
        }
        EditAction::Paste { .. } => {
            if let Some(clip) = clipboard.filter(|clip| clip.game == scenario.game) {
                for entry in &clip.entries {
                    if let Some((key, _)) = clip.tag_of(entry) {
                        add(copy_target(scenario, entry.category, paste_bsp(scenario, clip, entry), active_layer, key));
                    }
                }
            }
        }
    }
    if matches!(action, EditAction::Create { .. } | EditAction::DropAtMarkers { .. } | EditAction::Duplicate(_) | EditAction::Paste { .. } |
        EditAction::DuplicateBetweenBsps { .. } | EditAction::Rename { .. }) {
        add(root_target(scenario));
    }
    targets.into_values().collect()
}

/// Scratch copies only for blocks that grow. Joining successive rows sees the
/// palettes and shared lists already appended by the same action.
struct BatchBuilder<'a> {
    docs: &'a EditDocuments<'a>,
    scratch: BTreeMap<PlacementSource, TagFile>,
    ops: BTreeMap<PlacementSource, DeferredOps>,
}

impl<'a> BatchBuilder<'a> {
    fn new(docs: &'a EditDocuments<'a>) -> Self {
        Self { docs, scratch: BTreeMap::new(), ops: BTreeMap::new() }
    }

    fn tag(&self, source: PlacementSource) -> Result<&TagFile, String> {
        self.scratch.get(&source).or_else(|| self.docs.tag(source)).ok_or_else(|| "an edit document is missing".to_owned())
    }

    fn tag_mut(&mut self, source: PlacementSource) -> Result<&mut TagFile, String> {
        let tag = self.docs.tag(source).ok_or("an edit document is missing")?;
        Ok(self.scratch.entry(source).or_insert_with(|| tag.clone()))
    }

    fn ops(&mut self, source: PlacementSource) -> &mut DeferredOps {
        self.ops.entry(source).or_default()
    }

    fn append(&mut self, source: PlacementSource, path: &str, element: TagBlockElement, fields: &[(String, String)], game: GameId) -> Result<u32, String> {
        let tag = self.tag_mut(source)?;
        let at = {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut(path).ok_or_else(|| format!("{path} is not in the destination tag"))?;
            let mut block = field.as_block_mut().ok_or_else(|| format!("{path} is not a block"))?;
            let at = block.len();
            block.paste_element(at, &element).map_err(|err| format!("{path}: {err:?}"))?;
            at
        };
        for (field, input) in fields {
            apply_field_edit_in_game(tag, &format!("{path}[{at}]/{field}"), input, Some(game))?;
        }
        if fields.is_empty() {
            self.queue_append(source, path, at, element);
        } else {
            self.record_append(source, path, at)?;
        }
        u32::try_from(at).map_err(|_| format!("{path}: too many rows"))
    }

    fn record_append(&mut self, source: PlacementSource, path: &str, at: usize) -> Result<(), String> {
        let element = snapshot(self.tag(source)?, path, at).ok_or_else(|| format!("{path}[{at}] could not be copied"))?;
        self.queue_append(source, path, at, element);
        Ok(())
    }

    fn queue_append(&mut self, source: PlacementSource, path: &str, at: usize, element: TagBlockElement) {
        self.ops(source).block_ops.push(BlockOp { path: path.to_owned(), kind: BlockEdit::Paste { at, elements: Arc::from([element]) } });
    }

    fn set_salts(&mut self, target: &WriteTarget, ids: &IdAlloc<'_>, game: GameId) -> Result<(), String> {
        for (role, path, input) in ids.salt_edits() {
            let mut sources = [Some(target.source), None];
            if role == TagRole::Scenario {
                sources = [Some(ROOT), (!target.source.is_scenario() && target.role == role).then_some(target.source)];
            }
            for source in sources.into_iter().flatten() {
                apply_field_edit_in_game(self.tag_mut(source)?, &path, &input, Some(game))?;
                let pending = &mut self.ops(source).pending;
                if let Some(previous) = pending.iter_mut().find(|edit| edit.path == path) {
                    previous.input.clone_from(&input);
                } else {
                    pending.push(PendingFieldEdit { path: path.clone(), input: input.clone() });
                }
            }
        }
        Ok(())
    }

    fn finish(mut self, label: &'static str, message: String, after: SelectionAfter, skipped: Vec<String>) -> Result<EditBatch, String> {
        let steps: Vec<_> = self.docs.rows.iter().filter_map(|(source, key, layout, _)| {
            self.ops.remove(source).filter(|ops| !ops.is_empty()).map(|ops| (key.clone(), *layout, ops))
        }).collect();
        if steps.is_empty() {
            return Err(if skipped.is_empty() { "nothing to change".into() } else { skipped.join("; ") });
        }
        Ok(EditBatch { label, message, after, skipped, steps })
    }
}

pub(in crate::app) fn build(env: &EditEnv<'_>, action: &EditAction) -> Result<EditBatch, String> {
    if action.structural() && let Some(reason) = env.structure_locked {
        return Err(reason.to_owned());
    }
    match action {
        EditAction::SetTransforms { edits, .. } if edits.is_empty() => Err("nothing changed".into()),
        EditAction::SetTransforms { label, edits } => build_transforms(env, label, edits),
        EditAction::Create { kind, palette_index, position, rotation, origin_bsp } => {
            build_create(env, action.label(), *kind, *palette_index, [(*position, *rotation, *origin_bsp)])
        }
        EditAction::AddPaletteTag { owner, kind, input, file } => {
            let scenario = &env.level.level.scenario;
            let target = new_target(scenario, *kind, env.active_layer);
            if target.key != *owner || !scenario.layer(target.source).categories.contains(&Category::of_object(*kind)) {
                return Err("the palette's owner changed".into());
            }
            if file.as_ref().is_some_and(|path| !path.is_file()) {
                return Err(format!("{input}: no such tag in the kit"));
            }
            let mut batch = BatchBuilder::new(&env.documents);
            let tag = batch.tag(target.source)?;
            let (ops, message) = crate::app::model_preview::next::host::sidebar::palettes::palette_drop_ops(tag, env.game, target.role, *kind, input)?;
            if ops.is_empty() {
                return Ok(EditBatch { label: action.label(), message, after: SelectionAfter::Keep, skipped: Vec::new(), steps: Vec::new() });
            }
            *batch.ops(target.source) = ops;
            batch.finish(action.label(), message, SelectionAfter::Keep, Vec::new())
        }
        EditAction::Delete(subjects) | EditAction::Cut(subjects) => build_delete(env, action.label(), subjects),
        EditAction::Duplicate(subjects) => build_duplicate(env, subjects, None),
        EditAction::Paste { at } => build_paste(env, env.clipboard.ok_or("the clipboard is empty")?, *at, None, action.label(), Vec::new()),
        EditAction::ApplyTransform(targets) => build_apply_transform(env, targets),
        EditAction::Rename { targets, scheme } => build_rename(env, targets, scheme),
        EditAction::DropAtMarkers { kind, palette_index, substring } => {
            let needle = substring.to_ascii_lowercase();
            let spots = env.markers.iter().filter(|marker| marker.name.to_ascii_lowercase().contains(&needle)).map(|marker| {
                (marker.position, euler_of_quaternion(marker.rotation), Some(marker.bsp))
            }).collect::<Vec<_>>();
            if spots.is_empty() {
                return Err(format!("no active structure marker's name holds {substring:?}"));
            }
            build_create(env, action.label(), *kind, *palette_index, spots)
        }
        EditAction::MassTransform { op, bsp, ai } => {
            let mut edits = Vec::new();
            for_mass_rows(&env.level.level.scenario, *bsp, ai, |subject, position, rotation| {
                let [x, y, z] = mass_point(*op, position.to_array());
                edits.push(TransformEdit { subject, position: Some(RealPoint3d { x, y, z }), orientation: rotation.and_then(|r| mass_rotation(*op, r)).map(SubjectOrientation::Euler), scale: None });
            });
            if edits.is_empty() {
                return Err("no object or AI point is in what the dialog chose".into());
            }
            build_transforms(env, action.label(), &edits)
        }
        EditAction::DuplicateBetweenBsps { from, to } => {
            if from == to {
                return Err("choose two different BSPs".into());
            }
            let chosen: Vec<_> = in_bsp(&env.level.level.scenario, *from).collect();
            if chosen.is_empty() {
                return Err(format!("no object's origin BSP is {from}"));
            }
            build_duplicate(env, &chosen, Some(*to))
        }
    }
}

fn snapshot(tag: &TagFile, path: &str, index: usize) -> Option<TagBlockElement> {
    tag.root().field_path(path)?.as_block()?.element_snapshot(index)
}

fn block_len(tag: &TagFile, path: &str) -> Option<usize> {
    tag.root().field_path(path)?.as_block().map(|block| block.len())
}

fn build_transforms(env: &EditEnv<'_>, label: &'static str, edits: &[TransformEdit]) -> Result<EditBatch, String> {
    let mut batch = BatchBuilder::new(&env.documents);
    let mut lookup = SubjectLookup::of(&env.level.level.scenario, edits.iter().map(|edit| edit.subject));
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    let mut moved = 0;
    for edit in edits.iter().filter(|edit| seen.insert(edit.subject)) {
        let Some(target) = lookup.target(&edit.subject) else {
            skipped.push(lookup.why_not_written(&edit.subject));
            continue;
        };
        let pending = transform_edits(batch.tag(target.source)?, env.game, target.role, edit, crate::core::format::angles_in_degrees())
            .map_err(|why| format!("{}: {why}", edit.subject.label()))?;
        if !pending.is_empty() {
            moved += 1;
            batch.ops(target.source).pending.extend(pending.into_iter().map(|(path, input)| PendingFieldEdit { path, input }));
        }
    }
    batch.finish(label, format!("{label}: {moved} changed"), SelectionAfter::Keep, skipped)
}

fn build_create(
    env: &EditEnv<'_>, label: &'static str, kind: ObjectType, palette_index: u16,
    places: impl IntoIterator<Item = (RealPoint3d, RealEulerAngles3d, Option<BspIndex>)>,
) -> Result<EditBatch, String> {
    let scenario = &env.level.level.scenario;
    let target = new_target(scenario, kind, env.active_layer);
    let layer = scenario.layer(target.source);
    if !layer.categories.contains(&Category::of_object(kind)) {
        return Err(format!("no writable layer holds {kind:?}"));
    }
    let mut batch = BatchBuilder::new(&env.documents);
    let paths = placement_paths(batch.tag(target.source)?.root().definition(), env.game, kind, target.role).map_err(|error| error.to_string())?;
    if block_len(batch.tag(target.source)?, paths.palette).is_none_or(|len| usize::from(palette_index) >= len) {
        return Err("the selected palette entry is no longer in its owner".into());
    }
    let mut ids = IdAlloc::new(target.key.name.as_str());
    let mut created = Vec::new();
    let mut bsp_numbers = BTreeMap::new();
    for (position, rotation, bsp) in places {
        let unique_id = ids.next(batch.tag(ROOT)?, batch.tag(target.source)?, env.game, kind)?;
        let origin_bsp = match bsp.filter(|_| env.game == GameId::Halo2) {
            Some(bsp) => {
                let own = match bsp_numbers.get(&bsp) {
                    Some(&known) => known,
                    None => {
                        let own = destination_bsp(scenario, &mut batch, &target, bsp)?;
                        bsp_numbers.insert(bsp, own);
                        own
                    }
                };
                Some(own)
            }
            None => None,
        };
        let new = NewPlacement { kind, palette_index, transform: PlacementTransform { position, rotation, scale: None }, unique_id, origin_bsp };
        let element = new_placement_element(batch.tag(target.source)?, env.game, target.role, &new).map_err(|e| e.to_string())?;
        let block_index = batch.append(target.source, paths.block, element, &[], env.game)?;
        created.push(SubjectRef::Placement { source: target.source, kind, block_index });
    }
    batch.set_salts(&target, &ids, env.game)?;
    let message = if label == "Drop objects" {
        format!("Dropped {} objects at markers", created.len())
    } else if let [subject] = created.as_slice() {
        format!("Created {}", subject.label())
    } else {
        format!("Created {} objects", created.len())
    };
    batch.finish(label, message, SelectionAfter::Select(created), Vec::new())
}

fn destination_bsp(scenario: &ScenarioModel, batch: &mut BatchBuilder<'_>, target: &WriteTarget, bsp: BspIndex) -> Result<BspIndex, String> {
    if let Some(own) = scenario.layer(target.source).own_bsp(bsp) {
        return Ok(own);
    }
    let reference = scenario.bsps.get(usize::from(bsp)).and_then(|row| row.structure.as_ref()).ok_or("the selected BSP has no structure reference")?;
    let group = reference.group.ok_or("the selected BSP has no tag group")?;
    let path = BlockNames::RESOURCE.structure_bsps.ok_or("the destination cannot hold BSP references")?;
    let at = {
        let mut root = batch.tag_mut(target.source)?.root_mut();
        let mut field = root.field_path_mut(path).ok_or("the destination has no BSP reference block")?;
        let mut block = field.as_block_mut().ok_or("the destination has no BSP reference block")?;
        let at = block.add_element();
        let mut row = block.element_mut(at).ok_or("could not add the BSP reference")?;
        let mut field = row.field_mut("structure bsp").ok_or("the BSP reference field is missing")?;
        let value = TagReferenceData { group_tag_and_name: Some((group, reference.path.clone())) };
        field.set(TagFieldData::TagReference(value)).map_err(|e| format!("could not set the BSP reference: {e:?}"))?;
        at
    };
    batch.record_append(target.source, path, at)?;
    BspIndex::try_from(at).map_err(|_| "the destination has too many BSP references".to_owned())
}

fn build_delete(env: &EditEnv<'_>, label: &'static str, subjects: &[SubjectRef]) -> Result<EditBatch, String> {
    let mut lookup = SubjectLookup::of(&env.level.level.scenario, subjects.iter().copied());
    let mut batch = BatchBuilder::new(&env.documents);
    let mut groups: BTreeMap<(PlacementSource, String), Vec<(u32, SubjectRef)>> = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    for &subject in subjects.iter().filter(|subject| seen.insert(**subject)) {
        let (Some(target), Some(block), Some(index)) = (lookup.target(&subject), subject.block_id(), subject.element_index()) else {
            skipped.push(lookup.why_not_written(&subject));
            continue;
        };
        let path = block_path(env.game, block, target.role, &index).ok_or_else(|| format!("{}: no writable block", subject.label()))?;
        groups.entry((target.source, path)).or_default().push((index.own(), subject));
    }
    // A child must be removed before an ancestor that can shift its path.
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|((source, path), _)| (*source, std::cmp::Reverse(path.bytes().filter(|&b| b == b'[').count())));
    let mut removed = Vec::new();
    for ((source, path), mut rows) in groups {
        rows.sort_by_key(|&(index, _)| std::cmp::Reverse(index));
        for (index, subject) in rows {
            batch.ops(source).block_ops.push(BlockOp { path: path.clone(), kind: BlockEdit::Delete(index as usize) });
            removed.push(subject);
        }
    }
    batch.finish(label, format!("{label}: {} removed", removed.len()), SelectionAfter::Deleted(removed), skipped)
}

fn build_duplicate(env: &EditEnv<'_>, subjects: &[SubjectRef], to_bsp: Option<BspIndex>) -> Result<EditBatch, String> {
    let scenario = &env.level.level.scenario;
    let (clip, skipped) = clipboard::copy(scenario, |target| env.documents.tag(target.source), subjects);
    let label = if to_bsp.is_some() { "Duplicate between BSPs" } else { "Duplicate" };
    build_paste(env, &clip, None, to_bsp, label, skipped)
}

fn build_paste(env: &EditEnv<'_>, clip: &ScenarioClipboard, at: Option<RealPoint3d>, to_bsp: Option<BspIndex>, label: &'static str, skipped: Vec<String>) -> Result<EditBatch, String> {
    if clip.game != env.game {
        return Err(format!("the clipboard holds {:?} elements; this is a {:?} scenario", clip.game, env.game));
    }
    let scenario = &env.level.level.scenario;
    let offset = at.zip(clip.centre()).map(|(to, from)| [to.x - from.x, to.y - from.y, to.z - from.z]);
    let mut batch = BatchBuilder::new(&env.documents);
    let mut created = Vec::new();
    let mut claimed = HashSet::new();
    let mut allocators = BTreeMap::new();
    let mut mirrored = Vec::new();
    let time = to_bsp.map(|_| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as i64));
    let used_names: HashSet<_> = scenario.placements.living().filter_map(|(_, p)| scenario.object_names.get(usize::from(p.name?)).map(|row| row.name.to_ascii_lowercase())).collect();
    for entry in &clip.entries {
        let (from_key, from_tag) = clip.tag_of(entry).ok_or("the clipboard lost its source tag")?;
        let editing_bsp = to_bsp.or_else(|| paste_bsp(scenario, clip, entry));
        let target = copy_target(scenario, entry.category, editing_bsp, env.active_layer, from_key);
        let layer = scenario.layer(target.source);
        if !layer.categories.contains(&entry.category) {
            return Err(format!("no writable layer holds {:?}", entry.category));
        }
        if let Some(to) = to_bsp
            && entry.category.is_split_by_bsp() && matches!(env.game, GameId::Halo3 | GameId::Halo3Odst)
            && !target.source.is_scenario() && layer.kind != LayerKind::BspLayer(to)
        {
            return Err("add a layer for the BSP in its resource first".into());
        }
        let path = block_path(env.game, entry.block, target.role, &entry.index).ok_or("the destination has no block for the copied element")?;
        let keep_name = label == "Paste" && entry.name.as_ref().is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            !used_names.contains(&name) && claimed.insert(name)
        });
        let ids = allocators.entry(target.source).or_insert_with(|| IdAlloc::new(layer.key.name.as_str()));
        let row = row(env.game, entry.block).ok_or("the game has no layout for the copied element")?;
        let rebind = time.zip(to_bsp).filter(|_| matches!(env.game, GameId::Halo3 | GameId::Halo3Odst));
        let mut fields = if rebind.is_some() {
            Vec::new()
        } else {
            copy_fixups(batch.tag(ROOT)?, batch.tag(target.source)?, env.game, entry.block, ids, keep_name)?
        };
        if let (Some([dx, dy, dz]), Some(field), Some(p)) = (offset, row.position, entry.position) {
            fields.push((field.to_owned(), point_text(RealPoint3d { x: p.x + dx, y: p.y + dy, z: p.z + dz })));
        }
        if let SubjectBlockId::Object(kind) = entry.block {
            let paths = placement_paths(batch.tag(target.source)?.root().definition(), env.game, kind, target.role).map_err(|error| error.to_string())?;
            if let Some((time, to)) = rebind {
                // Rebinding keeps the source salt and replaces the editor BSP
                // and timestamp (Halo 3 Sapien 0x1403ED180).
                let subject = SubjectRef::element(entry.source, entry.block, entry.index);
                let slot = scenario.slot_of(&subject).ok_or("the copied placement is no longer in the scenario")?;
                let salt = (scenario.placements[slot].unique_id & 0x3FFF) as i32;
                let ctx = UniqueIdContext { time, layer_tag_path: layer.key.name.as_str() };
                let base = editor_unique_id(env.game, salt, 0, &ctx).map_err(|error| error.to_string())?;
                let id = base | ((i32::from(to) + 1) << 14);
                fields.push((paths.name.to_owned(), "NONE".into()));
                if let Some(field) = paths.unique_id {
                    fields.push((field.to_owned(), id.to_string()));
                }
                if let Some(field) = paths.id_source {
                    fields.push((field.to_owned(), "editor".into()));
                }
            }
            if entry.category.is_split_by_bsp() && matches!(env.game, GameId::Halo3 | GameId::Halo3Odst)
                && let Some(field) = paths.editing_bound_to_bsp
            {
                fields.push((field.to_owned(), target.editing_bsp.map_or_else(|| "NONE".into(), |bsp| bsp.to_string())));
            }
            if let (Some(to), Some(field)) = (to_bsp, paths.origin_bsp) {
                let own = layer.own_bsp(to).ok_or("the destination tag has no number for that BSP")?;
                fields.push((field.to_owned(), own.to_string()));
            }
        }
        let own = if from_key == &target.key && label != "Paste" {
            batch.append(target.source, &path, entry.element.clone(), &fields, env.game)?
        } else if row.depth() == 1 {
            let mut joined = join_block_rows(from_tag, batch.tag(target.source)?, env.game, entry.block, &[entry.index.own()], keep_name).map_err(|e| e.to_string())?;
            let element = joined.added.pop().filter(|element| element.block == path).ok_or("joining the copy did not produce an element")?;
            for added in joined.added {
                batch.append(target.source, added.block, added.element, &[], env.game)?;
            }
            batch.append(target.source, &path, element.element, &fields, env.game)?
        } else if block_len(batch.tag(target.source)?, &path).is_some() {
            batch.append(target.source, &path, entry.element.clone(), &fields, env.game)?
        } else {
            return Err("a nested element needs its original parent in the destination".into());
        };
        batch.set_salts(&target, ids, env.game)?;
        if keep_name && mirror_names(env.game, target.source, target.role) && let Some(name) = &entry.name {
            mirrored.push(name.clone());
        }
        let mut index = entry.index.as_slice().to_vec();
        *index.last_mut().ok_or("the copied row has no index")? = own;
        created.push(SubjectRef::element(target.source, entry.block, ElementIndex::new(&index)));
    }
    if created.is_empty() && skipped.is_empty() {
        return Err("the clipboard is empty".into());
    }
    if !mirrored.is_empty() {
        let names = BlockNames::SCENARIO.object_names;
        let root_names: HashSet<_> = batch.tag(ROOT)?.root().elements(names).into_iter().map(|row| row.string_id("name").to_ascii_lowercase()).collect();
        let mut added = BTreeMap::new();
        for name in mirrored.into_iter().filter(|name| !root_names.contains(&name.to_ascii_lowercase())) {
            push_name(&mut batch, &mut added, ROOT, names, name)?;
        }
    }
    batch.finish(label, format!("{label}: {} objects", created.len()), SelectionAfter::Select(created), skipped)
}

fn copy_transform(scenario: &ScenarioModel, selection: &[SubjectRef]) -> Result<CopiedTransform, String> {
    let [subject @ SubjectRef::Placement { .. }] = selection else { return Err("select exactly one object".into()) };
    let slot = scenario.slot_of(subject).ok_or("the object is no longer in the scenario")?;
    let placement = &scenario.placements[slot];
    Ok(CopiedTransform {
        game: scenario.game, position: copy_includes_position(scenario.game).then_some(placement.position), rotation: placement.rotation,
    })
}

fn build_apply_transform(env: &EditEnv<'_>, targets: &[SubjectRef]) -> Result<EditBatch, String> {
    let copied = env.copied.ok_or("copy a transform first (Ctrl+K)")?;
    if copied.game != env.game {
        return Err("the copied transform is from another game".into());
    }
    let edits: Vec<_> = targets.iter().filter(|subject| matches!(subject, SubjectRef::Placement { .. })).map(|&subject| {
        TransformEdit { subject, position: copied.position, orientation: Some(SubjectOrientation::Euler(copied.rotation)), scale: None }
    }).collect();
    let mut batch = build_transforms(env, "Apply transform", &edits)?;
    let mut text = String::new();
    let mut seen = HashSet::new();
    let mut lookup = SubjectLookup::of(&env.level.level.scenario, edits.iter().map(|edit| edit.subject));
    for edit in &edits {
        if seen.insert(edit.subject) && lookup.target(&edit.subject).is_some() && let Some(index) = edit.subject.index() {
            let _ = writeln!(text, "applying object orientation to object {index}");
        }
    }
    text.trim_end().clone_into(&mut batch.message);
    Ok(batch)
}

fn name_block(tag: &TagFile, role: TagRole) -> &'static str {
    match role {
        TagRole::Scenario => BlockNames::SCENARIO.object_names,
        TagRole::Resource(_) => {
            let name = BlockNames::RESOURCE.object_names;
            if block_len(tag, name).is_some() { name } else { BlockNames::SCENARIO.object_names }
        }
    }
}

fn mirror_names(game: GameId, source: PlacementSource, role: TagRole) -> bool {
    !source.is_scenario() && matches!(role, TagRole::Resource(_)) && matches!(game, GameId::Halo2 | GameId::HaloReach)
}

fn push_name(batch: &mut BatchBuilder<'_>, new_rows: &mut BTreeMap<PlacementSource, usize>, source: PlacementSource, names: &str, input: String) -> Result<usize, String> {
    let len = block_len(batch.tag(source)?, names).ok_or("the tag has no object names block")?;
    let already_added = new_rows.entry(source).or_default();
    let at = len + *already_added;
    *already_added += 1;
    batch.ops(source).block_ops.push(BlockOp { path: names.to_owned(), kind: BlockEdit::GrowAndSet {
        len: at + 1, index: at, field: "name".into(), input, fill: None,
    } });
    Ok(at)
}

fn build_rename(env: &EditEnv<'_>, targets: &[SubjectRef], scheme: &RenameScheme) -> Result<EditBatch, String> {
    let scenario = &env.level.level.scenario;
    let mut lookup = SubjectLookup::of(scenario, targets.iter().copied());
    let mut batch = BatchBuilder::new(&env.documents);
    let mut seen = HashSet::new();
    let mut skipped = Vec::new();
    let mut added = BTreeMap::<PlacementSource, usize>::new();
    let mut renamed = 0;
    for subject in targets.iter().filter(|subject| seen.insert(**subject)) {
        let SubjectRef::Placement { kind, block_index, .. } = *subject else { continue };
        let Some(target) = lookup.target(subject) else {
            skipped.push(lookup.why_not_written(subject));
            continue;
        };
        let tag = batch.tag(target.source)?;
        let paths = placement_paths(tag.root().definition(), env.game, kind, target.role).map_err(|e| e.to_string())?;
        let mut names = name_block(tag, target.role);
        let mut source = target.source;
        if block_len(tag, names).is_none() {
            source = ROOT;
            names = BlockNames::SCENARIO.object_names;
        }
        let new_name = scheme.apply(lookup.object_name(subject).unwrap_or_default(), renamed);
        let name = tag.root().field_path(&paths.field_path(block_index, paths.name)).and_then(|field| field.value()).and_then(|value| value.block_index());
        let len = block_len(batch.tag(source)?, names).ok_or("the tag has no object names block")?;
        if mirror_names(env.game, source, target.role) {
            // Halo 2 merges both lists by name and type (0x5EABA0);
            // Reach also keeps the scenario's merged names.
            let merged = lookup.placement(subject).and_then(|placement| placement.name);
            let root_name = merged.and_then(|name| scenario.layer(ROOT).own_name(name));
            let root_block = BlockNames::SCENARIO.object_names;
            if let Some(index) = root_name {
                batch.ops(ROOT).pending.push(PendingFieldEdit { path: format!("{root_block}[{index}]/name"), input: new_name.clone() });
            } else {
                push_name(&mut batch, &mut added, ROOT, root_block, new_name.clone())?;
            }
        }
        if let Some(n) = name.filter(|&n| n >= 0 && (n as usize) < len) {
            batch.ops(source).pending.push(PendingFieldEdit { path: format!("{names}[{n}]/name"), input: new_name });
        } else {
            let at = push_name(&mut batch, &mut added, source, names, new_name)?;
            let len = block_len(batch.tag(target.source)?, paths.block).ok_or("the tag has no placement block")?;
            batch.ops(target.source).block_ops.push(BlockOp { path: paths.block.to_owned(), kind: BlockEdit::GrowAndSet {
                len, index: block_index as usize, field: paths.name.to_owned(), input: at.to_string(), fill: None,
            } });
        }
        renamed += 1;
    }
    batch.finish("Rename objects", format!("Renamed {renamed} objects"), SelectionAfter::Keep, skipped)
}

fn ai_picked(row: &SubjectBlock, source: PlacementSource, index: &ElementIndex, ai: &AiPicks) -> bool {
    row.block.iter().zip(index.as_slice()).any(|(hop, &i)| {
        let hop = hop.rsplit('/').next().unwrap_or_default();
        let key = (source, i);
        (hop.eq_ignore_ascii_case("zones") && ai.zones.contains(&key))
            || (hop.eq_ignore_ascii_case("point sets") && ai.point_sets.contains(&key))
            || (hop.eq_ignore_ascii_case("squads") && ai.squads.contains(&key))
    })
}

const AI_ROWS: [SubjectBlockId; 4] =
    [SubjectBlockId::FiringPosition, SubjectBlockId::ScriptPoint, SubjectBlockId::SquadSpawnPoint, SubjectBlockId::SquadStartingLocation];

/// What a menu item, a shortcut or the context menu asks for; resolved
/// against the tab's selection when it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditCommand {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    CopyTransform,
    ApplyTransform,
    /// Opens Reset object Z…
    ResetZ,
    /// Reset object Z with the dialog's last values (`End`).
    ResetZAgain,
    SnapToNormal,
    /// Opens a Scenario dialog.
    Open(DialogKind),
}

/// The Edit and Scenario dialogs (the toolbar draws them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogKind {
    ResetZ,
    DropAtMarkers,
    Rename,
    Translate,
    Rotate,
    Mirror,
    DuplicateBetweenBsps,
}

impl EditCommand {
    /// Its menu label.
    pub fn label(self) -> &'static str {
        match self {
            EditCommand::Cut => "Cut",
            EditCommand::Copy => "Copy",
            EditCommand::Paste => "Paste",
            EditCommand::Duplicate => "Duplicate",
            EditCommand::Delete => "Delete",
            EditCommand::CopyTransform => "Copy transform",
            EditCommand::ApplyTransform => "Apply transform",
            EditCommand::ResetZ => "Reset object Z…",
            EditCommand::ResetZAgain => "Drop to ground",
            EditCommand::SnapToNormal => "Snap to normal",
            EditCommand::Open(DialogKind::ResetZ) => "Reset object Z…",
            EditCommand::Open(DialogKind::DropAtMarkers) => "Drop objects at markers…",
            EditCommand::Open(DialogKind::Rename) => "Rename selected objects…",
            EditCommand::Open(DialogKind::Translate) => "Translate…",
            EditCommand::Open(DialogKind::Rotate) => "Rotate…",
            EditCommand::Open(DialogKind::Mirror) => "Mirror…",
            EditCommand::Open(DialogKind::DuplicateBetweenBsps) => "Duplicate objects between BSPs…",
        }
    }

    /// Whether `game`'s Sapien has it: copy/apply transform and
    /// reset Z from Halo 2 on; drop objects in Halo CE and Halo 2; rename and
    /// the mass transforms in ODST, Reach and Halo 4 (H2AMP is Halo 4's
    /// Sapien); duplicate between BSPs only in ODST's menu. The rest in every
    /// game.
    pub fn offered(self, game: Option<GameId>) -> bool {
        let Some(game) = game else { return false };
        let h2_on = game != GameId::HaloCe;
        let od_on = matches!(game, GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp);
        match self {
            EditCommand::CopyTransform | EditCommand::ApplyTransform | EditCommand::ResetZ | EditCommand::Open(DialogKind::ResetZ) => h2_on,
            EditCommand::Open(DialogKind::DropAtMarkers) => matches!(game, GameId::HaloCe | GameId::Halo2),
            EditCommand::Open(DialogKind::Rename | DialogKind::Translate | DialogKind::Rotate | DialogKind::Mirror) => od_on,
            EditCommand::Open(DialogKind::DuplicateBetweenBsps) => game == GameId::Halo3Odst,
            _ => true,
        }
    }

    /// Whether it changes block counts.
    pub fn structural(self) -> bool {
        matches!(
            self,
            EditCommand::Cut
                | EditCommand::Paste
                | EditCommand::Duplicate
                | EditCommand::Delete
                | EditCommand::Open(DialogKind::DropAtMarkers | DialogKind::DuplicateBetweenBsps)
        )
    }
}

/// One edit shortcut.
#[derive(Clone, Copy, Debug)]
pub struct EditBinding {
    pub command: EditCommand,
    pub chord: Chord,
}

const fn chord(key: egui::Key, command: bool, alt: bool, shift: bool) -> Chord {
    Chord { key, command, alt, shift: Some(shift) }
}

/// The edit shortcuts the viewport answers while it has the keyboard, each
/// with what Sapien binds (its Ctrl is Cmd on macOS, Ctrl elsewhere). Cut, Copy and
/// Paste also arrive as egui's clipboard events ([`read_shortcuts`]).
/// None collides with the camera bindings (`input::bindings::KEY_BINDINGS`).
pub const EDIT_BINDINGS: &[EditBinding] = &[
    EditBinding { command: EditCommand::Delete, chord: chord(egui::Key::Delete, false, false, false) }, // Sapien: "Delete (all)"
    EditBinding { command: EditCommand::Delete, chord: chord(egui::Key::Backspace, false, false, false) }, // Sapien: "Delete (all); a Mac laptop has no Delete key"
    EditBinding { command: EditCommand::Cut, chord: chord(egui::Key::Delete, false, false, true) }, // Sapien: "Shift+Del cut (CE hierarchy)"
    EditBinding { command: EditCommand::Cut, chord: chord(egui::Key::X, true, false, false) }, // Sapien: "Ctrl+X (CE, R, H4)"
    EditBinding { command: EditCommand::Copy, chord: chord(egui::Key::C, true, false, false) }, // Sapien: "Ctrl+C (CE, R, H4)"
    EditBinding { command: EditCommand::Paste, chord: chord(egui::Key::V, true, false, false) }, // Sapien: "Ctrl+V (CE, R, H4)"
    EditBinding { command: EditCommand::Duplicate, chord: chord(egui::Key::D, true, false, true) }, // Sapien: "Duplicate (OD+ menu); owner: Cmd/Ctrl+Shift+D"
    EditBinding { command: EditCommand::Open(DialogKind::DropAtMarkers), chord: chord(egui::Key::D, true, false, false) }, // Sapien: "Ctrl+D drop objects (CE, H2)"
    EditBinding { command: EditCommand::CopyTransform, chord: chord(egui::Key::K, true, false, false) }, // Sapien: "Ctrl+K (H2+)"
    EditBinding { command: EditCommand::ApplyTransform, chord: chord(egui::Key::L, true, false, false) }, // Sapien: "Ctrl+L (H2+)"
    EditBinding { command: EditCommand::ResetZ, chord: chord(egui::Key::Z, true, true, false) }, // Sapien: "Ctrl+Alt+Z (H2+)"
    EditBinding { command: EditCommand::ResetZAgain, chord: chord(egui::Key::End, false, false, false) }, // Sapien: "– (Baboon: End drops to ground)"
    EditBinding { command: EditCommand::SnapToNormal, chord: chord(egui::Key::N, false, false, false) }, // Sapien: "N (CE)"
];

/// The edit command a press runs in `game`, if any.
pub fn command_for(key: egui::Key, modifiers: egui::Modifiers, game: Option<GameId>) -> Option<EditCommand> {
    EDIT_BINDINGS.iter().find(|b| b.chord.matches(key, modifiers) && b.command.offered(game)).map(|b| b.command)
}

/// The edit shortcuts and clipboard events of this frame, when the level
/// view has the keyboard (the pointer over it, or it focused, and no text
/// field taking keys): each is taken out of the frame's events and queued.
/// The panel calls it after the view's own input (lead line).
pub fn read_shortcuts(ctx: &egui::Context, response: &egui::Response, edits: &mut EditRequests, game: Option<GameId>) {
    if ctx.egui_wants_keyboard_input() || !(response.hovered() || response.has_focus()) {
        return;
    }
    let commands = ctx.input_mut(|input| take_commands(&mut input.events, game));
    for command in commands {
        edits.command(command);
    }
}

/// The edit commands in `events`, removed from them (a command once, however
/// many events ask for it: Cmd+C arrives as a copy event and may also as a
/// key).
pub fn take_commands(events: &mut Vec<egui::Event>, game: Option<GameId>) -> Vec<EditCommand> {
    let mut out = Vec::new();
    events.retain(|event| {
        let command = match event {
            egui::Event::Copy => Some(EditCommand::Copy),
            egui::Event::Cut => Some(EditCommand::Cut),
            egui::Event::Paste(_) => Some(EditCommand::Paste),
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => command_for(*key, *modifiers, game),
            _ => None,
        };
        match command {
            Some(command) => {
                if !out.contains(&command) {
                    out.push(command);
                }
                false
            }
            None => true,
        }
    });
    out
}

/// A tool request whose collision queries answer it with
/// [`EditAction::SetTransforms`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolRequest {
    ResetZ(ResetZParams),
    SnapToNormal,
}

/// Which way Reset object Z looks for ground: Halo 2 / Halo 3 / ODST offer
/// both and down, Reach and Halo 4 both, up and down (dialog 20022/20024,
/// `halo2.md`, `halo3odst.md`, `haloreach.md` §2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResetZDirection {
    Both,
    #[default]
    Down,
    Up,
}

impl ResetZDirection {
    /// The directions `game`'s dialog lists, in its order.
    pub fn offered(game: Option<GameId>) -> &'static [ResetZDirection] {
        match game {
            Some(GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp) => &[ResetZDirection::Both, ResetZDirection::Up, ResetZDirection::Down],
            Some(GameId::HaloCe | GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst | GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest) | None => {
                &[ResetZDirection::Both, ResetZDirection::Down]
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ResetZDirection::Both => "both",
            ResetZDirection::Down => "down",
            ResetZDirection::Up => "up",
        }
    }
}

/// Reset object Z's values. Sapien's defaults are not in the census.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResetZParams {
    pub max_distance: f32,
    pub direction: ResetZDirection,
}

impl Default for ResetZParams {
    fn default() -> Self {
        ResetZParams { max_distance: 10.0, direction: ResetZDirection::Down }
    }
}

#[derive(Debug, Clone)]
enum Pending {
    Action(EditAction),
    Command(EditCommand),
    Waiting { edit: WaitingEdit, since: f64 },
}

#[derive(Debug, Clone)]
enum WaitingEdit {
    Action { action: EditAction, clipboard: Option<Arc<ScenarioClipboard>>, active: PlacementSource },
    Copy(Vec<SubjectRef>),
}

const DOCUMENT_WAIT_SECONDS: f64 = 20.0;

struct NewSelection {
    root: TagKey,
    generation: u64,
    rows: Vec<(TagKey, SubjectRef)>,
    layouts: Vec<(TagKey, LayoutStamp)>,
}

#[derive(Default)]
pub(in crate::app) struct EditRequests {
    queue: VecDeque<Pending>,
    dialog: Option<DialogKind>,
    tool: Option<ToolRequest>,
    reset_z: ResetZParams,
    copied: Option<CopiedTransform>,
    selection: Option<NewSelection>,
}

impl EditRequests {
    pub(in crate::app) fn request(&mut self, action: EditAction) {
        self.queue.push_back(Pending::Action(action));
    }

    pub(in crate::app) fn command(&mut self, command: EditCommand) {
        self.queue.push_back(Pending::Command(command));
    }

    pub(in crate::app) fn has_pending(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(in crate::app) fn discard_stale(&mut self) -> bool {
        let pending = !self.queue.is_empty() || self.tool.is_some() || self.dialog.is_some();
        self.queue.clear();
        self.tool = None;
        self.dialog = None;
        pending
    }

    pub(in crate::app) fn dialog(&mut self, kind: DialogKind) {
        self.dialog = Some(kind);
    }

    pub(in crate::app) fn take_dialog(&mut self) -> Option<DialogKind> {
        self.dialog.take()
    }

    pub(in crate::app) fn tool(&mut self, request: ToolRequest) {
        if let ToolRequest::ResetZ(params) = request {
            self.reset_z = params;
        }
        self.tool = Some(request);
    }

    pub(in crate::app) fn take_tool(&mut self) -> Option<ToolRequest> {
        self.tool.take()
    }

    pub(in crate::app) fn reset_z(&self) -> ResetZParams {
        self.reset_z
    }

    pub(in crate::app) fn copied(&self) -> Option<CopiedTransform> {
        self.copied
    }

    #[cfg(test)]
    pub(in crate::app) fn take_queued_actions(&mut self) -> Vec<EditAction> {
        self.queue.drain(..).filter_map(|pending| match pending {
            Pending::Action(action) | Pending::Waiting { edit: WaitingEdit::Action { action, .. }, .. } => Some(action),
            Pending::Command(_) | Pending::Waiting { edit: WaitingEdit::Copy(_), .. } => None,
        }).collect()
    }
}

/// Run at most one queued request before drawing the level.
pub(in crate::app) fn flush(cx: &mut CardCx<'_, '_>) {
    if let Some(shown) = cx.tab.live.shown() {
        cx.tab.palettes.follow_owner(&shown.level.scenario, cx.tab.editor.active_layer);
    }
    finish_selection(cx);
    match cx.tab.edits.queue.pop_front() {
        Some(Pending::Action(action)) => { let _ = run(cx, action); }
        Some(Pending::Waiting { edit, since }) => { let _ = attempt(cx, edit, Some(since)); }
        Some(Pending::Command(command)) => run_command(cx, command),
        None => {}
    }
}

pub(in crate::app) fn run(cx: &mut CardCx<'_, '_>, action: EditAction) -> Result<(), String> {
    let clipboard = matches!(action, EditAction::Paste { .. }).then(|| clipboard::get(&cx.ctx)).flatten();
    let active = cx.tab.editor.active_layer;
    attempt(cx, WaitingEdit::Action { action, clipboard, active }, None)
}

fn attempt(cx: &mut CardCx<'_, '_>, work: WaitingEdit, since: Option<f64>) -> Result<(), String> {
    let settling = matches!(&work, WaitingEdit::Action { action: EditAction::SetTransforms { .. }, .. });
    let result = attempt_edit(cx, work, since);
    if settling && result.is_err() && let Some(shown) = &mut cx.tab.shown {
        cx.tab.live.cancel_drag(shown);
    }
    result
}

fn attempt_edit(cx: &mut CardCx<'_, '_>, work: WaitingEdit, since: Option<f64>) -> Result<(), String> {
    let label = match &work {
        WaitingEdit::Action { action, .. } => action.label(),
        WaitingEdit::Copy(_) => "Copy",
    };
    let Some(shown) = cx.tab.live.shown().cloned() else { return refuse(cx, label, "the level is not ready".into()) };
    let scenario = &shown.level.scenario;
    let Some(edit) = cx.edit.as_deref() else { return refuse(cx, label, "the tab has no editor".into()) };
    if let WaitingEdit::Action { action, .. } = &work {
        if !edit.editable {
            return refuse(cx, label, "the kit is read-only".into());
        }
        if action.structural() && edit.structure_locked {
            return refuse(cx, label, STRUCTURE_LOCKED.into());
        }
    }
    let Some(open) = edit.open_tags else { return refuse(cx, label, "the tab has no document lookup".into()) };
    let structure_locked = edit.structure_locked.then_some(STRUCTURE_LOCKED);
    let targets = match &work {
        WaitingEdit::Action { action, clipboard, active } => targets_of(&shown, action, clipboard.as_deref(), *active),
        WaitingEdit::Copy(subjects) => {
            let mut lookup = SubjectLookup::of(scenario, subjects.iter().copied());
            subjects.iter().filter_map(|subject| lookup.target(subject)).collect()
        }
    };
    let documents = match EditDocuments::of(scenario, &targets, open) {
        Ok(documents) => documents,
        Err(missing) => {
            let now = cx.ctx.input(|input| input.time);
            if since.is_some_and(|since| now - since >= DOCUMENT_WAIT_SECONDS) {
                let names = missing.iter().map(|key| key.name.as_str()).collect::<Vec<_>>().join(", ");
                return refuse(cx, label, format!("could not open the required documents: {names}"));
            }
            if since.is_none() && let Some(edit) = cx.edit.as_deref_mut() {
                edit.out.hold_documents.extend(missing);
            }
            cx.tab.edits.queue.push_front(Pending::Waiting { edit: work, since: since.unwrap_or(now) });
            return Ok(());
        }
    };
    match work {
        WaitingEdit::Copy(subjects) => {
            let (clip, skipped) = clipboard::copy(scenario, |target| documents.tag(target.source), &subjects);
            for why in skipped {
                cx.log(LogLevel::Warning, format!("Copy: {why}"));
            }
            if clip.entries.is_empty() {
                return refuse(cx, label, "nothing to copy".into());
            }
            cx.log(LogLevel::Info, format!("Copied {}", clip.entries.len()));
            clipboard::set(&cx.ctx, clip);
            Ok(())
        }
        WaitingEdit::Action { action, clipboard, active } => {
            let markers = if matches!(action, EditAction::DropAtMarkers { .. }) { markers_of(&shown) } else { Vec::new() };
            let env = EditEnv {
                level: &shown, documents, game: scenario.game, structure_locked,
                clipboard: clipboard.as_deref(), copied: cx.tab.edits.copied(), markers: &markers, active_layer: active,
            };
            let batch = match build(&env, &action) {
                Ok(batch) => batch,
                Err(why) => return refuse(cx, label, why),
            };
            let cut = if let (EditAction::Cut(subjects), SelectionAfter::Deleted(removed)) = (&action, &batch.after) {
                let deleted: HashSet<_> = removed.iter().copied().collect();
                let ordered: Vec<_> = subjects.iter().filter(|subject| deleted.contains(*subject)).copied().collect();
                let (clip, missed) = clipboard::copy(scenario, |target| env.documents.tag(target.source), &ordered);
                if !missed.is_empty() {
                    return refuse(cx, label, missed.join("; "));
                }
                Some(clip)
            } else {
                None
            };
            submit(cx, batch)?;
            if let Some(clip) = cut {
                clipboard::set(&cx.ctx, clip);
            }
            Ok(())
        }
    }
}

pub(in crate::app) fn run_command(cx: &mut CardCx<'_, '_>, command: EditCommand) {
    if !command.offered(cx.game()) {
        return;
    }
    let selected = || cx.tab.editor.selection.subjects().to_vec();
    let action = match command {
        EditCommand::Copy => {
            let subjects = selected();
            let _ = attempt(cx, WaitingEdit::Copy(subjects), None);
            return;
        }
        EditCommand::CopyTransform => {
            let result = cx.tab.live.shown().ok_or_else(|| "the level is not ready".to_owned())
                .and_then(|shown| copy_transform(&shown.level.scenario, cx.tab.editor.selection.subjects()));
            match result {
                Ok(copied) => {
                    cx.tab.edits.copied = Some(copied);
                    cx.log(LogLevel::Info, "copied object orientation");
                }
                Err(why) => cx.log(LogLevel::Warning, format!("Copy transform: {why}")),
            }
            return;
        }
        EditCommand::Cut => EditAction::Cut(selected()),
        EditCommand::Paste => EditAction::Paste { at: None },
        EditCommand::Duplicate => EditAction::Duplicate(selected()),
        EditCommand::Delete => EditAction::Delete(selected()),
        EditCommand::ApplyTransform => EditAction::ApplyTransform(selected()),
        EditCommand::ResetZ | EditCommand::Open(DialogKind::ResetZ) => {
            cx.tab.edits.dialog(DialogKind::ResetZ);
            return;
        }
        EditCommand::ResetZAgain => {
            let params = cx.tab.edits.reset_z();
            cx.tab.edits.tool(ToolRequest::ResetZ(params));
            return;
        }
        EditCommand::SnapToNormal => {
            cx.tab.edits.tool(ToolRequest::SnapToNormal);
            return;
        }
        EditCommand::Open(kind) => {
            cx.tab.edits.dialog(kind);
            return;
        }
    };
    let _ = run(cx, action);
}

/// Why nothing at all can be written. `None`: something can.
pub(in crate::app) fn why_not_editable(edit: Option<&FieldEditContext<'_>>) -> Option<&'static str> {
    match edit {
        None => Some("the tab has no editor"),
        Some(edit) => (!edit.editable).then_some("the kit is read-only"),
    }
}

pub(in crate::app) fn why_refused(cx: &CardCx<'_, '_>, subjects: &[SubjectRef], structural: bool) -> Option<String> {
    let edit = cx.edit.as_deref();
    if let Some(why) = why_not_editable(edit) {
        return Some(why.into());
    }
    if structural && edit.is_some_and(|edit| edit.structure_locked) {
        return Some(STRUCTURE_LOCKED.into());
    }
    if subjects.is_empty() {
        return None;
    }
    let shown = cx.tab.live.shown()?;
    if let Some(has_target) = cx.facts.has_target(subjects) {
        return (!has_target).then(|| "none of these rows has a writable owner".into());
    }
    let mut lookup = SubjectLookup::of(&shown.level.scenario, subjects.iter().copied());
    (!subjects.iter().any(|subject| lookup.target(subject).is_some())).then(|| "none of these rows has a writable owner".into())
}

fn refuse(cx: &mut CardCx<'_, '_>, label: &str, why: String) -> Result<(), String> {
    cx.log(LogLevel::Warning, format!("{label}: {why}"));
    Err(why)
}

pub(in crate::app) fn submit_ops(cx: &mut CardCx<'_, '_>, label: &'static str, source: PlacementSource, ops: DeferredOps) -> Result<(), String> {
    if ops.is_empty() {
        return Ok(());
    }
    let Some(shown) = cx.tab.live.shown() else { return refuse(cx, label, "the level is not ready".into()) };
    let Some(layer) = shown.level.scenario.layers.get(source.layer()) else { return refuse(cx, label, "the layer no longer exists".into()) };
    let key = layer.key.clone();
    let Some(doc) = cx.edit.as_deref().and_then(|edit| open_document(edit.open_tags?, &key)) else {
        return refuse(cx, label, format!("{} is not open", key.name));
    };
    let steps = vec![(key, doc.layout, ops)];
    submit(cx, EditBatch { label, message: String::new(), after: SelectionAfter::Keep, skipped: Vec::new(), steps })
}

pub(in crate::app) fn submit(cx: &mut CardCx<'_, '_>, batch: EditBatch) -> Result<(), String> {
    let EditBatch { label, message, after, skipped, steps } = batch;
    let Some(edit) = cx.edit.as_deref_mut() else { return refuse(cx, label, "the tab has no editor".into()) };
    if !edit.editable {
        return refuse(cx, label, "the kit is read-only".into());
    }
    if steps.is_empty() {
        if !message.is_empty() {
            cx.log(LogLevel::Info, message);
        }
        return Ok(());
    }
    if let SelectionAfter::Select(rows) = after && let Some(shown) = cx.tab.live.shown() {
        let scenario = &shown.level.scenario;
        let rows = rows.into_iter().filter_map(|subject| {
            Some((scenario.layers.get(subject.source()?.layer())?.key.clone(), subject))
        }).collect();
        let layouts = steps.iter().filter(|(_, _, ops)| !ops.block_ops.is_empty()).map(|(key, layout, _)| (key.clone(), *layout)).collect();
        cx.tab.edits.selection = Some(NewSelection { root: scenario.layer(ROOT).key.clone(), generation: shown.generation, rows, layouts });
    }
    edit.out.labelled_steps.push(LabelledStep { label, documents: steps, own: DeferredOps::default() });
    for why in skipped {
        cx.log(LogLevel::Warning, format!("{label}: {why}"));
    }
    if !message.is_empty() {
        cx.log(LogLevel::Info, message);
    }
    Ok(())
}

/// Select appended rows only once the document step and live follow have
/// taken effect. A rejected step does not move selection or history.
fn finish_selection(cx: &mut CardCx<'_, '_>) {
    let Some(pending) = cx.tab.edits.selection.take() else { return };
    let Some(shown) = cx.tab.live.shown() else { return };
    let scenario = &shown.level.scenario;
    if scenario.layer(ROOT).key != pending.root {
        return;
    }
    let Some(open) = cx.edit.as_deref().and_then(|edit| edit.open_tags) else { return };
    if !pending.layouts.iter().all(|(key, layout)| {
        open_document(open, key).is_some_and(|doc| {
            doc.layout.document == layout.document && doc.layout.revision == layout.revision + 1
        })
    }) {
        return;
    }
    if shown.generation == pending.generation {
        cx.tab.edits.selection = Some(pending);
        return;
    }
    let rows: Vec<_> = pending.rows.into_iter().filter_map(|(key, subject)| {
        let layer = scenario.layer_of(&key)?;
        Some(SubjectRef::element(layer.source, subject.block_id()?, subject.element_index()?))
    }).collect();
    let lookup = SubjectLookup::of(scenario, rows.iter().copied());
    if !rows.is_empty() && rows.iter().all(|subject| lookup.is_there(subject)) {
        cx.tab.editor.select(Selection::from_subjects(rows));
        cx.tab.hierarchy.follow(scenario.game, &cx.tab.editor.selection);
    }
}

pub(in crate::app) fn palettes(shown: &ShownLevel, active_layer: PlacementSource) -> Vec<(ObjectType, Vec<String>)> {
    let scenario = &shown.level.scenario;
    rows_for(scenario.game).filter_map(|row| {
        let SubjectBlockId::Object(kind) = row.id else { return None };
        row.palette?;
        let target = new_target(scenario, kind, active_layer);
        let names = scenario.palettes.get(target.source, kind).iter().map(|tag| tag.as_ref().map_or_else(|| "NONE".to_owned(), |tag| tag.path.clone())).collect();
        Some((kind, names))
    }).collect()
}

/// How many structure markers' names hold `substring`.
pub fn markers_matching(markers: &[MarkerSpot], substring: &str) -> usize {
    let needle = substring.to_ascii_lowercase();
    markers.iter().filter(|m| m.name.to_ascii_lowercase().contains(&needle)).count()
}

/// The view's context-menu edit items. Paste here centers the copies on the
/// point under the menu.
pub fn context_menu_items(ui: &mut egui::Ui, edits: &mut EditRequests, selection: &Selection, game: Option<GameId>, hit_point: Option<[f32; 3]>) {
    let ctx = ui.ctx().clone();
    let any = !selection.is_empty();
    let clip = clipboard::get(&ctx).is_some_and(|c| Some(c.game) == game);
    let item = |ui: &mut egui::Ui, label: &str, enabled: bool| ui.add_enabled(enabled, egui::Button::new(label)).clicked();
    for command in [EditCommand::Cut, EditCommand::Copy] {
        if item(ui, command.label(), any) {
            edits.command(command);
            crate::app::ui_kit::button_icons::close_menu(ui);
        }
    }
    if item(ui, "Paste here", clip && hit_point.is_some()) {
        let at = hit_point.map(|p| RealPoint3d { x: p[0], y: p[1], z: p[2] });
        edits.request(EditAction::Paste { at });
        crate::app::ui_kit::button_icons::close_menu(ui);
    }
    for command in [
        EditCommand::Duplicate,
        EditCommand::Delete,
        EditCommand::CopyTransform,
        EditCommand::ApplyTransform,
        EditCommand::ResetZAgain,
        EditCommand::SnapToNormal,
        EditCommand::Open(DialogKind::Rename),
    ] {
        if command.offered(game) && item(ui, command.label(), any) {
            edits.command(command);
            crate::app::ui_kit::button_icons::close_menu(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_picking_placements::PlacementIndex;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_zone_state::{LevelInputs, LoadedLevel};
    use blam_sim::tag_files::test_kits::documents;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::TagDocument;
    use crate::core::document::apply::apply_deferred_ops;

    const GAME: GameId = GameId::Halo3;
    const SCENARIO: &str = "levels\\test\\edit";
    const RESOURCE: &str = "levels\\test\\edit_scenery";

    struct Open<'a> {
        scenario: &'a TagDocument,
        resource: Option<&'a TagDocument>,
    }

    impl OpenTagLookup for Open<'_> {
        fn open_tag(&self, group: u32, path: &str) -> Option<&TagFile> {
            self.open_document(group_tag_to_extension(group)?, path).map(|document| document.tag)
        }

        fn open_document(&self, extension: &str, path: &str) -> Option<OpenDocument<'_>> {
            let doc = match (extension, path) {
                ("scenario", SCENARIO) => self.scenario,
                ("scenario_scenery_resource", RESOURCE) => self.resource?,
                _ => return None,
            };
            Some(OpenDocument { key: path.into(), tag: doc.tag(), revision: (doc.id, 0), layout: doc.layout_stamp() })
        }
    }

    fn add(tag: &mut TagFile, path: &str) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(path).expect("fixture field");
        field.as_block_mut().expect("fixture block").add_element();
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        tag.root_mut().field_path_mut(path).expect("fixture field").set(value).expect("fixture value");
    }

    fn point(x: f32) -> RealPoint3d {
        RealPoint3d { x, y: 0.0, z: 0.0 }
    }

    fn scenery(block_index: u32) -> SubjectRef {
        SubjectRef::Placement { source: PlacementSource::Merged(0), kind: ObjectType::Scenery, block_index }
    }

    fn split_level() -> (ShownLevel, TagDocument, TagDocument) {
        let definitions = locate_definitions_root().join(GAME.as_str());
        let mut scenario = TagFile::new(definitions.join("scenario.json")).expect("scenario layout");
        add(&mut scenario, "scenery"); // The game replaces this row.
        add(&mut scenario, "weapons");
        add(&mut scenario, "scenario resources");
        add(&mut scenario, "scenario resources[0]/new split resources");
        set(&mut scenario, "scenario resources[0]/new split resources[0]/scenery resource", TagFieldData::TagReference(TagReferenceData {
            group_tag_and_name: Some((u32::from_be_bytes(*b"*cen"), RESOURCE.into())),
        }));
        let mut resource = TagFile::new(definitions.join("scenario_scenery_resource.json")).expect("resource layout");
        let paths = placement_paths(resource.root().definition(), GAME, ObjectType::Scenery, TagRole::Resource("scenario_scenery_resource")).expect("scenery paths");
        add(&mut resource, paths.palette);
        for i in 0..6 {
            add(&mut resource, paths.block);
            set(&mut resource, &paths.field_path(i, paths.position), TagFieldData::RealPoint3d(point(i as f32)));
            set(&mut resource, &paths.field_path(i, paths.type_index), TagFieldData::ShortBlockIndex(0));
        }
        let kit = documents(GAME, vec![(b"scnr", SCENARIO, scenario.clone()), (b"*cen", RESOURCE, resource.clone())]);
        let level = LoadedLevel::load(&kit.tags(), &LevelInputs {
            scenario: SCENARIO, selection: None, creation: CreationOptions::default(), previous: None, threads: 1,
        }).expect("level with no active BSPs");
        (ShownLevel { level: Arc::new(level), index: Arc::new(PlacementIndex::default()), generation: 1 }, TagDocument::clean(scenario), TagDocument::clean(resource))
    }

    fn build_for(shown: &ShownLevel, open: &Open<'_>, action: &EditAction) -> Result<EditBatch, String> {
        let targets = targets_of(shown, action, None, ROOT);
        let docs = EditDocuments::of(&shown.level.scenario, &targets, open).map_err(|missing| format!("{missing:?}"))?;
        build(&EditEnv {
            level: shown, documents: docs, game: GAME, structure_locked: None,
            clipboard: None, copied: None, markers: &[], active_layer: ROOT,
        }, action)
    }

    fn apply(doc: &mut TagDocument, mut ops: DeferredOps, label: &'static str) {
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(GAME), false));
        let result = apply_deferred_ops(doc, ops, label, Some(GAME));
        assert!(result.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", result.status);
    }

    #[test]
    fn mixed_move_waits_for_both_owners_and_builds_one_ordered_batch() {
        let (shown, scenario, resource) = split_level();
        let weapon = SubjectRef::Placement { source: ROOT, kind: ObjectType::Weapon, block_index: 0 };
        let action = EditAction::SetTransforms { label: "Move objects", edits: vec![
            TransformEdit { subject: scenery(0), position: Some(point(3.0)), orientation: None, scale: None },
            TransformEdit { subject: weapon, position: Some(point(5.0)), orientation: None, scale: None },
        ] };
        let targets = targets_of(&shown, &action, None, ROOT);
        let missing = EditDocuments::of(&shown.level.scenario, &targets, &Open { scenario: &scenario, resource: None }).err().expect("resource must open");
        assert_eq!(missing, [shown.level.scenario.layer(PlacementSource::Merged(0)).key.clone()]);
        let batch = build_for(&shown, &Open { scenario: &scenario, resource: Some(&resource) }, &action).expect("build mixed move");
        let [(root, _, root_ops), (layer, _, layer_ops)] = <[_; 2]>::try_from(batch.steps).ok().expect("two documents in one step");
        assert_eq!(batch.label, "Move objects");
        assert_eq!(root.name.as_str(), SCENARIO);
        assert_eq!(layer.name.as_str(), RESOURCE);
        assert_eq!(root_ops.pending[0].path, "weapons[0]/object data/position");
        assert_eq!(layer_ops.pending[0].path, "scenerys[0]/object data/position");
    }

    #[test]
    fn deletion_uses_owner_indices_highest_first() {
        let (shown, scenario, mut resource) = split_level();
        let action = EditAction::Delete(vec![scenery(2), scenery(5)]);
        let batch = build_for(&shown, &Open { scenario: &scenario, resource: Some(&resource) }, &action).expect("delete");
        let [(key, _, ops)] = <[_; 1]>::try_from(batch.steps).ok().expect("one document");
        assert_eq!(key.name.as_str(), RESOURCE);
        assert!(matches!(&ops.block_ops[..], [BlockOp { kind: BlockEdit::Delete(5), .. }, BlockOp { kind: BlockEdit::Delete(2), .. }]));
        apply(&mut resource, ops, batch.label);
        assert_eq!(block_len(resource.tag(), "scenerys"), Some(4));
        let xs: Vec<_> = (0..4).map(|i| {
            let Some(TagFieldData::RealPoint3d(p)) = resource.tag().root().field_path(&format!("scenerys[{i}]/object data/position")).and_then(|f| f.value()) else { panic!("fixture point") };
            p.x
        }).collect();
        assert_eq!(xs, [0.0, 1.0, 3.0, 4.0]);
    }

    #[test]
    fn create_and_duplicate_append_to_the_resource_and_keep_root_salt_in_the_step() {
        let (shown, scenario, mut resource) = split_level();
        let create = EditAction::Create {
            kind: ObjectType::Scenery, palette_index: 0, position: point(9.0),
            rotation: RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 }, origin_bsp: None,
        };
        let batch = build_for(&shown, &Open { scenario: &scenario, resource: Some(&resource) }, &create).expect("create");
        assert_eq!(batch.after, SelectionAfter::Select(vec![scenery(6)]));
        let [(root, _, root_ops), (layer, _, layer_ops)] = <[_; 2]>::try_from(batch.steps).ok().expect("root and owner");
        assert_eq!(root.name.as_str(), SCENARIO);
        assert!(root_ops.block_ops.is_empty() && !root_ops.pending.is_empty(), "root only advances its salt");
        assert_eq!(layer.name.as_str(), RESOURCE);
        assert!(matches!(&layer_ops.block_ops[..], [BlockOp { kind: BlockEdit::Paste { at: 6, .. }, .. }]));
        apply(&mut resource, layer_ops, batch.label);

        let duplicate = EditAction::Duplicate(vec![scenery(4), scenery(1)]);
        let batch = build_for(&shown, &Open { scenario: &scenario, resource: Some(&resource) }, &duplicate).expect("duplicate");
        assert_eq!(batch.after, SelectionAfter::Select(vec![scenery(7), scenery(8)]));
    }

    #[test]
    fn library_drop_waits_for_and_writes_only_the_palette_owner() {
        let (shown, scenario, mut resource) = split_level();
        let owner = shown.level.scenario.layer(PlacementSource::Merged(0)).key.clone();
        let drop = |owner| EditAction::AddPaletteTag { owner, kind: ObjectType::Scenery, input: "scen:objects\\crate".into(), file: None };
        let action = drop(owner.clone());
        let targets = targets_of(&shown, &action, None, ROOT);
        let missing = EditDocuments::of(&shown.level.scenario, &targets, &Open { scenario: &scenario, resource: None })
            .err().expect("owner must be held");
        assert_eq!(missing.as_slice(), std::slice::from_ref(&owner));
        let open = Open { scenario: &scenario, resource: Some(&resource) };
        assert!(build_for(&shown, &open, &drop(shown.level.scenario.layer(ROOT).key.clone())).is_err(), "a stale drop cannot write the root");
        let batch = build_for(&shown, &open, &action).expect("palette drop");
        let [(key, _, ops)] = <[_; 1]>::try_from(batch.steps).ok().expect("one owner");
        assert_eq!(key, owner);
        let paths = placement_paths(resource.tag().root().definition(), GAME, ObjectType::Scenery, TagRole::Resource("scenario_scenery_resource")).expect("owner paths");
        assert!(matches!(ops.block_ops.as_slice(), [BlockOp { path, kind: BlockEdit::GrowAndSet { index: 1, .. } }] if path == paths.palette));
        apply(&mut resource, ops, batch.label);
        assert_eq!(block_len(resource.tag(), paths.palette), Some(2));
    }

    #[test]
    fn requests_keep_order_and_clear_row_dependent_work() {
        let mut requests = EditRequests::default();
        let delete = EditAction::Delete(vec![scenery(4)]);
        let duplicate = EditAction::Duplicate(vec![scenery(0)]);
        requests.request(delete.clone());
        requests.command(EditCommand::Copy);
        requests.request(duplicate.clone());
        assert_eq!(requests.take_queued_actions(), [delete, duplicate]);
        requests.dialog(DialogKind::Rename);
        requests.tool(ToolRequest::SnapToNormal);
        assert!(requests.discard_stale());
        assert!(!requests.has_pending() && requests.take_tool().is_none() && requests.take_dialog().is_none());
    }
    /// The edit shortcuts: Delete and Backspace delete, Cmd/Ctrl+Shift+D
    /// duplicates, Cmd/Ctrl+D is Drop objects only in CE and H2; none takes
    /// a camera chord. A copy event and its key make one command.
    #[test]
    fn the_edit_shortcuts_take_no_camera_chord() {
        use crate::app::model_preview::next::host::input::bindings::{KEY_BINDINGS, Platform, action_for};
        let cmd = egui::Modifiers { command: true, ctrl: true, ..egui::Modifiers::NONE };
        let shift_cmd = egui::Modifiers { shift: true, ..cmd };
        assert_eq!(command_for(egui::Key::Backspace, egui::Modifiers::NONE, Some(GAME)), Some(EditCommand::Delete));
        assert_eq!(command_for(egui::Key::D, shift_cmd, Some(GAME)), Some(EditCommand::Duplicate));
        assert_eq!(command_for(egui::Key::D, cmd, Some(GameId::HaloCe)), Some(EditCommand::Open(DialogKind::DropAtMarkers)));
        assert_eq!(command_for(egui::Key::D, cmd, Some(GAME)), None, "no Drop objects in Halo 3");
        assert_eq!(command_for(egui::Key::K, cmd, Some(GameId::HaloCe)), None, "CE has no copy transform");
        for binding in EDIT_BINDINGS {
            let modifiers = egui::Modifiers { command: binding.chord.command, ctrl: binding.chord.command, alt: binding.chord.alt, shift: binding.chord.shift == Some(true), ..egui::Modifiers::NONE };
            assert_eq!(action_for(binding.chord.key, modifiers, Platform::Other), None, "{:?} takes a camera chord", binding.command);
        }
        assert!(!KEY_BINDINGS.is_empty());
        let mut events = vec![
            egui::Event::Copy,
            egui::Event::Key { key: egui::Key::C, physical_key: None, pressed: true, repeat: false, modifiers: cmd },
            egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
        ];
        assert_eq!(take_commands(&mut events, Some(GAME)), [EditCommand::Copy]);
        assert_eq!(events.len(), 1, "the camera's W stays");
    }
}
