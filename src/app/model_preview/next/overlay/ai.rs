//! AI debug geometry from the shown scenario and the editor's live poses.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use blam_render::ai::ai_debug::*;
pub use blam_render::ai::ai_debug::area_at;
use blam_render::main::preview_load::LoadError;
use blam_render::render::old_render_debug::comment_text;
use blam_render::render::render_debug_commands::{LabelRole, MARKER_HALF, glyph_diamond};
use blam_render::render::render_picking::{AnalyticSubject, MarkerShape};
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_ai_shapes::{AreaKind, block_elements, patrol_paths, text_of};
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, SubjectRef, SubjectTable};
use blam_sim::tag_files::Tags;
use blam_tags::{TagStruct, game::{GameId, GameSet}};

use super::{CARD_AI, CARD_AI_OBJECTIVES, OverlayCx, OverlayKey, OverlayKind, OverlayOut, OverlayTab, ShownLevel, markers};
use crate::app::model_preview::next::editor::selection::Selection;

const CE: GameSet = GameSet::from_games(&[GameId::HaloCe]);
const H2_TO_OD: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst]);
const OD_ON: GameSet = GameSet::H3_ON.without(GameId::Halo3);
const R_ON: GameSet = GameSet::H4.with(GameId::HaloReach);

const fn kind(key: &'static str, label: &'static str, card: crate::app::model_preview::next::host::sidebar::CardId, games: GameSet, default_on: bool, dynamic: bool, build: super::BuildFn) -> OverlayKind {
    OverlayKind { key: OverlayKey(key), label, card, games, default_on, dynamic, build }
}

pub const FIRING_POSITIONS: OverlayKind = kind("ai_firing_positions", "Firing positions", CARD_AI, GameSet::ALL, false, false, build_firing_positions);
/// Halo 2, Halo 3, ODST: every area.
pub const AREAS: OverlayKind = kind("ai_areas", "Areas", CARD_AI, H2_TO_OD, false, false, build_areas_all);
/// Reach / Halo 4 "Render Ground Areas" (tool window 228).
pub const AREAS_GROUND: OverlayKind = kind("ai_areas_ground", "Ground areas", CARD_AI, R_ON, false, false, build_areas_ground);
/// Reach / Halo 4 "Render Vehicle Areas".
pub const AREAS_VEHICLE: OverlayKind = kind("ai_areas_vehicle", "Vehicle areas", CARD_AI, R_ON, false, false, build_areas_vehicle);
/// Reach / Halo 4 "Render Aerial Areas".
pub const AREAS_AERIAL: OverlayKind = kind("ai_areas_aerial", "Aerial areas", CARD_AI, R_ON, false, false, build_areas_aerial);
/// Squad starting locations (CE: the encounters' squads'; H2 / H3), spawn points and formations (ODST on).
pub const SQUADS: OverlayKind = kind("ai_squads", "Squads / starting points", CARD_AI, GameSet::ALL, true, false, build_squads);
/// Sapien's "squad starting point names" (H2 on).
pub const SQUAD_NAMES: OverlayKind = kind("ai_squad_names", "Squad starting point names", CARD_AI, GameSet::H2_ON, false, false, build_squad_names);
/// Fire team / cell / starting location / spawn point patrol points (Halo 3 on).
pub const PATROL_POINTS: OverlayKind = kind("ai_patrol_points", "Patrol points", CARD_AI, GameSet::H3_ON, false, false, build_patrol_points);
/// Squad patrols: transitions and their waypoints (ODST on).
pub const SQUAD_PATROLS: OverlayKind = kind("ai_squad_patrols", "Squad patrol waypoints", CARD_AI, OD_ON, false, false, build_squad_patrols);
pub const HINTS: OverlayKind = kind("ai_hints", "Hints", CARD_AI, GameSet::H2_ON, false, false, build_hints);
pub const FLOCKS: OverlayKind = kind("ai_flocks", "Flocks", CARD_AI, GameSet::H2_ON, false, false, build_flocks);
pub const POINT_SETS: OverlayKind = kind("ai_point_sets", "Script point sets", CARD_AI, GameSet::H2_ON, false, false, build_point_sets);
/// Halo CE: the encounters' squads' move positions.
pub const MOVE_POSITIONS: OverlayKind = kind("ai_move_positions", "Move positions", CARD_AI, CE, false, false, build_move_positions);
/// Halo CE: the encounters' player starting locations (Sapien's "Fake Start Positions").
pub const FAKE_STARTS: OverlayKind = kind("ai_fake_starts", "Fake start positions", CARD_AI, CE, false, false, build_fake_starts);
pub const COMMAND_LISTS: OverlayKind = kind("ai_command_lists", "Command lists", CARD_AI, CE, false, false, build_command_lists);
/// Halo CE's `M` labels. Dynamic: it follows the selection and the card's pinned encounter.
pub const ENCOUNTER_LABELS: OverlayKind = kind("ai_encounter_labels", "Encounter labels (M)", CARD_AI, CE, false, true, build_encounter_labels);
/// AI Objectives "Render Firing Points" (Halo 3 on). Dynamic: it follows the window's task.
pub const OBJECTIVE_FIRING_POINTS: OverlayKind =
    kind("ai_objective_firing_points", "Render firing points", CARD_AI_OBJECTIVES, GameSet::H3_ON, false, true, build_objective_firing_points);
/// AI Objectives "Render Cues" (Reach, Halo 4): full and quick cues.
pub const CUES: OverlayKind = kind("ai_cues", "Render cues", CARD_AI_OBJECTIVES, R_ON, false, false, build_cues);
/// AI Objectives "Render Performances" (Reach, Halo 4): thespian performances.
pub const PERFORMANCES: OverlayKind = kind("ai_performances", "Render performances", CARD_AI_OBJECTIVES, R_ON, false, false, build_performances);

/// P2-B's kinds, for `overlay::REGISTRY`.
pub const KINDS: &[OverlayKind] = &[
    FIRING_POSITIONS,
    AREAS,
    AREAS_GROUND,
    AREAS_VEHICLE,
    AREAS_AERIAL,
    SQUADS,
    SQUAD_NAMES,
    PATROL_POINTS,
    SQUAD_PATROLS,
    HINTS,
    FLOCKS,
    POINT_SETS,
    MOVE_POSITIONS,
    FAKE_STARTS,
    COMMAND_LISTS,
    ENCOUNTER_LABELS,
    OBJECTIVE_FIRING_POINTS,
    CUES,
    PERFORMANCES,
];

pub fn toggle_encounter_labels(state: &mut super::OverlayState) -> bool {
    let on = !state.is_on(&ENCOUNTER_LABELS);
    state.set_on(&ENCOUNTER_LABELS, on);
    on
}

/// The encounter the AI card pins for the `M` labels when nothing in an
/// encounter is selected (laptop: no need to click a point first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncounterFocus {
    pub encounter: Option<u32>,
}

/// What the AI Objectives window's "Render Firing Points" draws: the
/// `(zone, area)` pairs of the highlighted task (else of every task of the
/// objective), as the document indexes them. Written by the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectiveHighlight {
    pub areas: Vec<(u16, u16)>,
}

/// The task the AI Objectives window edits: its areas as `(zone, area)` and
/// the area type it gives each. While `editing`, areas take their colour
/// from it ([`task_area_colour`]). Written by the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskAreaTypes {
    pub editing: bool,
    pub areas: Vec<((u16, u16), i16)>,
}

/// The one zone whose areas the area overlays draw, while the AI
/// Objectives window is open on an objective with a zone (the zone its tasks
/// take their areas from); `None` draws every zone's. Written by the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AreaZoneFilter {
    pub zone: Option<u32>,
    /// A task is being edited in the window: its areas are what it is
    /// about, so the area kinds draw (and take clicks) whether or not their
    /// checkboxes are on. The checkboxes are left as the user set them.
    pub editing: bool,
    /// Halo 3, whose areas have no outline: a click picks an area through
    /// one of its firing positions, so while a task is edited those draw too.
    pub firing_positions: bool,
}

impl AreaZoneFilter {
    /// The area kinds, each game's: those [`Self::editing`] turns on.
    pub const KINDS: [&'static OverlayKind; 4] = [&AREAS, &AREAS_GROUND, &AREAS_VEHICLE, &AREAS_AERIAL];

    pub(super) fn enables(self, kind: &OverlayKind) -> bool {
        self.editing && (Self::KINDS.iter().any(|area| area.key == kind.key) || (self.firing_positions && kind.key == FIRING_POSITIONS.key))
    }

    /// `state` with the area kinds on while a task is edited, and the
    /// firing positions too where they are what a click picks.
    pub fn applied(self, state: &super::OverlayState) -> super::OverlayState {
        let mut state = state.clone();
        if self.editing {
            for kind in Self::KINDS {
                state.set_on(kind, true);
            }
            if self.firing_positions {
                state.set_on(&FIRING_POSITIONS, true);
            }
        }
        state
    }

    /// Whether `game`'s areas are picked through their firing positions
    /// (they have no outline to click): Halo 3's.
    pub fn picks_by_firing_position(game: GameId) -> bool {
        game == GameId::Halo3
    }
}

/// The encounters the `M` labels show: those with a selected point, else the pinned one.
pub fn label_encounters(selection: &Selection, pinned: Option<u32>) -> BTreeSet<u32> {
    let mut encounters = BTreeSet::new();
    for subject in selection.iter() {
        if let SubjectRef::Element { source: PlacementSource::Scenario, block, index } = subject
            && matches!(
                block,
                SubjectBlockId::EncounterSquadStartingLocation
                    | SubjectBlockId::EncounterSquadMovePosition
                    | SubjectBlockId::EncounterFiringPosition
                    | SubjectBlockId::EncounterPlayerStartingLocation
            )
            && let Some(&encounter) = index.as_slice().first()
        {
            encounters.insert(encounter);
        }
    }
    if encounters.is_empty() {
        encounters.extend(pinned);
    }
    encounters
}

/// Sparse fields that aren't yet represented by the shared scenario forms.
/// Resolve them on the worker for the same layers and versions as ShownLevel.
#[derive(Default)]
pub(super) struct ScenarioOverlayData {
    pub comments: HashMap<SubjectRef, String>,
    pub flags: HashMap<SubjectRef, String>,
    pub easy_starts: HashSet<SubjectRef>,
    firing_groups: HashMap<SubjectRef, usize>,
    encounter_labels: BTreeMap<u32, OverlayOut>,
    squad_names: HashMap<SubjectRef, String>,
    command_names: HashMap<(PlacementSource, u32), String>,
    point_set_names: HashMap<(PlacementSource, u32, u32), String>,
    static_parts: BTreeMap<(OverlayKey, &'static str), OverlayOut>,
    pub notes: Vec<String>,
}

impl ScenarioOverlayData {
    pub(super) fn read(shown: &ShownLevel, tags: &Tags) -> Result<Self, LoadError> {
        let scenario = &shown.level.scenario;
        let mut data = Self::default();
        for layer in scenario.layers.iter() {
            if tags.is_cancelled() {
                return Err(LoadError::Cancelled);
            }
            let document = match tags.raw(&layer.key) {
                Ok(tag) => tag,
                Err(error) => {
                    data.notes.push(error.to_string());
                    continue;
                }
            };
            if !document.version.same(&layer.version) {
                data.notes.push(format!("{} changed while the level was updating", layer.key.name));
                continue;
            }
            let root = document.root();
            let source = layer.source;
            for (at, element) in block_elements(root, "comments").into_iter().enumerate() {
                if let Some(body) = comment_text(element) {
                    data.comments.insert(SubjectRef::element(source, SubjectBlockId::Comment, ElementIndex::new(&[at as u32])), body);
                }
            }
            for (at, element) in block_elements(root, "netgame flags").into_iter().enumerate() {
                if let Some(kind) = element.read_enum_option("type") {
                    data.flags.insert(SubjectRef::element(source, SubjectBlockId::NetgameFlag, ElementIndex::new(&[at as u32])), kind);
                }
            }
            data.names(shown, source, root);
            if scenario.game == GameId::HaloCe {
                data.encounters(source, root);
            }
            data.shapes(scenario.game, root);
        }
        Ok(data)
    }

    fn names(&mut self, shown: &ShownLevel, source: PlacementSource, root: TagStruct<'_>) {
        use SubjectBlockId::{SquadSpawnPoint, SquadStartingLocation};
        let squads = block_elements(root, "squads");
        let table = &shown.level.scenario.subjects;
        for id in [SquadStartingLocation, SquadSpawnPoint] {
            let Some(block) = table.block(id) else { continue };
            for element in block.elements.iter().filter(|element| element.source == source) {
                let Some(index) = element.index.as_slice().first().copied() else { continue };
                if let Some(name) = squads.get(index as usize).and_then(|squad| text_of(*squad, "name")) {
                    self.squad_names.insert(SubjectRef::element(source, id, element.index), format!("{name}/{}", element.index.own()));
                }
            }
        }
        for (index, list) in block_elements(root, "command lists").into_iter().enumerate() {
            if let Some(name) = text_of(list, "name") {
                self.command_names.insert((source, index as u32), name);
            }
        }
        for (script, data) in block_elements(root, "scripting data").into_iter().enumerate() {
            for (index, set) in block_elements(data, "point sets").into_iter().enumerate() {
                if let Some(name) = text_of(set, "name") {
                    self.point_set_names.insert((source, script as u32, index as u32), name);
                }
            }
        }
    }

    fn encounters(&mut self, source: PlacementSource, root: TagStruct<'_>) {
        let palette: Vec<_> = block_elements(root, "actor palette").into_iter().map(|e| e.read_tag_ref_path("reference").filter(|p| !p.is_empty())).collect();
        for (encounter, row) in block_elements(root, "encounters").into_iter().enumerate() {
            let encounter = encounter as u32;
            for (index, position) in block_elements(row, "firing positions").into_iter().enumerate() {
                if let Some(group) = position.read_int_any("group index").and_then(|group| usize::try_from(group).ok()) {
                    self.firing_groups.insert(SubjectRef::element(source, SubjectBlockId::EncounterFiringPosition, ElementIndex::new(&[encounter, index as u32])), group);
                }
            }
            for (squad, row) in block_elements(row, "squads").into_iter().enumerate() {
                let name = text_of(row, "name").unwrap_or_else(|| format!("squad {squad}"));
                let squad_actor = row.read_block_index("actor type");
                for (index, point) in block_elements(row, "starting locations").into_iter().enumerate() {
                    let subject = SubjectRef::element(source, SubjectBlockId::EncounterSquadStartingLocation, ElementIndex::new(&[encounter, squad as u32, index as u32]));
                    if point.field("flags").and_then(|field| field.flag_bits()).is_some_and(|bits| bits & 1 != 0) {
                        self.easy_starts.insert(subject);
                    }
                    let own = point.read_block_index("actor type");
                    let actor = actor_label(&palette, if own >= 0 { own } else { squad_actor });
                    let [x, y, z] = point.read_point3d("position").to_array();
                    self.encounter_labels.entry(encounter).or_default().label([x, y, z + MARKER_HALF * 2.0], format!("{name} {actor}"), STARTING_POINT_COLOR, super::LabelRole::Name, Some(subject));
                }
            }
        }
    }

    fn shapes(&mut self, game: GameId, root: TagStruct<'_>) {
        if GameSet::H3_ON.contains(game) {
            for (key, path) in patrol_paths(root, game) {
                let out = self.static_parts.entry((PATROL_POINTS.key, key)).or_default();
                let mut chain = path.origin.into_iter().chain(path.points.iter().copied());
                if let Some(mut previous) = chain.next() {
                    for point in chain {
                        out.lines.line(previous, point, PATROL_COLOR);
                        previous = point;
                    }
                }
                if let [first, _, .., last] = path.points.as_slice() && path.closed && path.points.len() > 2 {
                    out.lines.line(*last, *first, PATROL_COLOR);
                }
                for point in path.points {
                    glyph_diamond(&mut out.lines, point, MARKER_HALF * 0.6, PATROL_COLOR);
                }
            }
        }
        if R_ON.contains(game) {
            for (kind, key, draw) in [(CUES.key, "fcue", draw_cues as fn(&AiInput<'_>, &mut OverlayOut) -> usize), (CUES.key, "qcue", draw_cues), (PERFORMANCES.key, "prfr", draw_performances)] {
                let input = AiInput {
                    game, subjects: None, shapes: None, document: Some(root),
                    hides_node: Box::new(move |node| node != key), hides_subject: Box::new(|_| false),
                    encounters: BTreeSet::new(), objective_areas: &[], area_zone: None, task_areas: None,
                };
                draw(&input, self.static_parts.entry((kind, key)).or_default());
            }
        }
    }
}

pub(super) fn uses_supplement(key: OverlayKey) -> bool {
    matches!(key, markers::COMMENTS | markers::NETGAME_FLAGS) || [SQUAD_NAMES, PATROL_POINTS, POINT_SETS, COMMAND_LISTS, ENCOUNTER_LABELS, FIRING_POSITIONS, CUES, PERFORMANCES]
        .iter().any(|kind| kind.key == key)
}

fn with_input(tab: &OverlayTab, cx: &OverlayCx<'_>, f: impl FnOnce(&AiInput<'_>)) {
    let scenario = &cx.shown.level.scenario;
    let mut posed: Option<SubjectTable> = None;
    for subject in cx.selection.iter() {
        let SubjectRef::Element { block, source, index } = *subject else { continue };
        let Some(element) = scenario.subjects.element(block, source, &index) else { continue };
        let Some(changed) = cx.placed_element(block, element) else { continue };
        let table = posed.get_or_insert_with(|| (*scenario.subjects).clone());
        let Some(row) = table.blocks.iter_mut().find(|row| row.row.id == block) else { continue };
        if let Some(element) = Arc::make_mut(row).elements.iter_mut().find(|e| e.source == element.source && e.index == element.index) {
            *element = changed;
        }
    }
    let input = AiInput {
        game: cx.game,
        subjects: Some(posed.as_ref().unwrap_or(&scenario.subjects)),
        shapes: Some(&scenario.ai),
        document: None,
        hides_node: Box::new(|key| cx.hidden.is_hidden(cx.game, key)),
        hides_subject: Box::new(|subject| cx.hides(subject)),
        encounters: label_encounters(cx.selection, tab.encounter.encounter),
        objective_areas: &tab.objective.areas,
        area_zone: tab.area_zone.zone,
        task_areas: tab.task_areas.editing.then_some(tab.task_areas.areas.as_slice()),
    };
    f(&input);
}

fn build_firing_positions(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    if cx.game == GameId::HaloCe {
        let id = SubjectBlockId::EncounterFiringPosition;
        let from = cx.shown.level.cluster_at(cx.view.position);
        let pvs = from.and_then(|from| blam_sim::scenario::scenario_pvs::pvs_set(&cx.shown.level, from));
        for element in cx.elements(id) {
            let subject = SubjectRef::element(element.source, id, element.index);
            if cx.hides(&subject) {
                continue;
            }
            let at = cx.live.pose_of(&subject).map_or(element.position.to_array(), |pose| pose.position);
            let group = tab.reads.scenario.data.as_ref().and_then(|data| data.firing_groups.get(&subject)).copied();
            let cluster = cx.shown.level.cluster_at(at);
            if pvs.as_ref().is_none_or(|set| cluster.is_some_and(|cluster| Some(cluster) == from || set.contains(&cluster))) {
                let color = group.map_or(FIRING_POSITION_COLOR, firing_color);
                let corners = firing_square(at);
                for index in 0..4 {
                    out.lines.line(corners[index], corners[(index + 1) % 4], color);
                }
                let selected = cx.selection.contains(&subject);
                let hovered = cx.hover == Some(subject);
                if selected || hovered {
                    let [r, g, b, _] = color;
                    let fill = [r, g, b, if selected && hovered { 255 } else { 128 }];
                    out.lines.triangle(corners[0], corners[1], corners[2], fill);
                    out.lines.triangle(corners[0], corners[2], corners[3], fill);
                }
                if tab.is_on(ENCOUNTER_LABELS.key) && let Some(letter) = group.and_then(|group| u32::try_from(group).ok()).and_then(|group| char::from_u32(u32::from('A').saturating_add(group))) {
                    out.label(at, letter.to_string(), color, LabelRole::Index, Some(subject));
                }
            }
            out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Point { radius: MARKER_HALF } });
        }
        return;
    }
    with_input(tab, cx, |input| {
        draw_firing_positions(input, out);
    });
}

fn firing_color(group: usize) -> [u8; 4] {
    let [red, green, blue] = markers::CE_COLORS[group % 16];
    let divisor = if group < 16 { 1 } else { 2 };
    [red / divisor, green / divisor, blue / divisor, 255]
}

// CE Sapien 0x433C60: 0.5 world units wide and lifted 0.05 above its point.
fn firing_square([x, y, z]: [f32; 3]) -> [[f32; 3]; 4] {
    [(-0.25, -0.25), (0.25, -0.25), (0.25, 0.25), (-0.25, 0.25)].map(|(dx, dy)| [x + dx, y + dy, z + 0.05])
}

fn build_areas_all(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_areas(input, out, &[AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial]);
    });
}

fn build_areas_ground(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_areas(input, out, &[AreaKind::Ground]);
    });
}

fn build_areas_vehicle(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_areas(input, out, &[AreaKind::Vehicle]);
    });
}

fn build_areas_aerial(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_areas(input, out, &[AreaKind::Aerial]);
    });
}

fn build_squads(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_squads(input, out);
    });
}

fn build_squad_names(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_squad_names(input, out);
    });
    if let Some(data) = &tab.reads.scenario.data {
        for label in &mut out.labels {
            if let Some(name) = label.subject.and_then(|subject| data.squad_names.get(&subject)) {
                // The point's own name takes priority over its squad's.
                let named = match label.subject {
                    Some(SubjectRef::Element { source, block, index }) => cx.subjects().element(block, source, &index)
                        .is_some_and(|element| element.name.as_ref().is_some_and(|name| !name.is_empty())),
                    Some(SubjectRef::Placement { .. } | SubjectRef::Cluster { .. }) | None => false,
                };
                if !named {
                    label.text.clone_from(name);
                }
            }
        }
    }
}

fn build_patrol_points(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    static_shapes(tab, cx, PATROL_POINTS.key, out);
}

fn build_squad_patrols(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_squad_patrols(input, out);
    });
}

fn build_hints(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_hints(input, out);
    });
}

fn build_flocks(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_flocks(input, out);
    });
}

fn build_point_sets(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_point_sets(input, out);
    });
    if let Some(data) = &tab.reads.scenario.data {
        let mut seen = HashSet::new();
        for marker in &out.markers {
            let SubjectRef::Element { source, index, .. } = marker.subject else { continue };
            let &[script, set, _] = index.as_slice() else { continue };
            let key = (source, script, set);
            if seen.insert(key) && let Some(name) = data.point_set_names.get(&key) {
                let [x, y, z] = marker.origin;
                out.labels.push(super::WorldLabel { at: [x, y, z + 0.3], text: name.clone(), color: SCRIPT_POINT_COLOR, role: LabelRole::Name, subject: None });
            }
        }
    }
}

fn build_move_positions(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        point_markers(input, out, SubjectBlockId::EncounterSquadMovePosition, MOVE_POSITION_COLOUR, true);
    });
}

fn build_fake_starts(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        point_markers(input, out, SubjectBlockId::EncounterPlayerStartingLocation, FAKE_START_COLOUR, true);
    });
}

fn build_command_lists(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_command_lists(input, out);
    });
    if let Some(data) = &tab.reads.scenario.data {
        let mut seen = HashSet::new();
        for marker in &out.markers {
            let SubjectRef::Element { source, index, .. } = marker.subject else { continue };
            let &[list, point] = index.as_slice() else { continue };
            let key = (source, list);
            let [x, y, z] = marker.origin;
            if seen.insert(key) && let Some(name) = data.command_names.get(&key) {
                out.labels.push(super::WorldLabel { at: [x, y, z + 0.3], text: name.clone(), color: COMMAND_LIST_COLOR, role: LabelRole::Name, subject: None });
            }
            if cx.game == GameId::HaloCe {
                out.labels.push(super::WorldLabel { at: [x, y, z + 0.2], text: point.to_string(), color: [0, 255, 0, 255], role: LabelRole::Index, subject: Some(marker.subject) });
            }
        }
    }
}

fn build_encounter_labels(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = &tab.reads.scenario.data else { return };
    for encounter in label_encounters(cx.selection, tab.encounter.encounter) {
        if let Some(part) = data.encounter_labels.get(&encounter) {
            for label in &part.labels {
                if label.subject.is_some_and(|subject| cx.hides(&subject)) {
                    continue;
                }
                let mut label = label.clone();
                if let Some(pose) = label.subject.and_then(|subject| cx.live.pose_of(&subject)) {
                    let [x, y, z] = pose.position;
                    label.at = [x, y, z + MARKER_HALF * 2.0];
                }
                out.labels.push(label);
            }
        }
    }
}

fn build_objective_firing_points(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(tab, cx, |input| {
        draw_objective_firing_points(input, out);
    });
}

fn build_cues(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    static_shapes(tab, cx, CUES.key, out);
}

fn build_performances(tab: &super::OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    static_shapes(tab, cx, PERFORMANCES.key, out);
}

fn static_shapes(tab: &OverlayTab, cx: &OverlayCx<'_>, key: OverlayKey, out: &mut OverlayOut) {
    if let Some(data) = &tab.reads.scenario.data {
        for ((kind, node), part) in data.static_parts.range((key, "")..) {
            if *kind != key {
                break;
            }
            if !cx.hidden.is_hidden(cx.game, node) {
                out.extend(part.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo_ce_firing_positions_are_flat_and_groups_wrap_at_half_strength() {
        assert_eq!(firing_square([1.0, 2.0, 3.0]), [[0.75, 1.75, 3.05], [1.25, 1.75, 3.05], [1.25, 2.25, 3.05], [0.75, 2.25, 3.05]]);
        assert_eq!(firing_color(1), [0, 255, 0, 255]);
        assert_eq!(firing_color(17), [0, 127, 0, 255]);
    }
}

