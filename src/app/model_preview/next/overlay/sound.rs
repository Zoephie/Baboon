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
//! - **The distances** are the engine's, game-aware
//!   ([`resolve_scenery_distances`]; native.md §1 "Consequence": the
//!   overlay's former all-reference min/max is replaced by the shared
//!   resolver). Each of the `sound_scenery` tag's `lsnd` attachments gives
//!   its loop's aggregate bounds (`game_sound_spatialization::
//!   loop_distance_bounds`: `in`/`loop`/`out`/`alt loop`/`alt out` reach
//!   the maximum, `loop`/`alt loop` the minimum, details both; each sound's
//!   own bounds with its class's defaults and the class-distance flags,
//!   `sound_distance_bounds`; the tool-computed `runtime distance bounds`
//!   when no sound contributes). The spheres span the loops' smallest
//!   minimum and largest maximum. The element's `override distance bounds`
//!   (`SoundSceneryMarker::override_bounds`, as authored) then applies as
//!   `sound_distance_bounds` applies a placement override: from Halo 3 on
//!   each positive bound replaces its own (a lone minimum included; Ares
//!   `game_sound.cpp:3094–3151`, spatial.md), Halo 2 takes it only when its
//!   maximum is positive, the positive minimum then too; the minimum is
//!   clamped to the maximum ([`scenery_distance`], blam-sim's
//!   `placement_distance`). Halo 2 resolves with the classes of the edition
//!   scene sound plays (`SoundClasses::read_for_edition` with the "H2
//!   remastered" preference: MCC's `sound_globals` names a legacy and a
//!   remastered table); the read is kept per edition ([`store_key`]).
//!   Bounds that resolve to no positive maximum draw the marker and no
//!   sphere.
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
//! - **Scene sound owners** (every game; scene sound on): the tab's playback
//!   world's owners that are making sound, a diamond and a label (their
//!   roles and first track's state) at each, bright while the world is
//!   audible. From the world's snapshot (`crate::app::audio::scene`),
//!   refreshed a few times a second.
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
#[cfg(test)]
use blam_sim::sound::sound_scenery::DistanceSource;
use blam_sim::tag_files::BackendTags;
use blam_tags::game::GameId;
use eframe::egui;

use super::lights::{ReadStore, any_on, cached, hides_block, provider_for, with_subjects};
use super::{CARD_SOUND, OverlayCx, OverlayKey, OverlayKind};
use crate::app::model_preview::next::host::sidebar::GameSet;

// ---------------------------------------------------------------------------
// Kinds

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
    kind(SCENE_SOUND_OWNERS, "Scene sound owners", GameSet::ALL, build_scene_owners),
];


/// `loaded`'s sound markers, read through a provider over `request`'s kit,
/// their distances resolved as the engine resolves them
/// ([`resolve_scenery_distances`]), Halo 2 with its legacy classes.
#[cfg(test)]
pub fn read_sound_for(request: &LevelRequest, loaded: &LoadedLevel) -> SoundData {
    read_sound_for_edition(request, loaded, false)
}

/// [`read_sound_for`], Halo 2's distances with its remastered classes when
/// `h2_remastered`.
pub fn read_sound_for_edition(request: &LevelRequest, loaded: &LoadedLevel, h2_remastered: bool) -> SoundData {
    let provider = provider_for(request);
    with_subjects(loaded, &provider, |table, p| {
        let mut data = read_sound(&loaded.level, table, p);
        resolve_scenery_distances(&mut data, p, &request.tags_root, h2_remastered, Some(&loaded.level.scenario.path));
        data
    })
    .unwrap_or_else(|error| SoundData { warnings: vec![format!("the scenario's subjects did not read: {error}")], ..SoundData::default() })
}

/// A sound scenery's drawn distances from its loops' resolved bounds
/// (`loops`: the smallest minimum and largest maximum) and its element's
/// authored override (`over`: `SoundSceneryMarker::override_bounds`), and
/// where they came from: the voices' own rule,
/// `game_sound_spatialization::placement_distance` (Halo 3 on replace each
/// positive bound independently, Ares `game_sound.cpp:3094–3151`, Reach
/// `0x140263140`; Halo 2 takes the override only with a positive maximum;
/// the minimum is clamped to the maximum). `None` without a positive
/// maximum.
#[cfg(test)]
pub fn scenery_distance(game: GameId, loops: Option<(f32, f32)>, over: Option<(f32, f32)>) -> (Option<(f32, f32)>, Option<DistanceSource>) {
    match blam_sim::sound::game_sound_spatialization::placement_distance(game, loops, over) {
        Some((bounds, true)) => (Some(bounds), Some(DistanceSource::Override)),
        Some((bounds, false)) => (Some(bounds), Some(DistanceSource::Definition)),
        None => (None, None),
    }
}

/// Every sound scenery's distances as the engine resolves them (module
/// doc), through blam-sim's shared resolver
/// (`sound_scenery::resolve_scenery_distances`: each looping sound's
/// `loop_distance_bounds`, then the element's override by
/// [`scenery_distance`]'s rule), with the game's sound classes of the
/// edition scene sound plays (Halo 2: the `h2_remastered` edition's,
/// `SoundClasses::read_for_edition`), as the cache load of `scenario` leaves
/// them (Halo 3: a multiplayer scenario's class and melee sound change,
/// `Halo3MultiplayerMix`).
pub fn resolve_scenery_distances(data: &mut SoundData, p: &BackendTags, tags_root: &std::path::Path, h2_remastered: bool, scenario: Option<&str>) {
    use blam_sim::sound::sound_classes::{Halo3MultiplayerMix, SoundClasses};
    use blam_sim::sound::sound_definitions::SoundReadOptions;
    if data.scenery.is_empty() {
        return;
    }
    let halo3_multiplayer = scenario.and_then(|s| Halo3MultiplayerMix::read(p, s)).map(std::sync::Arc::new);
    let mut classes = SoundClasses::read_for_edition(p, h2_remastered);
    if let Some(mix) = &halo3_multiplayer {
        mix.apply_to_classes(&mut classes);
    }
    let options = SoundReadOptions { tags_root: tags_root.to_path_buf(), h2_remastered, halo3_multiplayer, ..SoundReadOptions::default() };
    blam_sim::sound::sound_scenery::resolve_scenery_distances(data, p, &classes, &options);
}

static SOUND: ReadStore<SoundData> = ReadStore::new();

/// The read store's key for `level` read with `game`'s classes of the
/// `h2_remastered` edition: the level's id, except a Halo 2 level read with
/// its remastered classes, kept apart (its distances differ). Other games
/// have one class table, so the setting does not split their reads.
pub fn store_key(level: u64, game: GameId, h2_remastered: bool) -> u64 {
    if game == GameId::Halo2 && h2_remastered {
        // A fixed mix keeps it apart from the ids levels take.
        level ^ 0x9E37_79B9_7F4A_7C15
    } else {
        level
    }
}

/// The Halo 2 edition scene sound plays (its "H2 remastered" preference).
fn h2_remastered(ctx: &egui::Context) -> bool {
    crate::app::audio::scene::prefs(ctx).h2_remastered
}

/// Start reading `loaded`'s sound markers in the background when `force`
/// (the card is open) or one of its kinds is on, and `request` gives the
/// kit. Once per level (and Halo 2 edition).
pub fn start_read(ctx: &egui::Context, tab_key: &str, loaded: &Arc<LoadedLevel>, force: bool, request: impl FnOnce() -> Option<LevelRequest>) {
    let remastered = h2_remastered(ctx);
    let key = store_key(loaded.id, loaded.level.scenario.game, remastered);
    if SOUND.started(key) || !(force || any_on(ctx, tab_key, KINDS)) {
        return;
    }
    let level = Arc::clone(loaded);
    SOUND.start(key, ctx, move || {
        let request = request()?;
        Some(Box::new(move || read_sound_for_edition(&request, &level, remastered)) as Box<dyn FnOnce() -> SoundData + Send>)
    });
}

/// Read `loaded`'s sound markers now, on this thread, and keep them (a shot).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub fn read_now(loaded: &LoadedLevel, request: &LevelRequest) -> Arc<SoundData> {
    SOUND.put(loaded.id, read_sound_for(request, loaded))
}

/// `loaded`'s sound markers, once read (for the Halo 2 edition scene sound
/// plays).
pub fn data(ctx: &egui::Context, loaded: &LoadedLevel) -> Option<Arc<SoundData>> {
    SOUND.get(store_key(loaded.id, loaded.level.scenario.game, h2_remastered(ctx)))
}

fn build(part: Part, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = data(cx.ctx, cx.loaded) else { return };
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

/// The scene sound world's owners that make sound (module doc): built every
/// frame (the kind is dynamic), from the snapshot the scene last published.
fn build_scene_owners(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    draw_scene_owners(cx.ctx, cx.tab_key, cx.loaded.id, out);
}

fn draw_scene_owners(ctx: &egui::Context, tab_key: &str, level_id: u64, out: &mut OverlayOut) {
    use blam_render::render::render_debug_commands::{LabelRole, glyph_diamond};
    let Some(view) = crate::app::audio::scene::view_for_level(ctx, tab_key, level_id) else { return };
    let colour = if view.audible && !view.paused { [255, 196, 64, 255] } else { [150, 150, 150, 255] };
    for owner in view.snapshot.owners.iter().filter(|owner| !owner.roles.is_empty()) {
        glyph_diamond(&mut out.lines, owner.position, 0.3, colour);
        let name = owner.definition.as_deref().map_or("owner", |path| path.rsplit(['\\', '/']).next().unwrap_or(path));
        let roles: Vec<String> = owner
            .roles
            .iter()
            .map(|role| {
                let state = role.tracks.first().map_or("idle", |track| track.state);
                format!("{} {state}", role.role.producer.label())
            })
            .collect();
        out.label(owner.position, format!("{name}: {}", roles.join(", ")), colour, LabelRole::Name, None);
    }
}

// ---------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_sound_owner_overlay_waits_for_the_drawn_levels_plan() {
        use crate::app::audio::scene::{PlaybackKey, test_publish_level_view};
        use crate::app::kits::kit::KitId;
        use blam_sim::sound::sound_ids::{OwnerId, ProducerKind, RoleId};
        use blam_sim::sound::sound_scene::OwnerLocator;
        use blam_sim::sound::sound_world::{OwnerSnapshot, RoleSnapshot, WorldSnapshot};

        let ctx = egui::Context::default();
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let snapshot = |definition: &str, position| {
            let owner = OwnerId::default();
            WorldSnapshot {
                owners: vec![OwnerSnapshot {
                    owner,
                    locator: OwnerLocator::Placement { source: "resource".into(), kind: ObjectType::Machine.into(), block_index: 0 },
                    definition: Some(definition.into()),
                    position,
                    roles: vec![RoleSnapshot {
                        role: RoleId { owner, producer: ProducerKind::Device, ordinal: 0, part: 0 },
                        looping: String::new(),
                        tracks: Vec::new(),
                    }],
                }],
                ..WorldSnapshot::default()
            }
        };
        let old_position = [1.0, 2.0, 3.0];
        test_publish_level_view(&ctx, key.clone(), 10, snapshot("objects\\old_door", old_position));
        let mut old = OverlayOut::default();
        draw_scene_owners(&ctx, &key.key, 10, &mut old);
        assert!(!old.lines.is_empty());
        assert_eq!(old.labels.len(), 1);
        assert_eq!((old.labels[0].text.as_str(), old.labels[0].at), ("old_door: device idle", old_position));

        let mut replacement = OverlayOut::default();
        draw_scene_owners(&ctx, &key.key, 11, &mut replacement);
        assert!(replacement.is_empty(), "the old plan cannot draw on the replacement level");

        let new_position = [4.0, 5.0, 6.0];
        test_publish_level_view(&ctx, PlaybackKey { kit: KitId(2), key: key.key.clone() }, 12, snapshot("other_kit", [7.0; 3]));
        test_publish_level_view(&ctx, key.clone(), 11, snapshot("objects\\new_door", new_position));
        draw_scene_owners(&ctx, &key.key, 11, &mut replacement);
        assert!(!replacement.lines.is_empty());
        assert_eq!(replacement.labels.len(), 1);
        assert_eq!((replacement.labels[0].text.as_str(), replacement.labels[0].at), ("new_door: device idle", new_position));
    }

    /// native.md §1: the override's maximum wins and its minimum when
    /// positive; a zero override minimum keeps the loops'; the minimum is
    /// clamped to the maximum; without an override the loops'
    /// bounds stand, and nothing positive draws nothing.
    #[test]
    fn the_override_and_the_loops_resolve_as_the_engine_does() {
        let loops = Some((2.0, 30.0));
        assert_eq!(scenery_distance(GameId::Halo3, loops, Some((5.0, 10.0))), (Some((5.0, 10.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::Halo3, loops, Some((0.0, 10.0))), (Some((2.0, 10.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::HaloReach, Some((20.0, 30.0)), Some((0.0, 10.0))), (Some((10.0, 10.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::Halo3, loops, None), (Some((2.0, 30.0)), Some(DistanceSource::Definition)));
        // Halo 3 takes a lone positive minimum too (Ares `game_sound.cpp:
        // 3094–3151`: each positive bound independently); Halo 2 does not.
        assert_eq!(scenery_distance(GameId::Halo3, loops, Some((1.0, 0.0))), (Some((1.0, 30.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::Halo2, loops, Some((1.0, 0.0))), (Some((2.0, 30.0)), Some(DistanceSource::Definition)), "an override with no upper bound does not apply in Halo 2");
        assert_eq!(scenery_distance(GameId::Halo2, Some((0.0, 0.0)), None), (None, None));
        // Reach applies a lone minimum (spatial.md, `0x140263140`), clamped
        // to the maximum.
        assert_eq!(scenery_distance(GameId::HaloReach, loops, Some((5.0, 0.0))), (Some((5.0, 30.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::HaloReach, loops, Some((40.0, 0.0))), (Some((30.0, 30.0)), Some(DistanceSource::Override)));
        assert_eq!(scenery_distance(GameId::HaloReach, None, Some((5.0, 0.0))), (None, None), "a lone minimum draws no sphere without a maximum");
        assert_eq!(scenery_distance(GameId::HaloCe, None, None), (None, None));
    }

    /// The Halo 2 remastered read is kept apart; every other game's (and
    /// Halo 2's legacy) is the level's own.
    #[test]
    fn only_halo_2_reads_split_by_edition() {
        assert_eq!(store_key(7, GameId::Halo2, false), 7);
        assert_ne!(store_key(7, GameId::Halo2, true), 7);
        assert_eq!(store_key(7, GameId::Halo3, true), 7);
        assert_eq!(store_key(7, GameId::HaloCe, true), 7);
    }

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
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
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
