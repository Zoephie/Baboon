//! Lighting overlays (P2-D, plan §1.5 "Light volumes", §1.1 C15): the
//! scenario's light volumes with Sapien's three per-light views (the light
//! bounding sphere, the gel, the projection on structure), and the probe
//! points (cubemaps, cubemap reference points, airprobes, Halo 2's
//! spherical-harmonic lighting points). View only.
//!
//! What is drawn, and from where:
//! - **Light volumes** (Halo 2, Halo 3, ODST, Reach: the level's merged
//!   subject table, `LightVolume`). Position and orientation from the
//!   element; the shape from the palette entry's `light` tag, or from the
//!   element's own `light data` when its `custom geometry` flag is set (as
//!   `games::halo3::lights` reads them for drawing; Ares
//!   `lights.cpp:968–1039`). Orientation follows Halo 3: zero rotation points
//!   the light along `euler_basis`'s third row, its up along the second.
//!   Halo 2 is taken to be the same **[U: Halo 2's light basis was not
//!   read]**.
//! - The light's marker is the three vectors of Ares `render_debug_light`
//!   (forward yellow, up orange, right purple) at its origin.
//! - **Gel** (Sapien's "don't render gel" off): a frustum light's frustum,
//!   drawn as `render_debug_light` draws it: the near, falloff and cutoff
//!   quadrilaterals and the four edges. The width at distance `d` is
//!   `near width + 2·tan(fov/2)·d`, the height that × `height scale` (0
//!   reads as 1) **[inferred: Ares reads the projection and the inverse
//!   aspect from `geometry->intermediate`, which this does not derive; the
//!   gel's own aspect is taken as square]**. A sphere light has no gel
//!   geometry.
//! - **Bounding sphere** (Sapien's "render light bounding sphere"): a sphere
//!   light's radius (the definition's `maximum distance`, Halo 2's
//!   `radius`); a frustum light's sphere round its cutoff length, as
//!   `Halo3Light::sphere` computes it.
//! - **Projection on structure** (Sapien's "render projection on
//!   structure"): rays from the light through its cutoff quadrilateral's
//!   corners and centre (a frustum) or along its six axes to its radius (a
//!   sphere), against the level's collision; the hits, joined **[inferred:
//!   Sapien's projection drawing was not decoded; this shows where the
//!   light lands]**.
//! - A light whose palette entry is NONE, or whose definition did not read,
//!   draws its marker and nothing else.
//! - **Probes:** cubemaps (Halo 3 on) as small boxes, their reference
//!   points (Reach, Halo 4) as crosses joined to their cubemap, airprobes
//!   (Halo 3 on) as 0.5 wu aqua spheres (Ares `geometry_sampling.cpp:1306`),
//!   Halo 2's SH lighting points as crosses. The skies are the card's list
//!   ([`LightingData::skies`]).
//!
//! The light definitions are tag reads, so [`read_lighting`] runs off the UI
//! thread ([`start_read`], from the card and the panel) and its result is
//! kept per level id ([`data`]), where a shot's fresh context finds it too
//! ([`read_now`]). The kinds are `dynamic` (their data arrives after the
//! toggle) and keep their own lines per read
//! ([`cached`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_constants::LevelFamily;
use blam_sim::scenario::scenario_resources::resource_references;
use blam_sim::scenario::scenario_subjects::{
    ElementIndex, SubjectBlock, SubjectBlockId, SubjectElement, SubjectOrientation, SubjectTable, read_subjects_merged,
};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::game::GameId;
use blam_tags::math::{RealPoint3d, RealVector3d};
use blam_tags::{TagFile, TagStruct};
use eframe::egui;

use super::{CARD_LIGHTING, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, glyph_sphere, with_overlay_state};
use crate::app::model_preview::next::editor::subjects::{SubjectRef, SubjectSource};
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel};
use crate::app::model_preview::next::level::picking::{AnalyticSubject, MarkerShape};
use crate::app::model_preview::next::level::provider::SourceProvider;
use crate::app::model_preview::next::stages::overlay::OverlayLines;

// ---------------------------------------------------------------------------
// Kinds

pub const LIGHT_VOLUMES: OverlayKey = OverlayKey("light_volumes");
pub const LIGHT_GELS: OverlayKey = OverlayKey("light_gels");
pub const LIGHT_SPHERES: OverlayKey = OverlayKey("light_spheres");
pub const LIGHT_PROJECTION: OverlayKey = OverlayKey("light_projection");
pub const CUBEMAPS: OverlayKey = OverlayKey("cubemaps");
pub const CUBEMAP_REFERENCE_POINTS: OverlayKey = OverlayKey("cubemap_reference_points");
pub const AIRPROBES: OverlayKey = OverlayKey("airprobes");
pub const SH_LIGHTING_POINTS: OverlayKey = OverlayKey("sh_lighting_points");

/// The games whose scenarios place light volumes (P1-E's row: Halo 2 to
/// Reach).
pub const LIGHT_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach]);
/// Cubemaps and airprobes: Halo 3 on.
pub const PROBE_GAMES: GameSet = GameSet::H3_ON;
/// Cubemap reference points: Reach, Halo 4 (and H2AMP).
pub const REFERENCE_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
pub const SH_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2]);

const fn kind(key: OverlayKey, label: &'static str, games: GameSet, build: super::BuildFn) -> OverlayKind {
    // Dynamic: the data is read in the background after the toggle, and
    // the static cache would keep the empty build (the kind caches itself).
    OverlayKind { key, label, card: CARD_LIGHTING, games, default_on: false, dynamic: true, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(LIGHT_VOLUMES, "Light volumes", LIGHT_GAMES, |cx, out| build(Part::Markers, cx, out)),
    kind(LIGHT_GELS, "Light gels", LIGHT_GAMES, |cx, out| build(Part::Gels, cx, out)),
    kind(LIGHT_SPHERES, "Light bounding spheres", LIGHT_GAMES, |cx, out| build(Part::Spheres, cx, out)),
    kind(LIGHT_PROJECTION, "Light projection on structure", LIGHT_GAMES, |cx, out| build(Part::Projection, cx, out)),
    kind(CUBEMAPS, "Cubemaps", PROBE_GAMES, |cx, out| build(Part::Probes(ProbeKind::Cubemap), cx, out)),
    kind(CUBEMAP_REFERENCE_POINTS, "Cubemap reference points", REFERENCE_GAMES, |cx, out| build(Part::Probes(ProbeKind::ReferencePoint), cx, out)),
    kind(AIRPROBES, "Airprobes", PROBE_GAMES, |cx, out| build(Part::Probes(ProbeKind::Airprobe), cx, out)),
    kind(SH_LIGHTING_POINTS, "SH lighting points", SH_GAMES, |cx, out| build(Part::Probes(ProbeKind::ShLightingPoint), cx, out)),
];

// ---------------------------------------------------------------------------
// Colours (sRGB; Ares `render_debug_light` / `geometry_sampling` where it
// names one)

/// The light's forward vector and its gel (Ares primary: yellow).
pub const LIGHT_COLOUR: [u8; 4] = [255, 230, 0, 255];
/// The light's up vector and a frustum's falloff quadrilateral (orange).
pub const LIGHT_UP_COLOUR: [u8; 4] = [255, 140, 0, 255];
/// The light's right vector (purple).
pub const LIGHT_RIGHT_COLOUR: [u8; 4] = [170, 60, 255, 255];
/// The bounding sphere (Ares draws the light's LOD sphere green).
pub const LIGHT_SPHERE_COLOUR: [u8; 4] = [60, 220, 60, 255];
pub const PROJECTION_COLOUR: [u8; 4] = [255, 120, 40, 255];
pub const CUBEMAP_COLOUR: [u8; 4] = [80, 200, 255, 255];
pub const REFERENCE_POINT_COLOUR: [u8; 4] = [40, 140, 220, 255];
/// Ares `global_real_argb_aqua`.
pub const AIRPROBE_COLOUR: [u8; 4] = [0, 255, 255, 255];
pub const SH_POINT_COLOUR: [u8; 4] = [255, 80, 200, 255];

/// Length of the forward vector at a light's origin (wu).
pub const MARKER_FORWARD: f32 = 0.5;
/// Length of its up and right vectors.
pub const MARKER_SIDE: f32 = 0.25;
/// The marker's lines: forward, up, right.
#[cfg(test)]
pub const MARKER_LINES: usize = 3;
/// Segments per great circle of `overlay::glyph_sphere`.
#[cfg(test)]
pub const SPHERE_SEGMENTS: usize = 24;
/// Ares draws airprobes as 0.5 wu spheres.
pub const AIRPROBE_RADIUS: f32 = 0.5;
/// Half the edge of a cubemap's box.
pub const CUBEMAP_HALF: f32 = 0.25;
pub const POINT_HALF: f32 = 0.15;

// ---------------------------------------------------------------------------
// Data

/// A light's shape as placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightShape {
    Sphere { radius: f32 },
    /// Distances from the near plane; `field_of_view` in radians (0: a
    /// parallel beam, Halo 2's `orthogonal`).
    Frustum { near_width: f32, height_scale: f32, field_of_view: f32, falloff: f32, cutoff: f32 },
}

impl LightShape {
    /// How far the light reaches: a sphere's radius, a frustum's cutoff.
    #[cfg(test)]
    pub fn reach(&self) -> f32 {
        match *self {
            LightShape::Sphere { radius } => radius,
            LightShape::Frustum { cutoff, .. } => cutoff,
        }
    }

    /// The bounding sphere at `position` facing `forward`: the sphere's
    /// own, or the sphere round a frustum's cutoff length
    /// (`Halo3Light::sphere`).
    pub fn bounding_sphere(&self, position: [f32; 3], forward: [f32; 3]) -> ([f32; 3], f32) {
        match *self {
            LightShape::Sphere { radius } => (position, radius),
            LightShape::Frustum { near_width, field_of_view, cutoff, .. } => {
                let half = cutoff * 0.5;
                let spread = half * (field_of_view * 0.5).tan() + near_width * 0.5;
                (add(position, scale(forward, half)), (half * half + spread * spread).sqrt())
            }
        }
    }

    /// A frustum's width and height at `distance` from its near plane.
    fn frustum_size(&self, distance: f32) -> Option<(f32, f32)> {
        let LightShape::Frustum { near_width, height_scale, field_of_view, .. } = *self else { return None };
        let width = near_width + 2.0 * (field_of_view * 0.5).tan() * distance;
        let aspect = if height_scale == 0.0 { 1.0 } else { height_scale };
        Some((width, width * aspect))
    }
}

/// One scenario light volume.
#[derive(Debug, Clone, PartialEq)]
pub struct LightMarker {
    pub subject: SubjectRef,
    pub name: Option<String>,
    /// The palette entry's `light` tag path; `None` for a NONE entry.
    pub definition: Option<String>,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// `None`: no definition, or it did not read (the marker alone draws).
    pub shape: Option<LightShape>,
    /// The element's `light data` gave the shape (`custom geometry`).
    pub custom_geometry: bool,
    /// The definition's gel bitmap.
    pub gel: Option<String>,
    /// Where the projection rays hit structure, in ray order (a frustum:
    /// its cutoff corners, then its centre; a sphere: ±forward, ±up,
    /// ±right); `None` where a ray hit nothing.
    pub projection: Vec<Option<[f32; 3]>>,
}

impl LightMarker {
    pub fn right(&self) -> [f32; 3] {
        normalize(cross(self.forward, self.up))
    }

    /// One line for the card: the shape, or why there is none.
    pub fn summary(&self) -> String {
        let custom = if self.custom_geometry { " (custom)" } else { "" };
        match (self.shape, &self.definition) {
            (Some(LightShape::Sphere { radius }), _) => format!("sphere, radius {radius:.2}{custom}"),
            (Some(LightShape::Frustum { field_of_view, cutoff, .. }), _) => format!("frustum, cutoff {cutoff:.2}, fov {:.1}°{custom}", field_of_view.to_degrees()),
            (None, None) => "no definition".to_owned(),
            (None, Some(_)) => "definition did not read".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProbeKind {
    Cubemap,
    /// A cubemap's reference point (Reach, Halo 4).
    ReferencePoint,
    Airprobe,
    /// Halo 2's spherical-harmonic lighting point.
    ShLightingPoint,
}

impl ProbeKind {
    pub fn label(self) -> &'static str {
        match self {
            ProbeKind::Cubemap => "Cubemaps",
            ProbeKind::ReferencePoint => "Cubemap reference points",
            ProbeKind::Airprobe => "Airprobes",
            ProbeKind::ShLightingPoint => "SH lighting points",
        }
    }

    /// The subject-table row its points are (cubemaps and airprobes).
    pub fn block(self) -> Option<SubjectBlockId> {
        match self {
            ProbeKind::Cubemap => Some(SubjectBlockId::Cubemap),
            ProbeKind::Airprobe => Some(SubjectBlockId::Airprobe),
            _ => None,
        }
    }
}

/// A probe point.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeMarker {
    pub kind: ProbeKind,
    /// Cubemaps and airprobes are subjects; the others are not.
    pub subject: Option<SubjectRef>,
    pub name: Option<String>,
    pub position: [f32; 3],
    /// A reference point's cubemap position.
    pub parent: Option<[f32; 3]>,
}

/// One of the scenario's skies.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyRow {
    pub index: usize,
    pub name: Option<String>,
    pub sky: Option<String>,
    /// `active on bsp flags` (Halo 3 on).
    pub active_on_bsps: Vec<u8>,
}

/// What the lighting card and its overlays show of one level.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightingData {
    pub lights: Vec<LightMarker>,
    pub probes: Vec<ProbeMarker>,
    pub skies: Vec<SkyRow>,
    /// Tags that did not read, and the like.
    pub warnings: Vec<String>,
}

impl LightingData {
    pub fn count(&self, kind: ProbeKind) -> usize {
        self.probes.iter().filter(|p| p.kind == kind).count()
    }
}

// ---------------------------------------------------------------------------
// Reading (shared with `sound`)

/// The tags that hold the subject table's elements: the scenario (the
/// provider's document) and each merged source, each read once.
pub struct OwnerTags {
    scenario: String,
    tags: HashMap<SubjectSource, Option<TagFile>>,
}

impl OwnerTags {
    pub fn new(scenario: &str) -> Self {
        Self { scenario: scenario.to_owned(), tags: HashMap::new() }
    }

    /// The tag `source` names (`PlacementSource::Merged(i)` indexes
    /// `table.merges.sources`).
    pub fn get(&mut self, p: &mut dyn TagProvider, table: &SubjectTable, source: PlacementSource) -> Option<&TagFile> {
        let scenario = &self.scenario;
        self.tags
            .entry(SubjectSource::from(source))
            .or_insert_with(|| match source {
                PlacementSource::Scenario => p.read_tag("scenario", scenario).ok(),
                PlacementSource::Merged(i) => table.merges.sources.get(usize::from(i)).and_then(|s| p.read_tag(&s.group, &s.path).ok()),
            })
            .as_ref()
    }
}

/// The name of `row`'s first hop inside the tag `source` names: the row's
/// own in the scenario or a child scenario, the resource's block in a
/// resource tag.
pub fn owner_block(table: &SubjectTable, row: &SubjectBlock, source: PlacementSource) -> Option<&'static str> {
    match source {
        PlacementSource::Scenario => row.block.first().copied(),
        PlacementSource::Merged(i) => {
            let group = &table.merges.sources.get(usize::from(i))?.group;
            if group == "scenario" { row.block.first().copied() } else { row.resource.map(|r| r.block) }
        }
    }
}

/// Element `index` of block `block` of `root`.
pub fn element_in<'a>(root: TagStruct<'a>, block: &str, index: u32) -> Option<TagStruct<'a>> {
    root.field(block)?.as_block()?.element(index as usize)
}

/// Every element of block `block` of `root`.
pub fn elements_of<'a>(root: &TagStruct<'a>, block: &str) -> Vec<TagStruct<'a>> {
    root.field(block).and_then(|f| f.as_block()).map(|b| (0..b.len()).filter_map(|i| b.element(i)).collect()).unwrap_or_default()
}

/// Whether flags field `field` of `s` has option `name` set (markup after
/// `#` ignored).
pub fn has_flag(s: &TagStruct<'_>, field: &str, name: &str) -> bool {
    s.read_flag_names(field).unwrap_or_default().iter().any(|(_, n)| n.split('#').next().is_some_and(|n| n.trim() == name))
}

/// `f` over a depth-one element's struct in the tag that owns it.
pub fn with_element<R>(owners: &mut OwnerTags, p: &mut dyn TagProvider, table: &SubjectTable, row: &SubjectBlock, e: &SubjectElement, f: impl FnOnce(TagStruct<'_>) -> R) -> Option<R> {
    let block = owner_block(table, row, e.source)?;
    let tag = owners.get(p, table, e.source)?;
    element_in(tag.root(), block, e.index.own()).map(f)
}

/// A provider over `request`'s kit, reading its document for the scenario.
pub fn provider_for(request: &LevelRequest) -> SourceProvider {
    let provider = SourceProvider::loose(&request.tags_root, request.game, &request.definitions_root);
    match &request.document {
        Some(document) => provider.with_document("scenario", &request.scenario, document.clone()),
        None => provider,
    }
}

/// `f` over the level's merged subject table: the loader's when it read
/// one, else one read now through `p`.
pub fn with_subjects<R>(loaded: &LoadedLevel, p: &mut dyn TagProvider, f: impl FnOnce(&SubjectTable, &mut dyn TagProvider) -> R) -> Result<R, String> {
    if let Some(table) = loaded.subjects.as_deref() {
        return Ok(f(table, p));
    }
    let table = read_subjects_merged(p, &loaded.level.scenario.path).map_err(|error| format!("{error:?}"))?;
    Ok(f(&table, p))
}

/// A `light` tag's own geometry, by field name per family: Halo 2 `type`
/// (sphere / orthogonal / projective / pyramid), `radius`, `near width`,
/// `height stretch`, `field of view` (degrees), `falloff distance`, `cutoff
/// distance`, `gel map`; Halo 3 / ODST / Reach `type` (sphere / frustum),
/// `maximum distance` (Reach's clean name: `attenuation end distance`),
/// `frustum near width`, `frustum height scale`, `frustum field of view`
/// (degrees), `gel bitmap`, falloff = cutoff = maximum distance (Ares
/// `lights.cpp:968–1039`, `games::halo3::lights::tag_geometry`).
fn light_definition(family: LevelFamily, root: &TagStruct<'_>) -> (LightShape, Option<String>) {
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let kind = root.field("type");
    if matches!(family, LevelFamily::Halo2) {
        let gel = root.read_tag_ref_path("gel map").filter(|g| !g.is_empty());
        if kind.as_ref().is_none_or(|k| k.enum_is("sphere")) {
            return (LightShape::Sphere { radius: real("radius") }, gel);
        }
        let orthogonal = kind.as_ref().is_some_and(|k| k.enum_is("orthogonal"));
        let shape = LightShape::Frustum {
            near_width: real("near width"),
            height_scale: real("height stretch"),
            field_of_view: if orthogonal { 0.0 } else { real("field of view").to_radians() },
            falloff: real("falloff distance"),
            cutoff: real("cutoff distance"),
        };
        return (shape, gel);
    }
    let gel = root.read_tag_ref_path("gel bitmap").filter(|g| !g.is_empty());
    let maximum = root.read_real("maximum distance").or_else(|| root.read_real("attenuation end distance")).unwrap_or(0.0);
    if kind.as_ref().is_some_and(|k| k.enum_is("frustum")) {
        let shape = LightShape::Frustum {
            near_width: real("frustum near width"),
            height_scale: root.read_real("frustum height scale").unwrap_or(1.0),
            field_of_view: real("frustum field of view").to_radians(),
            falloff: maximum,
            cutoff: maximum,
        };
        return (shape, gel);
    }
    (LightShape::Sphere { radius: maximum }, gel)
}

/// The element's `light data` geometry when its `custom geometry` flag is
/// set (Halo 2, 3, ODST and Reach share the struct): `type`, `width`,
/// `height scale`, `field of view` (an angle: radians), `falloff distance`,
/// `cutoff distance`; a sphere's radius is the cutoff
/// (`games::halo3::lights`).
fn custom_geometry(element: &TagStruct<'_>) -> Option<LightShape> {
    let data = element.descend("light data")?;
    if !has_flag(&data, "flags", "custom geometry") {
        return None;
    }
    let real = |name: &str| data.read_real(name).unwrap_or(0.0);
    let kind = data.field("type");
    let cutoff = real("cutoff distance");
    if kind.as_ref().is_none_or(|k| k.enum_is("sphere")) {
        return Some(LightShape::Sphere { radius: cutoff });
    }
    Some(LightShape::Frustum {
        near_width: real("width").max(1e-4),
        height_scale: data.read_real("height scale").unwrap_or(1.0),
        field_of_view: if kind.as_ref().is_some_and(|k| k.enum_is("orthogonal")) { 0.0 } else { real("field of view") },
        falloff: real("falloff distance"),
        cutoff,
    })
}

/// Forward and up of an element's orientation (Halo 3's light convention:
/// `euler_basis` rows 2 and 1, `games::halo3::lights`).
fn light_axes(orientation: &SubjectOrientation) -> ([f32; 3], [f32; 3]) {
    match orientation {
        SubjectOrientation::Euler(angles) => {
            let [_, left, up] = euler_basis(*angles);
            (up, left)
        }
        SubjectOrientation::Basis { forward, up } => {
            let f = forward.to_array();
            (f, up.as_ref().map_or_else(|| any_perpendicular(f), |u| u.to_array()))
        }
        _ => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    }
}

/// The ends of a light's projection rays.
pub fn projection_targets(light: &LightMarker) -> Vec<[f32; 3]> {
    let Some(shape) = light.shape else { return Vec::new() };
    let p = light.position;
    match shape {
        LightShape::Sphere { radius } => {
            let r = light.right();
            [light.forward, scale(light.forward, -1.0), light.up, scale(light.up, -1.0), r, scale(r, -1.0)].into_iter().map(|d| add(p, scale(d, radius))).collect()
        }
        LightShape::Frustum { cutoff, .. } => {
            let mut out = frustum_quad(light, &shape, cutoff).to_vec();
            out.push(add(p, scale(light.forward, cutoff)));
            out
        }
    }
}

/// A frustum light's quadrilateral at `distance`, in loop order (Ares'
/// `itab = {0, 1, 3, 2}`).
fn frustum_quad(light: &LightMarker, shape: &LightShape, distance: f32) -> [[f32; 3]; 4] {
    let (w, h) = shape.frustum_size(distance).unwrap_or((0.0, 0.0));
    let centre = add(light.position, scale(light.forward, distance));
    let right = light.right();
    let up = light.up;
    [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(dx, dy)| add(add(centre, scale(right, dx * w)), scale(up, dy * h)))
}

/// Every lighting marker of the level: the subject table's light volumes,
/// cubemaps and airprobes (merged), the cubemaps' reference points, Halo
/// 2's SH lighting points (the structure lighting resource the scenario
/// names, else its inline block: the resource wins, as the engine merges),
/// and the skies. Reads the light definitions and the owning tags through
/// `p`; the projection rays go against `level`'s collision.
pub fn read_lighting(level: &Level, table: &SubjectTable, p: &mut dyn TagProvider) -> LightingData {
    let game = table.game;
    let family = LevelFamily::of(game);
    let mut out = LightingData::default();
    let mut owners = OwnerTags::new(&level.scenario.path);
    let mut definitions: HashMap<String, Option<(LightShape, Option<String>)>> = HashMap::new();

    if let Some(block) = table.block(SubjectBlockId::LightVolume) {
        let row = block.row;
        for e in &block.elements {
            let (forward, up) = light_axes(&e.orientation);
            let definition = e.definition.as_ref();
            let read = match definition {
                Some(d) => {
                    if !definitions.contains_key(&d.path) {
                        let value = match (p.read_tag("light", &d.path), family) {
                            (Ok(tag), Some(family)) => Some(light_definition(family, &tag.root())),
                            (Ok(_), None) => None,
                            (Err(error), _) => {
                                out.warnings.push(format!("light {}: {error}", d.path));
                                None
                            }
                        };
                        definitions.insert(d.path.clone(), value);
                    }
                    definitions.get(&d.path).cloned().flatten()
                }
                None => None,
            };
            let custom = with_element(&mut owners, p, table, row, e, |s| custom_geometry(&s)).flatten();
            let mut light = LightMarker {
                subject: SubjectRef::element(e.source.into(), SubjectBlockId::LightVolume, e.index),
                name: e.name.clone(),
                definition: definition.map(|d| d.path.clone()),
                position: e.position.to_array(),
                forward: normalize(forward),
                up: normalize(up),
                shape: custom.or_else(|| read.as_ref().map(|(shape, _)| *shape)),
                custom_geometry: custom.is_some(),
                gel: read.and_then(|(_, gel)| gel),
                projection: Vec::new(),
            };
            light.projection = projection_targets(&light)
                .into_iter()
                .map(|target| {
                    let v = sub(target, light.position);
                    level
                        .collision
                        .test_vector(level.active, point(light.position), RealVector3d { i: v[0], j: v[1], k: v[2] }, CollisionTestFlags::front_facing())
                        .map(|hit| hit.point.to_array())
                })
                .collect();
            out.lights.push(light);
        }
    }

    for kind in [ProbeKind::Cubemap, ProbeKind::Airprobe] {
        let Some(id) = kind.block() else { continue };
        let Some(block) = table.block(id) else { continue };
        for e in &block.elements {
            let position = e.position.to_array();
            out.probes.push(ProbeMarker { kind, subject: Some(SubjectRef::element(e.source.into(), id, e.index)), name: e.name.clone(), position, parent: None });
            if kind == ProbeKind::Cubemap {
                let points = with_element(&mut owners, p, table, block.row, e, |s| reference_points(&s)).unwrap_or_default();
                out.probes.extend(points.into_iter().map(|at| ProbeMarker { kind: ProbeKind::ReferencePoint, subject: None, name: None, position: at, parent: Some(position) }));
            }
        }
    }

    if game == GameId::Halo2 {
        let points = sh_lighting_points(level, p, &mut out.warnings);
        out.probes.extend(points.into_iter().map(|at| ProbeMarker { kind: ProbeKind::ShLightingPoint, subject: None, name: None, position: at, parent: None }));
    }

    out.skies = level
        .scenario
        .skies
        .iter()
        .enumerate()
        .map(|(index, sky)| SkyRow {
            index,
            name: sky.name.and_then(|n| level.scenario.object_names.get(usize::from(n))).map(|n| n.name.clone()),
            sky: sky.sky.as_ref().map(|s| s.path.clone()),
            active_on_bsps: sky.active_on_bsps.iter().collect(),
        })
        .collect();
    out
}

/// A cubemap element's `reference points` (Reach, Halo 4).
fn reference_points(cubemap: &TagStruct<'_>) -> Vec<[f32; 3]> {
    elements_of(cubemap, "reference points").iter().map(|e| e.read_point3d("reference point").to_array()).collect()
}

/// Halo 2's SH lighting points: those of the
/// `scenario_structure_lighting_resource` the scenario names (`structure
/// lighting`), else its inline `structure bsp lighting`; each element's
/// `lighting points/position`.
fn sh_lighting_points(level: &Level, p: &mut dyn TagProvider, warnings: &mut Vec<String>) -> Vec<[f32; 3]> {
    let Ok(scenario) = p.read_tag("scenario", &level.scenario.path) else { return Vec::new() };
    let resource = resource_references(scenario.root(), GameId::Halo2).into_iter().find(|(r, _)| r.group == "scenario_structure_lighting_resource");
    let from_resource = resource.and_then(|(r, _)| match p.read_tag(&r.group, &r.path) {
        Ok(tag) => Some(lighting_points(&tag.root(), "structure lighting")),
        Err(error) => {
            warnings.push(format!("{} {}: {error}", r.group, r.path));
            None
        }
    });
    from_resource.unwrap_or_else(|| lighting_points(&scenario.root(), "structure bsp lighting"))
}

fn lighting_points(root: &TagStruct<'_>, block: &str) -> Vec<[f32; 3]> {
    elements_of(root, block).iter().flat_map(|bsp| elements_of(bsp, "lighting points").into_iter().map(|e| e.read_point3d("position").to_array()).collect::<Vec<_>>()).collect()
}

/// `loaded`'s lighting, read through a provider over `request`'s kit.
pub fn read_lighting_for(request: &LevelRequest, loaded: &LoadedLevel) -> LightingData {
    let mut provider = provider_for(request);
    with_subjects(loaded, &mut provider, |table, p| read_lighting(&loaded.level, table, p))
        .unwrap_or_else(|error| LightingData { warnings: vec![format!("the scenario's subjects did not read: {error}")], ..LightingData::default() })
}

// ---------------------------------------------------------------------------
// Reads kept per level id (shared with `sound`)

/// Reads of one kind of level data, kept per level id (process-wide, so a
/// shot's fresh context and every split view of one level share one read).
/// The newest [`ReadStore::KEPT`] levels are kept.
pub struct ReadStore<T> {
    reads: Mutex<Vec<StoredRead<T>>>,
}

/// One level's read: its id and the slot the worker fills.
type StoredRead<T> = (u64, Arc<OnceLock<Arc<T>>>);

impl<T: Send + Sync + 'static> ReadStore<T> {
    pub const KEPT: usize = 8;

    pub const fn new() -> Self {
        Self { reads: Mutex::new(Vec::new()) }
    }

    fn slot(&self, level: u64, create: bool) -> Option<(Arc<OnceLock<Arc<T>>>, bool)> {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, slot)) = reads.iter().find(|(id, _)| *id == level) {
            return Some((Arc::clone(slot), false));
        }
        if !create {
            return None;
        }
        let slot = Arc::new(OnceLock::new());
        reads.push((level, Arc::clone(&slot)));
        if reads.len() > Self::KEPT {
            reads.remove(0);
        }
        Some((slot, true))
    }

    /// Level `level`'s data, once read.
    pub fn get(&self, level: u64) -> Option<Arc<T>> {
        self.slot(level, false).and_then(|(slot, _)| slot.get().cloned())
    }

    /// Whether a read of `level` was started (finished or not).
    pub fn started(&self, level: u64) -> bool {
        self.slot(level, false).is_some()
    }

    /// Start reading `level` on a worker with `job` (when it gives work:
    /// none without a kit), unless a read was started; a repaint of `ctx`
    /// when it is done.
    pub fn start(&self, level: u64, ctx: &egui::Context, job: impl FnOnce() -> Option<Box<dyn FnOnce() -> T + Send + 'static>>) {
        if self.started(level) {
            return;
        }
        let Some(work) = job() else { return };
        let Some((slot, true)) = self.slot(level, true) else { return };
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("scenario overlay read".to_owned()).spawn(move || {
            let _ = slot.set(Arc::new(work()));
            repaint.request_repaint();
        });
        if spawned.is_err() {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).retain(|(id, _)| *id != level);
        }
    }

    /// Keep `data` as level `level`'s (a read done on this thread: a shot).
    #[cfg(test)]
    pub fn put(&self, level: u64, data: T) -> Arc<T> {
        let data = Arc::new(data);
        if let Some((slot, _)) = self.slot(level, true)
            && slot.set(Arc::clone(&data)).is_err()
        {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).retain(|(id, _)| *id != level);
            if let Some((slot, _)) = self.slot(level, true) {
                let _ = slot.set(Arc::clone(&data));
            }
        }
        data
    }
}

static LIGHTING: ReadStore<LightingData> = ReadStore::new();

/// The kit and document a read needs, from what a card holds (`tags_root`
/// from the tab's edit context; the bundled definitions when it names
/// none).
pub fn request_for(loaded: &LoadedLevel, tags_root: Option<&std::path::Path>, definitions_root: Option<&std::path::Path>, document: &TagFile) -> Option<LevelRequest> {
    Some(LevelRequest {
        tags_root: tags_root?.to_path_buf(),
        kit_root: loaded.source.kit_root.clone(),
        game: loaded.level.scenario.game,
        definitions_root: definitions_root.map_or_else(crate::core::bundled::locate_definitions_root, PathBuf::from),
        scenario: loaded.level.scenario.path.clone(),
        document: Some(document.clone()),
        selection: None,
    })
}

/// Whether any of `kinds` is on in the tab.
pub fn any_on(ctx: &egui::Context, tab_key: &str, kinds: &[OverlayKind]) -> bool {
    with_overlay_state(ctx, tab_key, |state| kinds.iter().any(|kind| state.is_on(kind)))
}

/// Start reading `loaded`'s lighting in the background when `force` (the
/// card is open) or one of its kinds is on, and `request` gives the kit.
/// Once per level.
pub fn start_read(ctx: &egui::Context, tab_key: &str, loaded: &Arc<LoadedLevel>, force: bool, request: impl FnOnce() -> Option<LevelRequest>) {
    if LIGHTING.started(loaded.id) || !(force || any_on(ctx, tab_key, KINDS)) {
        return;
    }
    let level = Arc::clone(loaded);
    LIGHTING.start(loaded.id, ctx, move || {
        let request = request()?;
        Some(Box::new(move || read_lighting_for(&request, &level)) as Box<dyn FnOnce() -> LightingData + Send>)
    });
}

/// Read `loaded`'s lighting now, on this thread, and keep it (a shot).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub fn read_now(loaded: &LoadedLevel, request: &LevelRequest) -> Arc<LightingData> {
    LIGHTING.put(loaded.id, read_lighting_for(request, loaded))
}

/// `loaded`'s lighting, once read.
pub fn data(loaded: &LoadedLevel) -> Option<Arc<LightingData>> {
    LIGHTING.get(loaded.id)
}

// ---------------------------------------------------------------------------
// Drawing helpers (shared with `sound`)

pub(crate) fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// `a` at unit length; `a` itself when it has none.
pub(crate) fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = length(a);
    if l > 1e-12 { scale(a, 1.0 / l) } else { a }
}

/// A unit vector perpendicular to `a`.
pub(crate) fn any_perpendicular(a: [f32; 3]) -> [f32; 3] {
    let other = if a[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    normalize(cross(cross(a, other), a))
}

fn point(a: [f32; 3]) -> RealPoint3d {
    RealPoint3d { x: a[0], y: a[1], z: a[2] }
}

/// A closed loop through `points`.
pub(crate) fn polyline_loop(lines: &mut OverlayLines, points: &[[f32; 3]], colour: [u8; 4]) {
    for (k, &a) in points.iter().enumerate() {
        lines.line(a, points[(k + 1) % points.len()], colour);
    }
}

/// A world-axis box of half edge `half` round `c`.
pub(crate) fn small_box(lines: &mut OverlayLines, c: [f32; 3], half: f32, colour: [u8; 4]) {
    lines.aabb(&crate::app::model_preview::next::scene::Aabb { min: sub(c, [half; 3]), max: add(c, [half; 3]) }, colour);
}

/// A kind's output, kept per tab until its data changes (the kinds are
/// `dynamic`, so this is what keeps them cheap; a hidden node builds
/// nothing).
#[derive(Clone, Default)]
struct KindCache {
    entries: Vec<(&'static str, Pinned, Arc<OverlayOut>)>,
}

/// An allocation's address as a cache key, with the allocation held: while
/// the key lives no other allocation can take the address, so a new read
/// is always a new key (an address alone is reused once its allocation is
/// freed: F16's frozen water ripples, whose textures were keyed by the
/// address of images already dropped).
#[derive(Clone)]
pub(crate) struct Pinned {
    address: usize,
    _held: Arc<dyn std::any::Any + Send + Sync>,
}

impl Pinned {
    pub(crate) fn of<T: Send + Sync + 'static>(data: &Arc<T>) -> Self {
        Self { address: Arc::as_ptr(data) as *const () as usize, _held: Arc::clone(data) as Arc<dyn std::any::Any + Send + Sync> }
    }

}

impl PartialEq for Pinned {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
    }
}

impl std::fmt::Debug for Pinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pinned({:#x})", self.address)
    }
}

/// `build`'s output for kind `key` over `data` (a new read is a new
/// allocation, held by the key: [`Pinned`]), from the tab's cache.
pub(crate) fn cached<T: Send + Sync + 'static>(cx: &OverlayCx<'_>, key: OverlayKey, data: &Arc<T>, build: impl FnOnce() -> OverlayOut) -> Arc<OverlayOut> {
    let data = Pinned::of(data);
    let found = with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, |cache| {
        cache.entries.iter().find(|(k, d, _)| *k == key.0 && *d == data).map(|(_, _, out)| Arc::clone(out))
    });
    if let Some(out) = found {
        return out;
    }
    let out = Arc::new(build());
    let kept = Arc::clone(&out);
    with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, move |cache| {
        cache.entries.retain(|(k, _, _)| *k != key.0);
        cache.entries.push((key.0, data, kept));
    });
    out
}

/// Whether the hierarchy hides block `id` (its node, or one above it).
pub(crate) fn hides_block(cx: &OverlayCx<'_>, id: SubjectBlockId) -> bool {
    cx.hides(&SubjectRef::element(SubjectSource::Scenario, id, ElementIndex::new(&[0])))
}

// ---------------------------------------------------------------------------
// Drawing

/// What one kind draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Each light's three vectors, its name, its pick handle.
    Markers,
    /// Sapien's gel: a frustum light's frustum.
    Gels,
    /// Sapien's "render light bounding sphere".
    Spheres,
    /// Sapien's "render projection on structure".
    Projection,
    Probes(ProbeKind),
}

/// One light's lines for `part`. A light without a shape draws only its
/// marker.
pub fn light_lines(lines: &mut OverlayLines, light: &LightMarker, part: Part) {
    let p = light.position;
    match part {
        Part::Markers => {
            lines.line(p, add(p, scale(light.forward, MARKER_FORWARD)), LIGHT_COLOUR);
            lines.line(p, add(p, scale(light.up, MARKER_SIDE)), LIGHT_UP_COLOUR);
            lines.line(p, add(p, scale(light.right(), MARKER_SIDE)), LIGHT_RIGHT_COLOUR);
        }
        Part::Gels => {
            let Some(shape @ LightShape::Frustum { falloff, cutoff, .. }) = light.shape else { return };
            let near = frustum_quad(light, &shape, 0.0);
            let far = frustum_quad(light, &shape, cutoff);
            polyline_loop(lines, &near, LIGHT_COLOUR);
            polyline_loop(lines, &far, LIGHT_COLOUR);
            if falloff > 0.0 && (falloff - cutoff).abs() > 1e-4 {
                polyline_loop(lines, &frustum_quad(light, &shape, falloff), LIGHT_UP_COLOUR);
            }
            for k in 0..4 {
                lines.line(near[k], far[k], LIGHT_COLOUR);
            }
        }
        Part::Spheres => {
            let Some(shape) = light.shape else { return };
            let (centre, radius) = shape.bounding_sphere(p, light.forward);
            if radius > 0.0 {
                glyph_sphere(lines, centre, radius, LIGHT_SPHERE_COLOUR);
            }
        }
        Part::Projection => {
            let Some(shape) = light.shape else { return };
            for &hit in light.projection.iter().flatten() {
                lines.line(p, hit, PROJECTION_COLOUR);
                lines.cross(hit, POINT_HALF, PROJECTION_COLOUR);
            }
            // A frustum's four corner hits, joined, where all four landed.
            if matches!(shape, LightShape::Frustum { .. }) && light.projection.len() >= 4 && light.projection[..4].iter().all(Option::is_some) {
                let corners: Vec<[f32; 3]> = light.projection[..4].iter().flatten().copied().collect();
                polyline_loop(lines, &corners, PROJECTION_COLOUR);
            }
        }
        Part::Probes(_) => {}
    }
}

/// One probe's lines.
pub fn probe_lines(lines: &mut OverlayLines, probe: &ProbeMarker) {
    match probe.kind {
        ProbeKind::Cubemap => small_box(lines, probe.position, CUBEMAP_HALF, CUBEMAP_COLOUR),
        ProbeKind::ReferencePoint => {
            lines.cross(probe.position, POINT_HALF, REFERENCE_POINT_COLOUR);
            if let Some(parent) = probe.parent {
                lines.line(parent, probe.position, REFERENCE_POINT_COLOUR);
            }
        }
        ProbeKind::Airprobe => glyph_sphere(lines, probe.position, AIRPROBE_RADIUS, AIRPROBE_COLOUR),
        ProbeKind::ShLightingPoint => lines.cross(probe.position, POINT_HALF, SH_POINT_COLOUR),
    }
}

/// `part` of `data`, its hidden subjects left out: the lines, the light
/// names (markers), the pick handles (markers, cubemaps, airprobes).
pub fn part_out(data: &LightingData, part: Part, hidden: &dyn Fn(&SubjectRef) -> bool) -> OverlayOut {
    let mut out = OverlayOut::default();
    match part {
        Part::Probes(kind) => {
            for probe in data.probes.iter().filter(|p| p.kind == kind && !p.subject.as_ref().is_some_and(hidden)) {
                probe_lines(&mut out.lines, probe);
                if let Some(subject) = probe.subject {
                    let radius = if kind == ProbeKind::Airprobe { AIRPROBE_RADIUS } else { CUBEMAP_HALF };
                    out.markers.push(AnalyticSubject { subject, origin: probe.position, shape: MarkerShape::Point { radius } });
                }
            }
        }
        _ => {
            for light in data.lights.iter().filter(|l| !hidden(&l.subject)) {
                light_lines(&mut out.lines, light, part);
                if part == Part::Markers {
                    out.markers.push(AnalyticSubject { subject: light.subject, origin: light.position, shape: MarkerShape::Point { radius: MARKER_HALF * 2.0 } });
                    if let Some(name) = light.name.as_deref().filter(|n| !n.is_empty()) {
                        out.label(light.position, name, LIGHT_COLOUR, LabelRole::Name, Some(light.subject));
                    }
                }
            }
        }
    }
    out
}

/// A kind's build: its part of the level's lighting, once read.
fn build(part: Part, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = data(cx.loaded) else { return };
    let (key, block) = match part {
        Part::Markers => (LIGHT_VOLUMES, Some(SubjectBlockId::LightVolume)),
        Part::Gels => (LIGHT_GELS, Some(SubjectBlockId::LightVolume)),
        Part::Spheres => (LIGHT_SPHERES, Some(SubjectBlockId::LightVolume)),
        Part::Projection => (LIGHT_PROJECTION, Some(SubjectBlockId::LightVolume)),
        Part::Probes(ProbeKind::Cubemap) => (CUBEMAPS, Some(SubjectBlockId::Cubemap)),
        Part::Probes(ProbeKind::ReferencePoint) => (CUBEMAP_REFERENCE_POINTS, Some(SubjectBlockId::Cubemap)),
        Part::Probes(ProbeKind::Airprobe) => (AIRPROBES, Some(SubjectBlockId::Airprobe)),
        Part::Probes(ProbeKind::ShLightingPoint) => (SH_LIGHTING_POINTS, None),
    };
    // Reference points have no node of their own: they hide with their
    // cubemaps.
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

    /// A pinned address keeps its allocation: after the data's own handle is
    /// dropped, no new allocation can take the address while the key lives,
    /// so a new read is a new key. The control: two live allocations with
    /// equal contents are two keys; one allocation pinned twice is one.
    #[test]
    fn pinned_keys_hold_their_allocation() {
        let data = Arc::new(vec![1u32; 64]);
        let key = Pinned::of(&data);
        let weak = Arc::downgrade(&data);
        drop(data);
        assert!(weak.upgrade().is_some(), "the key holds the data");
        let fresh: Vec<Arc<Vec<u32>>> = (0..64).map(|_| Arc::new(vec![1u32; 64])).collect();
        assert!(fresh.iter().all(|other| Pinned::of(other) != key), "no new allocation takes a pinned address");
        let again = weak.upgrade().expect("held");
        assert_eq!(Pinned::of(&again), key);
        assert_ne!(Pinned::of(&fresh[0]), Pinned::of(&fresh[1]));
        drop(key);
        drop(again);
        assert!(weak.upgrade().is_none(), "dropping the key frees the data");
    }

    fn light(shape: Option<LightShape>) -> LightMarker {
        LightMarker {
            subject: SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::LightVolume, ElementIndex::new(&[0])),
            name: None,
            definition: shape.map(|_| "lights\\test".to_owned()),
            position: [1.0, 2.0, 3.0],
            forward: [0.0, 0.0, -1.0],
            up: [1.0, 0.0, 0.0],
            shape,
            custom_geometry: false,
            gel: None,
            projection: Vec::new(),
        }
    }

    fn lines_of(light: &LightMarker, parts: &[Part]) -> OverlayLines {
        let mut lines = OverlayLines::default();
        for &part in parts {
            light_lines(&mut lines, light, part);
        }
        lines
    }

    const ALL_LIGHT_PARTS: [Part; 4] = [Part::Markers, Part::Gels, Part::Spheres, Part::Projection];

    /// A sphere light's bounding sphere lies at its radius: every vertex
    /// after the marker's is 4.5 wu from the light. The control: the same
    /// light with no definition (a NONE palette entry) draws its marker and
    /// nothing at the radius.
    #[test]
    fn a_sphere_light_draws_its_radius_and_one_without_a_definition_draws_only_its_marker() {
        let radius = 4.5;
        let centre = [1.0, 2.0, 3.0];
        let with = lines_of(&light(Some(LightShape::Sphere { radius })), &ALL_LIGHT_PARTS);
        assert_eq!(with.len(), MARKER_LINES + 3 * SPHERE_SEGMENTS, "the marker and three great circles");
        for v in &with.vertices[MARKER_LINES * 2..] {
            assert!((length(sub(v.position, centre)) - radius).abs() < 1e-4, "{:?} is off the sphere", v.position);
        }
        let without = lines_of(&light(None), &ALL_LIGHT_PARTS);
        assert_eq!(without.len(), MARKER_LINES, "a light with no definition draws its marker alone");
        assert!(without.vertices.iter().all(|v| length(sub(v.position, centre)) <= MARKER_FORWARD + 1e-5), "nothing at the radius");
        // Through the kind's output too: the handle is there either way.
        let data = LightingData { lights: vec![light(None)], ..Default::default() };
        assert!(part_out(&data, Part::Spheres, &|_| false).lines.is_empty());
        assert_eq!(part_out(&data, Part::Markers, &|_| false).markers.len(), 1);
    }

    /// A frustum's far quadrilateral sits at its cutoff along the light's
    /// forward and is `near width + 2·tan(fov/2)·cutoff` wide; its bounding
    /// sphere is `Halo3Light::sphere`'s (centred half way to the cutoff, its
    /// radius over the half length and the spread there: it does not reach
    /// the far corners, as the game's does not); its gel is the near and far
    /// loops and four edges.
    #[test]
    fn a_frustum_reaches_its_cutoff_and_its_sphere_holds_it() {
        let shape = LightShape::Frustum { near_width: 0.5, height_scale: 1.0, field_of_view: 60f32.to_radians(), falloff: 3.0, cutoff: 3.0 };
        let l = light(Some(shape));
        let far = frustum_quad(&l, &shape, 3.0);
        let width = 0.5 + 2.0 * 30f32.to_radians().tan() * 3.0;
        assert!((length(sub(far[0], far[1])) - width).abs() < 1e-4);
        for corner in far {
            assert!((dot(sub(corner, l.position), l.forward) - 3.0).abs() < 1e-4, "the far quad is at the cutoff");
        }
        let (centre, radius) = shape.bounding_sphere(l.position, l.forward);
        let spread = 1.5 * 30f32.to_radians().tan() + 0.25;
        assert!(length(sub(centre, add(l.position, scale(l.forward, 1.5)))) < 1e-5, "the sphere is centred half way to the cutoff");
        assert!((radius - (1.5f32 * 1.5 + spread * spread).sqrt()).abs() < 1e-5, "the sphere's radius is Halo3Light::sphere's");
        // Control: a longer cutoff moves the centre and grows the radius.
        let longer = LightShape::Frustum { near_width: 0.5, height_scale: 1.0, field_of_view: 60f32.to_radians(), falloff: 3.0, cutoff: 6.0 };
        let (far_centre, far_radius) = longer.bounding_sphere(l.position, l.forward);
        assert!(length(sub(far_centre, centre)) > 1.0 && far_radius > radius, "a longer frustum's sphere differs");
        assert_eq!(shape.reach(), 3.0);
        assert_eq!(lines_of(&l, &[Part::Gels]).len(), 12, "near and far loops and four edges (falloff = cutoff: no third loop)");
        assert!(lines_of(&light(Some(LightShape::Sphere { radius: 2.0 })), &[Part::Gels]).is_empty(), "a sphere light has no gel geometry");
    }

    /// Hidden light volumes give nothing; each probe kind draws only its
    /// own points.
    #[test]
    fn hidden_lights_and_other_probe_kinds_draw_nothing() {
        let data = LightingData {
            lights: vec![light(Some(LightShape::Sphere { radius: 2.0 }))],
            probes: vec![
                ProbeMarker { kind: ProbeKind::Cubemap, subject: None, name: None, position: [0.0; 3], parent: None },
                ProbeMarker { kind: ProbeKind::Airprobe, subject: None, name: None, position: [5.0; 3], parent: None },
            ],
            ..Default::default()
        };
        assert!(part_out(&data, Part::Spheres, &|s| s.block_id() == Some(SubjectBlockId::LightVolume)).is_empty());
        assert!(!part_out(&data, Part::Spheres, &|_| false).is_empty(), "the control: shown, it draws");
        assert_eq!(part_out(&data, Part::Probes(ProbeKind::Cubemap), &|_| false).lines.len(), 12, "one box");
        assert_eq!(part_out(&data, Part::Probes(ProbeKind::Airprobe), &|_| false).lines.len(), 3 * SPHERE_SEGMENTS, "one sphere");
        assert!(part_out(&data, Part::Probes(ProbeKind::ShLightingPoint), &|_| false).is_empty());
    }

    /// The store keeps one read per level and drops the oldest past
    /// `KEPT`; a read put twice keeps the second.
    #[test]
    fn the_read_store_keeps_the_newest_levels() {
        static STORE: ReadStore<u32> = ReadStore::new();
        for level in 0..(ReadStore::<u32>::KEPT as u64 + 2) {
            STORE.put(level, level as u32);
        }
        assert!(STORE.get(0).is_none() && STORE.get(1).is_none(), "the oldest went");
        assert_eq!(STORE.get(5).as_deref(), Some(&5));
        STORE.put(5, 50);
        assert_eq!(STORE.get(5).as_deref(), Some(&50));
    }

    /// Kit levels: every light volume with a definition and no custom
    /// geometry reaches exactly what its definition says (read here by
    /// name, apart from the overlay's reader: Halo 3 `maximum distance`,
    /// Halo 2 `radius` / `cutoff distance`), and its drawn bounding sphere
    /// has the sphere's radius; a light whose palette entry is NONE
    /// (040_voi's first) has no shape and draws only its marker.
    #[test]
    fn kit_light_reach_equals_the_definition_and_a_light_without_one_has_no_sphere() {
        let levels = [(GameId::Halo3, "levels\\solo\\040_voi\\040_voi"), (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity")];
        for (game, scenario) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
                continue;
            }
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = crate::app::model_preview::next::level::load::load_level(request.clone()).expect("the level loads");
            let data = read_lighting_for(&request, &loaded);
            let with_definition = data.lights.iter().filter(|l| l.definition.is_some()).count();
            println!(
                "{game:?} {scenario}: {} lights ({with_definition} with a definition), {} cubemaps, {} reference points, {} airprobes, {} SH points, {} skies; warnings {:?}",
                data.lights.len(),
                data.count(ProbeKind::Cubemap),
                data.count(ProbeKind::ReferencePoint),
                data.count(ProbeKind::Airprobe),
                data.count(ProbeKind::ShLightingPoint),
                data.skies.len(),
                data.warnings
            );
            assert!(with_definition > 0, "{scenario}: the gate level has light volumes with definitions");
            let mut provider = SourceProvider::loose(&tags, game, &crate::core::bundled::locate_definitions_root());
            let mut checked = 0;
            for l in data.lights.iter().filter(|l| !l.custom_geometry) {
                let Some(path) = &l.definition else {
                    assert!(l.shape.is_none(), "a light with no definition has no shape");
                    assert_eq!(lines_of(l, &ALL_LIGHT_PARTS).len(), MARKER_LINES, "its marker alone, no sphere");
                    continue;
                };
                let tag = provider.read_tag("light", path).expect("the definition reads");
                let root = tag.root();
                let shape = l.shape.expect("a definition that reads gives a shape");
                let expected = match (game, shape) {
                    (GameId::Halo2, LightShape::Sphere { .. }) => root.read_real("radius"),
                    (GameId::Halo2, LightShape::Frustum { .. }) => root.read_real("cutoff distance"),
                    _ => root.read_real("maximum distance"),
                }
                .expect("the definition's distance field");
                assert_eq!(shape.reach(), expected, "{path}: the light reaches what its definition says");
                let (centre, radius) = shape.bounding_sphere(l.position, l.forward);
                if let LightShape::Sphere { .. } = shape {
                    assert_eq!(radius, expected, "{path}: sphere radius = the definition's");
                }
                let lines = lines_of(l, &[Part::Spheres]);
                if radius > 0.0 {
                    assert_eq!(lines.len(), 3 * SPHERE_SEGMENTS);
                    assert!(lines.vertices.iter().all(|v| (length(sub(v.position, centre)) - radius).abs() < 1e-3 * radius.max(1.0)));
                }
                checked += 1;
            }
            println!("  {checked} lights checked against their definitions");
            assert!(checked > 0);
            if game == GameId::Halo3 {
                assert!(data.lights.iter().any(|l| l.definition.is_none()), "040_voi's first light volume names no palette entry (the control)");
                assert!(data.count(ProbeKind::Cubemap) > 0 && data.count(ProbeKind::Airprobe) > 0, "040_voi has cubemaps and airprobes");
            }
        }
    }
}
