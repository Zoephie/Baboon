//! The AI layout overlays (plan §1.5 "AI", C11 / C12; P2-B): firing
//! positions, areas, squads and their starting / spawn points with names,
//! patrol points, squad patrols, hints, flocks, script point sets, cues and
//! performances (Reach / Halo 4), the AI Objectives window's "Render Firing
//! Points", and Halo CE's encounters (move and fake start positions, command
//! lists, the `M` labels). View only: placements, no AI run.
//!
//! **Sources.**
//! - Points the engine's subject table reads (P1-E, `scenario_subjects`:
//!   firing positions, starting / spawn points, spawn formations, script
//!   points, flock sources / sinks / destinations, CE encounter points,
//!   command list points) come from the level's merged table
//!   ([`OverlayCx::subjects`]) and are pickable ([`AnalyticSubject`]).
//! - Zones, areas, hints and squad patrols come from the engine's AI shape
//!   reader (P2-F, `scenario_ai_shapes`), kept on the loaded level
//!   (`LoadedLevel::ai_shapes`, a lead line).
//! - What neither reads (patrol points through point sets, cues,
//!   performances, CE squad and actor palette names) is read from the
//!   document ([`OverlayCx::document`]); a shot without a document draws none
//!   of it.
//!
//! **Rendering.** Hints follow the engine's debug render (Ares
//! `ai_hint_definitions.cpp`: `user_hint_render_line_segment`,
//! `user_hint_render_parallelogram`, `render_well_hint`, `render_flight_hint`,
//! `render_sector_hint`, and its colour table `color_math.cpp`). Sapien's
//! look for every other AI marker is not in the census or Ares **[U]**: the
//! glyphs and colours there are Baboon's, from P2-A's shared glyphs.
//!
//! **[U] and choices.**
//! - Area kinds (Reach / Halo 4 "Render Ground / Vehicle / Aerial Areas",
//!   tool window 228) are P2-F's `AreaKind` rule; Halo 4's "Decal Areas" is
//!   not classified [U] and has no toggle (no dead toggle).
//! - Halo 2 / Halo 3 areas have no outline in the tag: an area draws as
//!   spokes from the mean of its firing positions to each (Baboon's). Reach /
//!   Halo 4 areas draw their sector outline as a prism from `sink` below to
//!   `extrusion` above the points [U: the engine's use of the two].
//! - A point with a reference frame is drawn at its stored (frame-local)
//!   value in a dim colour: frames are not resolved (P2-F `AiPoint`).
//! - Halo CE's `M` labels (`haloce.md` §3.2, "partly inferred"): for the
//!   selected encounter (an encounter whose point is selected, else the one
//!   the AI card pins) each squad starting location shows its squad's name
//!   and the actor palette entry it spawns (the location's own actor type,
//!   else its squad's), `NONE` for none and `BAD` for an index out of range.
//! - Patrol points: the owner's point set's points in order, from the owner's
//!   position where it has one (starting locations, spawn points); closed
//!   when the `patrol mode` is `loop` (Baboon's drawing of the patrol).

use std::collections::{BTreeSet, HashSet};

use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_ai_shapes::{AiHint, AiShapes, AreaKind, HintKind, HintShape};
use blam_sim::scenario::scenario_subjects::{SubjectElement, SubjectOrientation, SubjectShape, SubjectTable};
use blam_tags::game::GameId;
use blam_tags::math::RealPoint3d;
use blam_tags::{TagField, TagFieldData, TagStruct};

use super::{
    CARD_AI, CARD_AI_OBJECTIVES, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, WorldLabel, facing, glyph_arrow, glyph_circle,
    glyph_diamond, glyph_polygon, glyph_sphere,
};
use crate::app::model_preview::next::editor::catalog;
use crate::app::model_preview::next::editor::selection::Selection;
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use crate::app::model_preview::next::editor::subjects::SubjectRef;
use crate::app::model_preview::next::editor::subjects::SubjectSource;
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::picking::{AnalyticSubject, MarkerShape};
use crate::app::model_preview::next::stages::overlay::OverlayLines;

// ---------------------------------------------------------------- colours

/// The engine's debug colours (Ares `color_math.cpp` `private_real_argb_colors`), as sRGB bytes.
pub mod colour {
    pub const WHITE: [u8; 4] = [255, 255, 255, 255];
    pub const RED: [u8; 4] = [255, 0, 0, 255];
    pub const GREEN: [u8; 4] = [0, 255, 0, 255];
    pub const BLUE: [u8; 4] = [0, 0, 255, 255];
    pub const CYAN: [u8; 4] = [0, 255, 255, 255];
    pub const YELLOW: [u8; 4] = [255, 255, 0, 255];
    pub const MAGENTA: [u8; 4] = [255, 0, 255, 255];
    pub const PINK: [u8; 4] = [255, 105, 179, 255];
    pub const LIGHTBLUE: [u8; 4] = [99, 148, 237, 255];
    pub const ORANGE: [u8; 4] = [255, 128, 0, 255];
    pub const PURPLE: [u8; 4] = [112, 13, 110, 255];
    pub const AQUA: [u8; 4] = [128, 255, 212, 255];
    pub const DARKGREEN: [u8; 4] = [0, 100, 0, 255];
    pub const SALMON: [u8; 4] = [255, 161, 122, 255];
    pub const VIOLET: [u8; 4] = [207, 33, 143, 255];
    /// A point whose reference frame is not resolved (Baboon's).
    pub const UNRESOLVED: [u8; 4] = [150, 150, 150, 200];
}

/// Baboon's colour per AI marker kind ([U]: Sapien's are not in the census).
pub const FIRING_POSITION_COLOUR: [u8; 4] = colour::ORANGE;
pub const STARTING_POINT_COLOUR: [u8; 4] = colour::GREEN;
pub const SPAWN_FORMATION_COLOUR: [u8; 4] = colour::DARKGREEN;
pub const MOVE_POSITION_COLOUR: [u8; 4] = colour::CYAN;
pub const FAKE_START_COLOUR: [u8; 4] = colour::WHITE;
pub const COMMAND_LIST_COLOUR: [u8; 4] = colour::MAGENTA;
pub const PATROL_COLOUR: [u8; 4] = colour::CYAN;
pub const WAYPOINT_COLOUR: [u8; 4] = colour::MAGENTA;
pub const SCRIPT_POINT_COLOUR: [u8; 4] = colour::AQUA;
pub const FLOCK_SOURCE_COLOUR: [u8; 4] = colour::AQUA;
pub const FLOCK_SINK_COLOUR: [u8; 4] = colour::SALMON;
pub const CUE_COLOUR: [u8; 4] = colour::YELLOW;
pub const QUICK_CUE_COLOUR: [u8; 4] = colour::ORANGE;
pub const PERFORMANCE_COLOUR: [u8; 4] = colour::PINK;
/// The AI Objectives window's "Render Firing Points".
pub const OBJECTIVE_FIRING_COLOUR: [u8; 4] = colour::WHITE;

/// An area's colour by its kind.
pub fn area_colour(kind: AreaKind) -> [u8; 4] {
    match kind {
        AreaKind::Ground => colour::GREEN,
        AreaKind::Vehicle => colour::ORANGE,
        AreaKind::Aerial => colour::LIGHTBLUE,
    }
}

/// How long a facing arrow is (world units).
pub const ARROW_LENGTH: f32 = 0.5;
/// The engine's hint end-point sphere radius (`render_debug_sphere(.., 0.06f, ..)`).
pub const HINT_POINT_RADIUS: f32 = 0.06;
/// The engine's flight hint point size (`render_debug_point(.., 0.1f, ..)`).
pub const FLIGHT_POINT_SIZE: f32 = 0.1;
/// "Render Firing Points" draws its points this much larger than a marker.
pub const OBJECTIVE_GROWTH: f32 = 1.6;

// ---------------------------------------------------------------- kinds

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

/// Flip Halo CE's `M` labels for the tab (Sapien's `M` key, first press
/// only in CE: here every press toggles). For the viewport's key binding.
pub fn toggle_encounter_labels(ctx: &eframe::egui::Context, tab_key: &str) -> bool {
    super::with_overlay_state(ctx, tab_key, |state| {
        let on = !state.is_on(&ENCOUNTER_LABELS);
        state.set_on(&ENCOUNTER_LABELS, on);
        on
    })
}

// ---------------------------------------------------------------- per-tab state the kinds read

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

// ---------------------------------------------------------------- the pure core

/// What the AI kinds draw from, apart from egui: the tests build one from a
/// fresh tag.
pub struct AiInput<'a> {
    pub game: GameId,
    /// The level's merged subject table (P1-E).
    pub subjects: Option<&'a SubjectTable>,
    /// The engine's AI shapes (P2-F).
    pub shapes: Option<&'a AiShapes>,
    /// The document's root, for what neither reader has.
    pub document: Option<TagStruct<'a>>,
    pub selection: &'a Selection,
    /// The hierarchy's hidden node keys (P1-D): a hidden node and all under it draw nothing.
    pub hidden_nodes: &'a BTreeSet<&'static str>,
    /// The `M` labels' pinned encounter.
    pub encounter: Option<u32>,
    /// "Render Firing Points": `(zone, area)` pairs.
    pub objective_areas: &'a [(u16, u16)],
}

impl<'a> AiInput<'a> {
    /// Whether the hierarchy hides node `key` (it, or a node above it).
    pub fn node_hidden(&self, key: &str) -> bool {
        self.hidden_nodes.iter().any(|hidden| catalog::is_under(self.game, key, hidden))
    }

    /// Whether the hierarchy hides `subject` (P1-D's `hides`, without egui).
    pub fn subject_hidden(&self, subject: &SubjectRef) -> bool {
        catalog::row_of_subject(self.game, subject).is_some_and(|row| self.node_hidden(row.key))
    }

    /// The subject table's elements of `id`, or none.
    pub fn elements(&self, id: SubjectBlockId) -> &'a [SubjectElement] {
        self.subjects.and_then(|table| table.block(id)).map_or(&[], |block| block.elements.as_slice())
    }
}

/// An element's subject (always through `SubjectRef::element`).
pub fn subject_of(id: SubjectBlockId, element: &SubjectElement) -> SubjectRef {
    SubjectRef::element(SubjectSource::from(element.source), id, element.index)
}

fn p3(p: RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

/// An element's facing, if its orientation gives one.
fn element_facing(element: &SubjectElement) -> Option<[f32; 3]> {
    match &element.orientation {
        SubjectOrientation::Euler(e) => Some(facing(e.yaw, e.pitch)),
        SubjectOrientation::Basis { forward, .. } => normalized([forward.i, forward.j, forward.k]),
        _ => None,
    }
}

fn normalized(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (length > 1e-6).then(|| [v[0] / length, v[1] / length, v[2] / length])
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn mean(points: &[[f32; 3]]) -> Option<[f32; 3]> {
    if points.is_empty() {
        return None;
    }
    let sum = points.iter().fold([0.0; 3], |acc, &p| add(acc, p));
    Some(scale(sum, 1.0 / points.len() as f32))
}

fn label(out: &mut OverlayOut, at: [f32; 3], text: String, colour: [u8; 4], role: LabelRole, subject: Option<SubjectRef>) {
    if !text.is_empty() {
        out.labels.push(WorldLabel { at, text, colour, role, subject });
    }
}

/// Every element of `id`: a diamond (and a facing arrow when `arrow`),
/// pickable as a point. How many it drew.
fn point_markers(input: &AiInput<'_>, out: &mut OverlayOut, id: SubjectBlockId, colour: [u8; 4], arrow: bool) -> usize {
    let mut drawn = 0;
    for element in input.elements(id) {
        let subject = subject_of(id, element);
        if input.subject_hidden(&subject) {
            continue;
        }
        let at = p3(element.position);
        glyph_diamond(&mut out.lines, at, MARKER_HALF, colour);
        if arrow && let Some(dir) = element_facing(element) {
            glyph_arrow(&mut out.lines, at, dir, ARROW_LENGTH, colour);
        }
        out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Point { radius: MARKER_HALF } });
        drawn += 1;
    }
    drawn
}

/// The firing positions whose point has a reference frame, by (source, zone, firing position).
fn framed_firing_positions(shapes: Option<&AiShapes>) -> HashSet<(SubjectSource, u32, u32)> {
    let mut framed = HashSet::new();
    for zone in shapes.map_or(&[][..], |s| s.zones.as_slice()) {
        for fp in &zone.firing_positions {
            if fp.point.reference_frame.is_some() {
                framed.insert((SubjectSource::from(zone.source), zone.index, fp.index));
            }
        }
    }
    framed
}

/// Firing positions: Halo CE's encounters', Halo 2 on the zones'. A point
/// relative to a reference frame draws dim at its stored value.
pub fn draw_firing_positions(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    if input.game == GameId::HaloCe {
        return point_markers(input, out, SubjectBlockId::EncounterFiringPosition, FIRING_POSITION_COLOUR, false);
    }
    let framed = framed_firing_positions(input.shapes);
    let mut drawn = 0;
    for element in input.elements(SubjectBlockId::FiringPosition) {
        let subject = subject_of(SubjectBlockId::FiringPosition, element);
        if input.subject_hidden(&subject) {
            continue;
        }
        let hops = element.index.as_slice();
        let relative = hops.len() == 2 && framed.contains(&(SubjectSource::from(element.source), hops[0], hops[1]));
        let colour = if relative { colour::UNRESOLVED } else { FIRING_POSITION_COLOUR };
        let at = p3(element.position);
        glyph_diamond(&mut out.lines, at, MARKER_HALF, colour);
        out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Point { radius: MARKER_HALF } });
        drawn += 1;
    }
    drawn
}

/// Areas of the kinds in `kinds` (every kind in Halo 2 / 3 / ODST): Reach /
/// Halo 4 outlines as prisms, Halo 2 / 3 areas as spokes to their firing
/// positions; the name at the centre. How many areas it drew.
pub fn draw_areas(input: &AiInput<'_>, out: &mut OverlayOut, kinds: &[AreaKind]) -> usize {
    let Some(shapes) = input.shapes else { return 0 };
    if input.node_hidden("area") {
        return 0;
    }
    let mut drawn = 0;
    for zone in &shapes.zones {
        for area in &zone.areas {
            if !kinds.contains(&area.kind) {
                continue;
            }
            let colour = area_colour(area.kind);
            let centre = if area.polygon.len() >= 2 {
                let base: Vec<[f32; 3]> = area.polygon.iter().map(|p| add(p3(p.position), [0.0, 0.0, -area.sink])).collect();
                glyph_polygon(&mut out.lines, &base, area.extrusion + area.sink, colour);
                mean(&area.polygon.iter().map(|p| p3(p.position)).collect::<Vec<_>>())
            } else {
                let points: Vec<[f32; 3]> =
                    area.firing_positions.iter().filter_map(|&i| zone.firing_positions.get(i as usize)).map(|fp| p3(fp.point.position)).collect();
                let centre = mean(&points);
                if let Some(c) = centre {
                    glyph_diamond(&mut out.lines, c, MARKER_HALF * 0.5, colour);
                    for &p in &points {
                        out.lines.line(c, p, colour);
                    }
                }
                centre
            };
            let Some(centre) = centre else { continue };
            label(out, add(centre, [0.0, 0.0, 0.25]), format!("{}/{}", zone.name, area.name), colour, LabelRole::Name, None);
            drawn += 1;
        }
    }
    drawn
}

/// Squads: starting locations (CE: the encounters' squads'; H2 / H3), spawn
/// points and spawn formations (ODST on), each with its facing.
pub fn draw_squads(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    match input.game {
        GameId::HaloCe => point_markers(input, out, SubjectBlockId::EncounterSquadStartingLocation, STARTING_POINT_COLOUR, true),
        GameId::Halo2 | GameId::Halo3 => point_markers(input, out, SubjectBlockId::SquadStartingLocation, STARTING_POINT_COLOUR, true),
        _ => {
            point_markers(input, out, SubjectBlockId::SquadSpawnPoint, STARTING_POINT_COLOUR, true)
                + point_markers(input, out, SubjectBlockId::SquadSpawnFormation, SPAWN_FORMATION_COLOUR, true)
        }
    }
}

/// A text field (string, long string or string id); `None` when empty.
pub fn field_text(field: TagField<'_>) -> Option<String> {
    match field.value()? {
        TagFieldData::String(text) | TagFieldData::LongString(text) => Some(text),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => Some(id.string),
        _ => None,
    }
    .filter(|text| !text.is_empty())
}

fn text_of(element: TagStruct<'_>, name: &str) -> Option<String> {
    element.field(name).and_then(field_text)
}

/// A block's elements under `root`, or none.
fn block_elements<'a>(root: TagStruct<'a>, path: &str) -> Vec<TagStruct<'a>> {
    root.field_path(path).and_then(|field| field.as_block()).map(|block| block.iter().collect()).unwrap_or_default()
}

/// A squad's name in the document.
fn squad_name(document: Option<TagStruct<'_>>, squad: u32) -> Option<String> {
    let squads = document?.field("squads")?.as_block()?;
    text_of(squads.element(squad as usize)?, "name")
}

/// Sapien's "squad starting point names": each starting / spawn point's
/// name, else its squad's name and its index.
pub fn draw_squad_names(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let id = match input.game {
        GameId::Halo2 | GameId::Halo3 => SubjectBlockId::SquadStartingLocation,
        GameId::HaloCe => return 0,
        _ => SubjectBlockId::SquadSpawnPoint,
    };
    let mut drawn = 0;
    for element in input.elements(id) {
        let subject = subject_of(id, element);
        if input.subject_hidden(&subject) {
            continue;
        }
        let hops = element.index.as_slice();
        let text = element.name.clone().filter(|n| !n.is_empty()).or_else(|| {
            let squad = element.source == PlacementSource::Scenario && !hops.is_empty();
            let name = if squad { squad_name(input.document, hops[0]) } else { None };
            Some(format!("{}/{}", name.unwrap_or_else(|| format!("squad {}", hops.first().copied().unwrap_or(0))), element.index.own()))
        });
        let at = add(p3(element.position), [0.0, 0.0, MARKER_HALF * 2.0]);
        label(out, at, text.unwrap_or_default(), STARTING_POINT_COLOUR, LabelRole::Name, Some(subject));
        drawn += 1;
    }
    drawn
}

/// The document's script point sets: per set, its points' positions.
pub fn point_set_positions(root: TagStruct<'_>) -> Vec<Vec<[f32; 3]>> {
    let Some(data) = root.field("scripting data").and_then(|f| f.as_block()).and_then(|b| b.element(0)) else { return Vec::new() };
    block_elements(data, "point sets")
        .into_iter()
        .map(|set| block_elements(set, "points").into_iter().map(|p| p3(p.read_point3d("position"))).collect())
        .collect()
}

/// One patrol: its owner's position (if it has one), the points in order,
/// closed for a `loop` patrol.
#[derive(Debug, Clone, PartialEq)]
pub struct PatrolPath {
    pub origin: Option<[f32; 3]>,
    pub points: Vec<[f32; 3]>,
    pub closed: bool,
}

fn patrol_of(owner: TagStruct<'_>, sets: &[Vec<[f32; 3]>], origin: Option<[f32; 3]>) -> Option<PatrolPath> {
    let set = owner.read_block_index("point set");
    let set = sets.get(usize::try_from(set).ok()?)?;
    let points: Vec<[f32; 3]> =
        block_elements(owner, "points").into_iter().filter_map(|p| usize::try_from(p.read_block_index("point")).ok()).filter_map(|i| set.get(i).copied()).collect();
    if points.is_empty() {
        return None;
    }
    let closed = owner.read_enum_name("patrol mode").as_deref() == Some("loop");
    Some(PatrolPath { origin, points, closed })
}

/// Every patrol in the document, with the node key that lists its points:
/// Halo 3 fire teams and their starting locations, ODST on cells and spawn
/// points.
pub fn patrol_paths(root: TagStruct<'_>, game: GameId) -> Vec<(&'static str, PatrolPath)> {
    let sets = point_set_positions(root);
    let mut out = Vec::new();
    for squad in block_elements(root, "squads") {
        if game == GameId::Halo3 {
            for team in block_elements(squad, "fire-teams") {
                out.extend(patrol_of(team, &sets, None).map(|p| ("ftpp", p)));
                for location in block_elements(team, "starting locations") {
                    out.extend(patrol_of(location, &sets, Some(p3(location.read_point3d("position")))).map(|p| ("ftpp", p)));
                }
            }
        } else {
            for cell in block_elements(squad, "designer/cells") {
                out.extend(patrol_of(cell, &sets, None).map(|p| ("ftpp", p)));
            }
            for spawn in block_elements(squad, "spawn points") {
                out.extend(patrol_of(spawn, &sets, Some(p3(spawn.read_point3d("position")))).map(|p| ("sppp", p)));
            }
        }
    }
    out
}

/// Patrol points: each patrol's path.
pub fn draw_patrol_points(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(root) = input.document else { return 0 };
    let mut drawn = 0;
    for (key, path) in patrol_paths(root, input.game) {
        if input.node_hidden(key) {
            continue;
        }
        let mut chain: Vec<[f32; 3]> = path.origin.into_iter().collect();
        chain.extend_from_slice(&path.points);
        for pair in chain.windows(2) {
            out.lines.line(pair[0], pair[1], PATROL_COLOUR);
        }
        if path.closed && path.points.len() > 2 {
            out.lines.line(path.points[path.points.len() - 1], path.points[0], PATROL_COLOUR);
        }
        for &p in &path.points {
            glyph_diamond(&mut out.lines, p, MARKER_HALF * 0.6, PATROL_COLOUR);
        }
        drawn += 1;
    }
    drawn
}

/// Squad patrols (ODST on): each transition's waypoints as a path.
pub fn draw_squad_patrols(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(shapes) = input.shapes else { return 0 };
    if input.node_hidden("sptp") {
        return 0;
    }
    let mut drawn = 0;
    for patrol in &shapes.patrols {
        let mut named = false;
        for transition in &patrol.transitions {
            let points: Vec<[f32; 3]> = transition.waypoints.iter().map(|w| p3(w.position)).collect();
            for pair in points.windows(2) {
                out.lines.line(pair[0], pair[1], WAYPOINT_COLOUR);
            }
            for &p in &points {
                glyph_diamond(&mut out.lines, p, MARKER_HALF * 0.6, WAYPOINT_COLOUR);
            }
            if !named && let Some(&first) = points.first() {
                label(out, add(first, [0.0, 0.0, 0.25]), patrol.name.clone(), WAYPOINT_COLOUR, LabelRole::Name, None);
                named = true;
            }
            drawn += usize::from(!points.is_empty());
        }
    }
    drawn
}

/// The hierarchy node that lists a hint kind (P1-D's keys).
pub fn hint_node(kind: HintKind) -> &'static str {
    match kind {
        HintKind::Jump => "jmht",
        HintKind::Climb => "clht",
        HintKind::Well => "well",
        HintKind::Flight => "fly!",
        HintKind::CookieCutter => "lame",
        HintKind::GiantSector => "gsec",
        HintKind::GiantRail => "grlh",
        HintKind::FloodSector => "fsec",
        HintKind::VolumeAvoidance => "vaht",
        HintKind::Spline => "spli",
        HintKind::NavmeshArea => "_nmsh",
        HintKind::Point | HintKind::Ray | HintKind::LineSegment | HintKind::Parallelogram | HintKind::Polygon => "ptht",
    }
}

/// Ares `render_arrow` as a line with a head (the engine's spheres along the
/// shaft become P2-A's arrow head); both ways when `bidirectional`.
fn arrow_between(lines: &mut OverlayLines, a: [f32; 3], b: [f32; 3], colour: [u8; 4], bidirectional: bool) {
    let d = sub(b, a);
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let Some(dir) = normalized(d) else { return };
    glyph_arrow(lines, a, dir, length, colour);
    if bidirectional {
        glyph_arrow(lines, b, scale(dir, -1.0), length, colour);
    }
}

/// Ares `user_hint_render_line_segment`: blue end spheres, the yellow line,
/// and a white guide up from the lower end to the higher's height.
fn line_segment(lines: &mut OverlayLines, a: [f32; 3], b: [f32; 3]) {
    glyph_diamond(lines, a, HINT_POINT_RADIUS, colour::BLUE);
    glyph_diamond(lines, b, HINT_POINT_RADIUS, colour::BLUE);
    lines.line(a, b, colour::YELLOW);
    let (low, high) = if a[2] < b[2] { (a, b) } else { (b, a) };
    lines.line(low, [low[0], low[1], high[2]], colour::WHITE);
}

/// Ares `user_hint_render_parallelogram`: blue corners, blue edges 0–1 and
/// 2–3, yellow arrows 0→2 and 1→3.
fn parallelogram(lines: &mut OverlayLines, p: [[f32; 3]; 4], bidirectional: bool) {
    for &corner in &p {
        glyph_diamond(lines, corner, HINT_POINT_RADIUS, colour::BLUE);
    }
    lines.line(p[0], p[1], colour::BLUE);
    lines.line(p[2], p[3], colour::BLUE);
    arrow_between(lines, p[0], p[2], colour::YELLOW, bidirectional);
    arrow_between(lines, p[1], p[3], colour::YELLOW, bidirectional);
}

/// One hint, as the engine renders its kind. False when its geometry did not resolve.
pub fn draw_hint(lines: &mut OverlayLines, hint: &AiHint) -> bool {
    match &hint.shape {
        HintShape::Point(p) => glyph_diamond(lines, p3(p.position), HINT_POINT_RADIUS, colour::BLUE),
        HintShape::Ray { origin, vector } => {
            let o = p3(origin.position);
            arrow_between(lines, o, add(o, [vector.i, vector.j, vector.k]), colour::YELLOW, false);
        }
        HintShape::Polyline { points, closed } => {
            let p: Vec<[f32; 3]> = points.iter().map(|q| p3(q.position)).collect();
            match hint.kind {
                HintKind::LineSegment | HintKind::GiantRail if p.len() == 2 => line_segment(lines, p[0], p[1]),
                // `render_well_hint` (full): blue arrows point to point.
                HintKind::Well => {
                    for pair in p.windows(2) {
                        arrow_between(lines, pair[0], pair[1], colour::BLUE, hint.bidirectional);
                    }
                }
                // `render_flight_hint`: yellow lines, a point at each.
                HintKind::Flight => {
                    for pair in p.windows(2) {
                        lines.line(pair[0], pair[1], colour::YELLOW);
                    }
                    for &q in &p {
                        lines.cross(q, FLIGHT_POINT_SIZE * 0.5, colour::YELLOW);
                    }
                }
                // `render_sector_hint`: blue edges, the closing edge light blue.
                _ => {
                    for pair in p.windows(2) {
                        lines.line(pair[0], pair[1], colour::BLUE);
                    }
                    if *closed && p.len() > 2 {
                        lines.line(p[p.len() - 1], p[0], colour::LIGHTBLUE);
                    }
                }
            }
        }
        HintShape::Parallelogram(points) => parallelogram(lines, std::array::from_fn(|i| p3(points[i].position)), hint.bidirectional),
        HintShape::Box { corner, forward, up, extents } => {
            // From the corner along forward, left (up × forward) and up, as a trigger volume spans.
            let f = [forward.i, forward.j, forward.k];
            let u = [up.i, up.j, up.k];
            let l = [u[1] * f[2] - u[2] * f[1], u[2] * f[0] - u[0] * f[2], u[0] * f[1] - u[1] * f[0]];
            let c = p3(*corner);
            let at = |k: usize| {
                let mut p = c;
                if k & 1 != 0 {
                    p = add(p, scale(f, extents.x));
                }
                if k & 2 != 0 {
                    p = add(p, scale(l, extents.y));
                }
                if k & 4 != 0 {
                    p = add(p, scale(u, extents.z));
                }
                p
            };
            for a in 0..8usize {
                for axis in 0..3 {
                    let b = a | (1 << axis);
                    if b != a {
                        lines.line(at(a), at(b), colour::VIOLET);
                    }
                }
            }
        }
        HintShape::Prism { points, height, sink } => {
            let colour = if matches!(hint.kind, HintKind::NavmeshArea) { colour::PURPLE } else { colour::VIOLET };
            // ODST's sector cookie cutters store no height [U]: the outline and its sink only.
            let base: Vec<[f32; 3]> = points.iter().map(|q| add(p3(q.position), [0.0, 0.0, -sink])).collect();
            glyph_polygon(lines, &base, height.unwrap_or(0.0) + sink, colour);
        }
        HintShape::Sphere { center, radius } => glyph_sphere(lines, p3(*center), *radius, colour::RED),
        HintShape::Pill { center, radius, facing: axis, height } => {
            let c = p3(*center);
            let top = add(c, scale([axis.i, axis.j, axis.k], *height));
            glyph_sphere(lines, c, *radius, colour::RED);
            glyph_sphere(lines, top, *radius, colour::RED);
            lines.line(c, top, colour::RED);
        }
        HintShape::Unresolved { .. } => return false,
    }
    true
}

/// Every user hint the hierarchy shows. (drawn, unresolved).
pub fn draw_hints(input: &AiInput<'_>, out: &mut OverlayOut) -> (usize, usize) {
    let Some(shapes) = input.shapes else { return (0, 0) };
    let (mut drawn, mut unresolved) = (0, 0);
    for hint in &shapes.hints {
        if input.node_hidden(hint_node(hint.kind)) {
            continue;
        }
        if draw_hint(&mut out.lines, hint) {
            drawn += 1;
            if let Some(name) = hint.name.clone().filter(|n| !n.is_empty())
                && let Some(at) = hint_anchor(hint)
            {
                label(out, add(at, [0.0, 0.0, 0.25]), name, colour::VIOLET, LabelRole::Name, None);
            }
        } else {
            unresolved += 1;
        }
    }
    (drawn, unresolved)
}

fn hint_anchor(hint: &AiHint) -> Option<[f32; 3]> {
    match &hint.shape {
        HintShape::Point(p) => Some(p3(p.position)),
        HintShape::Ray { origin, .. } => Some(p3(origin.position)),
        HintShape::Polyline { points, .. } | HintShape::Prism { points, .. } => points.first().map(|p| p3(p.position)),
        HintShape::Parallelogram(points) => Some(p3(points[0].position)),
        HintShape::Box { corner, .. } => Some(p3(*corner)),
        HintShape::Sphere { center, .. } | HintShape::Pill { center, .. } => Some(p3(*center)),
        HintShape::Unresolved { .. } => None,
    }
}

/// Flocks: sources (with their starting facing) and sinks / destinations,
/// spheres of their radius, pickable as spheres.
pub fn draw_flocks(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let mut drawn = 0;
    for (id, colour) in
        [(SubjectBlockId::FlockSource, FLOCK_SOURCE_COLOUR), (SubjectBlockId::FlockSink, FLOCK_SINK_COLOUR), (SubjectBlockId::FlockDestination, FLOCK_SINK_COLOUR)]
    {
        for element in input.elements(id) {
            let subject = subject_of(id, element);
            if input.subject_hidden(&subject) {
                continue;
            }
            let at = p3(element.position);
            let radius = match element.shape {
                SubjectShape::Sphere { radius } if radius > 0.0 => radius,
                _ => MARKER_HALF,
            };
            glyph_sphere(&mut out.lines, at, radius, colour);
            glyph_diamond(&mut out.lines, at, MARKER_HALF, colour);
            if let Some(dir) = element_facing(element) {
                glyph_arrow(&mut out.lines, at, dir, ARROW_LENGTH, colour);
            }
            out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Sphere { radius } });
            drawn += 1;
        }
    }
    drawn
}

/// Script point sets: each point with its facing; the set's name at its first point.
pub fn draw_point_sets(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let drawn = point_markers(input, out, SubjectBlockId::ScriptPoint, SCRIPT_POINT_COLOUR, true);
    if let Some(root) = input.document
        && !input.node_hidden("cspt")
        && let Some(data) = root.field("scripting data").and_then(|f| f.as_block()).and_then(|b| b.element(0))
    {
        for set in block_elements(data, "point sets") {
            let Some(first) = block_elements(set, "points").first().map(|p| p3(p.read_point3d("position"))) else { continue };
            label(out, add(first, [0.0, 0.0, 0.3]), text_of(set, "name").unwrap_or_default(), SCRIPT_POINT_COLOUR, LabelRole::Name, None);
        }
    }
    drawn
}

/// Halo CE command lists: each list's points as a path, its name at the first.
pub fn draw_command_lists(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let id = SubjectBlockId::CommandListPoint;
    let drawn = point_markers(input, out, id, COMMAND_LIST_COLOUR, false);
    // Group by list, in point order (the table reads them in that order).
    let mut lists: Vec<(PlacementSource, u32, Vec<[f32; 3]>)> = Vec::new();
    for element in input.elements(id) {
        if input.subject_hidden(&subject_of(id, element)) {
            continue;
        }
        let list = element.index.as_slice().first().copied().unwrap_or(0);
        match lists.last_mut() {
            Some((source, at, points)) if *source == element.source && *at == list => points.push(p3(element.position)),
            _ => lists.push((element.source, list, vec![p3(element.position)])),
        }
    }
    let names = input.document.map(|root| block_elements(root, "command lists")).unwrap_or_default();
    for (source, list, points) in &lists {
        for pair in points.windows(2) {
            out.lines.line(pair[0], pair[1], COMMAND_LIST_COLOUR);
        }
        let name = if *source == PlacementSource::Scenario { names.get(*list as usize).and_then(|l| text_of(*l, "name")) } else { None };
        if let (Some(name), Some(&first)) = (name, points.first()) {
            label(out, add(first, [0.0, 0.0, 0.3]), name, COMMAND_LIST_COLOUR, LabelRole::Name, None);
        }
    }
    drawn
}

/// The encounters the `M` labels show: those with a selected point, else the pinned one.
pub fn label_encounters(selection: &Selection, pinned: Option<u32>) -> BTreeSet<u32> {
    let mut encounters = BTreeSet::new();
    for subject in selection.iter() {
        if let SubjectRef::Element { source: SubjectSource::Scenario, block, index } = subject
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

/// An actor palette entry's label: its tag's name, `NONE` for no index, `BAD` past the palette.
pub fn actor_label(palette: &[Option<String>], index: i16) -> String {
    if index < 0 {
        return "NONE".to_owned();
    }
    match palette.get(index as usize) {
        Some(Some(path)) => path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned(),
        Some(None) => "NONE".to_owned(),
        None => "BAD".to_owned(),
    }
}

/// Halo CE's `M` labels (see the module doc). How many it wrote.
pub fn draw_encounter_labels(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(root) = input.document else { return 0 };
    if input.node_hidden("_esq") {
        return 0;
    }
    let palette: Vec<Option<String>> = block_elements(root, "actor palette").into_iter().map(|e| e.read_tag_ref_path("reference").filter(|p| !p.is_empty())).collect();
    let encounters = block_elements(root, "encounters");
    let mut drawn = 0;
    for encounter in label_encounters(input.selection, input.encounter) {
        let Some(element) = encounters.get(encounter as usize) else { continue };
        for (s, squad) in block_elements(*element, "squads").into_iter().enumerate() {
            let name = text_of(squad, "name").unwrap_or_else(|| format!("squad {s}"));
            let squad_actor = squad.read_block_index("actor type");
            for (l, location) in block_elements(squad, "starting locations").into_iter().enumerate() {
                let own = location.read_block_index("actor type");
                let actor = actor_label(&palette, if own >= 0 { own } else { squad_actor });
                let at = add(p3(location.read_point3d("position")), [0.0, 0.0, MARKER_HALF * 2.0]);
                let subject = SubjectRef::element(
                    SubjectSource::Scenario,
                    SubjectBlockId::EncounterSquadStartingLocation,
                    blam_sim::scenario::scenario_subjects::ElementIndex::new(&[encounter, s as u32, l as u32]),
                );
                label(out, at, format!("{name} {actor}"), STARTING_POINT_COLOUR, LabelRole::Name, Some(subject));
                drawn += 1;
            }
        }
    }
    drawn
}

/// "Render Firing Points": the firing positions of the highlighted areas, larger.
pub fn draw_objective_firing_points(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(shapes) = input.shapes else { return 0 };
    let mut drawn = 0;
    for zone in shapes.zones.iter().filter(|z| z.source == PlacementSource::Scenario) {
        for area in &zone.areas {
            if !input.objective_areas.contains(&(zone.index as u16, area.index as u16)) {
                continue;
            }
            for &i in &area.firing_positions {
                let Some(fp) = zone.firing_positions.get(i as usize) else { continue };
                glyph_diamond(&mut out.lines, p3(fp.point.position), MARKER_HALF * OBJECTIVE_GROWTH, OBJECTIVE_FIRING_COLOUR);
                drawn += 1;
            }
        }
    }
    drawn
}

/// Reach / Halo 4 cues: full cues and quick cues with their facing and name.
pub fn draw_cues(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(root) = input.document else { return 0 };
    let mut drawn = 0;
    for (path, key, colour) in [("full cues", "fcue", CUE_COLOUR), ("quick cues", "qcue", QUICK_CUE_COLOUR)] {
        if input.node_hidden(key) {
            continue;
        }
        for cue in block_elements(root, path) {
            let at = p3(cue.read_point3d("position"));
            let f = cue.read_euler2d("facing");
            glyph_diamond(&mut out.lines, at, MARKER_HALF, colour);
            glyph_arrow(&mut out.lines, at, facing(f.yaw, f.pitch), ARROW_LENGTH, colour);
            label(out, add(at, [0.0, 0.0, 0.3]), text_of(cue, "name").unwrap_or_default(), colour, LabelRole::Name, None);
            drawn += 1;
        }
    }
    drawn
}

/// Reach / Halo 4 performances (`thespian`): the origin with its facing, the
/// performance and attraction radii as circles, the name.
pub fn draw_performances(input: &AiInput<'_>, out: &mut OverlayOut) -> usize {
    let Some(root) = input.document else { return 0 };
    if input.node_hidden("prfr") {
        return 0;
    }
    let mut drawn = 0;
    for performance in block_elements(root, "thespian") {
        let at = p3(performance.read_point3d("position"));
        let f = performance.read_euler2d("template facing");
        glyph_diamond(&mut out.lines, at, MARKER_HALF, PERFORMANCE_COLOUR);
        glyph_arrow(&mut out.lines, at, facing(f.yaw, f.pitch), ARROW_LENGTH, PERFORMANCE_COLOUR);
        for radius in [performance.read_real("thespian radius"), performance.read_real("attraction radius")].into_iter().flatten() {
            if radius > 0.0 {
                glyph_circle(&mut out.lines, at, radius, PERFORMANCE_COLOUR);
            }
        }
        label(out, add(at, [0.0, 0.0, 0.3]), text_of(performance, "name").unwrap_or_default(), PERFORMANCE_COLOUR, LabelRole::Name, None);
        drawn += 1;
    }
    drawn
}

// ---------------------------------------------------------------- kind builds (OverlayCx glue)

/// The loaded level's AI shapes (lead line: `LoadedLevel::ai_shapes`).
fn shapes<'a>(cx: &'a OverlayCx<'_>) -> Option<&'a AiShapes> {
    cx.loaded.ai_shapes.as_deref()
}

fn with_input(cx: &OverlayCx<'_>, f: impl FnOnce(&AiInput<'_>)) {
    let encounter = with_tab_state::<EncounterFocus, _>(cx.ctx, cx.tab_key, |focus| focus.encounter);
    let areas = with_tab_state::<ObjectiveHighlight, _>(cx.ctx, cx.tab_key, |highlight| highlight.areas.clone());
    let input = AiInput {
        game: cx.game,
        subjects: cx.subjects(),
        shapes: shapes(cx),
        document: cx.document.map(|tag| tag.root()),
        selection: cx.selection,
        hidden_nodes: cx.hidden_nodes,
        encounter,
        objective_areas: &areas,
    };
    f(&input);
}

fn build_firing_positions(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_firing_positions(input, out);
    });
}

fn build_areas_all(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_areas(input, out, &[AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial]);
    });
}

fn build_areas_ground(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_areas(input, out, &[AreaKind::Ground]);
    });
}

fn build_areas_vehicle(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_areas(input, out, &[AreaKind::Vehicle]);
    });
}

fn build_areas_aerial(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_areas(input, out, &[AreaKind::Aerial]);
    });
}

fn build_squads(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_squads(input, out);
    });
}

fn build_squad_names(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_squad_names(input, out);
    });
}

fn build_patrol_points(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_patrol_points(input, out);
    });
}

fn build_squad_patrols(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_squad_patrols(input, out);
    });
}

fn build_hints(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_hints(input, out);
    });
}

fn build_flocks(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_flocks(input, out);
    });
}

fn build_point_sets(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_point_sets(input, out);
    });
}

fn build_move_positions(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        point_markers(input, out, SubjectBlockId::EncounterSquadMovePosition, MOVE_POSITION_COLOUR, true);
    });
}

fn build_fake_starts(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        point_markers(input, out, SubjectBlockId::EncounterPlayerStartingLocation, FAKE_START_COLOUR, true);
    });
}

fn build_command_lists(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_command_lists(input, out);
    });
}

fn build_encounter_labels(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_encounter_labels(input, out);
    });
}

fn build_objective_firing_points(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_objective_firing_points(input, out);
    });
}

fn build_cues(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_cues(input, out);
    });
}

fn build_performances(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_input(cx, |input| {
        draw_performances(input, out);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_ai_shapes::read_ai_shapes;
    use blam_sim::scenario::scenario_subjects::read_subjects;
    use blam_tags::TagFile;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use std::path::{Path, PathBuf};

    fn definitions_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    fn fresh(game: GameId) -> TagFile {
        TagFile::new(definitions_root().join(game.as_str()).join("scenario.json")).expect("a fresh scenario")
    }

    fn grow(tag: &mut TagFile, path: &str, count: usize) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(path).unwrap_or_else(|| panic!("{path}"));
        let mut block = field.as_block_mut().expect("a block");
        for _ in 0..count {
            block.add_element();
        }
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        let mut root = tag.root_mut();
        root.field_path_mut(path).unwrap_or_else(|| panic!("{path}")).set(value).unwrap_or_else(|e| panic!("{path}: {e:?}"));
    }

    fn set_point(tag: &mut TagFile, path: &str, p: [f32; 3]) {
        set(tag, path, TagFieldData::RealPoint3d(RealPoint3d { x: p[0], y: p[1], z: p[2] }));
    }

    fn set_flag(tag: &mut TagFile, path: &str, flag: &str) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(path).unwrap_or_else(|| panic!("{path}"));
        field.flag_mut(flag).unwrap_or_else(|| panic!("{path}: no flag {flag:?}")).set(true).expect("the flag sets");
    }

    /// An input over `subjects` / `shapes` / `document` with nothing hidden or selected.
    fn input<'a>(
        game: GameId,
        subjects: Option<&'a SubjectTable>,
        shapes: Option<&'a AiShapes>,
        document: Option<TagStruct<'a>>,
        selection: &'a Selection,
        hidden: &'a BTreeSet<&'static str>,
    ) -> AiInput<'a> {
        AiInput { game, subjects, shapes, document, selection, hidden_nodes: hidden, encounter: None, objective_areas: &[] }
    }

    fn has_vertex(out: &OverlayOut, p: [f32; 3], colour: [u8; 4]) -> bool {
        out.lines.vertices.iter().any(|v| v.colour == colour && (0..3).all(|k| (v.position[k] - p[k]).abs() < 1e-4))
    }

    fn lines_of(out: &OverlayOut, colour: [u8; 4]) -> usize {
        out.lines.vertices.iter().filter(|v| v.colour == colour).count() / 2
    }

    /// The plan's gate: a zone's firing positions draw at their points (a
    /// diamond's tips about each, pickable there). Controls: a hidden zone
    /// node draws none, and no marker sits where the document has no point.
    #[test]
    fn firing_positions_of_a_zone_draw_at_their_points() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        grow(&mut tag, "zones", 2);
        grow(&mut tag, "zones[0]/firing positions", 3);
        grow(&mut tag, "zones[1]/firing positions", 1);
        let points = [[1.0, 2.0, 3.0], [4.0, -5.0, 6.5], [-7.0, 8.0, 0.25]];
        for (i, p) in points.iter().enumerate() {
            set_point(&mut tag, &format!("zones[0]/firing positions[{i}]/position (local)"), *p);
        }
        set_point(&mut tag, "zones[1]/firing positions[0]/position (local)", [10.0, 10.0, 10.0]);
        let subjects = read_subjects(tag.root(), game);
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let mut out = OverlayOut::default();
        let drawn = draw_firing_positions(&input(game, Some(&subjects), None, None, &selection, &hidden), &mut out);
        println!("{drawn} firing positions, {} lines", out.lines.len());
        assert_eq!(drawn, 4);
        for (i, p) in points.iter().enumerate() {
            let subject = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::FiringPosition, ElementIndex::new(&[0, i as u32]));
            let marker = out.markers.iter().find(|m| m.subject == subject).unwrap_or_else(|| panic!("zone 0 firing position {i} is pickable"));
            assert_eq!(marker.origin, *p, "its marker sits at its point");
            for tip in [[MARKER_HALF, 0.0, 0.0], [-MARKER_HALF, 0.0, 0.0], [0.0, 0.0, MARKER_HALF], [0.0, 0.0, -MARKER_HALF]] {
                assert!(has_vertex(&out, add(*p, tip), FIRING_POSITION_COLOUR), "a diamond about {p:?}");
            }
        }
        // The control: nothing at a point no firing position has.
        assert!(!out.markers.iter().any(|m| m.origin == [0.0, 0.0, 0.0]));
        // The control: hiding the Zones node (above Firing positions) hides them all.
        let hidden: BTreeSet<&'static str> = ["zone"].into_iter().collect();
        let mut out = OverlayOut::default();
        assert_eq!(draw_firing_positions(&input(game, Some(&subjects), None, None, &selection, &hidden), &mut out), 0);
        assert!(out.lines.is_empty() && out.markers.is_empty());
    }

    /// Reach areas of three kinds: ground (no flags), vehicle (`vehicle
    /// area`), aerial (`airborne`), each a triangle.
    fn reach_areas() -> TagFile {
        let mut tag = fresh(GameId::HaloReach);
        grow(&mut tag, "zones", 1);
        grow(&mut tag, "zones[0]/areas", 3);
        for a in 0..3 {
            grow(&mut tag, &format!("zones[0]/areas[{a}]/points"), 3);
            for (k, p) in [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]].iter().enumerate() {
                set_point(&mut tag, &format!("zones[0]/areas[{a}]/points[{k}]/point"), [p[0] + 10.0 * a as f32, p[1], p[2]]);
            }
        }
        set_flag(&mut tag, "zones[0]/areas[1]/area flags", "vehicle area");
        set_flag(&mut tag, "zones[0]/areas[2]/flags", "airborne");
        tag
    }

    /// The plan's gate: an area toggle hides only its kind; the other kinds
    /// stay exactly as they were.
    #[test]
    fn an_area_toggle_hides_only_its_kind() {
        let game = GameId::HaloReach;
        let tag = reach_areas();
        let shapes = read_ai_shapes(tag.root(), game);
        let kinds: Vec<_> = shapes.zones[0].areas.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial], "P2-F classifies the three");
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let all_kinds = [AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial];
        let mut all = OverlayOut::default();
        assert_eq!(draw_areas(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut all, &all_kinds), 3);
        let per = |out: &OverlayOut| all_kinds.map(|k| lines_of(out, area_colour(k)));
        let full = per(&all);
        println!("lines per kind (ground, vehicle, aerial): {full:?}");
        assert!(full.iter().all(|&n| n > 0));
        for off in 0..3 {
            let kept: Vec<AreaKind> = all_kinds.iter().copied().enumerate().filter(|&(i, _)| i != off).map(|(_, k)| k).collect();
            let mut out = OverlayOut::default();
            assert_eq!(draw_areas(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out, &kept), 2);
            let now = per(&out);
            for k in 0..3 {
                if k == off {
                    assert_eq!(now[k], 0, "{:?} off draws none", all_kinds[k]);
                } else {
                    assert_eq!(now[k], full[k], "{:?} stays when {:?} is off", all_kinds[k], all_kinds[off]);
                }
            }
        }
        // The kinds the card and the View menu offer: three on Reach / Halo 4, one before.
        for kind in [AREAS_GROUND, AREAS_VEHICLE, AREAS_AERIAL] {
            assert!(kind.games.contains(GameId::HaloReach) && kind.games.contains(GameId::Halo4) && !kind.games.contains(GameId::Halo3));
        }
        assert!(AREAS.games.contains(GameId::Halo3) && !AREAS.games.contains(GameId::HaloReach));
    }

    /// Halo 3 areas have no outline: spokes from their firing positions'
    /// mean to each, named at the mean. A hidden Areas node draws none.
    #[test]
    fn halo3_areas_draw_spokes_to_their_firing_positions() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        grow(&mut tag, "zones", 1);
        grow(&mut tag, "zones[0]/areas", 2);
        grow(&mut tag, "zones[0]/firing positions", 3);
        for (i, (p, area)) in [([0.0, 0.0, 0.0], 0), ([2.0, 0.0, 0.0], 0), ([9.0, 9.0, 9.0], 1)].iter().enumerate() {
            set_point(&mut tag, &format!("zones[0]/firing positions[{i}]/position (local)"), *p);
            set(&mut tag, &format!("zones[0]/firing positions[{i}]/area"), TagFieldData::ShortBlockIndex(*area));
        }
        let shapes = read_ai_shapes(tag.root(), game);
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let mut out = OverlayOut::default();
        assert_eq!(draw_areas(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out, &[AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial]), 2);
        assert!(has_vertex(&out, [1.0, 0.0, 0.0], colour::GREEN), "area 0's centre is its points' mean");
        assert_eq!(out.labels.len(), 2);
        let hidden: BTreeSet<&'static str> = ["area"].into_iter().collect();
        let mut out = OverlayOut::default();
        assert_eq!(draw_areas(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out, &[AreaKind::Ground]), 0);
        assert!(out.lines.is_empty());
    }

    /// "Render Firing Points" draws exactly the highlighted areas' firing
    /// positions; nothing highlighted draws none.
    #[test]
    fn objective_firing_points_draw_only_the_tasks_areas() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        grow(&mut tag, "zones", 1);
        grow(&mut tag, "zones[0]/areas", 2);
        grow(&mut tag, "zones[0]/firing positions", 3);
        for (i, area) in [0, 1, 1].iter().enumerate() {
            set_point(&mut tag, &format!("zones[0]/firing positions[{i}]/position (local)"), [i as f32, 0.0, 0.0]);
            set(&mut tag, &format!("zones[0]/firing positions[{i}]/area"), TagFieldData::ShortBlockIndex(*area));
        }
        let shapes = read_ai_shapes(tag.root(), game);
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let areas = [(0u16, 1u16)];
        let mut highlighted = input(game, None, Some(&shapes), None, &selection, &hidden);
        highlighted.objective_areas = &areas;
        let mut out = OverlayOut::default();
        assert_eq!(draw_objective_firing_points(&highlighted, &mut out), 2);
        assert!(has_vertex(&out, [1.0, 0.0, MARKER_HALF * OBJECTIVE_GROWTH], OBJECTIVE_FIRING_COLOUR));
        assert!(!has_vertex(&out, [0.0, 0.0, MARKER_HALF * OBJECTIVE_GROWTH], OBJECTIVE_FIRING_COLOUR), "area 0's point is not the task's");
        let mut out = OverlayOut::default();
        assert_eq!(draw_objective_firing_points(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out), 0);
    }

    /// A Halo 3 line segment hint renders as the engine does (yellow line,
    /// blue ends, white guide up to the higher end); hiding Hints hides it.
    #[test]
    fn hints_render_as_the_engine_does() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        grow(&mut tag, "ai user hint data", 1);
        grow(&mut tag, "ai user hint data[0]/line segment geometry", 1);
        set_point(&mut tag, "ai user hint data[0]/line segment geometry[0]/Point 0", [0.0, 0.0, 0.0]);
        set_point(&mut tag, "ai user hint data[0]/line segment geometry[0]/Point 1", [3.0, 0.0, 2.0]);
        let shapes = read_ai_shapes(tag.root(), game);
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let mut out = OverlayOut::default();
        let (drawn, unresolved) = draw_hints(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out);
        assert_eq!((drawn, unresolved), (1, 0));
        assert_eq!(lines_of(&out, colour::YELLOW), 1);
        assert!(has_vertex(&out, [0.0, 0.0, 2.0], colour::WHITE), "the guide rises from the lower end");
        assert!(lines_of(&out, colour::BLUE) > 0);
        let hidden: BTreeSet<&'static str> = ["ptht"].into_iter().collect();
        let mut out = OverlayOut::default();
        assert_eq!(draw_hints(&input(game, None, Some(&shapes), None, &selection, &hidden), &mut out), (0, 0));
        assert!(out.lines.is_empty());
    }

    /// A fire team's patrol is its point set's points in its order, closed
    /// for `loop`; a team with no point set has none.
    #[test]
    fn patrol_points_follow_the_point_set() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        grow(&mut tag, "scripting data", 1);
        grow(&mut tag, "scripting data[0]/point sets", 1);
        grow(&mut tag, "scripting data[0]/point sets[0]/points", 3);
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 2.0, 0.0]];
        for (i, p) in points.iter().enumerate() {
            set_point(&mut tag, &format!("scripting data[0]/point sets[0]/points[{i}]/position"), *p);
        }
        grow(&mut tag, "squads", 1);
        grow(&mut tag, "squads[0]/fire-teams", 2);
        set(&mut tag, "squads[0]/fire-teams[0]/point set", TagFieldData::CustomShortBlockIndex(0));
        set(&mut tag, "squads[0]/fire-teams[0]/patrol mode", TagFieldData::ShortEnum { value: 1, name: None });
        grow(&mut tag, "squads[0]/fire-teams[0]/points", 3);
        for (k, point) in [2i16, 0, 1].iter().enumerate() {
            set(&mut tag, &format!("squads[0]/fire-teams[0]/points[{k}]/point"), TagFieldData::CustomShortBlockIndex(*point));
        }
        set(&mut tag, "squads[0]/fire-teams[1]/point set", TagFieldData::CustomShortBlockIndex(-1));
        grow(&mut tag, "squads[0]/fire-teams[1]/points", 1);
        let paths = patrol_paths(tag.root(), game);
        assert_eq!(paths.len(), 1, "the team with no point set has no patrol: {paths:?}");
        assert_eq!(paths[0].1, PatrolPath { origin: None, points: vec![points[2], points[0], points[1]], closed: true });
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let mut out = OverlayOut::default();
        assert_eq!(draw_patrol_points(&input(game, None, None, Some(tag.root()), &selection, &hidden), &mut out), 1);
        assert!(has_vertex(&out, points[1], PATROL_COLOUR) && has_vertex(&out, points[2], PATROL_COLOUR));
        // The control: without a document there is nothing to read.
        let mut out = OverlayOut::default();
        assert_eq!(draw_patrol_points(&input(game, None, None, None, &selection, &hidden), &mut out), 0);
    }

    /// Halo CE's `M` labels: the selected encounter's starting locations,
    /// each with its squad and actor (`NONE`, `BAD`); the pinned encounter
    /// when nothing in one is selected.
    #[test]
    fn encounter_labels_name_the_selected_encounters_actors() {
        assert_eq!(actor_label(&[Some("characters\\elite\\elite".into())], 0), "elite");
        assert_eq!(actor_label(&[Some("x".into())], -1), "NONE");
        assert_eq!(actor_label(&[Some("x".into())], 1), "BAD");
        let selected = Selection::single(SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::EncounterFiringPosition, ElementIndex::new(&[2, 5])));
        assert_eq!(label_encounters(&selected, Some(1)), BTreeSet::from([2]));
        assert_eq!(label_encounters(&Selection::new(), Some(1)), BTreeSet::from([1]));
        let other = Selection::single(SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[0])));
        assert_eq!(label_encounters(&other, None), BTreeSet::new(), "a trigger volume names no encounter");

        let game = GameId::HaloCe;
        let mut tag = fresh(game);
        grow(&mut tag, "encounters", 2);
        grow(&mut tag, "encounters[1]/squads", 2);
        set(&mut tag, "encounters[1]/squads[0]/name", TagFieldData::String("alpha".into()));
        set(&mut tag, "encounters[1]/squads[0]/actor type", TagFieldData::ShortBlockIndex(-1));
        set(&mut tag, "encounters[1]/squads[1]/actor type", TagFieldData::ShortBlockIndex(3));
        grow(&mut tag, "encounters[1]/squads[0]/starting locations", 1);
        grow(&mut tag, "encounters[1]/squads[1]/starting locations", 2);
        for l in 0..2 {
            set(&mut tag, &format!("encounters[1]/squads[1]/starting locations[{l}]/actor type"), TagFieldData::ShortBlockIndex(-1));
        }
        set(&mut tag, "encounters[1]/squads[0]/starting locations[0]/actor type", TagFieldData::ShortBlockIndex(-1));
        let hidden = BTreeSet::new();
        let nothing = Selection::new();
        let mut pinned = input(game, None, None, Some(tag.root()), &nothing, &hidden);
        pinned.encounter = Some(1);
        let mut out = OverlayOut::default();
        assert_eq!(draw_encounter_labels(&pinned, &mut out), 3);
        let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["alpha NONE", "squad 1 BAD", "squad 1 BAD"]);
        // The control: encounter 0 has no squads, so no labels.
        pinned.encounter = Some(0);
        let mut out = OverlayOut::default();
        assert_eq!(draw_encounter_labels(&pinned, &mut out), 0);
    }

    /// Every key is unique and lower snake case, and each kind's card is C11 or C12.
    #[test]
    fn kinds_are_unique_and_on_the_ai_cards() {
        let mut keys = BTreeSet::new();
        for kind in KINDS {
            assert!(keys.insert(kind.key), "{:?} twice", kind.key);
            assert!(kind.key.0.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "{:?}", kind.key);
            assert!(kind.card == CARD_AI || kind.card == CARD_AI_OBJECTIVES);
        }
        // Halo CE's kinds are CE's own; cues are Reach and Halo 4's.
        assert!(ENCOUNTER_LABELS.games.contains(GameId::HaloCe) && !ENCOUNTER_LABELS.games.contains(GameId::Halo2));
        assert!(CUES.games.contains(GameId::HaloReach) && CUES.games.contains(GameId::Halo2Amp) && !CUES.games.contains(GameId::Halo3Odst));
    }

    /// Kit levels: every firing position the subject table reads draws, and
    /// the AI shapes draw areas and hints (counts printed).
    #[test]
    fn kit_levels_draw_their_ai() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::tag_files::TagProvider as _;
        let levels = [
            (GameId::HaloCe, "levels\\a10\\a10"),
            (GameId::Halo3, "levels\\solo\\040_voi\\040_voi"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
        ];
        for (game, path) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            if !tags.is_dir() {
                println!("{game:?}: no kit, skipped");
                continue;
            }
            let mut provider = SourceProvider::loose(&tags, game, &definitions_root());
            let tag = match provider.read_tag("scenario", path) {
                Ok(tag) => tag,
                Err(error) => {
                    println!("{game:?} {path}: skipped, {error:?}");
                    continue;
                }
            };
            let subjects = read_subjects(tag.root(), game);
            let shapes = read_ai_shapes(tag.root(), game);
            let selection = Selection::new();
            let hidden = BTreeSet::new();
            let ai = input(game, Some(&subjects), Some(&shapes), Some(tag.root()), &selection, &hidden);
            let mut out = OverlayOut::default();
            let firing = draw_firing_positions(&ai, &mut out);
            let id = if game == GameId::HaloCe { SubjectBlockId::EncounterFiringPosition } else { SubjectBlockId::FiringPosition };
            assert_eq!(firing, subjects.count(id), "{game:?} {path}: every firing position draws");
            let areas = draw_areas(&ai, &mut out, &[AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial]);
            let squads = draw_squads(&ai, &mut out);
            let (hints, unresolved) = draw_hints(&ai, &mut out);
            let patrols = draw_patrol_points(&ai, &mut out);
            println!(
                "{game:?} {path}: {firing} firing positions, {areas} areas, {squads} squad points, {hints} hints ({unresolved} unresolved), {patrols} patrols; {} lines, {} labels, {} markers",
                out.lines.len(),
                out.labels.len(),
                out.markers.len()
            );
            if game != GameId::HaloCe {
                assert_eq!(areas, shapes.zones.iter().map(|z| z.areas.iter().filter(|a| a.polygon.len() >= 2 || !a.firing_positions.is_empty()).count()).sum::<usize>());
            }
        }
    }
}
