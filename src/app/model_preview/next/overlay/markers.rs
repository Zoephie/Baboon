//! Game-data markers and volumes (plan §1.5, P2-A): player starts,
//! netgame flags and equipment, spawn zones, trigger and named location
//! volumes, cutscene flags, camera points, decals and comments, drawn from
//! the level's merged subject table (P1-E's `read_subjects_merged`).
//!
//! - Volumes follow the game: a trigger volume spans `0..extents` from its
//!   corner along forward, left (up × forward) and up, in red (Ares
//!   `trigger_volume_get_matrix`, `render_debug_trigger_volumes`); a spawn
//!   zone is the disc test's cylinder, `z − |lower| .. z + upper` (Ares
//!   `game_engine_point_within_disc`, `game_engine_spawn_influencer.cpp`'s
//!   `fabs(lower_height)`); comments draw their name in red and their text
//!   in salmon (Ares `render_debug_scenario_comments`).
//! - Point markers are schematic glyphs at [`MARKER_HALF`], not Sapien's
//!   `ui\editor\markers` models.
//! - Not resolved [U]: a trigger volume attached to an object's node draws
//!   where its stored corner is (world space); a sector volume draws its
//!   points' outline raised by `extents.k` (the engine's extrusion is not
//!   read); Halo CE trigger volumes take P1-E's reading of the unnamed
//!   15-real array; Halo CE / Halo 2 decals' raw yaw/pitch chars are not
//!   converted (a cross, no plane); the camera points' field of view is not
//!   read (a nominal 70°).

use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectOrientation, SubjectShape};
use blam_tags::TagStruct;
use blam_tags::game::GameId;

use super::{
    CARD_CINEMATICS, CARD_COMMENTS, CARD_NETGAME, CARD_VOLUMES, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, add, cross, facing,
    glyph_arrow, glyph_cylinder, glyph_diamond, glyph_polygon, normalized, scale,
};
use crate::app::model_preview::next::editor::subjects::SubjectRef;
use crate::app::model_preview::next::host::sidebar::{CardId, GameSet};
use crate::app::model_preview::next::level::picking::{AnalyticSubject, MarkerShape};
use crate::app::model_preview::next::scene::Aabb;

pub const PLAYER_STARTS: OverlayKey = OverlayKey("player_starts");
pub const NETGAME_FLAGS: OverlayKey = OverlayKey("netgame_flags");
pub const NETGAME_EQUIPMENT: OverlayKey = OverlayKey("netgame_equipment");
pub const SPAWN_ZONES: OverlayKey = OverlayKey("spawn_zones");
pub const TRIGGER_VOLUMES: OverlayKey = OverlayKey("trigger_volumes");
pub const NAMED_VOLUMES: OverlayKey = OverlayKey("named_volumes");
pub const CUTSCENE_FLAGS: OverlayKey = OverlayKey("cutscene_flags");
pub const CAMERA_POINTS: OverlayKey = OverlayKey("camera_points");
pub const DECALS: OverlayKey = OverlayKey("decals");
pub const COMMENTS: OverlayKey = OverlayKey("comments");

const CE_H2: GameSet = GameSet::from_games(&[GameId::HaloCe, GameId::Halo2]);
const H2_TO_OD: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst]);
const R_ON: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

const fn kind(key: OverlayKey, label: &'static str, card: CardId, games: GameSet, default_on: bool, build: super::BuildFn) -> OverlayKind {
    OverlayKind { key, label, card, games, default_on, dynamic: false, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(PLAYER_STARTS, "Player starting locations", CARD_NETGAME, GameSet::ALL, true, |cx, out| build(Marker::PlayerStart, cx, out)),
    kind(NETGAME_FLAGS, "Netgame flags", CARD_NETGAME, CE_H2, false, |cx, out| build(Marker::NetgameFlag, cx, out)),
    kind(NETGAME_EQUIPMENT, "Netgame equipment", CARD_NETGAME, CE_H2, false, |cx, out| build(Marker::NetgameEquipment, cx, out)),
    kind(SPAWN_ZONES, "Spawn zones", CARD_NETGAME, H2_TO_OD, false, |cx, out| {
        build(Marker::RespawnZone, cx, out);
        build(Marker::InitialSpawnZone, cx, out);
    }),
    kind(TRIGGER_VOLUMES, "Trigger volumes", CARD_VOLUMES, GameSet::ALL, false, |cx, out| build(Marker::TriggerVolume, cx, out)),
    kind(NAMED_VOLUMES, "Named location volumes", CARD_VOLUMES, R_ON, false, |cx, out| build(Marker::NamedVolume, cx, out)),
    kind(CUTSCENE_FLAGS, "Cutscene flags", CARD_CINEMATICS, GameSet::ALL, false, |cx, out| build(Marker::CutsceneFlag, cx, out)),
    kind(CAMERA_POINTS, "Camera points", CARD_CINEMATICS, GameSet::ALL, false, |cx, out| build(Marker::CameraPoint, cx, out)),
    kind(DECALS, "Decal outlines", CardId::LAYERS, GameSet::ALL, false, |cx, out| build(Marker::Decal, cx, out)),
    kind(COMMENTS, "Comments", CARD_COMMENTS, GameSet::ALL, true, |cx, out| build(Marker::Comment, cx, out)),
];

/// One marker family: its block and look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    PlayerStart,
    NetgameFlag,
    NetgameEquipment,
    RespawnZone,
    InitialSpawnZone,
    TriggerVolume,
    NamedVolume,
    CutsceneFlag,
    CameraPoint,
    Decal,
    Comment,
}

/// Ares `global_real_argb_red` / `_salmon`.
pub const RED: [u8; 4] = [255, 0, 0, 255];
pub const SALMON: [u8; 4] = [250, 128, 114, 255];

impl Marker {
    pub const ALL: [Marker; 11] = [
        Marker::PlayerStart,
        Marker::NetgameFlag,
        Marker::NetgameEquipment,
        Marker::RespawnZone,
        Marker::InitialSpawnZone,
        Marker::TriggerVolume,
        Marker::NamedVolume,
        Marker::CutsceneFlag,
        Marker::CameraPoint,
        Marker::Decal,
        Marker::Comment,
    ];

    pub fn block(self) -> SubjectBlockId {
        match self {
            Marker::PlayerStart => SubjectBlockId::PlayerStartingLocation,
            Marker::NetgameFlag => SubjectBlockId::NetgameFlag,
            Marker::NetgameEquipment => SubjectBlockId::NetgameEquipment,
            Marker::RespawnZone => SubjectBlockId::StaticRespawnZone,
            Marker::InitialSpawnZone => SubjectBlockId::StaticInitialSpawnZone,
            Marker::TriggerVolume => SubjectBlockId::TriggerVolume,
            Marker::NamedVolume => SubjectBlockId::NamedLocationVolume,
            Marker::CutsceneFlag => SubjectBlockId::CutsceneFlag,
            Marker::CameraPoint => SubjectBlockId::CutsceneCameraPoint,
            Marker::Decal => SubjectBlockId::Decal,
            Marker::Comment => SubjectBlockId::Comment,
        }
    }

    /// The overlay kind that draws it.
    pub fn key(self) -> OverlayKey {
        match self {
            Marker::PlayerStart => PLAYER_STARTS,
            Marker::NetgameFlag => NETGAME_FLAGS,
            Marker::NetgameEquipment => NETGAME_EQUIPMENT,
            Marker::RespawnZone | Marker::InitialSpawnZone => SPAWN_ZONES,
            Marker::TriggerVolume => TRIGGER_VOLUMES,
            Marker::NamedVolume => NAMED_VOLUMES,
            Marker::CutsceneFlag => CUTSCENE_FLAGS,
            Marker::CameraPoint => CAMERA_POINTS,
            Marker::Decal => DECALS,
            Marker::Comment => COMMENTS,
        }
    }

    pub fn colour(self) -> [u8; 4] {
        match self {
            Marker::PlayerStart => [64, 220, 96, 255],
            Marker::NetgameFlag => [255, 140, 0, 255],
            Marker::NetgameEquipment => [170, 110, 255, 255],
            Marker::RespawnZone => [80, 200, 255, 255],
            Marker::InitialSpawnZone => [255, 100, 200, 255],
            Marker::TriggerVolume | Marker::Comment => RED,
            Marker::NamedVolume => [255, 170, 60, 255],
            Marker::CutsceneFlag => [255, 225, 60, 255],
            Marker::CameraPoint => [255, 255, 255, 255],
            Marker::Decal => [200, 200, 200, 200],
        }
    }

    /// An unnamed element's label prefix.
    fn prefix(self) -> &'static str {
        match self {
            Marker::PlayerStart => "start",
            Marker::NetgameFlag => "flag",
            Marker::NetgameEquipment => "equipment",
            Marker::RespawnZone => "respawn",
            Marker::InitialSpawnZone => "initial spawn",
            Marker::TriggerVolume => "trigger volume",
            Marker::NamedVolume => "location",
            Marker::CutsceneFlag => "cutscene flag",
            Marker::CameraPoint => "camera point",
            Marker::Decal => "decal",
            Marker::Comment => "comment",
        }
    }
}

fn build(marker: Marker, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let document = cx.document.map(|tag| tag.root());
    draw(marker, cx.elements(marker.block()), &|s| cx.hides(s), document, out);
}

fn point(p: blam_tags::math::RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

fn vector(v: blam_tags::math::RealVector3d) -> [f32; 3] {
    [v.i, v.j, v.k]
}

/// An element's forward, left and up, where its orientation gives them.
pub fn basis(orientation: &SubjectOrientation) -> Option<[[f32; 3]; 3]> {
    match orientation {
        SubjectOrientation::Euler(e) => {
            let forward = facing(e.yaw, e.pitch);
            let left0 = [-e.yaw.sin(), e.yaw.cos(), 0.0];
            let up0 = cross(forward, left0);
            let (s, c) = e.roll.sin_cos();
            let left = add(scale(left0, c), scale(up0, s));
            let up = add(scale(up0, c), scale(left0, -s));
            Some([forward, left, up])
        }
        SubjectOrientation::Quaternion(q) => {
            let (x, y, z, w) = (q.i, q.j, q.k, q.w);
            let n = (x * x + y * y + z * z + w * w).sqrt();
            if n < 1e-6 {
                return None;
            }
            let (x, y, z, w) = (x / n, y / n, z / n, w / n);
            let forward = [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)];
            let left = [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)];
            let up = [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)];
            Some([forward, left, up])
        }
        SubjectOrientation::Basis { forward, up } => {
            let forward = normalized(vector(*forward))?;
            let up = up.map(vector).and_then(normalized).unwrap_or([0.0, 0.0, 1.0]);
            let left = normalized(cross(up, forward))?;
            Some([forward, left, cross(forward, left)])
        }
        SubjectOrientation::None | SubjectOrientation::DecalYawPitch { .. } => None,
    }
}

/// Where a trigger volume's box is: its corner `origin`, the axes, and
/// the extents along each (Ares `matrix4x3_from_point_and_vectors`: the
/// stored vectors; left = up × forward).
/// A box as `(corner, axes, extents)`.
type VolumeBox = ([f32; 3], [[f32; 3]; 3], [f32; 3]);

fn volume_box(element: &SubjectElement, extents: [f32; 3]) -> Option<VolumeBox> {
    let axes = basis(&element.orientation).unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    Some((point(element.position), axes, extents))
}

/// The element's label: its name, else the family's prefix and its index.
fn label_text(marker: Marker, element: &SubjectElement) -> (String, LabelRole) {
    match element.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => (name.to_owned(), LabelRole::Name),
        None => (format!("{} {}", marker.prefix(), element.index.own()), LabelRole::Index),
    }
}

/// The document's element of a scenario-sourced top-level element, at the
/// same index (`None` for merged ones: their own tag holds them).
fn document_element<'a>(document: Option<TagStruct<'a>>, block: &str, element: &SubjectElement) -> Option<TagStruct<'a>> {
    if element.source != PlacementSource::Scenario || element.index.as_slice().len() != 1 {
        return None;
    }
    document?.field_path(block)?.as_block()?.element(element.index.own() as usize)
}

/// A comment's text, from the document (Halo CE `data`, later games a long
/// string).
pub fn comment_text(element: TagStruct<'_>) -> Option<String> {
    let field = element.field("comment")?;
    let text = match field.as_data() {
        Some(bytes) => {
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        }
        None => element.read_string("comment")?,
    };
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Draw `marker`'s elements that `hides` keeps into `out`. `document` is
/// the scenario's root (comment text, netgame flag types); `None` leaves
/// those out.
pub fn draw(marker: Marker, elements: &[SubjectElement], hides: &dyn Fn(&SubjectRef) -> bool, document: Option<TagStruct<'_>>, out: &mut OverlayOut) {
    let colour = marker.colour();
    let id = marker.block();
    for element in elements {
        let subject = SubjectRef::element(element.source.into(), id, element.index);
        if hides(&subject) {
            continue;
        }
        let p = point(element.position);
        let forward = basis(&element.orientation).map(|b| b[0]);
        let (text, role) = label_text(marker, element);
        let doc = |block: &str| document_element(document, block, element);
        let point_marker = |out: &mut OverlayOut, radius: f32| out.markers.push(AnalyticSubject { subject, origin: p, shape: MarkerShape::Point { radius } });
        match marker {
            Marker::PlayerStart => {
                glyph_diamond(&mut out.lines, add(p, [0.0, 0.0, MARKER_HALF]), MARKER_HALF, colour);
                glyph_arrow(&mut out.lines, add(p, [0.0, 0.0, MARKER_HALF]), forward.unwrap_or([1.0, 0.0, 0.0]), MARKER_HALF * 3.0, colour);
                point_marker(out, MARKER_HALF * 1.5);
                out.label(add(p, [0.0, 0.0, MARKER_HALF * 3.0]), text, colour, role, Some(subject));
            }
            Marker::NetgameFlag | Marker::CutsceneFlag => {
                let top = flag(&mut out.lines, p, forward.unwrap_or([1.0, 0.0, 0.0]), colour);
                point_marker(out, MARKER_HALF * 1.5);
                let text = match (marker, doc("netgame flags").and_then(|e| e.read_enum_option("type"))) {
                    (Marker::NetgameFlag, Some(kind)) => format!("{text} · {kind}"),
                    _ => text,
                };
                out.label(add(top, [0.0, 0.0, MARKER_HALF]), text, colour, role, Some(subject));
            }
            Marker::NetgameEquipment => {
                let c = add(p, [0.0, 0.0, MARKER_HALF]);
                out.lines.aabb(&Aabb { min: add(c, [-MARKER_HALF; 3]), max: add(c, [MARKER_HALF; 3]) }, colour);
                glyph_arrow(&mut out.lines, c, forward.unwrap_or([1.0, 0.0, 0.0]), MARKER_HALF * 3.0, colour);
                point_marker(out, MARKER_HALF * 1.5);
                out.label(add(p, [0.0, 0.0, MARKER_HALF * 3.0]), text, colour, role, Some(subject));
            }
            Marker::RespawnZone | Marker::InitialSpawnZone => {
                let SubjectShape::Cylinder { radius, lower, upper } = element.shape else { continue };
                let lower = -lower.abs();
                glyph_cylinder(&mut out.lines, p, radius, lower, upper, colour);
                glyph_diamond(&mut out.lines, p, MARKER_HALF * 0.5, colour);
                out.markers.push(AnalyticSubject { subject, origin: p, shape: MarkerShape::Cylinder { radius, lower, upper } });
                out.label(add(p, [0.0, 0.0, upper]), text, colour, role, Some(subject));
            }
            Marker::TriggerVolume => match &element.shape {
                SubjectShape::OrientedBox { extents } => {
                    let Some((corner, axes, e)) = volume_box(element, [extents.x, extents.y, extents.z]) else { continue };
                    let transform = [
                        axes[0][0], axes[0][1], axes[0][2], axes[1][0], axes[1][1], axes[1][2], axes[2][0], axes[2][1], axes[2][2], corner[0], corner[1], corner[2],
                    ];
                    let local = Aabb { min: std::array::from_fn(|k| e[k].min(0.0)), max: std::array::from_fn(|k| e[k].max(0.0)) };
                    out.lines.oriented_box(&transform, &local, colour);
                    let centre = (0..3).fold(corner, |c, k| add(c, scale(axes[k], e[k] * 0.5)));
                    out.markers.push(AnalyticSubject { subject, origin: centre, shape: MarkerShape::Box { half: e.map(|v| v.abs() * 0.5), axes } });
                    out.label(centre, text, colour, role, Some(subject));
                }
                SubjectShape::Sector { extents, points, .. } => {
                    let points: Vec<[f32; 3]> = points.iter().map(|q| point(*q)).collect();
                    let height = extents.z.max(0.0);
                    glyph_polygon(&mut out.lines, &points, height, colour);
                    let centre = Aabb::from_points(points.iter().copied());
                    let at = if centre.is_empty() { p } else { centre.center() };
                    out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Polygon { points, height } });
                    out.label(at, text, colour, role, Some(subject));
                }
                _ => {}
            },
            Marker::NamedVolume => {
                let SubjectShape::Polygon { points, height } = &element.shape else { continue };
                let points: Vec<[f32; 3]> = points.iter().map(|q| point(*q)).collect();
                glyph_polygon(&mut out.lines, &points, height.max(0.0), colour);
                let b = Aabb::from_points(points.iter().copied());
                let at = if b.is_empty() { p } else { b.center() };
                out.markers.push(AnalyticSubject { subject, origin: at, shape: MarkerShape::Polygon { points, height: height.max(0.0) } });
                out.label(at, text, colour, role, Some(subject));
            }
            Marker::CameraPoint => {
                let axes = basis(&element.orientation).unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
                frustum(&mut out.lines, p, axes, colour);
                point_marker(out, MARKER_HALF * 2.0);
                out.label(add(p, [0.0, 0.0, MARKER_HALF * 2.0]), text, colour, role, Some(subject));
            }
            Marker::Decal => {
                match basis(&element.orientation) {
                    Some([forward, left, up]) => {
                        let h = MARKER_HALF * 1.2;
                        let corner = |a: f32, b: f32| add(p, add(scale(left, a * h), scale(up, b * h)));
                        let square = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
                        glyph_polygon(&mut out.lines, &square, 0.0, colour);
                        out.lines.line(p, add(p, scale(forward, h)), colour);
                    }
                    None => out.lines.cross(p, MARKER_HALF, colour),
                }
                point_marker(out, MARKER_HALF);
            }
            Marker::Comment => {
                glyph_diamond(&mut out.lines, add(p, [0.0, 0.0, MARKER_HALF]), MARKER_HALF, colour);
                point_marker(out, MARKER_HALF * 1.5);
                let top = add(p, [0.0, 0.0, MARKER_HALF * 3.0]);
                out.label(top, text, colour, role, Some(subject));
                if let Some(body) = doc("comments").and_then(comment_text) {
                    out.label(top, body, SALMON, LabelRole::Body, Some(subject));
                }
            }
        }
    }
}

/// A flag: a pole up from `p` and a pennant toward `dir`. Its top.
fn flag(lines: &mut crate::app::model_preview::next::stages::overlay::OverlayLines, p: [f32; 3], dir: [f32; 3], colour: [u8; 4]) -> [f32; 3] {
    let pole = MARKER_HALF * 5.0;
    let top = add(p, [0.0, 0.0, pole]);
    let along = normalized([dir[0], dir[1], 0.0]).unwrap_or([1.0, 0.0, 0.0]);
    let tip = add(add(top, [0.0, 0.0, -pole * 0.2]), scale(along, pole * 0.5));
    let foot = add(top, [0.0, 0.0, -pole * 0.4]);
    lines.line(p, top, colour);
    lines.line(top, tip, colour);
    lines.line(tip, foot, colour);
    glyph_diamond(lines, p, MARKER_HALF * 0.4, colour);
    top
}

/// The camera's nominal field of view (horizontal), its frustum's length
/// and aspect: the camera points' own field of view is not read [U].
const FRUSTUM_FOV: f32 = 70.0 * std::f32::consts::PI / 180.0;
const FRUSTUM_LENGTH: f32 = 0.6;
const FRUSTUM_ASPECT: f32 = 16.0 / 9.0;

/// A frustum from `apex` along the axes' forward, its up edge marked.
fn frustum(lines: &mut crate::app::model_preview::next::stages::overlay::OverlayLines, apex: [f32; 3], [forward, left, up]: [[f32; 3]; 3], colour: [u8; 4]) {
    let w = FRUSTUM_LENGTH * (FRUSTUM_FOV * 0.5).tan();
    let h = w / FRUSTUM_ASPECT;
    let centre = add(apex, scale(forward, FRUSTUM_LENGTH));
    let corner = |a: f32, b: f32| add(centre, add(scale(left, a * w), scale(up, b * h)));
    let corners = [corner(1.0, 1.0), corner(-1.0, 1.0), corner(-1.0, -1.0), corner(1.0, -1.0)];
    for k in 0..4 {
        lines.line(apex, corners[k], colour);
        lines.line(corners[k], corners[(k + 1) % 4], colour);
    }
    // The up side: a small triangle over the top edge.
    let peak = add(centre, scale(up, h * 1.6));
    lines.line(corners[0], peak, colour);
    lines.line(peak, corners[1], colour);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealVector3d};

    fn element(i: u32, at: [f32; 3], orientation: SubjectOrientation, shape: SubjectShape, name: Option<&str>) -> SubjectElement {
        SubjectElement {
            source: PlacementSource::Scenario,
            index: ElementIndex::new(&[i]),
            position: RealPoint3d { x: at[0], y: at[1], z: at[2] },
            orientation,
            shape,
            name: name.map(str::to_owned),
            palette_index: None,
            definition: None,
            defaulted: Vec::new(),
        }
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    /// Every family draws at its element and labels it; no elements draw
    /// nothing (the control).
    #[test]
    fn each_family_draws_at_its_elements_and_none_without_them() {
        for marker in Marker::ALL {
            let shape = match marker {
                Marker::RespawnZone | Marker::InitialSpawnZone => SubjectShape::Cylinder { radius: 2.0, lower: 1.0, upper: 3.0 },
                Marker::TriggerVolume => SubjectShape::OrientedBox { extents: RealPoint3d { x: 2.0, y: 4.0, z: 6.0 } },
                Marker::NamedVolume => SubjectShape::Polygon {
                    points: vec![RealPoint3d { x: 10.0, y: 20.0, z: 30.0 }, RealPoint3d { x: 12.0, y: 20.0, z: 30.0 }, RealPoint3d { x: 12.0, y: 22.0, z: 30.0 }],
                    height: 1.0,
                },
                _ => SubjectShape::Point,
            };
            let e = element(3, [10.0, 20.0, 30.0], SubjectOrientation::Euler(RealEulerAngles3d::default()), shape, None);
            let mut out = OverlayOut::default();
            draw(marker, std::slice::from_ref(&e), &|_| false, None, &mut out);
            assert!(!out.lines.is_empty(), "{marker:?} draws lines");
            assert_eq!(out.markers.len(), 1, "{marker:?} one pickable shape");
            assert!(out.lines.vertices.iter().any(|v| (v.position[0] - 10.0).abs() < 8.0 && (v.position[2] - 30.0).abs() < 8.0), "{marker:?} near its element");
            if marker != Marker::Decal {
                assert_eq!(out.labels.len(), 1, "{marker:?} one label");
                assert!(out.labels[0].text.ends_with(" 3"), "{marker:?}: unnamed label carries the index: {}", out.labels[0].text);
            }
            let mut none = OverlayOut::default();
            draw(marker, &[], &|_| false, None, &mut none);
            assert!(none.is_empty(), "control: {marker:?} without elements draws nothing");
            let mut hidden = OverlayOut::default();
            draw(marker, std::slice::from_ref(&e), &|_| true, None, &mut hidden);
            assert!(hidden.is_empty(), "control: {marker:?} hidden by the hierarchy draws nothing");
        }
    }

    /// A trigger volume spans 0..extents from its corner along forward,
    /// left (up × forward) and up: rotated 90° about z, extents (2, 4, 6)
    /// from (1, 1, 1) reach (1 − 4, 1 + 2, 7) (Ares
    /// `scenario_trigger_volume_test_point`).
    #[test]
    fn a_trigger_volume_spans_its_extents_from_its_corner() {
        let e = element(
            0,
            [1.0, 1.0, 1.0],
            SubjectOrientation::Basis { forward: RealVector3d { i: 0.0, j: 1.0, k: 0.0 }, up: Some(RealVector3d { i: 0.0, j: 0.0, k: 1.0 }) },
            SubjectShape::OrientedBox { extents: RealPoint3d { x: 2.0, y: 4.0, z: 6.0 } },
            Some("tv_door"),
        );
        let mut out = OverlayOut::default();
        draw(Marker::TriggerVolume, &[e], &|_| false, None, &mut out);
        assert_eq!(out.lines.len(), 12);
        let points: Vec<[f32; 3]> = out.lines.vertices.iter().map(|v| v.position).collect();
        assert!(points.iter().any(|&q| near(q, [1.0, 1.0, 1.0])), "the corner");
        assert!(points.iter().any(|&q| near(q, [-3.0, 3.0, 7.0])), "the far corner: {points:?}");
        assert!(!points.iter().any(|&q| near(q, [5.0, -1.0, 7.0])), "control: not the other way round");
        assert_eq!(out.labels[0].text, "tv_door");
        assert!(out.labels[0].role == LabelRole::Name);
        let MarkerShape::Box { half, .. } = out.markers[0].shape else { panic!("a box") };
        assert!(near(half, [1.0, 2.0, 3.0]));
        assert!(near(out.markers[0].origin, [-1.0, 2.0, 4.0]), "the centre: {:?}", out.markers[0].origin);
    }

    /// A spawn zone's cylinder runs from z − |lower| to z + upper (Ares
    /// `game_engine_point_within_disc`), whichever sign `lower` is stored with.
    #[test]
    fn a_spawn_zone_spans_lower_below_and_upper_above() {
        for lower in [2.0, -2.0] {
            let e = element(0, [0.0, 0.0, 10.0], SubjectOrientation::None, SubjectShape::Cylinder { radius: 1.0, lower, upper: 3.0 }, None);
            let mut out = OverlayOut::default();
            draw(Marker::RespawnZone, &[e], &|_| false, None, &mut out);
            let zs: Vec<f32> = out.lines.vertices.iter().map(|v| v.position[2]).collect();
            let (lo, hi) = zs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &z| (lo.min(z), hi.max(z)));
            assert!((lo - 8.0).abs() < 1e-4 && (hi - 13.0).abs() < 1e-4, "lower {lower}: {lo}..{hi}");
        }
    }

    #[test]
    fn a_quaternion_basis_is_a_rotation() {
        // 90° about z: forward becomes +y, left becomes −x.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let b = basis(&SubjectOrientation::Quaternion(blam_tags::math::RealQuaternion { i: 0.0, j: 0.0, k: s, w: s })).expect("a basis");
        assert!(near(b[0], [0.0, 1.0, 0.0]) && near(b[1], [-1.0, 0.0, 0.0]) && near(b[2], [0.0, 0.0, 1.0]), "{b:?}");
        assert!(basis(&SubjectOrientation::DecalYawPitch { yaw: 3, pitch: 4 }).is_none(), "control: raw decal angles give none");
    }

    /// Per kind, on the kits' gate levels (merged as the engine merges
    /// them): a level that has the kind's elements draws its first one, its
    /// colour lands at the element's projection; a level that lacks them
    /// draws nothing, and the same shot stays black (the control). Prints
    /// what each level holds.
    #[test]
    fn each_kind_draws_on_a_level_that_has_it_and_not_on_one_that_lacks_it() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::editor::selection::project_to_screen;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::stages::overlay::{OverlayInput, OverlayRenderer};
        use blam_sim::scenario::scenario_subjects::{SubjectTable, read_subjects_merged};

        const LEVELS: &[(GameId, &str)] = &[
            (GameId::HaloCe, "levels\\a10\\a10"),
            (GameId::HaloCe, "levels\\test\\beavercreek\\beavercreek"),
            (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity"),
            (GameId::Halo2, "scenarios\\multi\\ascension\\ascension"),
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::Halo3, "levels\\solo\\040_voi\\040_voi"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
            (GameId::HaloReach, "levels\\multi\\52_ivory_tower\\52_ivory_tower"),
            (GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse"),
        ];
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut tables: Vec<(String, SubjectTable)> = Vec::new();
        for &(game, scenario) in LEVELS {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                eprintln!("skip {scenario}: {} missing", file.display());
                continue;
            }
            let mut provider = SourceProvider::loose(&tags, game, &definitions);
            let table = read_subjects_merged(&mut provider, scenario).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
            let counts: Vec<String> = Marker::ALL.iter().map(|m| format!("{:?} {}", m, table.count(m.block()))).collect();
            println!("{scenario}: {}", counts.join(", "));
            tables.push((scenario.to_owned(), table));
        }
        if tables.len() < 2 {
            eprintln!("skip: fewer than two gate levels in the kits");
            return;
        }
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("markers") else { return };
        const SIZE: [u32; 2] = [320, 240];
        let targets = SceneTargets::new(gpu, SIZE);
        let renderer = OverlayRenderer::new(gpu, targets.depth.format);
        let shoot = |view: &crate::app::model_preview::next::camera::View, out: &OverlayOut| -> Vec<u8> {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("markers test") });
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("markers test clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.ldr.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &targets.depth.view,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: targets.depth.format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            renderer.draw(gpu, &mut encoder, &targets, view, &OverlayInput { lines: out.lines.clone(), see_through: false });
            gpu.queue.submit([encoder.finish()]);
            read_back_rgba8(gpu, &targets.ldr)
        };
        // Lit pixels within 24 px of `at` (y down), in GL rows.
        let lit_near = |pixels: &[u8], at: [f32; 2]| -> usize {
            let (cx, cy) = (at[0].round() as i64, (SIZE[1] as f32 - at[1]).round() as i64);
            let mut lit = 0;
            for y in (cy - 24).max(0)..(cy + 24).min(i64::from(SIZE[1])) {
                for x in (cx - 24).max(0)..(cx + 24).min(i64::from(SIZE[0])) {
                    let i = (y as usize * SIZE[0] as usize + x as usize) * 4;
                    if pixels[i] > 40 || pixels[i + 1] > 40 || pixels[i + 2] > 40 {
                        lit += 1;
                    }
                }
            }
            lit
        };
        for marker in Marker::ALL {
            let with = tables.iter().find(|(_, t)| t.count(marker.block()) > 0);
            let without = tables.iter().find(|(_, t)| t.count(marker.block()) == 0);
            let (Some((with_name, with)), Some((without_name, without))) = (with, without) else {
                println!("{marker:?}: not checked (has it {}, lacks it {})", with.is_some(), without.is_some());
                continue;
            };
            let first = &with.block(marker.block()).expect("counted").elements[0];
            let mut out = OverlayOut::default();
            draw(marker, std::slice::from_ref(first), &|_| false, None, &mut out);
            assert!(!out.lines.is_empty(), "{marker:?} on {with_name}: lines");
            // Three units back along +x from the element, looking at it.
            let p = point(first.position);
            let camera = FreeCamera { position: blam_tags::math::RealPoint3d { x: p[0] - 3.0, y: p[1], z: p[2] }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
            let view = camera.view(SIZE);
            let at = project_to_screen(&view, p).expect("ahead");
            let shown = shoot(&view, &out);
            assert!(lit_near(&shown, at) > 0, "{marker:?} on {with_name}: its colour at {at:?}");
            let mut none = OverlayOut::default();
            let lacking = without.block(marker.block()).map_or(&[][..], |b| b.elements.as_slice());
            draw(marker, lacking, &|_| false, None, &mut none);
            assert!(none.is_empty(), "control: {marker:?} on {without_name} draws nothing");
            assert_eq!(lit_near(&shoot(&view, &none), at), 0, "control: {marker:?} on {without_name}: nothing lit");
            println!("{marker:?}: drawn on {with_name} ({} lit px), none on {without_name}", lit_near(&shown, at));
        }
    }
}
