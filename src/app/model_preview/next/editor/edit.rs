//! The edit session: every editing action of the scenario tab becomes one
//! batch of `DeferredOps` with an undo label, applied by the pane as one
//! journal step (`UndoStep::Own`), the same path the Tag Fields tab's popups
//! take (plan §3.3). Owned by P3-B.
//!
//! - **Asking.** Anything (the gizmo, a key, a menu, a card) asks with
//!   [`request`] or [`request_command`]; the request waits in the tab's queue
//!   and is built against the document at the start of the next toolbar
//!   draw ([`flush`], inside the card scope where the tab's
//!   `FieldEditContext` is). One action a frame: a batch's element indices
//!   are taken from the document as drawn, and the pane refuses a batch whose
//!   blocks changed shape before it applied (`ApplyPopupOps`' layout stamp).
//!   A card with a [`CardCx`] in hand runs one at once with [`run`].
//! - **Building** ([`build`]) is pure: the document, the game, the lock, the
//!   clipboard and the copied transform in, a [`EditBatch`] or a refusal out,
//!   so the tests apply a batch to a test document directly.
//! - **Paths** come from the engine: the subject table's rows (P1-E,
//!   `scenario_subjects`: block hops, position, orientation, name, palette)
//!   for every element, and P3-A's `scenario_edit` for what only placements
//!   have (scale, unique id, origin BSP) and for a new placement's element.
//!   No block or field is spelt here.
//! - **Writes.** Values are `PendingFieldEdit`s on the element's paths.
//!   Structure is `BlockOp`s: deletes highest index first per block (a delete
//!   of 2 and 5 removes those two, not 2 and the 4 that 5 became); copies are
//!   appended (`Duplicates` for copies of this block, `Paste` for the
//!   clipboard and new placements), and a value a copy needs changed (a new
//!   unique id, its name cleared, a palette index mapped, a position moved)
//!   is a `GrowAndSet` after it, because block ops apply in order and after
//!   every field edit of the batch.
//! - **Refusals** (plan §0.3: refuse the save, not the edit): a merged
//!   element lives in another tag ("open it to edit"; P4-F lifts this); a
//!   structural op is refused while the tag's structure is locked; a
//!   read-only kit refuses every edit; an element past its block's end is
//!   "no longer in the scenario". A mixed selection edits what it can and
//!   logs the rest. Each refusal goes to the Log card.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_sim::scenario::scenario_edit::{
    EditTag, NewPlacement, PlacementPaths, PlacementTransform, TagRole, UniqueIdContext, editor_unique_id, new_placement_element, next_unique_id,
    placement_paths, read_placements_document, role_of, subject_paths,
};
use blam_sim::scenario::scenario_structure_objects_halo2::euler_of_quaternion;
use blam_sim::scenario::scenario_subjects::{
    ElementIndex, NameField, Orientation, SubjectBlock, SubjectBlockId, SubjectOrientation, read_subjects, row, rows_for,
};
use blam_tags::game::GameId;
use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealQuaternion, RealVector3d};
use blam_tags::{TagBlockElement, TagFieldData, TagFieldType, TagFile};
use eframe::egui;

use super::clipboard::{self, ClipSource, ScenarioClipboard, block_path};
use super::selection::{EditorTabState, Selection};
use super::subjects::{SubjectRef, SubjectSource};
use crate::app::model_preview::next::host::input::bindings::Chord;
use crate::app::model_preview::next::host::sidebar::{CardCx, LogLevel};
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::load::LoadedLevel;
use crate::app::editor::ElsewhereStep;
use crate::app::editor::shader::OpenTags;
use crate::core::document::LayoutStamp;
use crate::core::document::apply::DeferredOps;
use crate::core::document::ops::{BlockOp, BlockOpKind, PendingFieldEdit};

// ---------------------------------------------------------------------------
// Actions

/// One subject's new transform; `None` leaves that part as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct TransformEdit {
    pub subject: SubjectRef,
    pub position: Option<RealPoint3d>,
    /// In the engine's reading of orientations (the subject table's); it is
    /// written in the row's own storage, see [`orientation_edits`].
    pub orientation: Option<SubjectOrientation>,
    /// Placements only (Halo 2 on).
    pub scale: Option<f32>,
}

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

/// Sapien's Transform objects (dialogs 20026–20028, ODST / Reach / Halo 4;
/// undo labels "Mass Transform / Rotate / Reflect", `halo4.md` §2). The
/// rotation's pivot and the reflection plane's meaning are not in the
/// census: the rotation turns about the axis through the world origin, the
/// reflection mirrors in the plane through `point` with `normal`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MassTransform {
    Translate { offset: [f32; 3] },
    Rotate { axis: [f32; 3], degrees: f32 },
    Mirror { point: [f32; 3], normal: [f32; 3] },
}

/// The AI blocks that move with a mass transform (dialogs 20029–20031,
/// `sapien_transform_pick_ai_blocks` Reach 0x140151740): indices of zones,
/// point sets and squads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiPicks {
    pub zones: Vec<u32>,
    pub point_sets: Vec<u32>,
    pub squads: Vec<u32>,
}

/// One editing action: one batch, one undo step.
#[derive(Debug, Clone, PartialEq)]
pub enum EditAction {
    /// Gizmo release, nudge, typed value, drop to ground, snap to normal.
    SetTransforms { label: &'static str, edits: Vec<TransformEdit> },
    /// One new placement of `kind` with palette entry `palette_index`.
    Create { kind: ObjectType, palette_index: u16, position: RealPoint3d, rotation: RealEulerAngles3d, origin_bsp: Option<u8> },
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
pub fn markers_of(loaded: Option<&LoadedLevel>) -> Vec<MarkerSpot> {
    let Some(loaded) = loaded else { return Vec::new() };
    loaded
        .level
        .bsps
        .iter()
        .flat_map(|bsp| {
            bsp.structure.markers.iter().map(move |m| MarkerSpot { name: m.name.clone(), position: m.position, rotation: m.rotation, bsp: bsp.index })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Building

/// What a batch is built from.
pub struct EditEnv<'a> {
    pub tag: &'a TagFile,
    pub game: GameId,
    /// Why the tag's block counts are fixed, when they are.
    pub structure_locked: Option<&'static str>,
    /// Each merged source's name (`path.group`), by `SubjectSource::Merged`.
    pub merged: &'a [String],
    /// The open document's id: a paste from it keeps names and palette
    /// indices.
    pub document_id: u64,
    pub clipboard: Option<&'a ScenarioClipboard>,
    pub copied: Option<CopiedTransform>,
    pub markers: &'a [MarkerSpot],
    /// The scenario's tag path (Halo 4's unique-id hash takes the current
    /// layer's path; P3-A: the scenario's is safe).
    pub scenario_path: &'a str,
    /// The open documents of the level's merged tags: a transform of a
    /// placement one of them holds is written there.
    pub merged_docs: &'a [MergedDocument<'a>],
}

/// An open document of one of the level's merged tags (a resource tag, or a
/// Halo CE / Halo 4 child scenario): Sapien edits the scenario and its
/// resources as one level and saves "the scenario and its modified tags",
/// so a placement's transform goes to the tag that holds it.
pub struct MergedDocument<'a> {
    /// Its place in the level's merge sources (`SubjectSource::Merged`).
    pub source: u16,
    /// Its group's name and tag path, as the merge log names it.
    pub group: String,
    pub path: String,
    /// The kit's key for it.
    pub key: String,
    pub tag: &'a TagFile,
    /// `(id, edit revision)`, as the scenario's `document_revision`.
    pub revision: (u64, u64),
    /// Its layout when the batch was built: the step is refused if its
    /// blocks changed shape before it applied.
    pub layout: LayoutStamp,
}

/// The level view's document stamp: the scenario's `(id, revision)` with
/// every open merged document's folded in, so an edit of a resource tag
/// (a move here, a Tag Fields edit, an undo) moves it as the scenario's do.
pub fn level_stamp(scenario: (u64, u64), merged: &[MergedDocument<'_>]) -> (u64, u64) {
    if merged.is_empty() {
        return scenario;
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    scenario.1.hash(&mut hasher);
    for doc in merged {
        (doc.source, doc.revision).hash(&mut hasher);
    }
    (scenario.0, hasher.finish())
}

/// The merged documents as a level load reads them instead of their files:
/// `(group, path, tag)`.
pub fn load_documents(merged: &[MergedDocument<'_>]) -> Vec<(String, String, TagFile)> {
    merged.iter().map(|doc| (doc.group.clone(), doc.path.clone(), doc.tag.clone())).collect()
}

/// The open documents of `loaded`'s merged tags, from the kit's `open`
/// tags (none where the kit has none to look in).
pub fn merged_documents<'a>(open: Option<&'a dyn OpenTags>, loaded: Option<&LoadedLevel>) -> Vec<MergedDocument<'a>> {
    let (Some(open), Some(loaded)) = (open, loaded) else { return Vec::new() };
    loaded
        .level
        .scenario
        .merges
        .sources
        .iter()
        .enumerate()
        .filter_map(|(i, source)| {
            let document = open.open_document(&source.group, &source.path)?;
            Some(MergedDocument {
                source: u16::try_from(i).ok()?,
                group: source.group.clone(),
                path: source.path.clone(),
                key: document.key,
                tag: document.tag,
                revision: document.revision,
                layout: document.layout,
            })
        })
        .collect()
}

/// The merged tags `action` writes into that are not open in `open`, as
/// `(group, path)`: a transform of a placement a resource tag holds needs
/// that tag's document.
pub fn documents_missing(open: Option<&dyn OpenTags>, loaded: Option<&LoadedLevel>, game: GameId, action: &EditAction) -> Vec<(String, String)> {
    let (EditAction::SetTransforms { edits, .. }, Some(loaded)) = (action, loaded) else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for edit in edits {
        let (Some(SubjectSource::Merged(m)), Some(block)) = (edit.subject.source(), edit.subject.block_id()) else { continue };
        let Some(source) = loaded.level.scenario.merges.sources.get(usize::from(m)) else { continue };
        let tag = EditTag::Merged { group: source.group.clone(), path: source.path.clone() };
        let Some(role) = role_of(&tag) else { continue };
        if subject_paths(game, block, role).is_none() || open.is_some_and(|open| open.open_document(&source.group, &source.path).is_some()) {
            continue;
        }
        let wanted = (source.group.clone(), source.path.clone());
        if !out.contains(&wanted) {
            out.push(wanted);
        }
    }
    out
}

/// What the selection becomes once the batch applies.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectionAfter {
    Keep,
    /// Remapped through these deletes, in this order (highest index first
    /// per block).
    Deleted(Vec<SubjectRef>),
    /// Exactly these (the new elements).
    Select(Vec<SubjectRef>),
}

/// One action's batch.
pub struct EditBatch {
    pub label: &'static str,
    /// The Log card's line ("Deleted 2").
    pub message: String,
    pub ops: DeferredOps,
    pub after: SelectionAfter,
    /// What was left out, and why.
    pub skipped: Vec<String>,
    /// Steps for other open documents (a resource tag's placements): the
    /// document's key, its layout when built, its ops.
    pub elsewhere: Vec<(String, LayoutStamp, DeferredOps)>,
}

/// The reason a structural op is refused when the structure is locked.
pub const STRUCTURE_LOCKED: &str = "this tag's writer can only patch values in place: its block counts are fixed";

/// The batch `action` makes against `env`'s document, or why not.
pub fn build(env: &EditEnv<'_>, action: &EditAction) -> Result<EditBatch, String> {
    if action.structural()
        && let Some(reason) = env.structure_locked
    {
        return Err(reason.to_owned());
    }
    match action {
        // An empty session is a drag or nudge that changed nothing (the
        // gizmo asks for none, but say so if one comes).
        EditAction::SetTransforms { edits, .. } if edits.is_empty() => Err("nothing changed".to_owned()),
        EditAction::SetTransforms { label, edits } => build_transforms(env, label, edits),
        EditAction::Create { kind, palette_index, position, rotation, origin_bsp } => {
            build_create(env, *kind, *palette_index, *position, *rotation, *origin_bsp)
        }
        EditAction::Delete(subjects) => build_delete(env, "Delete", subjects),
        EditAction::Cut(subjects) => build_delete(env, "Cut", subjects),
        EditAction::Duplicate(subjects) => build_duplicate(env, subjects),
        EditAction::Paste { at } => build_paste(env, *at),
        EditAction::ApplyTransform(targets) => build_apply_transform(env, targets),
        EditAction::Rename { targets, scheme } => build_rename(env, targets, scheme),
        EditAction::DropAtMarkers { kind, palette_index, substring } => build_drop_at_markers(env, *kind, *palette_index, substring),
        EditAction::MassTransform { op, bsp, ai } => build_mass_transform(env, action.label(), *op, *bsp, ai),
        EditAction::DuplicateBetweenBsps { from, to } => build_duplicate_between_bsps(env, *from, *to),
    }
}

/// The subjects the document holds, and why each other one is left out.
fn partition(env: &EditEnv<'_>, subjects: &[SubjectRef]) -> (Vec<SubjectRef>, Vec<String>) {
    let mut here = Vec::new();
    let mut skipped = Vec::new();
    for subject in subjects {
        match subject.source() {
            None => skipped.push(format!("{}: not an element", subject.label())),
            Some(SubjectSource::Merged(m)) => {
                let name = env.merged.get(m as usize).map_or_else(|| format!("merged tag {m}"), String::clone);
                skipped.push(format!("{} lives in {name}; open it to edit", subject.label()));
            }
            Some(SubjectSource::Scenario) if !element_exists(env.tag, env.game, subject) => {
                skipped.push(format!("{}: no longer in the scenario", subject.label()));
            }
            Some(SubjectSource::Scenario) => {
                if !here.contains(subject) {
                    here.push(*subject);
                }
            }
        }
    }
    (here, skipped)
}

/// Refused when nothing is left to edit.
fn nothing_left(here: &[SubjectRef], skipped: &[String]) -> Result<(), String> {
    if !here.is_empty() {
        return Ok(());
    }
    Err(if skipped.is_empty() { "nothing is selected".to_owned() } else { skipped.join("; ") })
}

fn element_exists(tag: &TagFile, game: GameId, subject: &SubjectRef) -> bool {
    let (Some(block), Some(index)) = (subject.block_id(), subject.element_index()) else { return false };
    block_path(game, block, &index).and_then(|path| block_len(tag, &path)).is_some_and(|len| (index.own() as usize) < len)
}

fn block_len(tag: &TagFile, path: &str) -> Option<usize> {
    tag.root().field_path(path)?.as_block().map(|b| b.len())
}

fn field_type_at(tag: &TagFile, path: &str) -> Option<TagFieldType> {
    tag.root().field_path(path).map(|f| f.field_type())
}

fn value_at(tag: &TagFile, path: &str) -> Option<TagFieldData> {
    tag.root().field_path(path)?.value()
}

/// A block index (or a short integer used as one) as stored.
fn index_value(value: &TagFieldData) -> Option<i32> {
    match *value {
        TagFieldData::CharBlockIndex(i) | TagFieldData::CustomCharBlockIndex(i) => Some(i32::from(i)),
        TagFieldData::ShortBlockIndex(i) | TagFieldData::CustomShortBlockIndex(i) | TagFieldData::ShortInteger(i) => Some(i32::from(i)),
        TagFieldData::LongBlockIndex(i) | TagFieldData::CustomLongBlockIndex(i) | TagFieldData::LongInteger(i) => Some(i),
        _ => None,
    }
}

fn point_value(value: &TagFieldData) -> Option<RealPoint3d> {
    match value {
        TagFieldData::RealPoint3d(p) => Some(*p),
        TagFieldData::RealVector3d(v) => Some(RealPoint3d { x: v.i, y: v.j, z: v.k }),
        _ => None,
    }
}

fn text_value(value: &TagFieldData) -> Option<String> {
    match value {
        TagFieldData::String(s) | TagFieldData::LongString(s) => Some(s.clone()),
        TagFieldData::StringId(s) | TagFieldData::OldStringId(s) => Some(s.string.clone()),
        _ => None,
    }
}

/// A real as the field parser reads it back exactly: Rust's shortest
/// round-trip form.
fn real_text(v: f32) -> String {
    format!("{v}")
}

/// An angle (radians) in the unit the field parser expects
/// (`core::format::angles_in_degrees`, degrees by default).
fn angle_text(radians: f32) -> String {
    if crate::core::format::angles_in_degrees() { real_text(radians.to_degrees()) } else { real_text(radians) }
}

fn point_text(p: RealPoint3d) -> String {
    format!("{}, {}, {}", real_text(p.x), real_text(p.y), real_text(p.z))
}

fn vector_text(v: RealVector3d) -> String {
    format!("{}, {}, {}", real_text(v.i), real_text(v.j), real_text(v.k))
}

fn euler_text(e: RealEulerAngles3d, components: usize) -> String {
    let parts = [e.yaw, e.pitch, e.roll];
    parts[..components].iter().map(|&a| angle_text(a)).collect::<Vec<_>>().join(", ")
}

/// The element's own `subject` with `own` as its index in its block.
fn at_index(subject: &SubjectRef, own: u32) -> SubjectRef {
    let (Some(source), Some(block), Some(index)) = (subject.source(), subject.block_id(), subject.element_index()) else { return *subject };
    let mut indices = index.as_slice().to_vec();
    if let Some(last) = indices.last_mut() {
        *last = own;
    }
    SubjectRef::element(source, block, ElementIndex::new(&indices))
}

/// Groups `subjects` by the block that holds them (path), in first-seen
/// order, each group's subjects in selection order.
fn by_block(game: GameId, subjects: &[SubjectRef]) -> Vec<(String, Vec<SubjectRef>)> {
    let mut groups: Vec<(String, Vec<SubjectRef>)> = Vec::new();
    for subject in subjects {
        let (Some(block), Some(index)) = (subject.block_id(), subject.element_index()) else { continue };
        let Some(path) = block_path(game, block, &index) else { continue };
        match groups.iter_mut().find(|(p, _)| *p == path) {
            Some((_, list)) => list.push(*subject),
            None => groups.push((path, vec![*subject])),
        }
    }
    groups
}

// --- Transforms -------------------------------------------------------------

fn build_transforms(env: &EditEnv<'_>, label: &'static str, edits: &[TransformEdit]) -> Result<EditBatch, String> {
    if edits.is_empty() {
        return Err("nothing is selected".to_owned());
    }
    let mut ops = DeferredOps::default();
    let mut elsewhere: Vec<(String, LayoutStamp, DeferredOps)> = Vec::new();
    let mut skipped = Vec::new();
    let mut seen: Vec<SubjectRef> = Vec::new();
    let mut moved = 0;
    for edit in edits {
        if seen.contains(&edit.subject) {
            continue;
        }
        seen.push(edit.subject);
        let target = match transform_target(env, &edit.subject) {
            Ok(target) => target,
            Err(why) => {
                skipped.push(why);
                continue;
            }
        };
        let (tag, role) = match target {
            None => (env.tag, TagRole::Scenario),
            Some((doc, role)) => (env.merged_docs[doc].tag, role),
        };
        let pending = match transform_edits(tag, env.game, role, edit) {
            Ok(pending) if pending.is_empty() => continue,
            Ok(pending) => pending,
            Err(why) => {
                skipped.push(format!("{}: {why}", edit.subject.label()));
                continue;
            }
        };
        moved += 1;
        match target {
            None => ops.pending.extend(pending),
            Some((doc, _)) => {
                let doc = &env.merged_docs[doc];
                match elsewhere.iter_mut().find(|(key, ..)| *key == doc.key) {
                    Some((_, _, ops)) => ops.pending.extend(pending),
                    None => elsewhere.push((doc.key.clone(), doc.layout, DeferredOps { pending, ..DeferredOps::default() })),
                }
            }
        }
    }
    if ops.pending.is_empty() && elsewhere.is_empty() {
        return Err(if skipped.is_empty() { "nothing to change".to_owned() } else { skipped.join("; ") });
    }
    Ok(EditBatch { label, message: format!("{label}: {moved} changed"), ops, after: SelectionAfter::Keep, skipped, elsewhere })
}

/// Where `subject`'s transform is written: the scenario (`None`), or the
/// open merged document (`env.merged_docs[i]`) that holds it, with that
/// tag's role. `Err`: why it is left out.
fn transform_target(env: &EditEnv<'_>, subject: &SubjectRef) -> Result<Option<(usize, TagRole)>, String> {
    match subject.source() {
        None => Err(format!("{}: not an element", subject.label())),
        Some(SubjectSource::Scenario) if !element_exists(env.tag, env.game, subject) => Err(format!("{}: no longer in the scenario", subject.label())),
        Some(SubjectSource::Scenario) => Ok(None),
        Some(SubjectSource::Merged(m)) => {
            let name = env.merged.get(usize::from(m)).map_or_else(|| format!("merged tag {m}"), String::clone);
            let Some(doc) = env.merged_docs.iter().position(|doc| doc.source == m) else {
                return Err(format!("{} lives in {name}, which could not be opened", subject.label()));
            };
            let open = &env.merged_docs[doc];
            let role = role_of(&EditTag::Merged { group: open.group.clone(), path: open.path.clone() })
                .ok_or_else(|| format!("{} lives in {name}; open it to edit", subject.label()))?;
            let (Some(block), Some(index)) = (subject.block_id(), subject.element_index()) else {
                return Err(format!("{}: not an element", subject.label()));
            };
            let paths = subject_paths(env.game, block, role).ok_or_else(|| format!("{}: {name} does not hold its block", subject.label()))?;
            let element = paths.element_path(&index);
            let held = element
                .rsplit_once('[')
                .and_then(|(block, _)| block_len(open.tag, block))
                .is_some_and(|len| (index.own() as usize) < len);
            if !held {
                return Err(format!("{}: no longer in {name}", subject.label()));
            }
            Ok(Some((doc, role)))
        }
    }
}

/// One subject's field edits in `tag`, a tag of `role` (the scenario, or
/// the resource tag holding it).
fn transform_edits(tag: &TagFile, game: GameId, role: TagRole, edit: &TransformEdit) -> Result<Vec<PendingFieldEdit>, String> {
    let (Some(block), Some(index)) = (edit.subject.block_id(), edit.subject.element_index()) else {
        return Err("not an element".to_owned());
    };
    let paths = subject_paths(game, block, role).ok_or("its block has no row in this game")?;
    let row = paths.row;
    let mut out = Vec::new();
    if let Some(p) = edit.position {
        let field = row.position.ok_or_else(|| format!("{} keep their position in their shape", row.label))?;
        out.push(PendingFieldEdit { path: paths.field_path(&index, field), input: point_text(p) });
    }
    if let Some(o) = &edit.orientation {
        orientation_edits_at(tag, row, &|field| paths.field_path(&index, field), o, &mut out)?;
    }
    if let Some(scale) = edit.scale {
        let SubjectRef::Placement { kind, block_index, .. } = edit.subject else {
            return Err("only objects have a scale".to_owned());
        };
        let paths = placement_paths(tag.root().definition(), game, kind, role).map_err(|e| e.to_string())?;
        let field = paths.scale.ok_or("objects of this game have no scale")?;
        out.push(PendingFieldEdit { path: paths.field_path(block_index, field), input: real_text(scale) });
    }
    Ok(out)
}

/// [`orientation_edits`] with the element's field paths from `path_of` (a
/// resource tag names its blocks its own way).
fn orientation_edits_at(tag: &TagFile, row: &SubjectBlock, path_of: &dyn Fn(&str) -> String, o: &SubjectOrientation, out: &mut Vec<PendingFieldEdit>) -> Result<(), String> {
    let mismatch = |stored: &str| format!("{} store {stored}, not {}", row.label, orientation_name(o));
    match row.orientation {
        Orientation::Yaw(field) | Orientation::Euler2d(field) | Orientation::Euler3d(field) => {
            let e = as_euler(o).ok_or_else(|| mismatch("euler angles"))?;
            let path = path_of(field);
            let input = match field_type_at(tag, &path) {
                Some(TagFieldType::Angle) => angle_text(e.yaw),
                Some(TagFieldType::RealEulerAngles2d) => euler_text(e, 2),
                Some(TagFieldType::RealEulerAngles3d) => euler_text(e, 3),
                other => return Err(format!("{path} is not a facing ({other:?})")),
            };
            out.push(PendingFieldEdit { path, input });
        }
        Orientation::YawPitch { yaw, pitch } => {
            let e = as_euler(o).ok_or_else(|| mismatch("a yaw and a pitch"))?;
            out.push(PendingFieldEdit { path: path_of(yaw), input: angle_text(e.yaw) });
            out.push(PendingFieldEdit { path: path_of(pitch), input: angle_text(e.pitch) });
        }
        Orientation::Quaternion(field) => {
            let SubjectOrientation::Quaternion(q) = o else { return Err(mismatch("a quaternion")) };
            let input = format!("{}, {}, {}, {}", real_text(q.i), real_text(q.j), real_text(q.k), real_text(q.w));
            out.push(PendingFieldEdit { path: path_of(field), input });
        }
        Orientation::Forward(field) => {
            let (forward, _) = as_basis(o).ok_or_else(|| mismatch("a forward vector"))?;
            out.push(PendingFieldEdit { path: path_of(field), input: vector_text(forward) });
        }
        Orientation::ForwardUp { forward, up } => {
            let (f, u) = as_basis(o).ok_or_else(|| mismatch("a forward and an up vector"))?;
            let u = u.ok_or_else(|| mismatch("a forward and an up vector"))?;
            out.push(PendingFieldEdit { path: path_of(forward), input: vector_text(f) });
            out.push(PendingFieldEdit { path: path_of(up), input: vector_text(u) });
        }
        Orientation::DecalYawPitch { yaw, pitch } => {
            let SubjectOrientation::DecalYawPitch { yaw: y, pitch: p } = *o else { return Err(mismatch("a raw decal yaw and pitch")) };
            out.push(PendingFieldEdit { path: path_of(yaw), input: y.to_string() });
            out.push(PendingFieldEdit { path: path_of(pitch), input: p.to_string() });
        }
        Orientation::None | Orientation::Halo1TriggerVolume => return Err(format!("{} store no orientation of their own", row.label)),
    }
    Ok(())
}

fn orientation_name(o: &SubjectOrientation) -> &'static str {
    match o {
        SubjectOrientation::None => "no orientation",
        SubjectOrientation::Euler(_) => "euler angles",
        SubjectOrientation::Quaternion(_) => "a quaternion",
        SubjectOrientation::Basis { .. } => "a forward/up basis",
        SubjectOrientation::DecalYawPitch { .. } => "a raw decal yaw and pitch",
    }
}

fn as_euler(o: &SubjectOrientation) -> Option<RealEulerAngles3d> {
    match *o {
        SubjectOrientation::Euler(e) => Some(e),
        SubjectOrientation::Basis { forward, up: Some(up) } => Some(euler_of_basis(basis_rows(forward.to_array(), up.to_array()))),
        _ => None,
    }
}

fn as_basis(o: &SubjectOrientation) -> Option<(RealVector3d, Option<RealVector3d>)> {
    match *o {
        SubjectOrientation::Basis { forward, up } => Some((forward, up)),
        SubjectOrientation::Euler(e) => {
            let [f, _, u] = euler_basis(e);
            Some((vector(f), Some(vector(u))))
        }
        _ => None,
    }
}

fn vector(v: [f32; 3]) -> RealVector3d {
    RealVector3d { i: v[0], j: v[1], k: v[2] }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalized(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = dot(v, v).sqrt();
    (len > 1e-6).then(|| v.map(|c| c / len))
}

/// `euler_basis`' rows (forward, left, up) from a forward and an up: left
/// is `up × forward`, as the engine's zero rotation has it.
pub fn basis_rows(forward: [f32; 3], up: [f32; 3]) -> [[f32; 3]; 3] {
    [forward, cross(up, forward), up]
}

/// The yaw, pitch and roll whose `euler_basis` is `rows` (the inverse of
/// H3 G 0x1800A1540's matrix: row 2 col 0 is −sin pitch, rows 0/1 col 0 are
/// cos yaw·cos pitch and −sin yaw·cos pitch, row 2 cols 1/2 are −cos
/// pitch·sin roll and cos pitch·cos roll).
pub fn euler_of_basis(rows: [[f32; 3]; 3]) -> RealEulerAngles3d {
    let pitch = (-rows[2][0]).clamp(-1.0, 1.0).asin();
    let yaw = (-rows[1][0]).atan2(rows[0][0]);
    let roll = (-rows[2][1]).atan2(rows[2][2]);
    RealEulerAngles3d { yaw, pitch, roll }
}

// --- Create, delete, duplicate ------------------------------------------------

/// A create (P3-A's recipe): the id from the scenario's object salt, the
/// element built with it, pasted at the block's end, and the salt moved on
/// in the same batch (Sapien post-increments it; without the write the next
/// create repeats the id). Origin BSP: Halo 2 takes Sapien's current BSP
/// (`origin_bsp`); Halo 3 on write NONE (`new_placement_element` follows the
/// game).
fn build_create(env: &EditEnv<'_>, kind: ObjectType, palette_index: u16, position: RealPoint3d, rotation: RealEulerAngles3d, origin_bsp: Option<u8>) -> Result<EditBatch, String> {
    let paths = paths_of(env.tag, env.game, kind)?;
    let len = block_len(env.tag, paths.block).ok_or_else(|| format!("{} does not resolve in this tag", paths.block))?;
    let mut ids = IdAlloc::new(env);
    let unique_id = ids.next(env.tag, env.game, kind)?;
    let new = NewPlacement { kind, palette_index, transform: PlacementTransform { position, rotation, scale: None }, unique_id, origin_bsp };
    let element = new_placement_element(env.tag, env.game, TagRole::Scenario, &new).map_err(|e| e.to_string())?;
    let mut ops = DeferredOps::default();
    ops.pending.extend(ids.salt_edits());
    ops.block_ops.push(BlockOp { path: paths.block.to_owned(), kind: BlockOpKind::Paste { at: len, elements: Arc::from(vec![element]) } });
    let created = SubjectRef::Placement { source: SubjectSource::Scenario, kind, block_index: len as u32 };
    Ok(EditBatch { label: "Create object", message: format!("Created {}", created.label()), ops, after: SelectionAfter::Select(vec![created]), skipped: Vec::new(), elsewhere: Vec::new() })
}

fn build_delete(env: &EditEnv<'_>, label: &'static str, subjects: &[SubjectRef]) -> Result<EditBatch, String> {
    let (here, skipped) = partition(env, subjects);
    nothing_left(&here, &skipped)?;
    let mut ops = DeferredOps::default();
    let mut order = Vec::new();
    for (path, mut list) in by_block(env.game, &here) {
        list.sort_by_key(|s| std::cmp::Reverse(s.index().unwrap_or(0)));
        for subject in list {
            ops.block_ops.push(BlockOp { path: path.clone(), kind: BlockOpKind::Delete(subject.index().unwrap_or(0) as usize) });
            order.push(subject);
        }
    }
    let message = format!("{label}: {} removed", order.len());
    Ok(EditBatch { label, message, ops, after: SelectionAfter::Deleted(order), skipped, elsewhere: Vec::new() })
}

/// P3-A's placement paths for `kind`, resolved in the scenario's own layout.
fn paths_of(tag: &TagFile, game: GameId, kind: ObjectType) -> Result<PlacementPaths, String> {
    placement_paths(tag.root().definition(), game, kind, TagRole::Scenario).map_err(|e| e.to_string())
}

/// Hands out the unique ids new placements get, by Sapien's rule (P3-A's
/// `next_unique_id`: the scenario's `object_salts[type]/salt`, then +1), and
/// the salt writes that go with them. Several ids of one type in a batch take
/// successive salts (`editor_unique_id`), and each salt is written once, at
/// the value after the last one used.
struct IdAlloc<'a> {
    ctx: UniqueIdContext<'a>,
    /// Per salt used: its positional path, the type index, the next salt.
    salts: Vec<(String, u32, i32)>,
}

impl<'a> IdAlloc<'a> {
    fn new(env: &EditEnv<'a>) -> Self {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        IdAlloc { ctx: UniqueIdContext { time, layer_tag_path: env.scenario_path }, salts: Vec::new() }
    }

    /// The next id for a new `kind`; `None` in Halo CE (no object ids).
    fn next(&mut self, tag: &TagFile, game: GameId, kind: ObjectType) -> Result<Option<i32>, String> {
        let Some(probe) = next_unique_id(tag.root(), game, kind, &self.ctx).map_err(|e| e.to_string())? else { return Ok(None) };
        if let Some(entry) = self.salts.iter_mut().find(|e| e.0 == probe.salt.positional_path) {
            let id = editor_unique_id(game, entry.2, entry.1, &self.ctx).map_err(|e| e.to_string())?;
            entry.2 += 1;
            return Ok(Some(id));
        }
        // `object_salts[N]/salt`: N is the type index the id was made with.
        let type_index = probe
            .salt
            .path
            .split_once('[')
            .and_then(|(_, rest)| rest.split_once(']'))
            .and_then(|(n, _)| n.parse().ok())
            .ok_or_else(|| format!("{}: no type index", probe.salt.path))?;
        self.salts.push((probe.salt.positional_path, type_index, probe.salt.value));
        Ok(Some(probe.unique_id))
    }

    /// The salt writes (field edits on the scenario).
    fn salt_edits(&self) -> Vec<PendingFieldEdit> {
        self.salts.iter().map(|(path, _, next)| PendingFieldEdit { path: path.clone(), input: next.to_string() }).collect()
    }
}

/// The values a copy of `subject`'s block changes once appended: a new
/// unique id for a placement, and its object name cleared (`NONE`) unless
/// `keep_name` (a name index names one object).
fn copy_fixups(env: &EditEnv<'_>, block: SubjectBlockId, ids: &mut IdAlloc<'_>, keep_name: bool) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    if let SubjectBlockId::Object(kind) = block
        && let Some(field) = paths_of(env.tag, env.game, kind)?.unique_id
        && let Some(id) = ids.next(env.tag, env.game, kind)?
    {
        out.push((field.to_owned(), id.to_string()));
    }
    if !keep_name
        && let Some(NameField::ObjectName(field)) = row(env.game, block).and_then(|r| r.name)
    {
        out.push((field.to_owned(), "NONE".to_owned()));
    }
    Ok(out)
}

/// `GrowAndSet` ops that set `fields` of element `index` of a block that
/// already holds `len` elements (nothing grows: the op only orders the set
/// after the copy that made the element).
fn set_after(ops: &mut DeferredOps, path: &str, len: usize, index: usize, fields: Vec<(String, String)>) {
    for (field, input) in fields {
        ops.block_ops.push(BlockOp { path: path.to_owned(), kind: BlockOpKind::GrowAndSet { len, index, field, input, fill: None } });
    }
}

/// One block's pasted entries: its path, a subject of it, and each entry
/// with its fix-ups (field path, value).
type PasteGroup = (String, SubjectRef, Vec<(TagBlockElement, Vec<(String, String)>)>);

fn snapshot(tag: &TagFile, path: &str, index: usize) -> Option<TagBlockElement> {
    tag.root().field_path(path)?.as_block()?.element_snapshot(index)
}

fn build_duplicate(env: &EditEnv<'_>, subjects: &[SubjectRef]) -> Result<EditBatch, String> {
    let (here, skipped) = partition(env, subjects);
    nothing_left(&here, &skipped)?;
    let mut ops = DeferredOps::default();
    let mut created = Vec::new();
    let mut ids = IdAlloc::new(env);
    for (path, list) in by_block(env.game, &here) {
        let len = block_len(env.tag, &path).unwrap_or(0);
        let elements: Vec<TagBlockElement> = list.iter().filter_map(|s| snapshot(env.tag, &path, s.index().unwrap_or(0) as usize)).collect();
        let n = elements.len();
        ops.block_ops.push(BlockOp { path: path.clone(), kind: BlockOpKind::Duplicates { at: len, elements: Arc::from(elements) } });
        for (k, subject) in list.iter().take(n).enumerate() {
            let Some(block) = subject.block_id() else { continue };
            set_after(&mut ops, &path, len + n, len + k, copy_fixups(env, block, &mut ids, false)?);
            created.push(at_index(subject, (len + k) as u32));
        }
    }
    ops.pending.extend(ids.salt_edits());
    Ok(EditBatch { label: "Duplicate", message: format!("Duplicated {}", created.len()), ops, after: SelectionAfter::Select(created), skipped, elsewhere: Vec::new() })
}

/// Whether any placement of the document names object name `name`.
fn name_in_use(tag: &TagFile, game: GameId, name: i32) -> bool {
    rows_for(game).filter(|r| matches!(r.id, SubjectBlockId::Object(_))).any(|r| {
        let Some(NameField::ObjectName(field)) = r.name else { return false };
        let Some(len) = r.block.first().and_then(|b| block_len(tag, b)) else { return false };
        (0..len).any(|i| value_at(tag, &r.field_path(&ElementIndex::new(&[i as u32]), field)).as_ref().and_then(index_value) == Some(name))
    })
}

fn build_paste(env: &EditEnv<'_>, at: Option<RealPoint3d>) -> Result<EditBatch, String> {
    let clip = env.clipboard.ok_or("the clipboard is empty")?;
    if clip.game != env.game {
        return Err(format!("the clipboard holds {:?} elements; this is a {:?} scenario", clip.game, env.game));
    }
    let same_document = clip.source.document_id == env.document_id;
    let offset = at.zip(clip.centre()).map(|(to, from)| [to.x - from.x, to.y - from.y, to.z - from.z]);
    let mut skipped = Vec::new();
    // Each block's accepted entries and their fix-ups, in clipboard order.
    let mut groups: Vec<PasteGroup> = Vec::new();
    let mut ids = IdAlloc::new(env);
    for entry in &clip.entries {
        let Some(row) = row(env.game, entry.block) else { continue };
        let Some(path) = block_path(env.game, entry.block, &entry.index).filter(|p| block_len(env.tag, p).is_some()) else {
            skipped.push(format!("{}: its block is not in this scenario", row.label));
            continue;
        };
        let keep_name = same_document && entry.name_index.is_some_and(|n| n >= 0 && !name_in_use(env.tag, env.game, n));
        let mut fixups = copy_fixups(env, entry.block, &mut ids, keep_name)?;
        if let (Some(offset), Some(field), Some(p)) = (offset, row.position, entry.position) {
            fixups.push((field.to_owned(), point_text(RealPoint3d { x: p.x + offset[0], y: p.y + offset[1], z: p.z + offset[2] })));
        }
        if !same_document
            && let (Some(palette), Some(reference)) = (row.palette, &entry.palette_reference)
        {
            match clipboard::palette_index_of(env.tag, palette.block, palette.reference, reference) {
                Some(i) => fixups.push((palette.index.to_owned(), i.to_string())),
                None => {
                    skipped.push(format!("add {} to the {} first", reference.1, palette.block));
                    continue;
                }
            }
        }
        let template = SubjectRef::element(SubjectSource::Scenario, entry.block, entry.index);
        match groups.iter_mut().find(|(p, _, _)| *p == path) {
            Some((_, _, list)) => list.push((entry.element.clone(), fixups)),
            None => groups.push((path, template, vec![(entry.element.clone(), fixups)])),
        }
    }
    let mut ops = DeferredOps::default();
    let mut created = Vec::new();
    for (path, template, list) in groups {
        let len = block_len(env.tag, &path).unwrap_or(0);
        let n = list.len();
        let (elements, fixups): (Vec<TagBlockElement>, Vec<Vec<(String, String)>>) = list.into_iter().unzip();
        ops.block_ops.push(BlockOp { path: path.clone(), kind: BlockOpKind::Paste { at: len, elements: Arc::from(elements) } });
        for (k, fields) in fixups.into_iter().enumerate() {
            set_after(&mut ops, &path, len + n, len + k, fields);
            created.push(at_index(&template, (len + k) as u32));
        }
    }
    if created.is_empty() {
        return Err(if skipped.is_empty() { "the clipboard is empty".to_owned() } else { skipped.join("; ") });
    }
    ops.pending.extend(ids.salt_edits());
    Ok(EditBatch { label: "Paste", message: format!("Pasted {}", created.len()), ops, after: SelectionAfter::Select(created), skipped, elsewhere: Vec::new() })
}

// --- Transform copy, rename ---------------------------------------------------

/// The transform Ctrl+K copies from `subject`: Sapien copies only when
/// exactly one object is selected ("copied object orientation", ODST
/// 0x1400685E0, Halo 4 0x1400f82f0).
pub fn copy_transform(tag: &TagFile, game: GameId, selection: &[SubjectRef]) -> Result<CopiedTransform, String> {
    let [subject] = selection else { return Err("select exactly one object".to_owned()) };
    let SubjectRef::Placement { kind, block_index, source } = *subject else { return Err("select exactly one object".to_owned()) };
    if !source.is_scenario() {
        return Err(format!("{} lives in another tag", subject.label()));
    }
    let paths = paths_of(tag, game, kind)?;
    let rotation = match value_at(tag, &paths.field_path(block_index, paths.rotation)) {
        Some(TagFieldData::RealEulerAngles3d(e)) => e,
        _ => return Err(format!("{}: no rotation", subject.label())),
    };
    let position = if copy_includes_position(game) {
        Some(value_at(tag, &paths.field_path(block_index, paths.position)).as_ref().and_then(point_value).ok_or("no position")?)
    } else {
        None
    };
    Ok(CopiedTransform { game, position, rotation })
}

fn build_apply_transform(env: &EditEnv<'_>, targets: &[SubjectRef]) -> Result<EditBatch, String> {
    let copied = env.copied.ok_or("copy a transform first (Ctrl+K)")?;
    if copied.game != env.game {
        return Err("the copied transform is from another game".to_owned());
    }
    let objects: Vec<SubjectRef> = targets.iter().copied().filter(|s| matches!(s, SubjectRef::Placement { .. })).collect();
    let edits: Vec<TransformEdit> = objects
        .iter()
        .map(|&subject| TransformEdit { subject, position: copied.position, orientation: Some(SubjectOrientation::Euler(copied.rotation)), scale: None })
        .collect();
    let mut batch = build_transforms(env, "Apply transform", &edits)?;
    // Sapien logs one line per object (ODST / Halo 4).
    let mut message = String::new();
    for subject in objects.iter().filter(|s| !batch.skipped.iter().any(|why| why.starts_with(&s.label()))) {
        let _ = writeln!(message, "applying object orientation to object {}", subject.index().unwrap_or(0));
    }
    message.trim_end().clone_into(&mut batch.message);
    Ok(batch)
}

/// An object's current name, through its object-names index.
fn object_name(tag: &TagFile, game: GameId, subject: &SubjectRef) -> (Option<i32>, String) {
    let (Some(block), Some(index)) = (subject.block_id(), subject.element_index()) else { return (None, String::new()) };
    let Some(row) = row(game, block) else { return (None, String::new()) };
    let Some(NameField::ObjectName(field)) = row.name else { return (None, String::new()) };
    let name = value_at(tag, &row.field_path(&index, field)).as_ref().and_then(index_value);
    let text = name
        .filter(|&n| n >= 0)
        .and_then(|n| value_at(tag, &format!("{}[{n}]/name", object_names_block(game))))
        .as_ref()
        .and_then(text_value)
        .unwrap_or_default();
    (name, text)
}

/// The scenario's object names block, as the object-name index fields of
/// the placement rows name it (every game: `object names`).
fn object_names_block(_game: GameId) -> &'static str {
    "object names"
}

fn build_rename(env: &EditEnv<'_>, targets: &[SubjectRef], scheme: &RenameScheme) -> Result<EditBatch, String> {
    let objects: Vec<SubjectRef> = targets.iter().copied().filter(|s| matches!(s, SubjectRef::Placement { .. })).collect();
    let (here, mut skipped) = partition(env, &objects);
    nothing_left(&here, &skipped)?;
    let names = object_names_block(env.game);
    let names_len = block_len(env.tag, names).ok_or("this scenario has no object names")?;
    let mut ops = DeferredOps::default();
    let mut added = 0usize;
    for (k, subject) in here.iter().enumerate() {
        let (index, current) = object_name(env.tag, env.game, subject);
        let new_name = scheme.apply(&current, k);
        match index {
            Some(n) if n >= 0 => ops.pending.push(PendingFieldEdit { path: format!("{names}[{n}]/name"), input: new_name }),
            _ => {
                // A new object name, then the object's index to it: both block
                // ops, so they apply in order after the batch's field edits.
                if env.structure_locked.is_some() {
                    skipped.push(format!("{}: has no name, and new names need a block that can grow", subject.label()));
                    continue;
                }
                let at = names_len + added;
                added += 1;
                ops.block_ops.push(BlockOp { path: names.to_owned(), kind: BlockOpKind::GrowAndSet { len: at + 1, index: at, field: "name".to_owned(), input: new_name, fill: None } });
                let (Some(block), Some(own)) = (subject.block_id(), subject.index()) else { continue };
                let (Some(path), Some(Some(NameField::ObjectName(field)))) =
                    (subject.element_index().and_then(|i| block_path(env.game, block, &i)), row(env.game, block).map(|r| r.name))
                else {
                    continue;
                };
                let len = block_len(env.tag, &path).unwrap_or(0);
                set_after(&mut ops, &path, len, own as usize, vec![(field.to_owned(), at.to_string())]);
            }
        }
    }
    if ops.is_empty() {
        return Err(skipped.join("; "));
    }
    Ok(EditBatch { label: "Rename objects", message: format!("Renamed {} objects", here.len()), ops, after: SelectionAfter::Keep, skipped, elsewhere: Vec::new() })
}

// --- Scenario commands ----------------------------------------------------------

/// Halo CE's Drop objects (D20013, `CMainFrame__OnDropObjects` 0x478170):
/// one placement of the chosen type at each structure marker whose name
/// holds the substring, with the marker's position and rotation. Halo 2's
/// dialog is the same (`halo2.md` §2), though whether it also adds palette
/// entries is undetermined; this is CE's rule for both. The marker's
/// quaternion turns into yaw/pitch/roll through Halo 2's structure-object
/// reading (`euler_of_quaternion`) [inferred for CE].
fn build_drop_at_markers(env: &EditEnv<'_>, kind: ObjectType, palette_index: u16, substring: &str) -> Result<EditBatch, String> {
    let paths = paths_of(env.tag, env.game, kind)?;
    let len = block_len(env.tag, paths.block).ok_or_else(|| format!("{} does not resolve in this tag", paths.block))?;
    let needle = substring.to_ascii_lowercase();
    let spots: Vec<&MarkerSpot> = env.markers.iter().filter(|m| m.name.to_ascii_lowercase().contains(&needle)).collect();
    if spots.is_empty() {
        return Err(format!("no active structure marker's name holds {substring:?}"));
    }
    // Each element is built with its own id (successive salts of its type);
    // the salt is written once, past the last.
    let mut ids = IdAlloc::new(env);
    let mut elements = Vec::with_capacity(spots.len());
    for spot in &spots {
        let new = NewPlacement {
            kind,
            palette_index,
            transform: PlacementTransform { position: spot.position, rotation: euler_of_quaternion(spot.rotation), scale: None },
            unique_id: ids.next(env.tag, env.game, kind)?,
            origin_bsp: Some(spot.bsp),
        };
        elements.push(new_placement_element(env.tag, env.game, TagRole::Scenario, &new).map_err(|e| e.to_string())?);
    }
    let n = elements.len();
    let mut ops = DeferredOps::default();
    ops.pending.extend(ids.salt_edits());
    ops.block_ops.push(BlockOp { path: paths.block.to_owned(), kind: BlockOpKind::Paste { at: len, elements: Arc::from(elements) } });
    let created: Vec<SubjectRef> = (0..n).map(|k| SubjectRef::Placement { source: SubjectSource::Scenario, kind, block_index: (len + k) as u32 }).collect();
    Ok(EditBatch { label: "Drop objects", message: format!("Dropped {n} objects at markers"), ops, after: SelectionAfter::Select(created), skipped: Vec::new(), elsewhere: Vec::new() })
}

/// A rotation matrix (rows) turning `angle` radians about unit `axis`.
fn axis_rotation(axis: [f32; 3], angle: f32) -> [[f32; 3]; 3] {
    let [x, y, z] = axis;
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

fn apply(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

/// Where `op` takes a point, and the new rows of a basis (`None`: a
/// translate leaves orientations).
pub fn mass_point(op: MassTransform, p: [f32; 3]) -> [f32; 3] {
    match op {
        MassTransform::Translate { offset } => [p[0] + offset[0], p[1] + offset[1], p[2] + offset[2]],
        MassTransform::Rotate { axis, degrees } => match normalized(axis) {
            Some(axis) => apply(&axis_rotation(axis, degrees.to_radians()), p),
            None => p,
        },
        MassTransform::Mirror { point, normal } => match normalized(normal) {
            Some(n) => {
                let d = dot([p[0] - point[0], p[1] - point[1], p[2] - point[2]], n);
                [p[0] - 2.0 * d * n[0], p[1] - 2.0 * d * n[1], p[2] - 2.0 * d * n[2]]
            }
            None => p,
        },
    }
}

/// The orientation `op` gives an object turned by `e`: its forward and up
/// turned (or mirrored) and left rebuilt as `up × forward`, so a mirrored
/// object keeps a proper rotation. `None` for a translate.
pub fn mass_rotation(op: MassTransform, e: RealEulerAngles3d) -> Option<RealEulerAngles3d> {
    let [f, _, u] = euler_basis(e);
    let turn = |v: [f32; 3]| -> [f32; 3] {
        match op {
            MassTransform::Translate { .. } => v,
            MassTransform::Rotate { axis, degrees } => normalized(axis).map_or(v, |axis| apply(&axis_rotation(axis, degrees.to_radians()), v)),
            MassTransform::Mirror { normal, .. } => normalized(normal).map_or(v, |n| {
                let d = dot(v, n);
                [v[0] - 2.0 * d * n[0], v[1] - 2.0 * d * n[1], v[2] - 2.0 * d * n[2]]
            }),
        }
    };
    match op {
        MassTransform::Translate { .. } => None,
        _ => Some(euler_of_basis(basis_rows(turn(f), turn(u)))),
    }
}

/// Whether an AI element at `index` of `row` lies in a picked zone, point
/// set or squad (the hop named `zones`, `point sets` or `squads`).
fn ai_picked(row: &SubjectBlock, index: &ElementIndex, ai: &AiPicks) -> bool {
    row.block.iter().zip(index.as_slice()).any(|(hop, &i)| {
        let hop = hop.rsplit('/').next().unwrap_or_default();
        (hop.eq_ignore_ascii_case("zones") && ai.zones.contains(&i))
            || (hop.eq_ignore_ascii_case("point sets") && ai.point_sets.contains(&i))
            || (hop.eq_ignore_ascii_case("squads") && ai.squads.contains(&i))
    })
}

/// The AI rows a mass transform moves (positions only: whether Sapien turns
/// their facings is not in the census).
const AI_ROWS: [SubjectBlockId; 4] =
    [SubjectBlockId::FiringPosition, SubjectBlockId::ScriptPoint, SubjectBlockId::SquadSpawnPoint, SubjectBlockId::SquadStartingLocation];

fn build_mass_transform(env: &EditEnv<'_>, label: &'static str, op: MassTransform, bsp: Option<u8>, ai: &AiPicks) -> Result<EditBatch, String> {
    let placements = read_placements_document(env.tag, env.game).map_err(|e| format!("{e:?}"))?;
    let mut edits = Vec::new();
    for p in placements.iter().filter(|p| bsp.is_none_or(|b| p.origin_bsp == Some(b))) {
        let position = mass_point(op, p.position.to_array());
        edits.push(TransformEdit {
            subject: SubjectRef::of_placement(p),
            position: Some(RealPoint3d { x: position[0], y: position[1], z: position[2] }),
            orientation: mass_rotation(op, p.rotation).map(SubjectOrientation::Euler),
            scale: None,
        });
    }
    if *ai != AiPicks::default() {
        let table = read_subjects(env.tag.root(), env.game);
        for block in table.blocks.iter().filter(|b| AI_ROWS.contains(&b.row.id)) {
            for element in block.elements.iter().filter(|e| ai_picked(block.row, &e.index, ai)) {
                let position = mass_point(op, element.position.to_array());
                edits.push(TransformEdit {
                    subject: SubjectRef::element(element.source.into(), block.row.id, element.index),
                    position: Some(RealPoint3d { x: position[0], y: position[1], z: position[2] }),
                    orientation: None,
                    scale: None,
                });
            }
        }
    }
    if edits.is_empty() {
        return Err("no object or AI point is in what the dialog chose".to_owned());
    }
    build_transforms(env, label, &edits)
}

/// ODST's Duplicate scenario objects (dialog 20025, `CDuplicateObjectsDlg`
/// "From BSP / To BSP", 0x1400B58D0): what the copy does past the dialog is
/// compiled out in Reach and Halo 4 and not in the census for ODST, so this
/// is Baboon's reading: a copy of every placement whose origin BSP is
/// `from`, at the same place, with `to` as its origin BSP and a new unique
/// id.
fn build_duplicate_between_bsps(env: &EditEnv<'_>, from: u8, to: u8) -> Result<EditBatch, String> {
    if from == to {
        return Err("choose two different BSPs".to_owned());
    }
    let placements = read_placements_document(env.tag, env.game).map_err(|e| format!("{e:?}"))?;
    let chosen: Vec<SubjectRef> = placements.iter().filter(|p| p.origin_bsp == Some(from)).map(SubjectRef::of_placement).collect();
    if chosen.is_empty() {
        return Err(format!("no object's origin BSP is {from}"));
    }
    let mut ops = DeferredOps::default();
    let mut created = Vec::new();
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as u32;
    for (path, list) in by_block(env.game, &chosen) {
        let len = block_len(env.tag, &path).unwrap_or(0);
        let elements: Vec<TagBlockElement> = list.iter().filter_map(|s| snapshot(env.tag, &path, s.index().unwrap_or(0) as usize)).collect();
        let n = elements.len();
        ops.block_ops.push(BlockOp { path: path.clone(), kind: BlockOpKind::Duplicates { at: len, elements: Arc::from(elements) } });
        for (k, subject) in list.iter().take(n).enumerate() {
            let SubjectRef::Placement { kind, block_index, .. } = *subject else { continue };
            let paths = paths_of(env.tag, env.game, kind)?;
            // H3 `scenario_duplicate_bsp_objects` (S 0x1404363B0, P3-A's
            // reading): the copy's id keeps the old id's salt (`& 0x3FFF`)
            // with the target BSP as the editor BSP, H3/ODST's id layout
            // (`salt | (bsp + 1) << 14 | (time << 9) & 0xFFF80000`).
            let mut fields = vec![(paths.name.to_owned(), "NONE".to_owned())];
            if let Some(field) = paths.unique_id {
                let old = value_at(env.tag, &paths.field_path(block_index, field)).as_ref().and_then(index_value).unwrap_or(0) as u32;
                let id = (old & 0x3FFF) | ((u32::from(to) + 1) << 14) | ((time << 9) & 0xFFF8_0000);
                fields.push((field.to_owned(), (id as i32).to_string()));
            }
            if let Some(field) = paths.origin_bsp {
                fields.push((field.to_owned(), to.to_string()));
            }
            set_after(&mut ops, &path, len + n, len + k, fields);
            created.push(at_index(subject, (len + k) as u32));
        }
    }
    Ok(EditBatch {
        label: "Duplicate between BSPs",
        message: format!("Duplicated {} objects from BSP {from} to BSP {to}", created.len()),
        ops,
        after: SelectionAfter::Select(created),
        skipped: Vec::new(),
        elsewhere: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Commands, shortcuts, the queue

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

    /// Whether `game`'s Sapien has it (plan §1.2): copy/apply transform and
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
    /// What Sapien binds, for the help overlay.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub sapien: &'static str,
}

const fn chord(key: egui::Key, command: bool, alt: bool, shift: bool) -> Chord {
    Chord { key, command, alt, shift: Some(shift) }
}

/// The edit shortcuts the viewport answers while it has the keyboard
/// (plan §2.5; Sapien's Ctrl is Cmd on macOS, Ctrl elsewhere). Cut, Copy and
/// Paste also arrive as egui's clipboard events ([`read_shortcuts`]).
/// None collides with the camera bindings (`input::bindings::KEY_BINDINGS`).
pub const EDIT_BINDINGS: &[EditBinding] = &[
    EditBinding { command: EditCommand::Delete, chord: chord(egui::Key::Delete, false, false, false), sapien: "Delete (all)" },
    EditBinding { command: EditCommand::Delete, chord: chord(egui::Key::Backspace, false, false, false), sapien: "Delete (all); a Mac laptop has no Delete key" },
    EditBinding { command: EditCommand::Cut, chord: chord(egui::Key::Delete, false, false, true), sapien: "Shift+Del cut (CE hierarchy)" },
    EditBinding { command: EditCommand::Cut, chord: chord(egui::Key::X, true, false, false), sapien: "Ctrl+X (CE, R, H4)" },
    EditBinding { command: EditCommand::Copy, chord: chord(egui::Key::C, true, false, false), sapien: "Ctrl+C (CE, R, H4)" },
    EditBinding { command: EditCommand::Paste, chord: chord(egui::Key::V, true, false, false), sapien: "Ctrl+V (CE, R, H4)" },
    EditBinding { command: EditCommand::Duplicate, chord: chord(egui::Key::D, true, false, true), sapien: "Duplicate (OD+ menu); owner: Cmd/Ctrl+Shift+D" },
    EditBinding { command: EditCommand::Open(DialogKind::DropAtMarkers), chord: chord(egui::Key::D, true, false, false), sapien: "Ctrl+D drop objects (CE, H2)" },
    EditBinding { command: EditCommand::CopyTransform, chord: chord(egui::Key::K, true, false, false), sapien: "Ctrl+K (H2+)" },
    EditBinding { command: EditCommand::ApplyTransform, chord: chord(egui::Key::L, true, false, false), sapien: "Ctrl+L (H2+)" },
    EditBinding { command: EditCommand::ResetZ, chord: chord(egui::Key::Z, true, true, false), sapien: "Ctrl+Alt+Z (H2+)" },
    EditBinding { command: EditCommand::ResetZAgain, chord: chord(egui::Key::End, false, false, false), sapien: "– (Baboon: End drops to ground)" },
    EditBinding { command: EditCommand::SnapToNormal, chord: chord(egui::Key::N, false, false, false), sapien: "N (CE)" },
];

/// The edit command a press runs in `game`, if any.
pub fn command_for(key: egui::Key, modifiers: egui::Modifiers, game: Option<GameId>) -> Option<EditCommand> {
    EDIT_BINDINGS.iter().find(|b| b.chord.matches(key, modifiers) && b.command.offered(game)).map(|b| b.command)
}

/// The edit shortcuts and clipboard events of this frame, when the level
/// view has the keyboard (the pointer over it, or it focused, and no text
/// field taking keys): each is taken out of the frame's events and queued.
/// The panel calls it after the view's own input (lead line).
pub fn read_shortcuts(ctx: &egui::Context, response: &egui::Response, tab_key: &str, game: Option<GameId>) {
    if ctx.egui_wants_keyboard_input() || !(response.hovered() || response.has_focus()) {
        return;
    }
    let commands = ctx.input_mut(|input| take_commands(&mut input.events, game));
    for command in commands {
        request_command(ctx, tab_key, command);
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

/// What waits for the next flush.
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    Action(EditAction),
    Command(EditCommand),
    /// An action waiting, since `since` (seconds, egui's clock), for the
    /// merged tags it writes into to be read ([`documents_missing`]).
    Waiting { action: EditAction, since: f64 },
}

/// How long an action waits for the merged tags it writes into to be read
/// before it runs without them (and refuses their part).
const DOCUMENT_WAIT_SECONDS: f64 = 20.0;

#[derive(Debug, Clone, Default)]
struct EditQueue(VecDeque<Pending>);

/// Queue `action` for `tab_key`'s next flush.
pub fn request(ctx: &egui::Context, tab_key: &str, action: EditAction) {
    with_tab_state::<EditQueue, _>(ctx, tab_key, |q| q.0.push_back(Pending::Action(action)));
    ctx.request_repaint();
}

/// Whether `tab_key` has an action or command waiting for a flush (a
/// drag's preview stays while its commit does).
pub fn has_pending(ctx: &egui::Context, tab_key: &str) -> bool {
    with_tab_state::<EditQueue, _>(ctx, tab_key, |q| !q.0.is_empty())
}

/// The actions waiting in `tab_key`'s queue, taken out of it (tests).
#[cfg(test)]
pub fn take_queued_actions(ctx: &egui::Context, tab_key: &str) -> Vec<EditAction> {
    with_tab_state::<EditQueue, _>(ctx, tab_key, |q| {
        q.0.drain(..)
            .filter_map(|pending| match pending {
                Pending::Action(action) | Pending::Waiting { action, .. } => Some(action),
                Pending::Command(_) => None,
            })
            .collect()
    })
}

/// Queue `command` for `tab_key`'s next flush.
pub fn request_command(ctx: &egui::Context, tab_key: &str, command: EditCommand) {
    with_tab_state::<EditQueue, _>(ctx, tab_key, |q| q.0.push_back(Pending::Command(command)));
    ctx.request_repaint();
}

/// A tool request for P3-D, whose collision queries answer it with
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
            _ => &[ResetZDirection::Both, ResetZDirection::Down],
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

#[derive(Debug, Clone, Default)]
struct ToolRequests {
    pending: Option<ToolRequest>,
    reset_z: ResetZParams,
}

/// Leave a tool request for P3-D (the last one wins).
pub fn set_tool_request(ctx: &egui::Context, tab_key: &str, request: ToolRequest) {
    with_tab_state::<ToolRequests, _>(ctx, tab_key, |r| {
        if let ToolRequest::ResetZ(params) = request {
            r.reset_z = params;
        }
        r.pending = Some(request);
    });
    ctx.request_repaint();
}

/// The tool request waiting, taken (P3-D).
pub fn take_tool_request(ctx: &egui::Context, tab_key: &str) -> Option<ToolRequest> {
    with_tab_state::<ToolRequests, _>(ctx, tab_key, |r| r.pending.take())
}

/// Reset object Z's last values (the dialog opens with them; `End` uses
/// them).
pub fn reset_z_params(ctx: &egui::Context, tab_key: &str) -> ResetZParams {
    with_tab_state::<ToolRequests, _>(ctx, tab_key, |r| r.reset_z)
}

#[derive(Debug, Clone, Default)]
struct Copied(Option<CopiedTransform>);

/// The tab's copied transform.
pub fn copied_transform(ctx: &egui::Context, tab_key: &str) -> Option<CopiedTransform> {
    with_tab_state::<Copied, _>(ctx, tab_key, |c| c.0)
}

#[derive(Debug, Clone, Default)]
struct DialogRequest(Option<DialogKind>);

/// Ask the toolbar to open `kind`.
pub fn open_dialog(ctx: &egui::Context, tab_key: &str, kind: DialogKind) {
    with_tab_state::<DialogRequest, _>(ctx, tab_key, |d| d.0 = Some(kind));
    ctx.request_repaint();
}

/// The dialog asked for, taken (the toolbar).
pub fn take_dialog_request(ctx: &egui::Context, tab_key: &str) -> Option<DialogKind> {
    with_tab_state::<DialogRequest, _>(ctx, tab_key, |d| d.0.take())
}

/// The tab's selection.
pub fn selection(ctx: &egui::Context, tab_key: &str) -> Vec<SubjectRef> {
    with_tab_state::<EditorTabState, _>(ctx, tab_key, |e| e.selection.subjects().to_vec())
}

/// Run the tab's next queued request (one a frame; the toolbar calls it
/// first thing, inside the card scope).
pub fn flush(cx: &mut CardCx<'_, '_>) {
    let (next, more) = cx.tab_state::<EditQueue, _>(|q| {
        let next = q.0.pop_front();
        (next, !q.0.is_empty())
    });
    if more {
        cx.ctx.request_repaint();
    }
    match next {
        Some(Pending::Action(action)) => run_or_wait(cx, action, None),
        Some(Pending::Waiting { action, since }) => run_or_wait(cx, action, Some(since)),
        Some(Pending::Command(command)) => run_command(cx, command),
        None => {}
    }
}

/// Run `action`, unless it writes into merged tags (resource tags) not open
/// yet: those are asked for once (held for the tab, as the Material Editor
/// holds its shader) and the action waits at the front of the queue for
/// them, up to [`DOCUMENT_WAIT_SECONDS`], then runs and refuses what is
/// still not open. `since`: when it started waiting.
fn run_or_wait(cx: &mut CardCx<'_, '_>, action: EditAction, since: Option<f64>) {
    let now = cx.ctx.input(|input| input.time);
    let missing = match (cx.game, cx.edit.as_deref()) {
        (Some(game), Some(edit)) => documents_missing(edit.open_tags, cx.loaded.as_deref(), game, &action),
        _ => Vec::new(),
    };
    if !missing.is_empty() && since.is_none_or(|since| now - since < DOCUMENT_WAIT_SECONDS) {
        if since.is_none()
            && let Some(edit) = cx.edit.as_deref_mut()
        {
            edit.out.hold_documents.extend(missing);
        }
        cx.tab_state::<EditQueue, _>(|q| q.0.push_front(Pending::Waiting { action, since: since.unwrap_or(now) }));
        cx.ctx.request_repaint();
        return;
    }
    let _ = run(cx, &action);
}

/// Run `command` on the tab's selection now.
pub fn run_command(cx: &mut CardCx<'_, '_>, command: EditCommand) {
    if !command.offered(cx.game) {
        return;
    }
    let ctx = cx.ctx.clone();
    let key = cx.tab_key.to_owned();
    let selected = selection(&ctx, &key);
    match command {
        EditCommand::Copy => copy_selection(cx, &selected),
        EditCommand::Cut => {
            let _ = run(cx, &EditAction::Cut(selected));
        }
        EditCommand::Paste => {
            let _ = run(cx, &EditAction::Paste { at: None });
        }
        EditCommand::Duplicate => {
            let _ = run(cx, &EditAction::Duplicate(selected));
        }
        EditCommand::Delete => {
            let _ = run(cx, &EditAction::Delete(selected));
        }
        EditCommand::CopyTransform => match cx.game.ok_or_else(|| "the game is not known".to_owned()).and_then(|game| copy_transform(cx.tag, game, &selected)) {
            Ok(copied) => {
                with_tab_state::<Copied, _>(&ctx, &key, |c| c.0 = Some(copied));
                cx.log(LogLevel::Info, "copied object orientation");
            }
            Err(why) => cx.log(LogLevel::Warning, format!("Copy transform: {why}")),
        },
        EditCommand::ApplyTransform => {
            let _ = run(cx, &EditAction::ApplyTransform(selected));
        }
        EditCommand::ResetZ => open_dialog(&ctx, &key, DialogKind::ResetZ),
        EditCommand::ResetZAgain => set_tool_request(&ctx, &key, ToolRequest::ResetZ(reset_z_params(&ctx, &key))),
        EditCommand::SnapToNormal => set_tool_request(&ctx, &key, ToolRequest::SnapToNormal),
        EditCommand::Open(kind) => open_dialog(&ctx, &key, kind),
    }
}

/// Put the selection on the clipboard.
fn copy_selection(cx: &mut CardCx<'_, '_>, selected: &[SubjectRef]) {
    let Some(game) = cx.game else { return };
    let document_id = cx.edit.as_deref().map_or(0, |edit| edit.document_revision.0);
    let source = ClipSource { tab_key: cx.tab_key.to_owned(), document_id };
    let (clip, skipped) = clipboard::copy(cx.tag, game, source, selected);
    for why in &skipped {
        cx.log(LogLevel::Warning, format!("Copy: {why}"));
    }
    if clip.entries.is_empty() {
        cx.log(LogLevel::Warning, "Copy: nothing to copy");
        return;
    }
    cx.log(LogLevel::Info, format!("Copied {}", clip.entries.len()));
    clipboard::set(&cx.ctx, clip);
}

/// Each merged source's name, as the refusals say it.
fn merged_names(loaded: Option<&LoadedLevel>) -> Vec<String> {
    loaded.map_or_else(Vec::new, |l| l.level.scenario.merges.sources.iter().map(|s| format!("{}.{}", s.path, s.group)).collect())
}

/// Why a structural action (`structural`) on `subjects` would be refused
/// in `cx`'s tab now, for a button's tooltip; `None` when it would not.
pub fn why_refused(cx: &CardCx<'_, '_>, subjects: &[SubjectRef], structural: bool) -> Option<String> {
    let Some(edit) = cx.edit.as_deref() else { return Some("the tab has no editor".to_owned()) };
    if !edit.editable {
        return Some("the kit is read-only".to_owned());
    }
    if structural && edit.structure_locked {
        return Some(STRUCTURE_LOCKED.to_owned());
    }
    let game = cx.game?;
    let merged = merged_names(cx.loaded.as_deref());
    let env = EditEnv { tag: cx.tag, game, structure_locked: None, merged: &merged, document_id: 0, clipboard: None, copied: None, markers: &[], scenario_path: "", merged_docs: &[] };
    let (here, skipped) = partition(&env, subjects);
    (!subjects.is_empty() && here.is_empty()).then(|| skipped.join("; "))
}

/// Build `action` against the tab's document and submit it (one labelled
/// undo step). `Err` is the refusal, also in the Log card.
pub fn run(cx: &mut CardCx<'_, '_>, action: &EditAction) -> Result<(), String> {
    let label = action.label();
    let Some(game) = cx.game else { return refuse(cx, label, "the game is not known".to_owned()) };
    let (document_id, locked) = match cx.edit.as_deref() {
        Some(edit) => (edit.document_revision.0, edit.structure_locked),
        None => return refuse(cx, label, "the tab has no editor".to_owned()),
    };
    let clip = clipboard::get(&cx.ctx);
    let copied = copied_transform(&cx.ctx, cx.tab_key);
    let markers = markers_of(cx.loaded.as_deref());
    let merged = merged_names(cx.loaded.as_deref());
    let scenario_path = cx.loaded.as_ref().map_or_else(String::new, |l| l.level.scenario.path.clone());
    let open = cx.edit.as_deref().and_then(|edit| edit.open_tags);
    let merged_docs = merged_documents(open, cx.loaded.as_deref());
    let env = EditEnv {
        tag: cx.tag,
        game,
        structure_locked: locked.then_some(STRUCTURE_LOCKED),
        merged: &merged,
        document_id,
        clipboard: clip.as_deref(),
        copied,
        markers: &markers,
        scenario_path: &scenario_path,
        merged_docs: &merged_docs,
    };
    let batch = match build(&env, action) {
        Ok(batch) => batch,
        Err(why) => return refuse(cx, label, why),
    };
    if let EditAction::Cut(subjects) = action {
        let source = ClipSource { tab_key: cx.tab_key.to_owned(), document_id };
        let (clip, _) = clipboard::copy(cx.tag, game, source, subjects);
        if !clip.entries.is_empty() {
            clipboard::set(&cx.ctx, clip);
        }
    }
    submit(cx, batch)
}

/// Log `why` as `label`'s refusal, and return it.
fn refuse(cx: &CardCx<'_, '_>, label: &str, why: String) -> Result<(), String> {
    cx.log(LogLevel::Warning, format!("{label}: {why}"));
    Err(why)
}

/// Queue `ops` as one labelled undo step (P3-E's multi-select edits).
pub fn submit_ops(cx: &mut CardCx<'_, '_>, label: &'static str, ops: DeferredOps) -> Result<(), String> {
    submit(cx, EditBatch { label, message: String::new(), ops, after: SelectionAfter::Keep, skipped: Vec::new(), elsewhere: Vec::new() })
}

/// Hand `batch` to the pane (`EditOutputs::labelled_steps`, applied after
/// the draw with `UndoStep::Own`) and move the selection as it says.
fn submit(cx: &mut CardCx<'_, '_>, batch: EditBatch) -> Result<(), String> {
    let EditBatch { label, message, ops, after, skipped, elsewhere } = batch;
    let queued = match cx.edit.as_deref_mut() {
        None => Err("the tab has no editor".to_owned()),
        Some(edit) if !edit.editable => Err("the kit is read-only".to_owned()),
        Some(edit) => {
            if !ops.is_empty() {
                edit.out.labelled_steps.push((label, ops));
            }
            for (tag_key, opened_at, ops) in elsewhere {
                edit.out.labelled_steps_elsewhere.push(ElsewhereStep { tag_key, opened_at, label, ops });
            }
            Ok(())
        }
    };
    if let Err(why) = queued {
        cx.log(LogLevel::Warning, format!("{label}: {why}"));
        return Err(why);
    }
    with_tab_state::<EditorTabState, _>(&cx.ctx, cx.tab_key, |editor| apply_selection(editor, &after));
    for why in &skipped {
        cx.log(LogLevel::Warning, format!("{label}: {why}"));
    }
    if !message.is_empty() {
        cx.log(LogLevel::Info, message);
    }
    Ok(())
}

/// The selection (and its history) once a batch applied.
pub fn apply_selection(editor: &mut EditorTabState, after: &SelectionAfter) {
    match after {
        SelectionAfter::Keep => {}
        SelectionAfter::Deleted(order) => {
            for deleted in order {
                editor.remap(|s| s.after_delete(deleted));
            }
        }
        SelectionAfter::Select(subjects) => {
            editor.select(Selection::from_subjects(subjects.iter().copied()));
        }
    }
}

// ---------------------------------------------------------------------------
// Lists the dialogs read

/// The object types `game`'s scenario places, with their palette entries'
/// tag paths (an empty palette: no entry to place).
pub fn palettes(tag: &TagFile, game: GameId) -> Vec<(ObjectType, Vec<String>)> {
    rows_for(game)
        .filter_map(|r| {
            let SubjectBlockId::Object(kind) = r.id else { return None };
            let palette = r.palette?;
            let len = block_len(tag, palette.block)?;
            let names = (0..len)
                .map(|i| match value_at(tag, &format!("{}[{i}]/{}", palette.block, palette.reference)) {
                    Some(TagFieldData::TagReference(reference)) => reference.group_tag_and_name.map_or_else(|| "NONE".to_owned(), |(_, path)| path),
                    _ => format!("#{i}"),
                })
                .collect();
            Some((kind, names))
        })
        .collect()
}

/// The names of a block's elements (`name`, or `#i`).
fn element_names(tag: &TagFile, block: &str) -> Vec<String> {
    let len = block_len(tag, block).unwrap_or(0);
    (0..len).map(|i| value_at(tag, &format!("{block}[{i}]/name")).as_ref().and_then(text_value).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("#{i}"))).collect()
}

/// The zones, point sets and squads the mass transforms can take along,
/// named as stored (paths from the subject table's AI rows).
pub fn ai_lists(tag: &TagFile, game: GameId) -> (Vec<String>, Vec<String>, Vec<String>) {
    let prefix = |id: SubjectBlockId, hop: &str| -> Option<String> {
        let r = row(game, id)?;
        let at = r.block.iter().position(|h| h.rsplit('/').next().is_some_and(|last| last.eq_ignore_ascii_case(hop)))?;
        let mut path = String::new();
        for (k, h) in r.block[..=at].iter().enumerate() {
            if k > 0 {
                path.push_str("[0]/");
            }
            path.push_str(h);
        }
        Some(path)
    };
    let list = |path: Option<String>| path.map_or_else(Vec::new, |p| element_names(tag, &p));
    (
        list(prefix(SubjectBlockId::FiringPosition, "zones")),
        list(prefix(SubjectBlockId::ScriptPoint, "point sets")),
        list(prefix(SubjectBlockId::SquadSpawnPoint, "squads").or_else(|| prefix(SubjectBlockId::SquadStartingLocation, "squads"))),
    )
}

/// How many structure markers' names hold `substring`.
pub fn markers_matching(markers: &[MarkerSpot], substring: &str) -> usize {
    let needle = substring.to_ascii_lowercase();
    markers.iter().filter(|m| m.name.to_ascii_lowercase().contains(&needle)).count()
}

/// The view's context-menu edit items (plan §1.3), for the panel's
/// `LevelInput::menu_items` (lead line): each queues its command, or for
/// Paste here a paste centred on the point under the menu.
pub fn context_menu_items(ui: &mut egui::Ui, tab_key: &str, game: Option<GameId>, hit_point: Option<[f32; 3]>) {
    let ctx = ui.ctx().clone();
    let any = !selection(&ctx, tab_key).is_empty();
    let clip = clipboard::get(&ctx).is_some_and(|c| Some(c.game) == game);
    let item = |ui: &mut egui::Ui, label: &str, enabled: bool| ui.add_enabled(enabled, egui::Button::new(label)).clicked();
    for command in [EditCommand::Cut, EditCommand::Copy] {
        if item(ui, command.label(), any) {
            request_command(&ctx, tab_key, command);
            crate::app::ui_kit::button_icons::close_menu(ui);
        }
    }
    if item(ui, "Paste here", clip && hit_point.is_some()) {
        let at = hit_point.map(|p| RealPoint3d { x: p[0], y: p[1], z: p[2] });
        request(&ctx, tab_key, EditAction::Paste { at });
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
            request_command(&ctx, tab_key, command);
            crate::app::ui_kit::button_icons::close_menu(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::TagDocument;
    use crate::core::document::apply::apply_deferred_ops;

    const GAME: GameId = GameId::Halo3;

    fn scenario() -> TagFile {
        TagFile::new(locate_definitions_root().join("halo3_mcc/scenario.json")).unwrap()
    }

    fn add(tag: &mut TagFile, block: &str, count: usize) {
        let mut root = tag.root_mut();
        let mut field = root.field_mut(block).unwrap();
        let mut block = field.as_block_mut().unwrap();
        for _ in 0..count {
            block.add_element();
        }
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        tag.root_mut().field_path_mut(path).unwrap_or_else(|| panic!("{path}")).set(value).unwrap();
    }

    fn point(x: f32, y: f32, z: f32) -> RealPoint3d {
        RealPoint3d { x, y, z }
    }

    fn scenery(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    /// Six scenery of palette entry 0, scenery[i] at (i, 0, 0).
    fn six_scenery() -> TagFile {
        let mut tag = scenario();
        add(&mut tag, "scenery palette", 1);
        add(&mut tag, "scenery", 6);
        for i in 0..6 {
            set(&mut tag, &format!("scenery[{i}]/type"), TagFieldData::ShortBlockIndex(0));
            set(&mut tag, &format!("scenery[{i}]/object data/position"), TagFieldData::RealPoint3d(point(i as f32, 0.0, 0.0)));
        }
        tag
    }

    fn env<'a>(tag: &'a TagFile, merged: &'a [String]) -> EditEnv<'a> {
        EditEnv { tag, game: GAME, structure_locked: None, merged, document_id: 1, clipboard: None, copied: None, markers: &[], scenario_path: "levels\\test\\test", merged_docs: &[] }
    }

    /// Apply a batch as the pane does: index targets loaded, one call, the
    /// step closed.
    fn apply(doc: &mut TagDocument, batch: EditBatch) {
        let mut ops = batch.ops;
        if !ops.block_ops.is_empty() {
            ops.index_targets = Some(crate::core::index_targets::load(Some(&locate_definitions_root()), Some(GAME), false));
        }
        apply_deferred_ops(doc, ops, batch.label, Some(GAME));
        doc.journal.end_edit_window();
    }

    fn x_of(tag: &TagFile, i: usize) -> f32 {
        match value_at(tag, &format!("scenery[{i}]/object data/position")) {
            Some(TagFieldData::RealPoint3d(p)) => p.x,
            other => panic!("scenery[{i}]: {other:?}"),
        }
    }

    fn xs(tag: &TagFile) -> Vec<f32> {
        (0..block_len(tag, "scenery").unwrap()).map(|i| x_of(tag, i)).collect()
    }

    /// Deleting [2, 5] removes exactly those two (the rest keep their
    /// order); control: the same two indices lowest first leave the old 5
    /// in place (after 2 goes, index 5 is past the end).
    #[test]
    fn deleting_two_and_five_removes_those_two() {
        let tag = six_scenery();
        let batch = build(&env(&tag, &[]), &EditAction::Delete(vec![scenery(2), scenery(5)])).unwrap();
        let deletes: Vec<usize> = batch.ops.block_ops.iter().map(|op| match op.kind {
            BlockOpKind::Delete(i) => i,
            _ => panic!("only deletes"),
        }).collect();
        assert_eq!(deletes, [5, 2], "highest first");
        let mut doc = TagDocument::clean(tag.clone());
        apply(&mut doc, batch);
        assert_eq!(xs(doc.tag()), [0.0, 1.0, 3.0, 4.0]);
        // Control: lowest first takes the wrong one.
        let mut wrong = TagDocument::clean(tag);
        let mut ops = DeferredOps::default();
        ops.block_ops.push(BlockOp { path: "scenery".to_owned(), kind: BlockOpKind::Delete(2) });
        ops.block_ops.push(BlockOp { path: "scenery".to_owned(), kind: BlockOpKind::Delete(5) });
        apply(&mut wrong, EditBatch { label: "x", message: String::new(), ops, after: SelectionAfter::Keep, skipped: Vec::new(), elsewhere: Vec::new() });
        assert_ne!(xs(wrong.tag()), [0.0, 1.0, 3.0, 4.0]);
    }

    /// The selection after the delete: 2 and 5 are gone, 3 became 2;
    /// control: an element of another block keeps its index.
    #[test]
    fn a_delete_remaps_the_selection() {
        let tag = six_scenery();
        let batch = build(&env(&tag, &[]), &EditAction::Delete(vec![scenery(2), scenery(5)])).unwrap();
        let biped = SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Biped, block_index: 4 };
        let mut editor = EditorTabState::default();
        editor.select(Selection::from_subjects([scenery(2), scenery(3), scenery(5), biped]));
        apply_selection(&mut editor, &batch.after);
        assert_eq!(editor.selection.subjects(), &[scenery(2), biped]);
    }

    /// A move writes the new position and nothing else; one action is one
    /// journal step, and undoing it restores the tag's exact bytes. Control:
    /// a second action is a second step.
    #[test]
    fn a_move_is_one_step_and_undo_restores_the_bytes() {
        let tag = six_scenery();
        let before = tag.write_to_bytes().unwrap();
        let mut doc = TagDocument::clean(tag);
        let edits = vec![TransformEdit { subject: scenery(1), position: Some(point(9.0, 8.0, 7.0)), orientation: None, scale: None }];
        let batch = build(&env(doc.tag(), &[]), &EditAction::SetTransforms { label: "Move objects", edits }).unwrap();
        apply(&mut doc, batch);
        assert_eq!(value_at(doc.tag(), "scenery[1]/object data/position"), Some(TagFieldData::RealPoint3d(point(9.0, 8.0, 7.0))));
        assert_eq!(x_of(doc.tag(), 2), 2.0, "another element is untouched");
        let after_one = doc.tag().write_to_bytes().unwrap();
        let edits = vec![TransformEdit { subject: scenery(2), position: Some(point(5.0, 5.0, 5.0)), orientation: None, scale: None }];
        let batch = build(&env(doc.tag(), &[]), &EditAction::SetTransforms { label: "Move objects", edits }).unwrap();
        apply(&mut doc, batch);
        let (state, label) = doc.journal_undo().expect("the second step");
        assert_eq!(label, "Move objects");
        assert_eq!(state.test_bytes(), after_one, "undo of the second leaves the first");
        doc.replace(state.test_tag());
        let (state, _) = doc.journal_undo().expect("the first step");
        assert_eq!(state.test_bytes(), before, "the exact prior bytes");
        assert!(doc.journal_undo().is_none(), "two actions, two steps");
    }

    /// An action on a merged placement queues no op and says why; control:
    /// with a scenario element beside it, that one is edited and the merged
    /// one is reported.
    #[test]
    fn an_action_on_a_merged_placement_is_refused_with_its_reason() {
        let tag = six_scenery();
        let merged_names = ["levels\\x\\x_scenery.scenario_scenery_resource".to_owned()];
        let merged = SubjectRef::Placement { source: SubjectSource::Merged(0), kind: ObjectType::Scenery, block_index: 0 };
        let why = build(&env(&tag, &merged_names), &EditAction::Delete(vec![merged])).err().expect("refused");
        assert!(why.contains("lives in levels\\x\\x_scenery.scenario_scenery_resource") && why.contains("open it to edit"), "{why}");
        let edits = vec![TransformEdit { subject: merged, position: Some(point(1.0, 1.0, 1.0)), orientation: None, scale: None }];
        assert!(build(&env(&tag, &merged_names), &EditAction::SetTransforms { label: "Move objects", edits }).is_err());
        let mixed = build(&env(&tag, &merged_names), &EditAction::Delete(vec![merged, scenery(1)])).unwrap();
        assert_eq!(mixed.ops.block_ops.len(), 1);
        assert_eq!(mixed.skipped.len(), 1);
    }

    /// A locked structure refuses a delete, a duplicate and a paste but not
    /// a move (value edits patch in place).
    #[test]
    fn a_locked_structure_refuses_only_structural_actions() {
        let tag = six_scenery();
        let mut locked = env(&tag, &[]);
        locked.structure_locked = Some(STRUCTURE_LOCKED);
        assert_eq!(build(&locked, &EditAction::Delete(vec![scenery(1)])).err().as_deref(), Some(STRUCTURE_LOCKED));
        assert!(build(&locked, &EditAction::Duplicate(vec![scenery(1)])).is_err());
        let edits = vec![TransformEdit { subject: scenery(1), position: Some(point(1.0, 1.0, 1.0)), orientation: None, scale: None }];
        assert!(build(&locked, &EditAction::SetTransforms { label: "Move objects", edits }).is_ok());
    }

    /// A duplicate appends copies at the same place and selects them;
    /// control: the originals are unchanged.
    #[test]
    fn a_duplicate_appends_copies_and_selects_them() {
        let tag = six_scenery();
        let batch = build(&env(&tag, &[]), &EditAction::Duplicate(vec![scenery(4), scenery(1)])).unwrap();
        assert_eq!(batch.after, SelectionAfter::Select(vec![scenery(6), scenery(7)]));
        let mut doc = TagDocument::clean(tag);
        apply(&mut doc, batch);
        assert_eq!(xs(doc.tag()), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 4.0, 1.0]);
    }

    /// Cut then paste into the same document puts the element back at the
    /// end, at its place; a paste-here centres it on the point. Control: a
    /// clipboard from another game is refused.
    #[test]
    fn a_paste_appends_the_clipboard_and_paste_here_moves_it() {
        let tag = six_scenery();
        let source = ClipSource { tab_key: "t".to_owned(), document_id: 1 };
        let (clip, _) = clipboard::copy(&tag, GAME, source, &[scenery(3)]);
        let mut e = env(&tag, &[]);
        e.clipboard = Some(&clip);
        let batch = build(&e, &EditAction::Paste { at: Some(point(20.0, 1.0, 2.0)) }).unwrap();
        assert_eq!(batch.after, SelectionAfter::Select(vec![scenery(6)]));
        let mut doc = TagDocument::clean(tag.clone());
        apply(&mut doc, batch);
        assert_eq!(value_at(doc.tag(), "scenery[6]/object data/position"), Some(TagFieldData::RealPoint3d(point(20.0, 1.0, 2.0))));
        let mut other = clip.clone();
        other.game = GameId::HaloReach;
        e.clipboard = Some(&other);
        assert!(build(&e, &EditAction::Paste { at: None }).err().unwrap().contains("clipboard"));
    }

    /// Apply transform writes the copied rotation to each selected object;
    /// Halo 3 copies no position (Halo 4 does: the control).
    #[test]
    fn apply_transform_writes_the_copied_rotation() {
        let _unit = crate::core::format::AngleUnitGuard::set(true);
        let mut tag = six_scenery();
        let rotation = RealEulerAngles3d { yaw: 0.5, pitch: 0.25, roll: -0.125 };
        set(&mut tag, "scenery[0]/object data/rotation", TagFieldData::RealEulerAngles3d(rotation));
        let copied = copy_transform(&tag, GAME, &[scenery(0)]).unwrap();
        assert_eq!(copied.position, None);
        assert!(copy_transform(&tag, GAME, &[scenery(0), scenery(1)]).is_err(), "exactly one");
        assert!(copy_includes_position(GameId::Halo4) && !copy_includes_position(GAME));
        let mut e = env(&tag, &[]);
        e.copied = Some(copied);
        let batch = build(&e, &EditAction::ApplyTransform(vec![scenery(3)])).unwrap();
        assert!(batch.message.contains("applying object orientation to object 3"), "{}", batch.message);
        let mut doc = TagDocument::clean(tag);
        apply(&mut doc, batch);
        let Some(TagFieldData::RealEulerAngles3d(written)) = value_at(doc.tag(), "scenery[3]/object data/rotation") else { panic!() };
        for (a, b) in [(written.yaw, 0.5), (written.pitch, 0.25), (written.roll, -0.125)] {
            assert!((a - b).abs() < 1e-5, "{written:?}");
        }
        assert_eq!(x_of(doc.tag(), 3), 3.0, "position kept");
    }

    /// The basis inverse undoes the engine's basis; control: swapping yaw
    /// and roll does not.
    #[test]
    fn the_basis_inverse_matches_the_engines_basis() {
        for (yaw, pitch, roll) in [(0.3, -0.7, 1.1), (-2.0, 0.4, 0.0), (1.0, 1.2, -2.5)] {
            let e = RealEulerAngles3d { yaw, pitch, roll };
            let back = euler_of_basis(euler_basis(e));
            let (a, b) = (euler_basis(e), euler_basis(back));
            for r in 0..3 {
                for c in 0..3 {
                    assert!((a[r][c] - b[r][c]).abs() < 1e-5, "{e:?} → {back:?}");
                }
            }
            let swapped = euler_basis(RealEulerAngles3d { yaw: roll, pitch, roll: yaw });
            assert!((0..3).any(|r| (0..3).any(|c| (a[r][c] - swapped[r][c]).abs() > 1e-3)));
        }
        // A quarter turn about z moves +x to +y and turns the yaw by 90°.
        let op = MassTransform::Rotate { axis: [0.0, 0.0, 1.0], degrees: 90.0 };
        let p = mass_point(op, [1.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-5 && (p[1] - 1.0).abs() < 1e-5, "{p:?}");
        let turned = mass_rotation(op, RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 }).unwrap();
        assert!((euler_basis(turned)[0][1] - 1.0).abs() < 1e-5, "forward is +y: {turned:?}");
        assert!(mass_rotation(MassTransform::Translate { offset: [1.0, 0.0, 0.0] }, turned).is_none());
    }

    /// A mass translate moves every object; control: one limited to a BSP
    /// no object is in moves none and says so.
    #[test]
    fn a_mass_translate_moves_every_object_of_its_bsp() {
        let tag = six_scenery();
        let op = MassTransform::Translate { offset: [10.0, 0.0, 0.0] };
        let batch = build(&env(&tag, &[]), &EditAction::MassTransform { op, bsp: None, ai: AiPicks::default() }).unwrap();
        assert_eq!(batch.label, "Mass Transform");
        let mut doc = TagDocument::clean(tag.clone());
        apply(&mut doc, batch);
        assert_eq!(xs(doc.tag()), [10.0, 11.0, 12.0, 13.0, 14.0, 15.0]);
        assert!(build(&env(&tag, &[]), &EditAction::MassTransform { op, bsp: Some(7), ai: AiPicks::default() }).is_err());
    }

    /// Rename writes the scheme's names into the objects' names, adding a
    /// name for one that has none; control: the scheme's parts in order.
    #[test]
    fn rename_names_each_object() {
        let scheme = RenameScheme { base: String::new(), prefix: "p_".to_owned(), suffix: "_s".to_owned(), numbered: true, base_number: 10, step: 5, strip_first: 2 };
        assert_eq!(scheme.apply("abcrate", 0), "p_crate_s10");
        assert_eq!(scheme.apply("abcrate", 2), "p_crate_s20");
        let mut tag = six_scenery();
        add(&mut tag, "object names", 1);
        set(&mut tag, "object names[0]/name", TagFieldData::String("xxbox".to_owned()));
        set(&mut tag, "scenery[0]/name", TagFieldData::ShortBlockIndex(0));
        let batch = build(&env(&tag, &[]), &EditAction::Rename { targets: vec![scenery(0), scenery(1)], scheme }).unwrap();
        let mut doc = TagDocument::clean(tag);
        apply(&mut doc, batch);
        let name = |i: usize| value_at(doc.tag(), &format!("object names[{i}]/name")).as_ref().and_then(text_value);
        assert_eq!(name(0).as_deref(), Some("p_box_s10"));
        assert_eq!(name(1).as_deref(), Some("p__s15"));
        assert_eq!(value_at(doc.tag(), "scenery[1]/name").as_ref().and_then(index_value), Some(1));
    }

    /// An empty transform session is "nothing changed", not "nothing is
    /// selected" (a scale of a stored 0 used to arrive as one). Control: a
    /// session with a change builds.
    #[test]
    fn an_empty_session_says_nothing_changed() {
        let tag = six_scenery();
        let empty = build(&env(&tag, &[]), &EditAction::SetTransforms { label: "Scale objects", edits: Vec::new() });
        assert_eq!(empty.err().as_deref(), Some("nothing changed"));
        let edits = vec![TransformEdit { subject: scenery(1), position: None, orientation: None, scale: Some(1.5) }];
        assert!(build(&env(&tag, &[]), &EditAction::SetTransforms { label: "Scale objects", edits }).is_ok(), "control: a change builds");
    }

    /// The edit shortcuts: Delete and Backspace delete, Cmd/Ctrl+Shift+D
    /// duplicates, Cmd/Ctrl+D is Drop objects only in CE and H2; none takes
    /// a camera chord. A copy event and its key make one command.
    #[test]
    fn the_shortcuts_follow_the_plan_and_take_no_camera_chord() {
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

    /// F15, the user's report: "the object move/rotate/scale tools don't
    /// actually apply … as soon as you release the mouse button the object
    /// resets". In every game but CE and Halo 4's multiplayer maps the
    /// placements live in the scenario's resource tags, and the commit was
    /// refused ("lives in …; open it to edit"), so the preview dropped back.
    /// Against each family's kit level: the gizmo's commit (its own session
    /// edits) is written into the tag that holds the placement, the view's
    /// patch reads the written values and draws its instances there, and
    /// undo restores both; scale is written where placements have one.
    /// Controls: the same commit with the resource tag not open is refused
    /// by name (the old behaviour), and a cancelled drag leaves the document
    /// and the view as they were.
    mod kits {
        use super::*;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario::Placement;
        use blam_sim::scenario::scenario_edit::{edit_tag_of, read_placement_transform};
        use blam_sim::scenario::scenario_zone_state::Level;
        use blam_sim::tag_files::TagProvider;

        use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
        use crate::app::model_preview::next::editor::sync::{LiveSync, SyncResponse};
        use crate::app::model_preview::next::effects::scenery::placement_transform_of;
        use crate::app::model_preview::next::host::gizmo;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::object_patch::PlacementPose;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::document::journal::StepState;

        const RESOURCE_KEY: &str = "file:resource";

        fn near(a: &[f32; 12], b: &[f32; 12]) -> bool {
            a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-3)
        }

        /// Where `placement` is written: its tag and that tag's role, when
        /// it has paths there.
        fn target(level: &Level, game: GameId, placement: &Placement) -> Option<(EditTag, TagRole)> {
            let tag = edit_tag_of(placement.source, &level.scenario.merges)?;
            let role = role_of(&tag)?;
            subject_paths(game, SubjectBlockId::Object(placement.kind), role)?;
            Some((tag, role))
        }

        /// The scenario document, and the resource document if the edit
        /// target is one (`(merge index, group, path, document)`).
        struct Documents {
            scenario: TagDocument,
            resource: Option<(u16, String, String, TagDocument)>,
        }

        impl Documents {
            fn merged(&self) -> Vec<MergedDocument<'_>> {
                self.resource
                    .iter()
                    .map(|(source, group, path, doc)| MergedDocument {
                        source: *source,
                        group: group.clone(),
                        path: path.clone(),
                        key: RESOURCE_KEY.to_owned(),
                        tag: doc.tag(),
                        revision: (doc.id, doc.dirty.revision()),
                        layout: doc.layout_stamp(),
                    })
                    .collect()
            }

            fn stamp(&self) -> (u64, u64) {
                level_stamp((self.scenario.id, self.scenario.dirty.revision()), &self.merged())
            }

            fn target(&mut self) -> &mut TagDocument {
                match &mut self.resource {
                    Some((_, _, _, doc)) => doc,
                    None => &mut self.scenario,
                }
            }

            fn provider(&self, tags: &std::path::Path, game: GameId, definitions: &std::path::Path, scenario: &str) -> Box<dyn TagProvider> {
                let mut provider = SourceProvider::loose(tags, game, definitions).with_document("scenario", scenario, self.scenario.tag().clone());
                for (group, path, tag) in load_documents(&self.merged()) {
                    provider = provider.with_document(&group, &path, tag);
                }
                Box::new(provider)
            }
        }

        fn commit(game: GameId, var: &str, scenario: &'static str) {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return;
            }
            let definitions = locate_definitions_root();
            let read = |group: &str, path: &str| {
                SourceProvider::loose(&tags, game, &definitions).read_tag(group, path).unwrap_or_else(|e| panic!("{path}.{group} reads: {e:?}"))
            };
            let original = read("scenario", scenario);
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: definitions.clone(),
                scenario: scenario.to_owned(),
                document: Some(original.clone()),
                selection: None,
            };
            let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
            let level = &loaded.level;
            let base = &loaded.scene.scene;
            let index = PlacementIndex::build(level, &loaded.scene);
            let placements = &level.scenario.placements;

            // A root placement with no children, drawn at its placement
            // matrix, whose tag has paths for it; the first one held by a
            // resource tag when the level has any.
            let candidate = |p: u32| {
                let placement = &placements[p as usize];
                let subject = SubjectRef::of_placement(placement);
                target(level, game, placement).is_some()
                    && placement.parent.is_none()
                    && row(game, SubjectBlockId::Object(placement.kind)).is_some_and(|r| r.position.is_some())
                    && !placements.iter().any(|q| q.parent.as_ref().is_some_and(|r| Some(r.name) == placement.name))
                    && index.instances_of(&subject).iter().any(|&i| near(&base.instances[i as usize].transform, &placement_transform_of(game, placement)))
            };
            let drawn: Vec<u32> = level.objects.iter().map(|o| o.placement).filter(|&p| candidate(p)).collect();
            let chosen = drawn
                .iter()
                .copied()
                .find(|&p| matches!(placements[p as usize].source, blam_sim::scenario::scenario::PlacementSource::Merged(_)))
                .or_else(|| drawn.first().copied())
                .unwrap_or_else(|| panic!("{scenario}: no root placement to move"));
            let placement = &placements[chosen as usize];
            let subject = SubjectRef::of_placement(placement);
            let (tag, role) = target(level, game, placement).expect("a target");
            let mut docs = Documents { scenario: TagDocument::clean(original), resource: None };
            if let (EditTag::Merged { group, path }, SubjectSource::Merged(m)) = (&tag, subject.source().expect("an element")) {
                docs.resource = Some((m, group.clone(), path.clone(), TagDocument::clean(read(group, path))));
            }
            println!("{scenario}: moving {} in {tag:?}", subject.label());
            let merged_names: Vec<String> = level.scenario.merges.sources.iter().map(|s| format!("{}.{}", s.path, s.group)).collect();
            let creation = CreationOptions::default();
            let mut live = LiveSync::default();
            live.load_started(Some(docs.stamp()));
            live.adopt(loaded.id);

            // The gizmo's commit, as its release builds it: two units along
            // x and half a radian of yaw.
            let before = gizmo::pose_transform(level.scenario.family, live.pose_of(&loaded, &subject).expect("a pose"));
            let mut after = before;
            after.position[0] += 2.0;
            after.rotation = before.rotation.map(|r| RealEulerAngles3d { yaw: r.yaw + 0.5, ..r });
            let session = gizmo::session_edits(&[gizmo::TransformEdit { subject, before, after }]);
            let action = EditAction::SetTransforms { label: "Move objects", edits: session };
            let build_with = |docs: &Documents, merged: &[MergedDocument<'_>]| {
                let env = EditEnv {
                    tag: docs.scenario.tag(),
                    game,
                    structure_locked: None,
                    merged: &merged_names,
                    document_id: docs.scenario.id,
                    clipboard: None,
                    copied: None,
                    markers: &[],
                    scenario_path: scenario,
                    merged_docs: merged,
                };
                build(&env, &action)
            };

            // Control: the resource tag not open refuses the commit by name.
            if docs.resource.is_some() {
                let refused = build_with(&docs, &[]).err().expect("refused without its tag");
                assert!(refused.contains("could not be opened"), "{scenario}: {refused}");
                let open = documents_missing(None, Some(&loaded), game, &action);
                assert_eq!(open.len(), 1, "{scenario}: the commit asks for its resource tag: {open:?}");
            } else {
                assert!(documents_missing(None, Some(&loaded), game, &action).is_empty(), "{scenario}: a scenario placement needs no other tag");
            }

            // The commit lands in the tag that holds the placement.
            let batch = build_with(&docs, &docs.merged()).unwrap_or_else(|why| panic!("{scenario}: {why}"));
            let ops = match &docs.resource {
                Some(_) => {
                    assert!(batch.ops.is_empty(), "{scenario}: nothing goes to the scenario");
                    let [(key, _, ops)] = <[_; 1]>::try_from(batch.elsewhere).unwrap_or_else(|e| panic!("{scenario}: one other document, not {}", e.len()));
                    assert_eq!(key, RESOURCE_KEY);
                    ops
                }
                None => {
                    assert!(batch.elsewhere.is_empty(), "{scenario}: no other document");
                    batch.ops
                }
            };
            let applied = apply_deferred_ops(docs.target(), ops, "Move objects", Some(game));
            assert!(applied.outcomes.iter().all(|o| o.result.is_ok()), "{scenario}: {:?}", applied.status);
            let paths = placement_paths(docs.target().tag().root().definition(), game, placement.kind, role).expect("its paths");
            let written = read_placement_transform(docs.target().tag().root(), &paths, placement.block_index).expect("reads back");
            assert!((written.position.x - after.position[0]).abs() < 1e-4 && (written.position.y - after.position[1]).abs() < 1e-4, "{scenario}: the position field: {:?}", written.position);
            let turned = after.rotation.expect("a rotation");
            assert!((written.rotation.yaw - turned.yaw).abs() < 1e-4 && (written.rotation.pitch - turned.pitch).abs() < 1e-4, "{scenario}: the rotation field: {:?}", written.rotation);

            // The view follows: a transform patch, its instances at the written values.
            let stamp = docs.stamp();
            let response = live.sync(&loaded, stamp, &creation, || Some(docs.provider(&tags, game, &definitions, scenario)), None);
            assert_eq!(response, SyncResponse::Patched { subjects: 1 }, "{scenario}: the move patches the view");
            let patch = Arc::clone(live.patch(&loaded).expect("a patch"));
            let moved = &patch.placements[chosen as usize];
            assert_eq!((moved.position, moved.rotation), (written.position, written.rotation), "{scenario}: the view reads the written fields");
            let mut roots = 0;
            for &i in index.instances_of(&subject) {
                if near(&base.instances[i as usize].transform, &placement_transform_of(game, placement)) {
                    assert!(near(&patch.scene.instances[i as usize].transform, &placement_transform_of(game, moved)), "{scenario}: instance {i} sits at the written transform");
                    roots += 1;
                }
            }
            assert!(roots > 0, "{scenario}: its root instances moved");
            assert_eq!(live.pose_of(&loaded, &subject), Some(PlacementPose::of(moved)), "{scenario}: the next drag starts from the written pose");
            // The next frame keeps it.
            assert_eq!(live.sync(&loaded, stamp, &creation, || Some(docs.provider(&tags, game, &definitions, scenario)), None), SyncResponse::Unchanged);
            assert!(live.frame_scene(&loaded).is_some(), "{scenario}: the patched scene draws");

            // Undo restores the field and the view.
            let doc = docs.target();
            doc.journal.end_edit_window();
            let (state, _) = doc.journal_undo().expect("an undo step");
            let StepState::Tag(restored) = state else { panic!("held as a tag") };
            // As the app's undo installs it (`install_restored_tag`): the
            // revision moves, and with it the view's stamp.
            doc.replace_shared(restored);
            doc.dirty.touch();
            doc.note_layout_change();
            let back = read_placement_transform(docs.target().tag().root(), &paths, placement.block_index).expect("reads back");
            assert_eq!((back.position, back.rotation), (placement.position, placement.rotation), "{scenario}: undo restores the fields");
            let response = live.sync(&loaded, docs.stamp(), &creation, || Some(docs.provider(&tags, game, &definitions, scenario)), None);
            assert_eq!(response, SyncResponse::Patched { subjects: 0 }, "{scenario}: undo patches back");
            assert!(live.frame_scene(&loaded).is_none(), "{scenario}: the level's own scene draws again");

            // Control: a cancelled drag (the panel's `GizmoOutput::Cancel`)
            // drops its preview and leaves the document and the view alone.
            let revision = docs.target().dirty.revision();
            let mut previewed = gizmo::pose(&after).expect("a pose");
            previewed.position[2] += 1.0;
            live.set_override(subject, previewed);
            assert!(live.frame_scene(&loaded).is_some(), "the drag previews");
            live.clear_overrides();
            assert!(live.frame_scene(&loaded).is_none(), "{scenario}: Esc drops the preview");
            assert_eq!(docs.target().dirty.revision(), revision, "{scenario}: and writes nothing");
            assert_eq!(live.sync(&loaded, docs.stamp(), &creation, || Some(docs.provider(&tags, game, &definitions, scenario)), None), SyncResponse::Unchanged);

            // Scale (every family but CE's): the field takes the new value.
            if let Some(scale) = before.scale {
                // The scale drag's own rule (`gizmo::scaled`): half again on
                // what the game draws, so a stored 0 (drawn as 1) becomes 1.5.
                let bigger = gizmo::scaled(&before, 1.5);
                let wanted = if scale > 0.0 { scale * 1.5 } else { 1.5 };
                assert_eq!(bigger.scale, Some(wanted), "{scenario}: stored {scale}");
                let session = gizmo::session_edits(&[gizmo::TransformEdit { subject, before, after: bigger }]);
                let env = EditEnv {
                    tag: docs.scenario.tag(),
                    game,
                    structure_locked: None,
                    merged: &merged_names,
                    document_id: docs.scenario.id,
                    clipboard: None,
                    copied: None,
                    markers: &[],
                    scenario_path: scenario,
                    merged_docs: &docs.merged(),
                };
                let batch = build(&env, &EditAction::SetTransforms { label: "Scale objects", edits: session }).unwrap_or_else(|why| panic!("{scenario}: {why}"));
                let ops = batch.elsewhere.into_iter().next().map_or(batch.ops, |(_, _, ops)| ops);
                let applied = apply_deferred_ops(docs.target(), ops, "Scale objects", Some(game));
                assert!(applied.outcomes.iter().all(|o| o.result.is_ok()), "{scenario}: {:?}", applied.status);
                let scaled = read_placement_transform(docs.target().tag().root(), &paths, placement.block_index).expect("reads back");
                assert!(scaled.scale.is_some_and(|s| (s - wanted).abs() < 1e-5), "{scenario}: the scale field {:?}, wanted {wanted}", scaled.scale);
            }
        }

        #[test]
        fn a10_drag_commits() {
            commit(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a10\\a10");
        }

        #[test]
        fn high_charity_drag_commits() {
            commit(GameId::Halo2, "BLAM_TEST_H2EK", "scenarios\\solo\\07a_highcharity\\07a_highcharity");
        }

        #[test]
        fn guardian_drag_commits() {
            commit(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\guardian\\guardian");
        }

        #[test]
        fn sc100_drag_commits() {
            commit(GameId::Halo3Odst, "BLAM_TEST_ODSTEK", "levels\\atlas\\sc100\\sc100");
        }

        #[test]
        fn m60_drag_commits() {
            commit(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\solo\\m60\\m60");
        }

        #[test]
        fn warhouse_drag_commits() {
            commit(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\ca_warhouse\\ca_warhouse");
        }

        /// How one run of [`release_frames`] went: the moved object's root
        /// instance's drawn position each frame, and whether a preview was
        /// left at the end.
        struct Release {
            drawn: Vec<[f32; 3]>,
            preview_left: bool,
        }

        /// Round 16 (the user's report, Halo 3 cyberdyne, a weapon moved
        /// with the Move gizmo): on release the object "briefly snaps back to
        /// its original position before snapping back to the moved position".
        /// The weapon lives in the level's weapons resource tag, which the
        /// commit waits for (`run_or_wait`); the tag opening joins the view's
        /// stamp (`level_stamp`) a frame before the commit lands, and the
        /// sync dropped the preview on any stamp move, so the view drew the
        /// unmoved level for the frames between. Frame by frame as the panel
        /// runs them (the sync, the toolbar's flush, the view's
        /// `frame_scene`, the gizmo's own `finish` and `frame`, and as the
        /// frame ends the app's apply and the held tag's load): the weapon
        /// is drawn moved on every frame, whenever its tag opens, and no
        /// preview is left. Controls: the old order (a stamp move drops the
        /// preview) draws it back at its old place for a frame; a refused
        /// commit drops the preview and draws the old place.
        fn release_frames(game: GameId, var: &str, scenario: &'static str) {
            use blam_sim::scenario::scenario::PlacementSource;

            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return;
            }
            let definitions = locate_definitions_root();
            let read = |group: &str, path: &str| {
                SourceProvider::loose(&tags, game, &definitions).read_tag(group, path).unwrap_or_else(|e| panic!("{path}.{group} reads: {e:?}"))
            };
            let original = read("scenario", scenario);
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: definitions.clone(),
                scenario: scenario.to_owned(),
                document: Some(original.clone()),
                selection: None,
            };
            let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
            let level = &loaded.level;
            let base = &loaded.scene.scene;
            let index = PlacementIndex::build(level, &loaded.scene);
            let placements = &level.scenario.placements;
            let root_of = |placement: &Placement| {
                index.instances_of(&SubjectRef::of_placement(placement)).iter().copied().find(|&i| near(&base.instances[i as usize].transform, &placement_transform_of(game, placement)))
            };
            // A root weapon a resource tag holds, drawn at its placement.
            let chosen = level
                .objects
                .iter()
                .map(|o| &placements[o.placement as usize])
                .find(|p| {
                    p.kind == ObjectType::Weapon
                        && matches!(p.source, PlacementSource::Merged(_))
                        && p.parent.is_none()
                        && target(level, game, p).is_some()
                        && root_of(p).is_some()
                })
                .unwrap_or_else(|| panic!("{scenario}: no weapon of a resource tag to move"));
            let subject = SubjectRef::of_placement(chosen);
            let root = root_of(chosen).expect("a root instance") as usize;
            let (EditTag::Merged { group, path }, Some(SubjectSource::Merged(m))) = (target(level, game, chosen).expect("a target").0, subject.source()) else {
                panic!("{scenario}: {} is not held by a resource tag", subject.label())
            };
            let resource = read(&group, &path);
            println!("{scenario}: moving {} in {path}.{group}", subject.label());
            let merged_names: Vec<String> = level.scenario.merges.sources.iter().map(|s| format!("{}.{}", s.path, s.group)).collect();
            let creation = CreationOptions::default();
            let family = level.scenario.family;
            let camera = loaded.start_camera();
            const AXES: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

            // `opens_at`: the frame whose start first finds the resource tag
            // open; `lands`: the session runs the commit (else refuses it);
            // `old_order`: a stamp move drops the preview, as the sync did.
            let run = |opens_at: usize, lands: bool, old_order: bool| -> (Release, [f32; 3], [f32; 3]) {
                let open = || Some((m, group.clone(), path.clone(), TagDocument::clean(resource.clone())));
                let mut docs = Documents { scenario: TagDocument::clean(original.clone()), resource: None };
                if opens_at == 0 {
                    docs.resource = open();
                }
                let mut live = LiveSync::default();
                live.load_started(Some(docs.stamp()));
                live.adopt(loaded.id);
                let ctx = egui::Context::default();
                let key = "release";
                let before = gizmo::pose_transform(family, live.pose_of(&loaded, &subject).expect("a pose"));
                let mut after = before;
                after.position[0] += 2.0;
                let drag = gizmo::Drag {
                    level: loaded.id,
                    handle: gizmo::Handle::Axis(0),
                    lock: None,
                    origin_px: [0.0; 2],
                    pointer_px: [0.0; 2],
                    origin: before.position,
                    world_axes: AXES,
                    local_axes: AXES,
                    start: vec![(subject, before)],
                    free_start: None,
                    last: vec![gizmo::TransformEdit { subject, before, after }],
                };
                // The drag's last frame showed it moved.
                live.set_override(subject, gizmo::pose(&after).expect("a pose"));
                let mut seen = None;
                let mut drawn = Vec::new();
                for frame in 0..12 {
                    let mut ops = None;
                    crate::app::run_ui_test(&ctx, egui::RawInput::default(), |_| {
                        // The sync.
                        let stamp = docs.stamp();
                        if old_order && seen.is_some_and(|seen| seen != stamp) {
                            live.clear_overrides();
                        }
                        seen = Some(stamp);
                        let response = live.sync(&loaded, stamp, &creation, || Some(docs.provider(&tags, game, &definitions, scenario)), None);
                        assert!(!matches!(response, SyncResponse::Reload { .. } | SyncResponse::Failed(_)), "{scenario}: frame {frame}: {response:?}");
                        // The toolbar's flush: the commit waits for its tag, then runs or is refused.
                        if docs.resource.is_some() && has_pending(&ctx, key) {
                            let [action] = <[_; 1]>::try_from(take_queued_actions(&ctx, key)).expect("one commit");
                            if lands {
                                let merged = docs.merged();
                                let env = EditEnv {
                                    tag: docs.scenario.tag(),
                                    game,
                                    structure_locked: None,
                                    merged: &merged_names,
                                    document_id: docs.scenario.id,
                                    clipboard: None,
                                    copied: None,
                                    markers: &[],
                                    scenario_path: scenario,
                                    merged_docs: &merged,
                                };
                                let batch = build(&env, &action).unwrap_or_else(|why| panic!("{scenario}: {why}"));
                                let [(_, _, step)] = <[_; 1]>::try_from(batch.elsewhere).unwrap_or_else(|e| panic!("{scenario}: one step elsewhere, not {}", e.len()));
                                ops = Some(step);
                            }
                        }
                        // The view draws.
                        let scene = live.frame_scene(&loaded);
                        let t = scene.as_deref().unwrap_or(base).instances[root].transform;
                        drawn.push([t[9], t[10], t[11]]);
                        // The gizmo: the release, then its settling.
                        let selection = Selection::new();
                        let snap = gizmo::SnapTargets::default();
                        let transform_of = |_: &SubjectRef| -> Option<gizmo::SubjectTransform> { None };
                        let collision = |_: [f32; 3], _: [f32; 3], _: gizmo::Faces| -> Option<gizmo::SurfaceHit> { None };
                        let mut pick = |_: [f32; 3], _: [f32; 3]| -> Option<(Option<SubjectRef>, [f32; 3])> { None };
                        let mut cx = gizmo::GizmoCx {
                            ctx: &ctx,
                            tab_key: key,
                            game: Some(game),
                            family,
                            level: loaded.id,
                            camera: &camera,
                            size: [800, 600],
                            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
                            selection: &selection,
                            lock_selection: false,
                            transform_of: &transform_of,
                            collision: &collision,
                            pick: &mut pick,
                            snap: &snap,
                            keyboard: false,
                        };
                        let mut out = Vec::new();
                        if frame == 0 {
                            gizmo::finish(&cx, &drag, &mut out);
                        } else {
                            gizmo::frame(&mut cx, &mut out);
                        }
                        for out in out {
                            match out {
                                gizmo::GizmoOutput::Preview(_) => panic!("no drag is in flight"),
                                gizmo::GizmoOutput::Cancel => live.clear_overrides(),
                                gizmo::GizmoOutput::Settled => live.settle_overrides(),
                            }
                        }
                    });
                    // As the frame ends: the app applies the step, and the held tag's load finishes.
                    if let Some(ops) = ops {
                        let applied = apply_deferred_ops(docs.target(), ops, "Move objects", Some(game));
                        assert!(applied.outcomes.iter().all(|o| o.result.is_ok()), "{scenario}: {:?}", applied.status);
                    }
                    if frame + 1 == opens_at {
                        docs.resource = open();
                    }
                }
                (Release { drawn, preview_left: live.has_overrides() }, before.position, after.position)
            };
            let at = |p: [f32; 3], q: [f32; 3]| p.iter().zip(q).all(|(a, b)| (a - b).abs() <= 1e-3);

            for opens_at in [0, 2, 3, 5] {
                let (release, _, moved) = run(opens_at, true, false);
                for (frame, p) in release.drawn.iter().enumerate() {
                    assert!(at(*p, moved), "{scenario}: tag open from frame {opens_at}: frame {frame} draws {p:?}, not the move {moved:?}: {:?}", release.drawn);
                }
                assert!(!release.preview_left, "{scenario}: tag open from frame {opens_at}: the preview went once the move was drawn");
            }

            // Control: the old order draws it back for a frame.
            let (old, unmoved, moved) = run(3, true, true);
            assert!(old.drawn.iter().any(|p| at(*p, unmoved)), "{scenario}: the old order draws the old place: {:?}", old.drawn);
            assert!(old.drawn.last().is_some_and(|p| at(*p, moved)), "{scenario}: and then the move");

            // Control: a refused commit drops its preview.
            let (refused, unmoved, moved) = run(3, false, false);
            assert!(!refused.preview_left, "{scenario}: a refused commit leaves no preview");
            assert!(refused.drawn[..3].iter().all(|p| at(*p, moved)), "{scenario}: the preview shows till the refusal: {:?}", refused.drawn);
            assert!(refused.drawn.last().is_some_and(|p| at(*p, unmoved)), "{scenario}: then the old place: {:?}", refused.drawn);
        }

        #[test]
        fn cyberdyne_weapon_release_never_draws_the_old_place() {
            release_frames(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\cyberdyne\\cyberdyne");
        }

        /// One gizmo edit of the sweep: the subject, the edit, what the sync
        /// answered and its steps' wall time.
        struct SweepEdit {
            subject: String,
            label: &'static str,
            response: SyncResponse,
            /// The patch left the subject drawn by nothing: every instance
            /// the patched index gives it is retired (it drew before).
            gone: bool,
            /// Whether the edited placement passes the BSP tests (any of
            /// the three).
            in_bsp: bool,
            /// Its BSP tests as loaded and as edited.
            tests: String,
            timings: Vec<(&'static str, std::time::Duration)>,
        }

        /// `p`'s BSP tests (`scenario_object_in_active_bsp`'s three, as the
        /// engine's creation makes them) at `position`, `rotation`, `scale`.
        fn bsp_tests(level: &Level, p: &Placement, position: [f32; 3], rotation: RealEulerAngles3d, scale: f32) -> (String, bool) {
            use blam_sim::physics::collisions::BspPointQuery as _;
            let at = blam_tags::math::RealPoint3d { x: position[0], y: position[1], z: position[2] };
            let scale = if scale > 0.0 { scale } else { 1.0 };
            let (centre, radius) = blam_sim::render::render_objects_static_lighting::bounding_sphere(at, rotation, scale, p.bounds);
            let q = &level.collision;
            let (own, middle, touches) =
                (q.bsp_containing(level.active, at), q.bsp_containing(level.active, centre), q.bsps_touching_sphere(level.active, centre, radius));
            let line = format!("at {position:?} scale {scale}: position {own:?}, centre {:?} {middle:?}, sphere r {radius} touches {touches:?}", [centre.x, centre.y, centre.z]);
            (line, own.is_some() || middle.is_some() || !touches.is_empty())
        }

        /// Round 16b (the owner's report, Halo 3 riverworld): releasing a
        /// gizmo flashed the loading card before the edit showed. Every
        /// created object of the level, each moved, turned and scaled alone
        /// by the gizmo's own commit: what the view's sync answers, with the
        /// level's single-object builder as the panel hands it.
        fn gizmo_sweep(game: GameId, var: &str, scenario: &'static str) -> Vec<SweepEdit> {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return Vec::new();
            }
            let definitions = locate_definitions_root();
            let read = |group: &str, path: &str| {
                SourceProvider::loose(&tags, game, &definitions).read_tag(group, path).unwrap_or_else(|e| panic!("{path}.{group} reads: {e:?}"))
            };
            let original = read("scenario", scenario);
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: definitions.clone(),
                scenario: scenario.to_owned(),
                document: Some(original.clone()),
                selection: None,
            };
            let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
            let level = &loaded.level;
            let placements = &level.scenario.placements;
            let merged_names: Vec<String> = level.scenario.merges.sources.iter().map(|s| format!("{}.{}", s.path, s.group)).collect();
            let creation = CreationOptions::default();
            let base = PlacementIndex::build(level, &loaded.scene);
            let mut out = Vec::new();
            for object in &level.objects {
                let placement = &placements[object.placement as usize];
                let Some((tag, _)) = target(level, game, placement) else { continue };
                let subject = SubjectRef::of_placement(placement);
                let mut probe = LiveSync::default();
                probe.load_started(Some((0, 0)));
                probe.adopt(loaded.id);
                let Some(pose) = probe.pose_of(&loaded, &subject) else { continue };
                let before = gizmo::pose_transform(level.scenario.family, pose);
                let mut moved = before;
                moved.position[0] += 0.5;
                let mut turned = before;
                turned.rotation = before.rotation.map(|r| RealEulerAngles3d { yaw: r.yaw + 0.3, ..r });
                let scaled = gizmo::scaled(&before, 1.5);
                for (label, after) in [("Move objects", moved), ("Rotate objects", turned), ("Scale objects", scaled)] {
                    let session = gizmo::session_edits(&[gizmo::TransformEdit { subject, before, after }]);
                    if session.is_empty() {
                        continue;
                    }
                    let mut docs = Documents { scenario: TagDocument::clean(original.clone()), resource: None };
                    if let (EditTag::Merged { group, path }, Some(SubjectSource::Merged(m))) = (&tag, subject.source()) {
                        docs.resource = Some((m, group.clone(), path.clone(), TagDocument::clean(read(group, path))));
                    }
                    let mut live = LiveSync::default();
                    live.load_started(Some(docs.stamp()));
                    live.adopt(loaded.id);
                    let batch = {
                        let merged = docs.merged();
                        let env = EditEnv {
                            tag: docs.scenario.tag(),
                            game,
                            structure_locked: None,
                            merged: &merged_names,
                            document_id: docs.scenario.id,
                            clipboard: None,
                            copied: None,
                            markers: &[],
                            scenario_path: scenario,
                            merged_docs: &merged,
                        };
                        build(&env, &EditAction::SetTransforms { label, edits: session })
                    };
                    let Ok(batch) = batch else { continue };
                    let ops = batch.elsewhere.into_iter().next().map_or(batch.ops, |(_, _, ops)| ops);
                    let applied = apply_deferred_ops(docs.target(), ops, label, Some(game));
                    assert!(applied.outcomes.iter().all(|o| o.result.is_ok()), "{scenario}: {:?}", applied.status);
                    let started = std::time::Instant::now();
                    let mut builder = crate::app::model_preview::next::level::object_patch::object_builder(&loaded);
                    let provider = || Some(docs.provider(&tags, game, &definitions, scenario));
                    let response = live.sync(&loaded, docs.stamp(), &creation, provider, builder.as_deref_mut());
                    let mut timings = vec![("builder made", started.elapsed().saturating_sub(live.timings.iter().map(|(_, t)| *t).sum()))];
                    timings.extend(live.timings.iter().copied());
                    timings.push(("sync (all)", started.elapsed()));
                    let drew = !base.instances_of(&subject).is_empty();
                    let patched = live.index(&loaded);
                    let gone = drew
                        && live.patch(&loaded).is_some_and(|patch| {
                            patched.instances_of(&subject).iter().all(|&i| patch.scene.instances.get(i as usize).is_none_or(|x| x.tags == crate::app::model_preview::next::scene::DrawableTags(0)))
                        });
                    let (loaded_tests, _) = bsp_tests(level, placement, before.position, placement.rotation, placement.scale);
                    let rotation = after.rotation.unwrap_or(placement.rotation);
                    let (edited_tests, in_bsp) = bsp_tests(level, placement, after.position, rotation, after.scale.unwrap_or(placement.scale));
                    let tests = format!("loaded {loaded_tests}; edited {edited_tests}");
                    out.push(SweepEdit { subject: subject.label(), label, response, gone, in_bsp, tests, timings });
                }
            }
            out
        }

        /// Every gizmo edit of riverworld's objects patches the view: none
        /// reloads (a reload gives the level a new id, so the view's gates
        /// start again and the loading card showed). An edit that leaves an
        /// object on no active BSP (a move that sinks its origin into the
        /// ground; a turn or scale that carries its bounding centre there
        /// when its origin is not in a leaf) takes it away, as Sapien's
        /// re-creation of every edited object deletes it
        /// (`sync::creation_change`): its instances all retire.
        /// Before: 57 moves reloaded ("no longer created") and every scale
        /// ("no single-object builder for halo3_mcc yet"). Control: a zone
        /// set change still reloads.
        #[test]
        fn riverworld_gizmo_edits_patch() {
            let scenario = "levels\\multi\\riverworld\\riverworld";
            let results = gizmo_sweep(GameId::Halo3, "BLAM_TEST_H3EK", scenario);
            if results.is_empty() {
                return;
            }
            let mut tally: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            // By edit, each step's slowest wall time.
            let mut slowest: std::collections::BTreeMap<&str, Vec<(&str, std::time::Duration)>> = std::collections::BTreeMap::new();
            let mut gone = 0;
            for edit in &results {
                let key = match &edit.response {
                    SyncResponse::Reload { why } => format!("{}: reload: {why}", edit.label),
                    SyncResponse::Patched { .. } => format!("{}: patched", edit.label),
                    other => format!("{}: {other:?}", edit.label),
                };
                if !matches!(edit.response, SyncResponse::Patched { .. }) {
                    println!("{}: {key}", edit.subject);
                }
                *tally.entry(key).or_default() += 1;
                let steps = slowest.entry(edit.label).or_default();
                for &(name, took) in &edit.timings {
                    match steps.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, worst)) => *worst = (*worst).max(took),
                        None => steps.push((name, took)),
                    }
                }
                if edit.gone {
                    println!("{}: {} retired it: {}", edit.subject, edit.label, edit.tests);
                    gone += 1;
                }
                // An object that passes the game's tests where the edit left
                // it stays (one that fails them may stay too: a startup
                // object, a child of a live parent).
                assert!(!(edit.gone && edit.in_bsp), "{}: {}: retired, yet {}", edit.subject, edit.label, edit.tests);
            }
            for (key, n) in &tally {
                println!("{n:5} {key}");
            }
            println!("riverworld: {gone} edits retired their object");
            for (label, steps) in &slowest {
                let steps: Vec<String> = steps.iter().map(|(name, took)| format!("{name} {took:.1?}")).collect();
                println!("riverworld: slowest {label}: {}", steps.join(", "));
            }
            let patched = results.iter().filter(|e| matches!(e.response, SyncResponse::Patched { .. })).count();
            assert_eq!(patched, results.len(), "every gizmo edit patches");
            assert!(gone > 0, "the sweep's moves include objects sunk off the BSP (the case is tested)");

            // Control: a zone set change reloads.
            let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
            let request = LevelRequest {
                tags_root: tags,
                kit_root: None,
                game: GameId::Halo3,
                definitions_root: locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = load_level(request).expect("riverworld loads");
            let mut document = loaded.level.scenario.clone();
            assert!(!document.zone_sets.is_empty(), "riverworld has zone sets");
            document.zone_sets.clear();
            let plan = crate::app::model_preview::next::editor::sync::plan_sync(&loaded.level, &document, &CreationOptions::default());
            assert_eq!(plan.reload.as_deref(), Some("the scenario's zone sets changed"), "control: a zone set change reloads");
        }
    }
}
