//! Sound scenery, acoustic volumes, transitions and live sound owners.

use std::sync::Arc;

use blam_render::render::render_debug_commands::{LabelRole, OverlayOut, glyph_diamond};
use blam_render::sound::sound_manager_debug::{Part, part_out};
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::sound::sound_acoustics_definitions::{AcousticKind, VolumeShape};
use blam_sim::sound::sound_classes::SoundTables;
use blam_sim::sound::sound_scenery::{read_sound, resolve_scenery_distances};
pub(super) use blam_sim::sound::sound_scenery::SoundData;
use blam_tags::game::{GameId, GameSet};
use blam_tags::math::{matrix_math::euler_basis, real_math::{minus, plus}};

use super::{CARD_SOUND, OverlayCx, OverlayDataCx, OverlayKey, OverlayKind, OverlayTab, Read};

pub const SOUND_SCENERY: OverlayKey = OverlayKey("sound_scenery");
pub const SOUND_RADII: OverlayKey = OverlayKey("sound_radii");
pub const ACOUSTIC_SPACES: OverlayKey = OverlayKey("acoustic_spaces");
pub const ACOUSTIC_SECTORS: OverlayKey = OverlayKey("acoustic_sectors");
pub const ACOUSTIC_TRANSITIONS: OverlayKey = OverlayKey("acoustic_transitions");
pub const ATMOSPHERE_DUMPLINGS: OverlayKey = OverlayKey("atmosphere_dumplings");
pub const WEATHER_DUMPLINGS: OverlayKey = OverlayKey("weather_dumplings");
pub const SCENE_SOUND_OWNERS: OverlayKey = OverlayKey("scene_sound_owners");

/// Halo 3 and ODST (acoustic spaces).
pub const SPACE_GAMES: GameSet = GameSet::from_games(&[GameId::Halo3, GameId::Halo3Odst]);
/// Reach, Halo 4 and H2AMP (sectors, transitions, dumplings).
pub const SECTOR_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

const fn kind(key: OverlayKey, label: &'static str, games: GameSet, build: super::BuildFn) -> OverlayKind {
    OverlayKind { key, label, card: CARD_SOUND, games, default_on: false, dynamic: false, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(SOUND_SCENERY, "Sound scenery", GameSet::ALL, |tab, cx, out| build(Part::Scenery, tab, cx, out)),
    kind(SOUND_RADII, "Sound distances", GameSet::ALL, |tab, cx, out| build(Part::Radii, tab, cx, out)),
    kind(ACOUSTIC_SPACES, "Acoustic spaces", SPACE_GAMES, |tab, cx, out| build(Part::Volumes(AcousticKind::Space), tab, cx, out)),
    kind(ACOUSTIC_SECTORS, "Acoustic sectors", SECTOR_GAMES, |tab, cx, out| build(Part::Volumes(AcousticKind::Sector), tab, cx, out)),
    kind(ACOUSTIC_TRANSITIONS, "Acoustic transitions", SECTOR_GAMES, |tab, cx, out| build(Part::Transitions, tab, cx, out)),
    kind(ATMOSPHERE_DUMPLINGS, "Atmosphere dumplings", SECTOR_GAMES, |tab, cx, out| build(Part::Volumes(AcousticKind::AtmosphereDumpling), tab, cx, out)),
    kind(WEATHER_DUMPLINGS, "Weather dumplings", SECTOR_GAMES, |tab, cx, out| build(Part::Volumes(AcousticKind::WeatherDumpling), tab, cx, out)),
    kind(SCENE_SOUND_OWNERS, "Scene sound owners", GameSet::ALL, build_scene_owners),
];


pub fn sound(tab: &mut OverlayTab, cx: &OverlayDataCx<'_>) -> Option<Arc<SoundData>> {
    tab.reads.reset(cx.shown.generation);
    let remastered = cx.shown.level.scenario.game == GameId::Halo2 && crate::app::audio::scene::prefs(cx.ctx).h2_remastered;
    if tab.reads.remastered != remastered {
        tab.reads.sound = Read::default();
        tab.reads.remastered = remastered;
        tab.kept.retain(|(key, _), _| !KINDS.iter().any(|kind| kind.key == *key));
    }
    tab.reads.sound.service(cx, move |shown, tags| {
        let mut data = read_sound(&shown.level, &shown.level.scenario.subjects, tags);
        match tags.runtime::<SoundTables>((b"matg", "globals\\globals"), &remastered) {
            Ok(tables) => resolve_scenery_distances(&mut data, tags, &tables),
            Err(error) => data.warnings.push(error.to_string()),
        }
        Ok(data)
    });
    tab.reads.sound.data.clone()
}

pub fn sound_note(tab: &OverlayTab) -> Option<&str> {
    tab.reads.sound.note.as_deref().or_else(|| tab.reads.sound.data.as_ref()?.warnings.first().map(String::as_str))
}

fn build(part: Part, tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = &tab.reads.sound.data else { return };
    if matches!(part, Part::Scenery | Part::Radii) {
        let mut posed = SoundData {
            scenery: data.scenery.iter().filter(|marker| !cx.hides(&marker.subject)).cloned().collect(),
            ..SoundData::default()
        };
        for marker in &mut posed.scenery {
            if let Some(pose) = cx.live.pose_of(&marker.subject) {
                marker.position = pose.position;
                marker.up = euler_basis(pose.rotation)[2];
            }
        }
        *out = part_out(&posed, part, &|_| false);
    } else if let Part::Volumes(kind) = part {
        let mut posed = SoundData::default();
        for volume in data.volumes.iter().filter(|volume| volume.kind == kind && !cx.hides(&volume.subject)) {
            let mut volume = volume.clone();
            if let Some(pose) = cx.live.pose_of(&volume.subject) {
                match &mut volume.shape {
                    VolumeShape::Box { corner, axes, .. } => {
                        *corner = pose.position;
                        *axes = euler_basis(pose.rotation);
                    }
                    VolumeShape::Prism { points, .. } => {
                        if let SubjectRef::Element { source, block, index } = volume.subject
                            && let Some(element) = cx.subjects().element(block, source, &index)
                        {
                            let offset = minus(pose.position, element.position.to_array());
                            for point in points {
                                *point = plus(*point, offset);
                            }
                        }
                    }
                }
            }
            posed.volumes.push(volume);
        }
        *out = part_out(&posed, part, &|_| false);
    } else {
        *out = part_out(data, part, &|subject| cx.hides(subject));
    }
}

fn build_scene_owners(_: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(view) = &cx.sound else { return };
    let Some(detail) = &view.detail else { return };
    let color = if view.audible && !view.paused { [255, 196, 64, 255] } else { [150, 150, 150, 255] };
    for owner in detail.world.owners.iter().filter(|owner| !owner.roles.is_empty()) {
        glyph_diamond(&mut out.lines, owner.position, 0.3, color);
        let name = owner.definition.as_deref().map_or("owner", |path| path.rsplit('\\').next().unwrap_or(path));
        let roles: Vec<String> = owner.roles.iter().map(|role| {
            let state = role.tracks.first().map_or("idle", |track| track.state);
            format!("{} {state}", role.role.producer.label())
        }).collect();
        out.label(owner.position, format!("{name}: {}", roles.join(", ")), color, LabelRole::Name, None);
    }
}
