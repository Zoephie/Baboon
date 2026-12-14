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
//! Audition is the card's (`host::sidebar::sound`): the selected sound
//! scenery's looping sound through Baboon's sound player. The data is read
//! as `lights` reads its own ([`start_read`], [`read_now`], [`data`]).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_sim::scenario::scenario_resources::resource_references;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectOrientation, SubjectShape, SubjectTable};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;
use blam_tags::game::GameId;
use eframe::egui;

use super::lights::{
    OwnerTags, ReadStore, add, any_on, cached, cross, elements_of, hides_block, normalize, polyline_loop, provider_for, scale, sub, with_element, with_subjects,
};
use super::{CARD_SOUND, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, glyph_arrow, glyph_diamond, glyph_polygon, glyph_sphere};
use crate::app::model_preview::next::editor::subjects::SubjectRef;
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel};
use crate::app::model_preview::next::level::picking::{AnalyticSubject, MarkerShape};
use crate::app::model_preview::next::stages::overlay::OverlayLines;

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

// ---------------------------------------------------------------------------
// Colours (sRGB; Ares `render_debug_sound_at_point`'s green / dark green)

pub const SOUND_COLOUR: [u8; 4] = [120, 255, 120, 255];
pub const MINIMUM_COLOUR: [u8; 4] = [0, 255, 0, 255];
pub const MAXIMUM_COLOUR: [u8; 4] = [0, 128, 0, 255];
pub const SPACE_COLOUR: [u8; 4] = [90, 140, 255, 255];
pub const SECTOR_COLOUR: [u8; 4] = [120, 110, 255, 255];
pub const TRANSITION_COLOUR: [u8; 4] = [200, 120, 255, 255];
pub const ATMOSPHERE_COLOUR: [u8; 4] = [150, 200, 230, 255];
pub const WEATHER_COLOUR: [u8; 4] = [190, 190, 190, 255];

/// Segments of a cylinder's circles.
const CIRCLE_SEGMENTS: usize = 24;

// ---------------------------------------------------------------------------
// Data

/// A sound scenery's volume (`sound_scenery/volume type`; Halo CE has only
/// spheres).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoundVolume {
    Sphere,
    /// Up the element's up axis by `height`.
    Cylinder { height: f32 },
    Pill { height: f32 },
}

/// Where a sound scenery's distances came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceSource {
    /// The element's `override distance bounds`.
    Override,
    /// Its definition's looping sounds' sounds.
    Definition,
}

/// One sound scenery.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundSceneryMarker {
    pub subject: SubjectRef,
    pub name: Option<String>,
    /// The `sound_scenery` tag.
    pub definition: Option<String>,
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub volume: SoundVolume,
    /// Minimum and maximum distance; `None` when neither the override nor
    /// the definition gives one above zero.
    pub distance: Option<(f32, f32)>,
    pub distance_source: Option<DistanceSource>,
    /// The definition's `sound_looping` tags (what the card auditions).
    pub loops: Vec<String>,
}

impl SoundSceneryMarker {
    pub fn summary(&self) -> String {
        let volume = match self.volume {
            SoundVolume::Sphere => String::new(),
            SoundVolume::Cylinder { height } => format!(", cylinder {height:.2} high"),
            SoundVolume::Pill { height } => format!(", pill {height:.2} high"),
        };
        match (self.distance, self.distance_source) {
            (Some((min, max)), Some(DistanceSource::Override)) => format!("{min:.2}–{max:.2} wu (override){volume}"),
            (Some((min, max)), _) => format!("{min:.2}–{max:.2} wu{volume}"),
            (None, _) if self.definition.is_none() => "no definition".to_owned(),
            (None, _) => "distance from its sound class (not read)".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AcousticKind {
    Space,
    Sector,
    AtmosphereDumpling,
    WeatherDumpling,
}

impl AcousticKind {
    pub fn block(self) -> SubjectBlockId {
        match self {
            AcousticKind::Space => SubjectBlockId::AcousticSpace,
            AcousticKind::Sector => SubjectBlockId::AcousticSector,
            AcousticKind::AtmosphereDumpling => SubjectBlockId::AtmosphereDumpling,
            AcousticKind::WeatherDumpling => SubjectBlockId::WeatherDumpling,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AcousticKind::Space => "Acoustic spaces",
            AcousticKind::Sector => "Acoustic sectors",
            AcousticKind::AtmosphereDumpling => "Atmosphere dumplings",
            AcousticKind::WeatherDumpling => "Weather dumplings",
        }
    }

    fn colour(self) -> [u8; 4] {
        match self {
            AcousticKind::Space => SPACE_COLOUR,
            AcousticKind::Sector => SECTOR_COLOUR,
            AcousticKind::AtmosphereDumpling => ATMOSPHERE_COLOUR,
            AcousticKind::WeatherDumpling => WEATHER_COLOUR,
        }
    }
}

/// A volume's shape in the world.
#[derive(Debug, Clone, PartialEq)]
pub enum VolumeShape {
    /// From `corner` to `extents` along the (unit) axes.
    Box { corner: [f32; 3], axes: [[f32; 3]; 3], extents: [f32; 3] },
    /// An outline extruded up by `height` (0: the outline alone).
    Prism { points: Vec<[f32; 3]>, height: f32 },
}

/// One acoustic volume or dumpling.
#[derive(Debug, Clone, PartialEq)]
pub struct AcousticVolume {
    pub kind: AcousticKind,
    pub subject: SubjectRef,
    pub name: Option<String>,
    pub shape: VolumeShape,
}

impl AcousticVolume {
    /// A point inside it, for its label and go-to.
    pub fn centre(&self) -> [f32; 3] {
        match &self.shape {
            VolumeShape::Box { corner, axes, extents } => (0..3).fold(*corner, |p, k| add(p, scale(axes[k], extents[k] * 0.5))),
            VolumeShape::Prism { points, height } => {
                let n = points.len().max(1) as f32;
                let mean = points.iter().fold([0.0; 3], |a, &p| add(a, p));
                add(scale(mean, 1.0 / n), [0.0, 0.0, height * 0.5])
            }
        }
    }
}

/// One acoustic transition (Reach, Halo 4).
#[derive(Debug, Clone, PartialEq)]
pub struct AcousticTransition {
    pub index: usize,
    pub center: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub half_width: f32,
    pub half_height: f32,
}

impl AcousticTransition {
    /// The rectangle's corners, in loop order.
    pub fn corners(&self) -> [[f32; 3]; 4] {
        let right = normalize(cross(self.up, self.forward));
        let up = normalize(self.up);
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| add(add(self.center, scale(right, x * self.half_width)), scale(up, y * self.half_height)))
    }
}

/// What the sound card and its overlays show of one level.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundData {
    pub scenery: Vec<SoundSceneryMarker>,
    pub volumes: Vec<AcousticVolume>,
    pub transitions: Vec<AcousticTransition>,
    pub warnings: Vec<String>,
}

impl SoundData {
    pub fn count(&self, kind: AcousticKind) -> usize {
        self.volumes.iter().filter(|v| v.kind == kind).count()
    }
}

// ---------------------------------------------------------------------------
// Reading

/// The real named `name` in `s` or in a struct inside it (at most `depth`
/// levels down).
fn find_real(s: &TagStruct<'_>, name: &str, depth: usize) -> Option<f32> {
    if let Some(value) = s.read_real(name) {
        return Some(value);
    }
    if depth == 0 {
        return None;
    }
    s.fields().filter_map(|f| f.as_struct()).find_map(|inner| find_real(&inner, name, depth - 1))
}

/// The block named `name` in `s` or in a struct inside it (Halo CE keeps
/// an object's `attachments` at the root, later games under `object`).
fn find_block_elements<'a>(s: &TagStruct<'a>, name: &str, depth: usize) -> Option<Vec<TagStruct<'a>>> {
    if s.field(name).and_then(|f| f.as_block()).is_some() {
        return Some(elements_of(s, name));
    }
    if depth == 0 {
        return None;
    }
    s.fields().filter_map(|f| f.as_struct()).find_map(|inner| find_block_elements(&inner, name, depth - 1))
}

/// The paths of every tag reference of group `group` (four bytes, as
/// stored) among `s`'s own fields.
fn refs_of_group(s: &TagStruct<'_>, group: [u8; 4], extension: &str) -> Vec<String> {
    s.field_names()
        .filter_map(|name| s.read_tag_ref_with_group(name))
        .filter(|(g, path)| g.to_be_bytes() == group && !path.is_empty())
        .map(|(_, path)| strip_extension(path, extension))
        .collect()
}

fn strip_extension(path: String, extension: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case(extension) => stem.to_owned(),
        _ => path,
    }
}

/// A sound scenery definition's looping sounds and the distances their
/// sounds give.
#[derive(Debug, Clone, Default, PartialEq)]
struct DefinitionSound {
    loops: Vec<String>,
    distance: Option<(f32, f32)>,
}

fn definition_sound(p: &mut dyn TagProvider, path: &str, sounds: &mut HashMap<String, Option<(f32, f32)>>, warnings: &mut Vec<String>) -> DefinitionSound {
    let mut out = DefinitionSound::default();
    let definition = match p.read_tag("sound_scenery", path) {
        Ok(tag) => tag,
        Err(error) => {
            warnings.push(format!("sound_scenery {path}: {error}"));
            return out;
        }
    };
    let root = definition.root();
    for attachment in find_block_elements(&root, "attachments", 2).unwrap_or_default() {
        out.loops.extend(refs_of_group(&attachment, *b"lsnd", "sound_looping"));
    }
    let (mut min, mut max) = (f32::INFINITY, 0.0f32);
    for looping in &out.loops {
        let Ok(tag) = p.read_tag("sound_looping", looping) else {
            warnings.push(format!("sound_looping {looping}: did not read"));
            continue;
        };
        let root = tag.root();
        let mut parts: Vec<String> = Vec::new();
        for block in ["track", "detail sound"] {
            if let Some(b) = root.block_containing(block) {
                for e in (0..b.len()).filter_map(|i| b.element(i)) {
                    parts.extend(refs_of_group(&e, *b"snd!", "sound"));
                }
            }
        }
        for sound in parts {
            let bounds = *sounds.entry(sound.clone()).or_insert_with(|| {
                let tag = p.read_tag("sound", &sound).ok()?;
                let root = tag.root();
                Some((find_real(&root, "minimum distance", 3)?, find_real(&root, "maximum distance", 3)?))
            });
            if let Some((lo, hi)) = bounds
                && hi > 0.0
            {
                min = min.min(lo);
                max = max.max(hi);
            }
        }
    }
    if max > 0.0 {
        out.distance = Some((min.min(max), max));
    }
    out
}

/// The element's `sound_scenery` struct (Halo 2 on): volume, override.
fn element_sound(element: &TagStruct<'_>) -> Option<(SoundVolume, Option<(f32, f32)>)> {
    let s = element.descend("sound_scenery")?;
    let height = s.read_real("height").unwrap_or(0.0);
    let volume = match s.field("volume type") {
        Some(f) if f.enum_is("vertical cylinder") => SoundVolume::Cylinder { height },
        Some(f) if f.enum_is("pill") => SoundVolume::Pill { height },
        _ => SoundVolume::Sphere,
    };
    let bounds = s.read_real_bounds("override distance bounds");
    Some((volume, (bounds.upper > 0.0).then_some((bounds.lower, bounds.upper))))
}

/// The up axis of an element's orientation (`euler_basis`'s third row).
fn up_of(orientation: &SubjectOrientation) -> [f32; 3] {
    match orientation {
        SubjectOrientation::Euler(angles) => euler_basis(*angles)[2],
        SubjectOrientation::Basis { up: Some(up), .. } => up.to_array(),
        _ => [0.0, 0.0, 1.0],
    }
}

/// A trigger-volume box's axes: forward, left = up × forward, up (P1-E;
/// world up made perpendicular when the row reads none).
fn box_axes(orientation: &SubjectOrientation) -> [[f32; 3]; 3] {
    let (forward, up) = match orientation {
        SubjectOrientation::Basis { forward, up } => (forward.to_array(), up.map(|u| u.to_array())),
        SubjectOrientation::Euler(angles) => {
            let b = euler_basis(*angles);
            (b[0], Some(b[2]))
        }
        _ => ([1.0, 0.0, 0.0], None),
    };
    let forward = normalize(forward);
    let up = normalize(up.unwrap_or_else(|| {
        let world = [0.0, 0.0, 1.0];
        let along = super::lights::dot(world, forward);
        sub(world, scale(forward, along))
    }));
    [forward, normalize(cross(up, forward)), up]
}

/// The level's sound markers: the subject table's sound scenery (with each
/// definition's distances read through `p`) and acoustic volumes, and the
/// acoustic transitions (the scenario's sound scenery resource when it
/// names one, else the inline block).
pub fn read_sound(level: &Level, table: &SubjectTable, p: &mut dyn TagProvider) -> SoundData {
    let mut out = SoundData::default();
    let mut owners = OwnerTags::new(&level.scenario.path);
    let mut definitions: HashMap<String, DefinitionSound> = HashMap::new();
    let mut sounds: HashMap<String, Option<(f32, f32)>> = HashMap::new();
    let id = SubjectBlockId::Object(ObjectType::SoundScenery);
    if let Some(block) = table.block(id) {
        for e in &block.elements {
            let definition = e.definition.as_ref().map(|d| d.path.clone());
            let read = match &definition {
                Some(path) => {
                    if !definitions.contains_key(path) {
                        let value = definition_sound(p, path, &mut sounds, &mut out.warnings);
                        definitions.insert(path.clone(), value);
                    }
                    definitions.get(path).cloned().unwrap_or_default()
                }
                None => DefinitionSound::default(),
            };
            let (volume, over) = with_element(&mut owners, p, table, block.row, e, |s| element_sound(&s)).flatten().unwrap_or((SoundVolume::Sphere, None));
            let (distance, distance_source) = match (over, read.distance) {
                (Some(d), _) => (Some(d), Some(DistanceSource::Override)),
                (None, Some(d)) => (Some(d), Some(DistanceSource::Definition)),
                (None, None) => (None, None),
            };
            out.scenery.push(SoundSceneryMarker {
                subject: SubjectRef::element(e.source.into(), id, e.index),
                name: e.name.clone(),
                definition,
                position: e.position.to_array(),
                up: normalize(up_of(&e.orientation)),
                volume,
                distance,
                distance_source,
                loops: read.loops,
            });
        }
    }
    for kind in [AcousticKind::Space, AcousticKind::Sector, AcousticKind::AtmosphereDumpling, AcousticKind::WeatherDumpling] {
        let Some(block) = table.block(kind.block()) else { continue };
        out.volumes.extend(block.elements.iter().filter_map(|e| volume_of(kind, e)));
    }
    out.transitions = acoustic_transitions(level, table.game, p, &mut out.warnings);
    out
}

/// An acoustic element's volume.
fn volume_of(kind: AcousticKind, e: &SubjectElement) -> Option<AcousticVolume> {
    let points = |points: &[blam_tags::math::RealPoint3d]| points.iter().map(|p| p.to_array()).collect::<Vec<_>>();
    let shape = match &e.shape {
        SubjectShape::OrientedBox { extents } => VolumeShape::Box { corner: e.position.to_array(), axes: box_axes(&e.orientation), extents: [extents.x, extents.y, extents.z] },
        SubjectShape::Sector { points: p, .. } => VolumeShape::Prism { points: points(p), height: 0.0 },
        SubjectShape::Polygon { points: p, height } => VolumeShape::Prism { points: points(p), height: *height },
        _ => return None,
    };
    Some(AcousticVolume { kind, subject: SubjectRef::element(e.source.into(), kind.block(), e.index), name: e.name.clone(), shape })
}

/// Reach / Halo 4 `acoustic transitions`: `center`, `forward`, `up`, `half
/// width`, `half height` (tool-computed fields).
fn acoustic_transitions(level: &Level, game: GameId, p: &mut dyn TagProvider, warnings: &mut Vec<String>) -> Vec<AcousticTransition> {
    if !SECTOR_GAMES.contains(game) {
        return Vec::new();
    }
    let Ok(scenario) = p.read_tag("scenario", &level.scenario.path) else { return Vec::new() };
    let read = |root: &TagStruct<'_>| -> Option<Vec<AcousticTransition>> {
        root.field("acoustic transitions")?.as_block()?;
        Some(
            elements_of(root, "acoustic transitions")
                .iter()
                .enumerate()
                .map(|(index, e)| AcousticTransition {
                    index,
                    center: e.read_point3d("center").to_array(),
                    forward: e.read_point3d("forward").to_array(),
                    up: e.read_point3d("up").to_array(),
                    half_width: e.read_real("half width").unwrap_or(0.0),
                    half_height: e.read_real("half height").unwrap_or(0.0),
                })
                .collect(),
        )
    };
    let resource = resource_references(scenario.root(), game).into_iter().find(|(r, _)| r.group == "scenario_sound_scenery_resource");
    if let Some((r, _)) = resource {
        match p.read_tag(&r.group, &r.path) {
            Ok(tag) => {
                if let Some(found) = read(&tag.root()) {
                    return found;
                }
            }
            Err(error) => warnings.push(format!("{} {}: {error}", r.group, r.path)),
        }
    }
    read(&scenario.root()).unwrap_or_default()
}

/// `loaded`'s sound markers, read through a provider over `request`'s kit.
pub fn read_sound_for(request: &LevelRequest, loaded: &LoadedLevel) -> SoundData {
    let mut provider = provider_for(request);
    with_subjects(loaded, &mut provider, |table, p| read_sound(&loaded.level, table, p))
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

// ---------------------------------------------------------------------------
// Drawing

/// A circle of `radius` round `centre` perpendicular to unit `axis`.
fn circle_about(lines: &mut OverlayLines, centre: [f32; 3], axis: [f32; 3], radius: f32, colour: [u8; 4]) {
    let u = super::lights::any_perpendicular(axis);
    let v = normalize(cross(axis, u));
    let at = |k: usize| {
        let a = std::f32::consts::TAU * k as f32 / CIRCLE_SEGMENTS as f32;
        add(centre, add(scale(u, radius * a.cos()), scale(v, radius * a.sin())))
    };
    for k in 0..CIRCLE_SEGMENTS {
        lines.line(at(k), at(k + 1), colour);
    }
}

/// A cylinder of `radius` from `base` `height` along unit `up`, with four
/// side lines.
fn cylinder_about(lines: &mut OverlayLines, base: [f32; 3], up: [f32; 3], height: f32, radius: f32, colour: [u8; 4]) {
    let top = add(base, scale(up, height));
    circle_about(lines, base, up, radius, colour);
    circle_about(lines, top, up, radius, colour);
    let u = super::lights::any_perpendicular(up);
    let v = normalize(cross(up, u));
    for side in [u, v, scale(u, -1.0), scale(v, -1.0)] {
        lines.line(add(base, scale(side, radius)), add(top, scale(side, radius)), colour);
    }
}

/// One sound scenery's distance volumes (Ares `render_debug_sound_at_point`):
/// nothing without distances.
pub fn radius_lines(lines: &mut OverlayLines, s: &SoundSceneryMarker) {
    let Some((min, max)) = s.distance else { return };
    for (radius, colour) in [(min, MINIMUM_COLOUR), (max, MAXIMUM_COLOUR)] {
        if radius <= 0.0 {
            continue;
        }
        match s.volume {
            SoundVolume::Sphere => glyph_sphere(lines, s.position, radius, colour),
            SoundVolume::Cylinder { height } => cylinder_about(lines, s.position, s.up, height, radius, colour),
            SoundVolume::Pill { height } => {
                cylinder_about(lines, s.position, s.up, height, radius, colour);
                glyph_sphere(lines, s.position, radius, colour);
                glyph_sphere(lines, add(s.position, scale(s.up, height)), radius, colour);
            }
        }
    }
}

/// One volume's lines.
pub fn volume_lines(lines: &mut OverlayLines, v: &AcousticVolume) {
    let colour = v.kind.colour();
    match &v.shape {
        VolumeShape::Box { corner, axes, extents } => {
            let at = |k: usize| (0..3).fold(*corner, |p, a| if k & (1 << a) != 0 { add(p, scale(axes[a], extents[a])) } else { p });
            for a in 0..8usize {
                for axis in 0..3 {
                    let b = a | (1 << axis);
                    if b != a {
                        lines.line(at(a), at(b), colour);
                    }
                }
            }
        }
        VolumeShape::Prism { points, height } => glyph_polygon(lines, points, *height, colour),
    }
}

/// One transition's rectangle and its forward arrow.
pub fn transition_lines(lines: &mut OverlayLines, t: &AcousticTransition) {
    polyline_loop(lines, &t.corners(), TRANSITION_COLOUR);
    glyph_arrow(lines, t.center, t.forward, (t.half_width.min(t.half_height)).max(0.25), TRANSITION_COLOUR);
}

/// What one kind draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// A diamond per sound scenery, its name, its pick handle.
    Scenery,
    /// The distance volumes.
    Radii,
    Volumes(AcousticKind),
    Transitions,
}

/// `part` of `data`, subjects `hidden` names left out.
pub fn part_out(data: &SoundData, part: Part, hidden: &dyn Fn(&SubjectRef) -> bool) -> OverlayOut {
    let mut out = OverlayOut::default();
    match part {
        Part::Scenery => {
            for s in data.scenery.iter().filter(|s| !hidden(&s.subject)) {
                glyph_diamond(&mut out.lines, s.position, MARKER_HALF, SOUND_COLOUR);
                out.markers.push(AnalyticSubject { subject: s.subject, origin: s.position, shape: MarkerShape::Point { radius: MARKER_HALF } });
                if let Some(name) = s.name.as_deref().filter(|n| !n.is_empty()) {
                    out.label(s.position, name, SOUND_COLOUR, LabelRole::Name, Some(s.subject));
                }
            }
        }
        Part::Radii => {
            for s in data.scenery.iter().filter(|s| !hidden(&s.subject)) {
                radius_lines(&mut out.lines, s);
            }
        }
        Part::Volumes(kind) => {
            for v in data.volumes.iter().filter(|v| v.kind == kind && !hidden(&v.subject)) {
                volume_lines(&mut out.lines, v);
                if let Some(name) = v.name.as_deref().filter(|n| !n.is_empty()) {
                    out.label(v.centre(), name, kind.colour(), LabelRole::Name, Some(v.subject));
                }
            }
        }
        Part::Transitions => {
            for t in &data.transitions {
                transition_lines(&mut out.lines, t);
            }
        }
    }
    out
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
    use crate::app::model_preview::next::editor::subjects::SubjectSource;
    use blam_sim::scenario::scenario_subjects::ElementIndex;

    fn scenery(volume: SoundVolume, distance: Option<(f32, f32)>) -> SoundSceneryMarker {
        SoundSceneryMarker {
            subject: SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::Object(ObjectType::SoundScenery), ElementIndex::new(&[0])),
            name: None,
            definition: Some("sound\\test".to_owned()),
            position: [0.0, 0.0, 1.0],
            up: [0.0, 0.0, 1.0],
            volume,
            distance,
            distance_source: distance.map(|_| DistanceSource::Definition),
            loops: Vec::new(),
        }
    }

    /// A sphere sound draws its minimum and maximum spheres at those radii
    /// (every vertex at one of the two distances); with no distances it
    /// draws none (the control).
    #[test]
    fn sound_radii_are_the_distances_and_none_without_them() {
        let mut lines = OverlayLines::default();
        radius_lines(&mut lines, &scenery(SoundVolume::Sphere, Some((0.7, 8.0))));
        assert_eq!(lines.len(), 2 * 3 * 24);
        for v in &lines.vertices {
            let d = super::super::lights::length(sub(v.position, [0.0, 0.0, 1.0]));
            assert!((d - 0.7).abs() < 1e-4 || (d - 8.0).abs() < 1e-4, "{d}");
        }
        let mut none = OverlayLines::default();
        radius_lines(&mut none, &scenery(SoundVolume::Sphere, None));
        assert!(none.is_empty());
        // A cylinder's circles sit at its base and `height` up its axis.
        let mut cylinder = OverlayLines::default();
        radius_lines(&mut cylinder, &scenery(SoundVolume::Cylinder { height: 3.0 }, Some((1.0, 2.0))));
        assert!(cylinder.vertices.iter().all(|v| (v.position[2] - 1.0).abs() < 1e-4 || (v.position[2] - 4.0).abs() < 1e-4 || v.position[2] > 1.0 && v.position[2] < 4.0));
    }

    /// A transition's rectangle is `2·half width` by `2·half height` about
    /// its centre, perpendicular to its forward.
    #[test]
    fn a_transition_spans_its_half_extents() {
        let t = AcousticTransition { index: 0, center: [1.0, 1.0, 1.0], forward: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], half_width: 2.0, half_height: 0.5 };
        let c = t.corners();
        let len = |a: [f32; 3], b: [f32; 3]| super::super::lights::length(sub(a, b));
        assert!((len(c[0], c[1]) - 4.0).abs() < 1e-5 && (len(c[1], c[2]) - 1.0).abs() < 1e-5);
        assert!(c.iter().all(|p| (p[0] - 1.0).abs() < 1e-5), "in the plane through the centre normal to forward");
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
            let request = LevelRequest {
                tags_root: tags,
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = crate::app::model_preview::next::level::load::load_level(request.clone()).expect("the level loads");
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
