//! The AI layout overlays' kinds, toggles and per-tab state (plan §1.5
//! "AI", C11 / C12; P2-B). The line builders are the engine's
//! (`blam_render::ai::ai_debug`), the document readers
//! (`blam_sim::scenario::scenario_ai_shapes`); here: which kinds a game
//! offers, the encounter labels' selection, and the glue that builds an
//! [`AiInput`] from an [`OverlayCx`].

use std::collections::BTreeSet;

use blam_render::ai::ai_debug::*;
pub use blam_render::ai::ai_debug::area_at;
use blam_render::render::render_debug_commands::OverlayOut;
use blam_sim::scenario::scenario_ai_shapes::{AiShapes, AreaKind};
#[cfg(test)]
use blam_render::render::render_debug_commands::MARKER_HALF;
#[cfg(test)]
use blam_sim::scenario::scenario_ai_shapes::{PatrolPath, patrol_paths};
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectRef, SubjectSource, SubjectTable};
use blam_tags::game::GameId;
use blam_tags::TagStruct;
#[cfg(test)]
use blam_tags::{TagFieldData, math::RealPoint3d};

use super::{CARD_AI, CARD_AI_OBJECTIVES, OverlayCx, OverlayKey, OverlayKind};
use crate::app::model_preview::next::editor::catalog;
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;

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

/// The host's [`AiInput`]: the hierarchy's hidden nodes (P1-D) become the
/// hide rules, the selection (else the pinned encounter) the `M` labels'
/// encounters.
#[allow(clippy::too_many_arguments)]
pub fn ai_input<'a>(
    game: GameId,
    subjects: Option<&'a SubjectTable>,
    shapes: Option<&'a AiShapes>,
    document: Option<TagStruct<'a>>,
    selection: &Selection,
    hidden_nodes: &'a BTreeSet<&'static str>,
    encounter: Option<u32>,
    objective_areas: &'a [(u16, u16)],
) -> AiInput<'a> {
    let hides_node = move |key: &str| hidden_nodes.iter().any(|hidden| catalog::is_under(game, key, hidden));
    AiInput {
        game,
        subjects,
        shapes,
        document,
        hides_node: Box::new(hides_node),
        hides_subject: Box::new(move |subject: &SubjectRef| catalog::row_of_subject(game, subject).is_some_and(|row| hides_node(row.key))),
        encounters: label_encounters(selection, encounter),
        objective_areas,
        area_zone: None,
        task_areas: None,
    }
}

// ---------------------------------------------------------------- kind builds (OverlayCx glue)

/// The loaded level's AI shapes (lead line: `LoadedLevel::ai_shapes`).
fn shapes<'a>(cx: &'a OverlayCx<'_>) -> Option<&'a AiShapes> {
    cx.loaded.ai_shapes.as_deref()
}

fn with_input(cx: &OverlayCx<'_>, f: impl FnOnce(&AiInput<'_>)) {
    let encounter = with_tab_state::<EncounterFocus, _>(cx.ctx, cx.tab_key, |focus| focus.encounter);
    let areas = with_tab_state::<ObjectiveHighlight, _>(cx.ctx, cx.tab_key, |highlight| highlight.areas.clone());
    let task = with_tab_state::<TaskAreaTypes, _>(cx.ctx, cx.tab_key, |task| task.clone());
    let document = cx.document.map(|tag| tag.root());
    let mut input = ai_input(cx.game, cx.subjects(), shapes(cx), document, cx.selection, cx.hidden_nodes, encounter, &areas);
    input.area_zone = with_tab_state::<AreaZoneFilter, _>(cx.ctx, cx.tab_key, |filter| filter.zone);
    input.task_areas = task.editing.then_some(task.areas.as_slice());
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
    use blam_tags::math::real_math::plus as add;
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
        ai_input(game, subjects, shapes, document, selection, hidden, None, &[])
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
        pinned.encounters = BTreeSet::from([1]);
        let mut out = OverlayOut::default();
        assert_eq!(draw_encounter_labels(&pinned, &mut out), 3);
        let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["alpha NONE", "squad 1 BAD", "squad 1 BAD"]);
        // The control: encounter 0 has no squads, so no labels.
        pinned.encounters = BTreeSet::from([0]);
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

    #[test]
    fn editing_a_task_turns_the_areas_on() {
        let state = super::super::OverlayState::default();
        assert!(!state.is_on(&AREAS_GROUND));
        let idle = AreaZoneFilter { zone: Some(2), editing: false, firing_positions: true }.applied(&state);
        assert!(!idle.is_on(&AREAS_GROUND) && !idle.is_on(&AREAS) && !idle.is_on(&FIRING_POSITIONS));
        let editing = AreaZoneFilter { zone: Some(2), editing: true, firing_positions: false }.applied(&state);
        for kind in AreaZoneFilter::KINDS {
            assert!(editing.is_on(kind), "{:?}", kind.key);
        }
        assert!(!editing.is_on(&FIRING_POSITIONS), "Reach and ODST pick by outline");
        // Halo 3 picks an area through a firing position: those draw too.
        let h3 = AreaZoneFilter { zone: Some(2), editing: true, firing_positions: true }.applied(&state);
        assert!(h3.is_on(&FIRING_POSITIONS));
        assert!(AreaZoneFilter::picks_by_firing_position(GameId::Halo3));
        assert!(!AreaZoneFilter::picks_by_firing_position(GameId::Halo3Odst) && !AreaZoneFilter::picks_by_firing_position(GameId::HaloReach));
        // The user's own state is left alone.
        assert!(!state.is_on(&AREAS_GROUND));
    }

    #[test]
    fn task_areas_colour_as_in_sapien() {
        assert_eq!(task_area_colour(None), colour::WHITE);
        assert_eq!(task_area_colour(Some(0)), colour::GREEN);
        assert_eq!(task_area_colour(Some(1)), colour::BLUE);
        assert_eq!(task_area_colour(Some(2)), colour::RED);
        // Two areas of zone 3: the task uses area 1 as search, not area 0.
        use blam_sim::scenario::scenario::PlacementSource;
        use blam_sim::scenario::scenario_ai_shapes::{AiArea, AiPoint, AiZone};
        let point = |x: f32, y: f32| AiPoint { position: RealPoint3d { x, y, z: 0.0 }, reference_frame: None, bsp: None };
        let square = |x: f32| vec![point(x, 0.0), point(x + 2.0, 0.0), point(x + 2.0, 2.0), point(x, 2.0)];
        let area = |index: u32, x: f32| AiArea { index, name: format!("a{index}"), polygon: square(x), extrusion: 2.0, ..AiArea::default() };
        let mut shapes = read_ai_shapes(fresh(GameId::HaloReach).root(), GameId::HaloReach);
        shapes.zones = vec![AiZone { source: PlacementSource::Scenario, index: 3, areas: vec![area(0, 0.0), area(1, 10.0)], ..AiZone::default() }];
        let task = TaskAreaTypes { editing: true, areas: vec![((3, 1), 1)] };
        let selection = Selection::new();
        let hidden = BTreeSet::new();
        let colours = |task_areas: Option<&TaskAreaTypes>| {
            let mut input = ai_input(GameId::HaloReach, None, Some(&shapes), None, &selection, &hidden, None, &[]);
            input.task_areas = task_areas.map(|task| task.areas.as_slice());
            let mut out = OverlayOut::default();
            assert_eq!(draw_areas(&input, &mut out, &[AreaKind::Ground]), 2);
            // The first area's lines come first: x < 5 is area 0.
            let of = |left: bool| {
                out.lines.vertices.iter().filter(|v| (v.position[0] < 5.0) == left).map(|v| v.colour).collect::<BTreeSet<_>>()
            };
            (of(true), of(false))
        };
        let one = |c: [u8; 4]| BTreeSet::from([c]);
        assert_eq!(colours(Some(&task)), (one(colour::WHITE), one(colour::BLUE)));
        // Not editing: each kind's own colour.
        assert_eq!(colours(None), (one(area_colour(AreaKind::Ground)), one(area_colour(AreaKind::Ground))));
    }

    #[test]
    fn an_area_on_a_slope_takes_the_click() {
        // m10's zones_1stbowl/areas_32: its corners run from z 0.14 to 1.66.
        // Clicked from above where the ground is at z 1.15, the ground hit
        // (10.45 away) must not hide it.
        let game = GameId::HaloReach;
        let tags = crate::core::test_kits::kit_tags(game);
        if !tags.is_dir() {
            println!("no Reach kit, skipped");
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions_root());
        let Ok(tag) = provider.read_tag("scenario", "levels\\solo\\m10\\m10") else {
            println!("no m10, skipped");
            return;
        };
        let shapes = read_ai_shapes(tag.root(), game);
        let kinds = [AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial];
        assert_eq!(area_at(&shapes, None, [76.85, 76.80, 11.6], [0.0, 0.0, -1.0], Some(10.45), &kinds, Some(2)), Some((2, 30)));
    }

    /// Kit levels: every firing position the subject table reads draws, and
    /// the AI shapes draw areas and hints (counts printed).
    #[test]
    fn kit_levels_draw_their_ai() {
        let levels = [
            (GameId::HaloCe, "levels\\a10\\a10"),
            (GameId::Halo3, "levels\\solo\\040_voi\\040_voi"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
            (GameId::Halo4, "environments\\solo\\m40_invasion\\m40_chopper_design"),
        ];
        for (game, path) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            if !tags.is_dir() {
                println!("{game:?}: no kit, skipped");
                continue;
            }
            let provider = crate::core::source::store::loose_tags(&tags, game, &definitions_root());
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

    /// A click picks the area of the firing position it is on, else the
    /// nearest area volume in front of the level's meshes; a merged zone's
    /// areas are not the scenario's.
    #[test]
    fn an_area_under_the_pointer() {
        use blam_sim::scenario::scenario::PlacementSource;
        use blam_sim::scenario::scenario_ai_shapes::{AiArea, AiFiringPosition, AiPoint, AiZone};
        let point = |x: f32, y: f32| AiPoint { position: RealPoint3d { x, y, z: 0.0 }, reference_frame: None, bsp: None };
        let square = |x: f32| vec![point(x, 0.0), point(x + 2.0, 0.0), point(x + 2.0, 2.0), point(x, 2.0)];
        let area = |index: u32, x: f32| AiArea { index, name: format!("a{index}"), polygon: square(x), extrusion: 2.0, ..AiArea::default() };
        let mut shapes = read_ai_shapes(fresh(GameId::HaloReach).root(), GameId::HaloReach);
        shapes.zones = vec![
            AiZone {
                source: PlacementSource::Scenario,
                index: 3,
                firing_positions: vec![AiFiringPosition { index: 5, point: point(9.0, 9.0), area: Some(1) }],
                areas: vec![area(0, 0.0), area(1, 10.0)],
                ..AiZone::default()
            },
            AiZone { source: PlacementSource::Merged(0), index: 3, areas: vec![area(0, 20.0)], ..AiZone::default() },
        ];
        let down = [0.0, 0.0, -1.0];
        let ground = [AreaKind::Ground];
        // Straight down into area 0 of zone 3, and into area 1.
        assert_eq!(area_at(&shapes, None, [1.0, 1.0, 10.0], down, None, &ground, Some(3)), Some((3, 0)));
        assert_eq!(area_at(&shapes, None, [11.0, 1.0, 10.0], down, None, &ground, Some(3)), Some((3, 1)));
        // Behind a wall the ray meets first: nothing.
        assert_eq!(area_at(&shapes, None, [1.0, 1.0, 10.0], down, Some(5.0), &ground, Some(3)), None);
        // Hidden kinds and other zones' volumes (not drawn) are passed over.
        assert_eq!(area_at(&shapes, None, [1.0, 1.0, 10.0], down, None, &[AreaKind::Aerial], Some(3)), None);
        assert_eq!(area_at(&shapes, None, [1.0, 1.0, 10.0], down, None, &ground, Some(4)), None);
        // The merged zone's area is passed over.
        assert_eq!(area_at(&shapes, None, [21.0, 1.0, 10.0], down, None, &ground, Some(3)), None);
        // A firing position picked: its own area, wherever the ray goes.
        let fp = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::FiringPosition, ElementIndex::new(&[3, 5]));
        assert_eq!(area_at(&shapes, Some(fp), [100.0, 100.0, 10.0], down, None, &[], None), Some((3, 1)));
    }
}
