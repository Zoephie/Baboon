//! Sound overlays (P2-D, plan §1.5, §1.1 C16): sound scenery with its
//! distance bounds, Halo 3 / ODST acoustic spaces, Reach / Halo 4 acoustic
//! sectors and transitions, and atmosphere and weather dumplings. View only.
//!
//! - **Sound scenery** (every game; the subject table's `Object(SoundScenery)`
//!   row, merged). Its volume is Ares `render_debug_sound_at_point`'s: a
//!   sphere draws the minimum (green) and maximum (dark green) distance
//!   spheres; a vertical cylinder draws both radii as cylinders `height` up
//!   the element's up axis. Halo 2 on: the element's `sound_scenery/volume
//!   type`, `height` and `override distance bounds`. A pill draws as the
//!   cylinder with spheres at its ends **[inferred: Ares' pill branch was
//!   not read]**.
//! - **The distances.** The element's override when its upper bound is
//!   above zero; else the definition's: the `sound_scenery` tag's `lsnd`
//!   attachments, their tracks' and detail sounds' `sound` tags, each
//!   sound's `minimum distance` / `maximum distance` (Halo 3: `playback/…`,
//!   Reach: `playback/distance parameters/…`), the smallest minimum and the
//!   largest maximum **[inferred: the looping sound's `runtime distance
//!   bounds` are tool-computed and zero in loose tags; their rule was not
//!   read]**. A sound whose distances are all zero takes its sound class's
//!   defaults in the engine: **[U]** (not read), so it draws its marker and
//!   no sphere.
//! - **Acoustic spaces** (Halo 3, ODST): the trigger volume's box from its
//!   corner along forward, left (up × forward), up (P1-E's reading; the up
//!   the row does not read is world up made perpendicular); an ODST sector
//!   volume draws its points' outline.
//! - **Acoustic sectors, dumplings** (Reach, Halo 4): the points' outline,
//!   extruded by `height` (`overlay::glyph_polygon`); a sector's `sink` is
//!   not applied **[U]**.
//! - **Acoustic transitions** (Reach, Halo 4): the portal rectangle at
//!   `center`, `half width` along `up × forward` and `half height` along
//!   `up`, with its `forward` as an arrow (the tools compute these fields;
//!   the scenario's sound scenery resource wins over the inline block, as
//!   the engine merges resources).
//!
//! The data is the engine's (`blam_sim::sound::{sound_scenery,
//! sound_acoustics_definitions}`), the drawing too
//! (`blam_render::sound::sound_manager_debug`); here are the kinds and the
//! read store.
//!
//! Audition is the card's (`host::sidebar::sound`): the selected sound
//! scenery's looping sound through Baboon's sound player. The data is read
//! as `lights` reads its own ([`start_read`], [`read_now`], [`data`]).

use std::sync::Arc;

use blam_render::main::main_game::{LevelRequest, LoadedLevel};
use blam_render::render::render_debug_commands::OverlayOut;
use blam_render::sound::sound_manager_debug::{Part, part_out};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_sim::sound::sound_acoustics_definitions::AcousticKind;
use blam_sim::sound::sound_scenery::{SoundData, read_sound};
use blam_tags::game::GameId;
use eframe::egui;

use super::lights::{ReadStore, any_on, cached, hides_block, provider_for, with_subjects};
use super::{CARD_SOUND, OverlayCx, OverlayKey, OverlayKind};
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel};

// ---------------------------------------------------------------------------
// Kinds

pub const SOUND_SCENERY: OverlayKey = OverlayKey("sound_scenery");
pub const SOUND_RADII: OverlayKey = OverlayKey("sound_radii");
pub const ACOUSTIC_SPACES: OverlayKey = OverlayKey("acoustic_spaces");
pub const ACOUSTIC_SECTORS: OverlayKey = OverlayKey("acoustic_sectors");
pub const ACOUSTIC_TRANSITIONS: OverlayKey = OverlayKey("acoustic_transitions");
pub const ATMOSPHERE_DUMPLINGS: OverlayKey = OverlayKey("atmosphere_dumplings");
pub const WEATHER_DUMPLINGS: OverlayKey = OverlayKey("weather_dumplings");

/// Halo 3 and ODST (acoustic spaces).
pub const SPACE_GAMES: GameSet = GameSet::from_games(&[GameId::Halo3, GameId::Halo3Odst]);
/// Reach, Halo 4 and H2AMP (sectors, transitions, dumplings).
pub const SECTOR_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

const fn kind(key: OverlayKey, label: &'static str, games: GameSet, build: super::BuildFn) -> OverlayKind {
    // Dynamic for the reason `lights` gives: the data arrives after the toggle.
    OverlayKind { key, label, card: CARD_SOUND, games, default_on: false, dynamic: true, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(SOUND_SCENERY, "Sound scenery", GameSet::ALL, |cx, out| build(Part::Scenery, cx, out)),
    kind(SOUND_RADII, "Sound distances", GameSet::ALL, |cx, out| build(Part::Radii, cx, out)),
    kind(ACOUSTIC_SPACES, "Acoustic spaces", SPACE_GAMES, |cx, out| build(Part::Volumes(AcousticKind::Space), cx, out)),
    kind(ACOUSTIC_SECTORS, "Acoustic sectors", SECTOR_GAMES, |cx, out| build(Part::Volumes(AcousticKind::Sector), cx, out)),
    kind(ACOUSTIC_TRANSITIONS, "Acoustic transitions", SECTOR_GAMES, |cx, out| build(Part::Transitions, cx, out)),
    kind(ATMOSPHERE_DUMPLINGS, "Atmosphere dumplings", SECTOR_GAMES, |cx, out| build(Part::Volumes(AcousticKind::AtmosphereDumpling), cx, out)),
    kind(WEATHER_DUMPLINGS, "Weather dumplings", SECTOR_GAMES, |cx, out| build(Part::Volumes(AcousticKind::WeatherDumpling), cx, out)),
];


/// `loaded`'s sound markers, read through a provider over `request`'s kit.
pub fn read_sound_for(request: &LevelRequest, loaded: &LoadedLevel) -> SoundData {
    let provider = provider_for(request);
    with_subjects(loaded, &provider, |table, p| read_sound(&loaded.level, table, p))
        .unwrap_or_else(|error| SoundData { warnings: vec![format!("the scenario's subjects did not read: {error}")], ..SoundData::default() })
}

static SOUND: ReadStore<SoundData> = ReadStore::new();

/// Start reading `loaded`'s sound markers in the background when `force`
/// (the card is open) or one of its kinds is on, and `request` gives the
/// kit. Once per level.
pub fn start_read(ctx: &egui::Context, tab_key: &str, loaded: &Arc<LoadedLevel>, force: bool, request: impl FnOnce() -> Option<LevelRequest>) {
    if SOUND.started(loaded.id) || !(force || any_on(ctx, tab_key, KINDS)) {
        return;
    }
    let level = Arc::clone(loaded);
    SOUND.start(loaded.id, ctx, move || {
        let request = request()?;
        Some(Box::new(move || read_sound_for(&request, &level)) as Box<dyn FnOnce() -> SoundData + Send>)
    });
}

/// Read `loaded`'s sound markers now, on this thread, and keep them (a shot).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub fn read_now(loaded: &LoadedLevel, request: &LevelRequest) -> Arc<SoundData> {
    SOUND.put(loaded.id, read_sound_for(request, loaded))
}

/// `loaded`'s sound markers, once read.
pub fn data(loaded: &LoadedLevel) -> Option<Arc<SoundData>> {
    SOUND.get(loaded.id)
}

fn build(part: Part, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = data(cx.loaded) else { return };
    let (key, block) = match part {
        Part::Scenery => (SOUND_SCENERY, Some(SubjectBlockId::Object(ObjectType::SoundScenery))),
        Part::Radii => (SOUND_RADII, Some(SubjectBlockId::Object(ObjectType::SoundScenery))),
        Part::Volumes(kind) => (
            match kind {
                AcousticKind::Space => ACOUSTIC_SPACES,
                AcousticKind::Sector => ACOUSTIC_SECTORS,
                AcousticKind::AtmosphereDumpling => ATMOSPHERE_DUMPLINGS,
                AcousticKind::WeatherDumpling => WEATHER_DUMPLINGS,
            },
            Some(kind.block()),
        ),
        Part::Transitions => (ACOUSTIC_TRANSITIONS, None),
    };
    if block.is_some_and(|id| hides_block(cx, id)) {
        return;
    }
    let built = cached(cx, key, &data, || part_out(&data, part, &|_| false));
    out.extend((*built).clone());
}

// ---------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::sound::sound_scenery::DistanceSource;

    /// Kit: 040_voi's sound scenery read distances (each from its override
    /// or its definition's sounds, every minimum ≤ maximum), and m60's
    /// acoustic sectors and transitions read with their counts as stored
    /// (27 and 84); a Halo 3 level has no transitions (the control).
    #[test]
    fn kit_sound_scenery_distances_and_reach_acoustics() {
        let levels = [(GameId::Halo3, "levels\\solo\\040_voi\\040_voi"), (GameId::HaloReach, "levels\\solo\\m60\\m60")];
        for (game, scenario) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
                continue;
            }
            let request = LevelRequest {
                tags_root: tags,
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = blam_render::main::main_game::load_level(request.clone()).expect("the level loads");
            let data = read_sound_for(&request, &loaded);
            let with = data.scenery.iter().filter(|s| s.distance.is_some()).count();
            let overridden = data.scenery.iter().filter(|s| s.distance_source == Some(DistanceSource::Override)).count();
            println!(
                "{game:?} {scenario}: {} sound scenery ({with} with distances, {overridden} overridden), spaces {}, sectors {}, transitions {}, dumplings {}/{}; {} warnings",
                data.scenery.len(),
                data.count(AcousticKind::Space),
                data.count(AcousticKind::Sector),
                data.transitions.len(),
                data.count(AcousticKind::AtmosphereDumpling),
                data.count(AcousticKind::WeatherDumpling),
                data.warnings.len()
            );
            assert!(!data.scenery.is_empty() && with > 0, "{scenario}: sound scenery with distances");
            assert!(data.scenery.iter().filter_map(|s| s.distance).all(|(lo, hi)| lo <= hi && hi > 0.0));
            assert!(data.scenery.iter().any(|s| !s.loops.is_empty()), "the definitions name looping sounds (what the card auditions)");
            match game {
                GameId::HaloReach => {
                    assert_eq!(data.count(AcousticKind::Sector), 27, "m60's acoustic sectors");
                    assert_eq!(data.transitions.len(), 84, "m60's acoustic transitions");
                    let lines = part_out(&data, Part::Transitions, &|_| false);
                    assert!(lines.lines.len() >= 84 * 4, "a rectangle each (and an arrow where forward is set)");
                }
                _ => assert!(data.transitions.is_empty(), "Halo 3 has no acoustic transitions"),
            }
        }
    }
}
