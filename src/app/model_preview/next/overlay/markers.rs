//! Scenario markers and volumes. Their live poses come from the editor.

use std::collections::BTreeMap;
use std::sync::Arc;

use blam_render::render::old_render_debug::{Marker, MarkerModel, basis, draw, marker_model};
use blam_render::render::render_debug::{OverlayMesh, OverlaySource};
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectOrientation, SubjectRef, SubjectShape};
use blam_sim::tag_files::Tags;
use blam_tags::game::{GameId, GameSet};
use blam_tags::math::matrix_math::frame;

use super::{CARD_CINEMATICS, CARD_COMMENTS, CARD_NETGAME, CARD_VOLUMES, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, OverlayTab, ai};
use crate::app::model_preview::next::host::sidebar::CardId;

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
    kind(PLAYER_STARTS, "Player starting locations", CARD_NETGAME, GameSet::ALL, true, |tab, cx, out| build(Marker::PlayerStart, tab, cx, out)),
    kind(NETGAME_FLAGS, "Netgame flags", CARD_NETGAME, CE_H2, false, |tab, cx, out| build(Marker::NetgameFlag, tab, cx, out)),
    kind(NETGAME_EQUIPMENT, "Netgame equipment", CARD_NETGAME, CE_H2, false, |tab, cx, out| build(Marker::NetgameEquipment, tab, cx, out)),
    kind(SPAWN_ZONES, "Spawn zones", CARD_NETGAME, H2_TO_OD, false, |tab, cx, out| {
        build(Marker::RespawnZone, tab, cx, out);
        build(Marker::InitialSpawnZone, tab, cx, out);
    }),
    kind(TRIGGER_VOLUMES, "Trigger volumes", CARD_VOLUMES, GameSet::ALL, false, |tab, cx, out| build(Marker::TriggerVolume, tab, cx, out)),
    kind(NAMED_VOLUMES, "Named location volumes", CARD_VOLUMES, R_ON, false, |tab, cx, out| build(Marker::NamedVolume, tab, cx, out)),
    kind(CUTSCENE_FLAGS, "Cutscene flags", CARD_CINEMATICS, GameSet::ALL, false, |tab, cx, out| build(Marker::CutsceneFlag, tab, cx, out)),
    kind(CAMERA_POINTS, "Camera points", CARD_CINEMATICS, GameSet::ALL, false, |tab, cx, out| build(Marker::CameraPoint, tab, cx, out)),
    kind(DECALS, "Decal outlines", CardId::LAYERS, GameSet::ALL, false, |tab, cx, out| build(Marker::Decal, tab, cx, out)),
    kind(COMMENTS, "Comments", CARD_COMMENTS, GameSet::ALL, true, |tab, cx, out| build(Marker::Comment, tab, cx, out)),
];

pub(super) struct MarkerModels {
    normal: Option<Arc<MarkerModel>>,
    movement: Option<Arc<MarkerModel>>,
    pub note: Option<String>,
}

impl MarkerModels {
    pub(super) fn load(tags: &Tags) -> Self {
        let normal = marker_model(tags, "normal");
        let movement = marker_model(tags, "move");
        let note = tags.report().notes().first().map(ToString::to_string);
        Self { normal, movement, note }
    }
}

const WORLD_AXES: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn build(marker: Marker, tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let id = marker.block();
    for element in cx.elements(id) {
        let subject = SubjectRef::element(element.source, id, element.index);
        if cx.hides(&subject) {
            continue;
        }
        let posed = cx.placed_element(id, element);
        let element = posed.as_ref().unwrap_or(element);
        let mut row = OverlayOut::default();
        draw(marker, std::slice::from_ref(element), &|_| false, None, &mut row);
        if let Some(data) = &tab.reads.scenario.data {
            if marker == Marker::Comment
                && let (Some(body), Some(label)) = (data.comments.get(&subject), row.labels.first())
            {
                row.label(label.at, body, [250, 128, 114, 255], LabelRole::Body, Some(subject));
            } else if marker == Marker::NetgameFlag
                && let (Some(kind), Some(label)) = (data.flags.get(&subject), row.labels.first_mut())
            {
                label.text.push_str(" · ");
                label.text.push_str(kind);
            }
        }
        if cx.game == GameId::HaloCe {
            match marker {
                // CE Sapien 0x4548B0: the angles turn its marker, not a camera frame.
                Marker::CameraPoint => {
                    row.lines.vertices.clear();
                    if tab.reads.markers.data.as_ref().is_none_or(|models| models.normal.is_none()) {
                        row.lines.cross(element.position.to_array(), MARKER_HALF, marker.color());
                    }
                }
                Marker::TriggerVolume => {
                    row.lines.vertices.clear();
                    if tab.reads.markers.data.as_ref().is_none_or(|models| models.normal.is_none()) {
                        row.lines.cross(element.position.to_array(), MARKER_HALF, marker.color());
                    }
                }
                Marker::CutsceneFlag => {
                    for label in &mut row.labels {
                        label.color = [99, 148, 237, 255];
                    }
                }
                Marker::PlayerStart | Marker::NetgameFlag | Marker::NetgameEquipment | Marker::RespawnZone
                | Marker::InitialSpawnZone | Marker::NamedVolume | Marker::Decal | Marker::Comment => {}
            }
        }
        out.extend(row);
    }
}

fn model_block(key: OverlayKey) -> Option<SubjectBlockId> {
    Some(match key {
        PLAYER_STARTS => SubjectBlockId::PlayerStartingLocation,
        NETGAME_FLAGS => SubjectBlockId::NetgameFlag,
        NETGAME_EQUIPMENT => SubjectBlockId::NetgameEquipment,
        TRIGGER_VOLUMES => SubjectBlockId::TriggerVolume,
        CUTSCENE_FLAGS => SubjectBlockId::CutsceneFlag,
        CAMERA_POINTS => SubjectBlockId::CutsceneCameraPoint,
        DECALS => SubjectBlockId::Decal,
        COMMENTS => SubjectBlockId::Comment,
        key if key == ai::MOVE_POSITIONS.key => SubjectBlockId::EncounterSquadMovePosition,
        key if key == ai::SQUADS.key => SubjectBlockId::EncounterSquadStartingLocation,
        key if key == ai::FAKE_STARTS.key => SubjectBlockId::EncounterPlayerStartingLocation,
        key if key == ai::COMMAND_LISTS.key => SubjectBlockId::CommandListPoint,
        _ => return None,
    })
}

pub(super) fn uses_model(key: OverlayKey) -> bool {
    model_block(key).is_some()
}

// CE Sapien 0x8F84F8. The firing groups use the same palette as the squads.
pub(super) const CE_COLORS: [[u8; 3]; 16] = [
    [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0],
    [255, 0, 255], [0, 255, 255], [255, 128, 0], [0, 255, 128],
    [128, 0, 255], [255, 255, 128], [255, 128, 255], [128, 255, 255],
    [255, 64, 128], [128, 255, 64], [64, 128, 255], [255, 64, 191],
];

fn base_color(tab: &OverlayTab, id: SubjectBlockId, element: &SubjectElement) -> [u8; 3] {
    let squad = match element.index.as_slice() {
        &[encounter, squad, ..] if tab.encounter.encounter == Some(encounter) => Some(squad as usize),
        _ => None,
    };
    match id {
        SubjectBlockId::CommandListPoint => [0, 255, 0],
        SubjectBlockId::EncounterPlayerStartingLocation => [0, 0, 255],
        SubjectBlockId::EncounterSquadMovePosition => squad.map_or([255, 105, 179], |squad| CE_COLORS[squad % 16]),
        SubjectBlockId::EncounterSquadStartingLocation => squad.map_or([255, 105, 179], |squad| {
            let subject = SubjectRef::element(element.source, id, element.index);
            let on_easy = tab.reads.scenario.data.as_ref().is_some_and(|data| data.easy_starts.contains(&subject));
            CE_COLORS[(squad + if on_easy { 0 } else { 8 }) % 16]
        }),
        _ => [255, 105, 179],
    }
}

fn model_frame(element: &SubjectElement) -> [f32; 12] {
    let origin = element.position.to_array();
    let axes = match element.orientation {
        SubjectOrientation::DecalYawPitch { yaw, pitch } => {
            let rotation = blam_tags::math::RealEulerAngles3d { yaw: f32::from(yaw) * std::f32::consts::PI / 127.0, pitch: f32::from(pitch) * std::f32::consts::PI / 254.0, roll: 0.0 };
            basis(&SubjectOrientation::Euler(rotation))
        }
        orientation => basis(&orientation),
    };
    frame(axes.unwrap_or(WORLD_AXES), origin, 1.0)
}

pub(super) fn meshes(tab: &OverlayTab, cx: &OverlayCx<'_>, key: OverlayKey, out: &mut OverlayOut) -> Vec<OverlayMesh> {
    let Some(block) = model_block(key).filter(|_| cx.game == GameId::HaloCe) else { return Vec::new() };
    let movement = block == SubjectBlockId::EncounterSquadMovePosition;
    let model = tab.reads.markers.data.as_ref().and_then(|models| (if movement { &models.movement } else { &models.normal }).as_ref());
    // CE Sapien 0x48C230 draws the six faces, with no lines on the edges.
    let mut volumes = Vec::new();
    let mut transforms = BTreeMap::<[u8; 4], Vec<[f32; 12]>>::new();
    for element in cx.elements(block) {
        let subject = SubjectRef::element(element.source, block, element.index);
        if cx.hides(&subject) {
            continue;
        }
        let posed = cx.placed_element(block, element);
        let element = posed.as_ref().unwrap_or(element);
        if block == SubjectBlockId::TriggerVolume
            && let SubjectShape::OrientedBox { extents } = element.shape
        {
            volumes.push(trigger_volume(model_frame(element), extents.to_array()));
        }
        if model.is_some() {
            // CE Sapien 0x432571 applies the tint after its base map.
            let scale = if cx.hover == Some(subject) { 1.0 } else if cx.selection.contains(&subject) { 0.75 } else { 0.6 };
            let [r, g, b] = base_color(tab, block, element).map(|channel| (f32::from(channel) * scale).round() as u8);
            transforms.entry([r, g, b, 255]).or_default().push(model_frame(element));
        }
    }
    if let Some(model) = model {
        if block == SubjectBlockId::CommandListPoint {
            // The builder appends one diamond per point, then the path.
            let glyph_vertices = (out.markers.len() * 24).min(out.lines.vertices.len());
            out.lines.vertices.drain(..glyph_vertices);
        } else {
            out.lines.vertices.clear();
        }
        let transforms: Vec<_> = transforms.into_iter().map(|(fill, at)| (fill, Arc::<[[f32; 12]]>::from(at))).collect();
        // CE Sapien 0x4325B0 draws the untested models before the tested ones.
        for depth_test in [false, true].into_iter().filter(|test| *test || !movement) {
            volumes.extend(transforms.iter().map(|(fill, at)| OverlayMesh {
                what: OverlaySource::Models { model: model.clone(), at: at.clone() },
                fill: *fill, edge: None, depth_test,
            }));
        }
    }
    volumes
}

fn trigger_volume(transform: [f32; 12], extents: [f32; 3]) -> OverlayMesh {
    let vertices: Arc<[[f32; 3]]> = (0..8).map(|corner| std::array::from_fn(|axis| if corner & (1 << axis) == 0 { 0.0 } else { extents[axis] })).collect();
    let indices = [
        0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4,
        2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5,
    ];
    OverlayMesh { what: OverlaySource::Triangles { vertices, indices: Arc::new(indices), transform }, fill: [255, 0, 0, 51], edge: None, depth_test: true }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;

    #[test]
    fn halo_ce_volume_uses_two_triangles_per_face_and_no_edge() {
        let mesh = trigger_volume(IDENTITY_TRANSFORM, [2.0, 3.0, 5.0]);
        assert_eq!(mesh.fill, [255, 0, 0, 51]);
        assert_eq!(mesh.edge, None);
        let OverlaySource::Triangles { vertices, indices, .. } = mesh.what else { panic!("expected a box mesh") };
        assert_eq!(vertices.len(), 8);
        assert_eq!(vertices[7], [2.0, 3.0, 5.0]);
        assert_eq!(indices.len(), 36);
        for side in indices.as_chunks::<6>().0 {
            let first = vertices[side[0] as usize];
            assert_eq!((0..3).filter(|&axis| side.iter().all(|&i| vertices[i as usize][axis] == first[axis])).count(), 1);
        }
    }
}
