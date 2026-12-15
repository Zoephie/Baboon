//! Halo 3's lens flares in a level: where they are, the patch each tests
//! for occlusion, and the GPU pass that measures how much of each patch is
//! visible. Owned by B-7.
//!
//! Sources (1-h3-level E.6.1): `lens` attachments of objects (sky scenery
//! included: a "sun flare" is a `lens_flare` attached to the sky), lights
//! with a `Lens Flare` (`light_submit_lens_flares`, G `0x1803A046C`, Ares
//! `objects/lights.cpp:1643`), and (G-FL) the `lens_flare` parts of the
//! effects objects' attachments start (`effect_generate_lens_flares`, Ares
//! `effects/effects.cpp:5882`), as Ares' three `lens_flares_create` callers
//! submit them. An object attachment's flare takes its primary × secondary
//! scale, each named one the object's function at rest (inactive: 0; Ares
//! `render_objects.cpp:1805-1835`), and is created only when that is above
//! 0; an effect attachment starts when its primary scale is empty or active
//! (`attachments_update`, Ares `objects.cpp:10606`), and its flares take the
//! effect's scales where the part says so (`effect_generate_lens_flares`).
//!
//! Occlusion (E-6.2): the game draws a camera-facing quad at the flare
//! (radius ÷ `2^occlusion inner radius scale`, pushed `occlusion offset
//! distance` toward the viewer or along the marker's forward) against the
//! depth buffer and counts the pixels that pass; `visible = clamp(pixels /
//! expected, 0, 1)`, drawn when above 0.05, through the flare's `falloff
//! function`; `expected` is the patch's whole rectangle, not clipped to the
//! window (`lens_flare_render_internal`). wgpu's occlusion queries are
//! boolean, so the count is a resolve pass instead (proven in 3-wgpu-proof
//! §3a, 108 of 108 exact): one fragment per flare tests N×N taps of the
//! patch against the scene depth (G-FL's shared
//! `effects::flare_occlusion` taps) and writes passed / all taps, an
//! off-screen tap counting as hidden. A still has one moment: the share is
//! the same frame's, unsmoothed. Depth here is reversed: a tap passes when
//! the flare's depth is at least the scene's.
//!
//! Not done: drawing the reflections (explicit shader 46, the 156-byte
//! reflection walk with opacity feedback), the flare's distance and angle
//! fades on the patch, and `rotate occlusion testing box`.

#[cfg(test)]
use std::borrow::Cow;
use std::collections::HashMap;

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::TagStruct;
use blam_tags::tag_function::transition_function_evaluate;

use super::level_volumes::LevelFlights;
use super::lights::{Halo3Lights, OBJECT_FUNCTION_TIME};
use crate::app::model_preview::next::scene::InstanceMotion;
use std::sync::Arc;
use super::objects::{Halo3LevelObjects, compose, dot3, elements, halo3_object_definition, has_flag, normalize3, tag_ref};
use blam_sim::effects::lens_flares::OcclusionOffset;
use blam_sim::effects::lens_flares::occlusion_inner_scale;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::effects::flare_occlusion::flare_taps_wgsl;
#[cfg(test)]
use crate::app::model_preview::next::gpu::{Gpu, GpuTexture, with_error_scope};
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
#[cfg(test)]
use blam_sim::math::bounds::BoundingSphere;

/// The most flares a frame resolves (`lens_flares_create`'s table holds 256).
pub const MAX_FLARES: usize = 256;
/// Taps a side: N×N per patch.
pub const RESOLVE_TAPS: u32 = 16;
/// `k_minimum_visible_lens_flare`.
pub const MINIMUM_VISIBLE: f32 = 0.05;
/// The resolve target's format: a texel per flare (fraction, share of taps
/// on screen, passed taps, 1).
pub const RESOLVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// `occlusion offset direction`: where the patch moves from the flare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlareOffset {
    TowardViewer,
    MarkerForward,
    None,
}

/// What occlusion needs of a `lens_flare` tag, by field name.
#[derive(Debug, Clone, PartialEq)]
pub struct Halo3FlareTag {
    pub path: String,
    pub tests_occlusion: bool,
    pub first_person_only: bool,
    /// `falloff function`, a transition table index.
    pub falloff: u8,
    pub occlusion_offset: f32,
    pub offset_direction: FlareOffset,
    /// The patch's share of the radius (`occlusion inner radius scale`).
    pub inner_share: f32,
    /// Reflection 0's `radius` bounds.
    pub radius: [f32; 2],
    /// Reflection 0's `radius scaled by distance`.
    pub radius_by_distance: bool,
    /// Reflection 0's `bitmapOverride`, else the flare's `bitmap`.
    pub bitmap: Option<String>,
    /// Reflection 0's `bitmap index`.
    pub bitmap_index: i16,
    /// Reflection 0's `color`.
    pub color: [f32; 3],
    /// Reflection 0's `modulation factor`.
    pub modulation: f32,
    /// Reflection 0's `tint power` (≤ 1e-4 → 4).
    pub tint_power: f32,
    /// Reflection 0's `brightness` bounds.
    pub brightness: [f32; 2],
    /// Reflection 0's `use legacy H3 flares system`.
    pub legacy: bool,
}

impl Halo3FlareTag {
    pub fn read(path: &str, root: &TagStruct<'_>) -> Self {
        let reflection = elements(root, "reflections").into_iter().next();
        let radius = reflection.as_ref().map_or([0.0; 2], |r| {
            let b = r.read_real_bounds("radius");
            [b.lower, b.upper]
        });
        let brightness = reflection.as_ref().map_or([1.0; 2], |r| {
            let b = r.read_fraction_bounds("brightness");
            [b.lower, b.upper]
        });
        let ref_path = |s: &TagStruct<'_>, name: &str| s.read_tag_ref_path(name).filter(|p| !p.is_empty());
        let bitmap = reflection.as_ref().and_then(|r| ref_path(r, "bitmapOverride")).or_else(|| ref_path(root, "bitmap"));
        Self {
            path: path.to_owned(),
            tests_occlusion: !has_flag(root, "flags", "no occlusion test"),
            first_person_only: has_flag(root, "flags", "only render in first person"),
            falloff: root.read_int_any("falloff function").and_then(|i| u8::try_from(i).ok()).unwrap_or(0),
            occlusion_offset: root.read_real("occlusion offset distance").unwrap_or(0.0),
            offset_direction: match OcclusionOffset::read(*root, OcclusionOffset::TowardViewer) {
                OcclusionOffset::TowardViewer => FlareOffset::TowardViewer,
                OcclusionOffset::MarkerForward => FlareOffset::MarkerForward,
                OcclusionOffset::None => FlareOffset::None,
            },
            inner_share: occlusion_inner_scale(*root).unwrap_or(1.0),
            radius,
            radius_by_distance: reflection.as_ref().is_some_and(|r| has_flag(r, "flags", "radius scaled by distance")),
            bitmap,
            bitmap_index: reflection.as_ref().and_then(|r| r.read_int_any("bitmap index")).and_then(|i| i16::try_from(i).ok()).unwrap_or(0),
            color: reflection.as_ref().map_or([1.0; 3], |r| {
                let c = r.read_rgb("color");
                [c.red, c.green, c.blue]
            }),
            modulation: reflection.as_ref().and_then(|r| r.read_real("modulation factor")).unwrap_or(0.0),
            tint_power: reflection.as_ref().and_then(|r| r.read_real("tint power")).filter(|p| *p > 1e-4).unwrap_or(4.0),
            brightness,
            legacy: reflection.as_ref().is_some_and(|r| has_flag(r, "flags", "use legacy H3 flares system")),
        }
    }

    /// The drawn radius at `scale`: `(upper − lower)·scale + lower`.
    #[cfg(test)]
    pub fn radius_at(&self, scale: f32) -> f32 {
        (self.radius[1] - self.radius[0]) * scale + self.radius[0]
    }
}

/// What a flare hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlareOwner {
    /// A light in [`Halo3Lights::lights`].
    Light(u32),
    /// An object's attachment.
    Object { object: u32, attachment: u32 },
    /// A sky's scenery attachment (`ScenarioModel::skies` index).
    Sky { sky: u32, attachment: u32 },
    /// A lens flare part of the effect an object's attachment starts.
    Effect { object: u32, attachment: u32, part: u32 },
    /// A lens flare part of a projectile's own effect, the projectile fired
    /// by an effect part of an object's (PROJ): one slot of its flights
    /// ([`ProjectileFlare`]).
    Projectile { object: u32, part: u32, slot: u32 },
}

/// One flare in the level.
#[derive(Debug, Clone, PartialEq)]
pub struct FlareSource {
    pub owner: FlareOwner,
    /// An index into [`Halo3Flares::tags`].
    pub tag: u32,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    /// The light's colour, or the attachment's change colour.
    pub tint: [f32; 3],
    pub scale: f32,
}

/// The level's flares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Halo3Flares {
    pub tags: Vec<Halo3FlareTag>,
    pub sources: Vec<FlareSource>,
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct FlareTable {
    tags: Vec<Halo3FlareTag>,
    by_path: std::collections::HashMap<String, Option<u32>>,
}

impl FlareTable {
    fn get(&mut self, p: &mut dyn TagProvider, path: &str, warnings: &mut Vec<String>) -> Option<u32> {
        if let Some(&known) = self.by_path.get(path) {
            return known;
        }
        let read = match p.read_tag("lens_flare", path) {
            Ok(tag) => {
                let flare = Halo3FlareTag::read(path, &tag.root());
                (!flare.first_person_only).then(|| {
                    self.tags.push(flare);
                    (self.tags.len() - 1) as u32
                })
            }
            Err(error) => {
                warnings.push(format!("lens_flare {path}: {error}"));
                None
            }
        };
        self.by_path.insert(path.to_owned(), read);
        read
    }
}

fn is_flare(r: &TagRef) -> bool {
    r.group == "lens_flare"
}

/// An object attachment's two scale function names (empty for none), in the
/// order of B-7's `Halo3ObjectDefinition::attachments` (elements with a
/// `type`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttachmentScales {
    pub primary: String,
    pub secondary: String,
}

impl AttachmentScales {
    /// A flare attachment's scale (`render_object`, Ares
    /// `render_objects.cpp:1805-1835`): 1, the primary's value when it names
    /// a function, times the secondary's; a named function that is not
    /// active reads 0. `value` is `object_get_function_value`: the value and
    /// whether it is active.
    pub fn flare_scale(&self, value: impl Fn(&str) -> (f32, bool)) -> f32 {
        let mut scale = 1.0;
        for name in [self.primary.as_str(), self.secondary.as_str()] {
            if !name.is_empty() {
                let (found, active) = value(name);
                scale *= if active { found } else { 0.0 };
            }
        }
        scale
    }

    /// Whether an effect attachment starts (`attachments_update`, Ares
    /// `objects.cpp:10606`): no primary scale, or an active one.
    pub fn effect_starts(&self, value: impl Fn(&str) -> (f32, bool)) -> bool {
        self.primary.is_empty() || value(self.primary.as_str()).1
    }

    /// The started effect's `scale_a` and `scale_b` (`effect_update`, Ares
    /// `effects.cpp:5775`): each scale's function value, 1 where it names
    /// none (`effect_new`'s default).
    pub fn effect_scales(&self, value: impl Fn(&str) -> (f32, bool)) -> [f32; 2] {
        [self.primary.as_str(), self.secondary.as_str()].map(|name| if name.is_empty() { 1.0 } else { value(name).0 })
    }
}

/// The attachments' scale names of object definition `tag`.
///
/// F14-GLOW: the block sits in the definition's `object` struct, under its
/// type's (`vehicle` → `unit` → `object`), as B-7's
/// `Halo3ObjectDefinition::attachments` reads it, not at the tag's root.
/// Read at the root it was never found, so every attachment took
/// [`AttachmentScales::default`] (no names): each `lens_flare` attachment
/// drew at scale 1 and each effect attachment started, which lit every
/// parked vehicle (warthog `headlights` effect flares on `fx_headlight`,
/// mongoose `headlights`, banshee `running_lights` and `pod_flare`).
fn attachment_scales(p: &mut dyn TagProvider, tag: &TagRef) -> Vec<AttachmentScales> {
    let Ok(file) = p.read_tag(&tag.group, &tag.path) else { return Vec::new() };
    let Some(object) = blam_sim::geometry::geometry_sampling::object_struct(file.root(), 0) else { return Vec::new() };
    read_attachment_scales(&object)
}

/// Each attachment's scale names (elements with a `type`) of an object
/// definition's `object` struct.
pub fn read_attachment_scales(object: &TagStruct<'_>) -> Vec<AttachmentScales> {
    elements(object, "attachments")
        .iter()
        .filter(|e| tag_ref(e, "type").is_some())
        .map(|e| AttachmentScales { primary: e.read_string_id("primary scale").unwrap_or_default(), secondary: e.read_string_id("secondary scale").unwrap_or_default() })
        .collect()
}

/// A `lens_flare` part of an effect's first event.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectFlarePart {
    pub flare: TagRef,
    /// Its location's `marker name` (empty: the effect's own origin, here the
    /// attachment's marker `[inferred]`).
    pub marker: String,
    /// The event has a duration (`event->duration != 0`), so the flare's age
    /// input runs and its scale takes `1 − falloff(age)`.
    pub lasts: bool,
    /// Its `A scales values:` / `B scales values:` take `type-specific
    /// scale` (`_effect_part_type_scale_bit`): the flare's scale is the
    /// effect's `scale_a` / times its `scale_b`.
    pub scales: [bool; 2],
    /// Its `relative offset` and `relative orientation (yaw, pitch)` on its
    /// location (`effect_get_part_to_node`).
    pub placement: ([f32; 3], f32, f32),
    /// Its effect's `use parent position but world orientation`.
    pub world_oriented: bool,
}

impl EffectFlarePart {
    /// Its place and forward in the world on object `index` of `objects`,
    /// its effect attached at `attachment_marker`, by `rules` (the game's):
    /// laid out as every effect part is in the object's space (its location a
    /// marker, or one of the effect's world vectors, `effect_new_looping`,
    /// halo3.dll 0x18014D0B8; on world axes when world-oriented,
    /// `effect_get_node_matrix` 0x180154CE0; then its own offset and turn),
    /// then put in the world through the object's placement by the shared
    /// rule ([`PartFollow::placed_by`](crate::app::model_preview::common::view::PartFollow::placed_by)).
    /// None when its location finds no marker.
    pub fn world_place(&self, objects: &Halo3LevelObjects, index: usize, attachment_marker: &str, rules: &blam_sim::game::game_rules::SimRules) -> Option<([f32; 3], [f32; 3])> {
        use blam_sim::effects::effects::{ObjectEffect, REPLACE, WORLD_AXES, part_frame, vector_axes};
        use blam_sim::objects::object_markers::MarkerFrame;
        use blam_sim::render::render_view::PartFollow;
        use blam_sim::render::render_view::PlacementTurn;
        use blam_sim::math::bounds::transform_point;
        use blam_sim::math::bounds::transform_vector;
        let effect = ObjectEffect {
            path: String::new(),
            marker: attachment_marker.to_owned(),
            scale_by: String::new(),
            secondary_by: String::new(),
            change_color: None,
            once: false,
            vectors: rules.effect_vectors,
            vectors_at_origin: rules.effect_vectors_at_origin,
            vector_up_in_world: rules.effect_vector_up_in_world,
            offset: 0.0,
        };
        let name = if self.marker.is_empty() || self.marker.eq_ignore_ascii_case(REPLACE) { attachment_marker } else { self.marker.as_str() };
        let to_world = objects.transform(index)?;
        let location = match effect.vector(name) {
            Some(direction) => MarkerFrame { axes: vector_axes(direction), ..MarkerFrame::ORIGIN },
            None => {
                let m = objects.marker_local(index, name)?;
                MarkerFrame { axes: [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]], position: [m[9], m[10], m[11]], ..MarkerFrame::ORIGIN }
            }
        };
        // The level's markers carry no node binds: a world-oriented part keeps
        // its place and the world's axes (`EffectPart::placed`'s unanchored form).
        let (location, follow) = if self.world_oriented {
            (MarkerFrame { axes: WORLD_AXES, ..location }, PartFollow::World { anchor: None })
        } else {
            (location, effect.location_follow(name))
        };
        let (offset, yaw, pitch) = self.placement;
        let part = part_frame(&location, offset, yaw, pitch);
        let (position, forward) = match follow.placed_by(&PlacementTurn::of(&to_world)) {
            Some(placed) => (placed.point(part.position), placed.direction(part.axes[0])),
            None => (part.position, part.axes[0]),
        };
        Some((transform_point(&to_world, position), normalize3(transform_vector(&to_world, forward))))
    }
}

/// The lens flare parts `effect_generate_lens_flares` (Ares
/// `effects.cpp:5882`, `0x180302A20`) creates at the effect's start: a
/// looping effect's first event `[inferred: the event playing at the still's
/// moment, time 0]`, each part whose `type` is a `lens_flare` and whose
/// `location` is valid, but not one `only in first person` (the camera
/// mode `effect_location_get_next_instance` filters by).
pub fn read_effect_flare_parts(root: &TagStruct<'_>) -> Vec<EffectFlarePart> {
    let locations: Vec<String> = elements(root, "locations").iter().map(|l| l.read_string_id("marker name").unwrap_or_default()).collect();
    let world_oriented = blam_sim::effects::effects::ObjectEffect::world_oriented(*root);
    let Some(event) = elements(root, "events").into_iter().next() else { return Vec::new() };
    let lasts = event.read_real_bounds("duration bounds").upper != 0.0;
    elements(&event, "parts")
        .iter()
        .filter_map(|part| {
            let flare = tag_ref(part, "type").filter(is_flare)?;
            if part.read_enum_option("camera mode").is_some_and(|m| m.starts_with("only in first person")) {
                return None;
            }
            let location = usize::try_from(part.read_int_any("location")?).ok()?;
            let marker = locations.get(location)?.clone();
            let scales = ["A scales values:", "B scales values:"].map(|field| has_flag(part, field, "type-specific scale"));
            let placement = blam_sim::effects::effects::read_part_placement(*part);
            Some(EffectFlarePart { flare, marker, lasts, scales, placement, world_oriented })
        })
        .collect()
}

fn effect_flare_parts(p: &mut dyn TagProvider, effect: &TagRef, warnings: &mut Vec<String>) -> Vec<EffectFlarePart> {
    match p.read_tag("effect", &effect.path) {
        Ok(file) => read_effect_flare_parts(&file.root()),
        Err(error) => {
            warnings.push(format!("effect {}: {error}", effect.path));
            Vec::new()
        }
    }
}

/// An effect flare's scale at the still's moment (age 0): 1, times `1 −
/// falloff(0)` when its event lasts (`effect_generate_lens_flares`, the
/// flare's `falloff function` = `effect_falloff_function`).
pub fn effect_flare_scale(falloff: u8, lasts: bool) -> f32 {
    if lasts { 1.0 - transition_function_evaluate(falloff, 0.0) } else { 1.0 }
}

/// An effect flare part's share of its effect's scales
/// (`effect_generate_lens_flares`, Ares `effects.cpp:5916`): 1, `scale_a`
/// where the part's A scales take it, times `scale_b` where its B scales do.
pub fn effect_part_scale(part: &EffectFlarePart, effect: [f32; 2]) -> f32 {
    let mut scale = 1.0;
    if part.scales[0] {
        scale = effect[0];
    }
    if part.scales[1] {
        scale *= effect[1];
    }
    scale
}

/// Every flare: lights' `Lens Flare`s (at the light's position and forward,
/// tinted by its colour at `time`), objects' and skies' `lens_flare`
/// attachments at their markers (skies at the origin, scale 1), and the
/// lens flare parts of the effects objects' attachments start (G-FL). An
/// object attachment's scale functions read the object's functions at rest
/// ([`Halo3LevelObjects::function_at_rest`] at `OBJECT_FUNCTION_TIME`;
/// module doc).
pub fn halo3_flare_sources(level: &Level, objects: &Halo3LevelObjects, lights: &Halo3Lights, time: f32, p: &mut dyn TagProvider) -> Halo3Flares {
    // Only Halo 3 and ODST objects' functions are followed here; Reach's
    // and Halo 4's (which share this walk) keep the old rule: a named scale
    // is off, and an effect's flares take no scale.
    let rest = matches!(p.game(), blam_tags::game::GameId::Halo3 | blam_tags::game::GameId::Halo3Odst);
    let at_rest = |object: usize, name: &str| if rest { objects.function_at_rest(object, name, OBJECT_FUNCTION_TIME) } else { (0.0, false) };
    flare_sources_with(level, objects, lights, time, p, rest, &at_rest)
}

/// [`halo3_flare_sources`] with `value(object, name)` as
/// `object_get_function_value` (the value and whether it is active), and
/// `scaled` whether a started effect's flares take its scales.
fn flare_sources_with(
    level: &Level,
    objects: &Halo3LevelObjects,
    lights: &Halo3Lights,
    time: f32,
    p: &mut dyn TagProvider,
    scaled: bool,
    value: &dyn Fn(usize, &str) -> (f32, bool),
) -> Halo3Flares {
    let mut table = FlareTable::default();
    let mut out = Halo3Flares::default();
    let sim = &crate::app::model_preview::load::rules(Some(p.game())).sim;
    for (index, light) in lights.lights.iter().enumerate() {
        let Some(flare) = &lights.tags[light.tag as usize].lens_flare else { continue };
        let Some(tag) = table.get(p, &flare.path, &mut out.warnings) else { continue };
        out.sources.push(FlareSource {
            owner: FlareOwner::Light(index as u32),
            tag,
            position: light.position,
            forward: light.forward,
            tint: lights.color(light, time),
            scale: 1.0,
        });
    }
    let mut scales: HashMap<u32, Vec<AttachmentScales>> = HashMap::new();
    let mut effects: HashMap<String, Vec<EffectFlarePart>> = HashMap::new();
    for (object_index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(object_index) else { continue };
        let Some(definition_index) = object.definition else { continue };
        let named = scales
            .entry(definition_index)
            .or_insert_with(|| {
                let named = attachment_scales(p, &definition.tag);
                if named.len() != definition.attachments.len() {
                    out.warnings.push(format!("{}: {} attachment scales read for {} attachments", definition.tag.path, named.len(), definition.attachments.len()));
                }
                named
            })
            .clone();
        let at_rest = |name: &str| value(object_index, name);
        for (attachment_index, attachment) in definition.attachments.iter().enumerate() {
            // `render_object` (Ares `render_objects.cpp:1805-1835`): the
            // flare's scale is its primary × secondary scale function at
            // rest (an inactive one 0), created only above 0; an effect starts
            // when its primary scale is empty or active (`attachments_update`).
            // An attachment whose names did not read keeps the primary scale
            // B-7 read, so it is never taken for unscaled.
            let scales_of = named
                .get(attachment_index)
                .cloned()
                .unwrap_or_else(|| AttachmentScales { primary: attachment.primary_scale.clone(), secondary: String::new() });
            if is_flare(&attachment.kind) {
                let scale = scales_of.flare_scale(at_rest);
                if scale <= 0.0 {
                    continue;
                }
                let Some(at) = objects.marker_frame(object_index, &attachment.marker) else { continue };
                let Some(tag) = table.get(p, &attachment.kind.path, &mut out.warnings) else { continue };
                out.sources.push(FlareSource {
                    owner: FlareOwner::Object { object: object_index as u32, attachment: attachment_index as u32 },
                    tag,
                    position: [at[9], at[10], at[11]],
                    forward: normalize3([at[0], at[1], at[2]]),
                    tint: attachment.change_color.and_then(|c| object.change_colors.get(c).copied()).unwrap_or([1.0; 3]),
                    scale,
                });
            } else if attachment.kind.group == "effect" && scales_of.effect_starts(at_rest) {
                let effect_scales = if scaled { scales_of.effect_scales(at_rest) } else { [1.0; 2] };
                let parts = effects.entry(attachment.kind.path.to_ascii_lowercase()).or_insert_with(|| effect_flare_parts(p, &attachment.kind, &mut out.warnings)).clone();
                for (part_index, part) in parts.iter().enumerate() {
                    let Some((position, forward)) = part.world_place(objects, object_index, &attachment.marker, sim) else { continue };
                    let Some(tag) = table.get(p, &part.flare.path, &mut out.warnings) else { continue };
                    let falloff = table.tags[tag as usize].falloff;
                    let scale = effect_part_scale(part, effect_scales) * effect_flare_scale(falloff, part.lasts);
                    if scale <= 0.0 {
                        continue;
                    }
                    out.sources.push(FlareSource {
                        owner: FlareOwner::Effect { object: object_index as u32, attachment: attachment_index as u32, part: part_index as u32 },
                        tag,
                        position,
                        forward,
                        tint: [1.0; 3],
                        scale,
                    });
                }
            }
        }
    }
    sky_flare_sources(level, &mut table, &mut out, p);
    out.tags = table.tags;
    out
}

/// A `lens_flare` part of a projectile's own effect (PROJ): its projectiles
/// are fired by an effect part of placed object `object`
/// ([`LevelFlights`]), and the flare rides each one while its effect runs.
pub struct ProjectileFlare {
    pub object: u32,
    pub part: u32,
    pub flare: String,
    pub flights: Arc<LevelFlights>,
    /// The projectile's effect's events, and the flare part's.
    pub times: Arc<blam_sim::effects::effects::EffectTimes>,
    pub event: usize,
}

/// Where a projectile's flare is each frame ([`InstanceMotion`]): on the
/// flight its slot shows (every `slots`-th from `slot`), at the scale
/// `effect_generate_lens_flares` gives an effect flare each frame (MCC
/// halo3.dll 0x1801536D8, Ares `effects.cpp:5894-5944`): every event not
/// stopped (event flags bit 1) draws its flares, scaled `1 − falloff(age)`
/// with `age = event->time / event->duration`. `effect_start_event`
/// (0x180152D54) runs an event's delay as a phase of its own, `time` from 0
/// over `duration` = the delay, so a flare draws through the delay too,
/// falling off over it, then again over the event's duration. Nowhere
/// while no flight of its slot flies.
struct ProjectileFlareMotion {
    flights: Arc<LevelFlights>,
    slot: usize,
    slots: usize,
    times: Arc<blam_sim::effects::effects::EffectTimes>,
    event: usize,
    falloff: u8,
}

impl InstanceMotion for ProjectileFlareMotion {
    fn transform_at(&self, time: f32) -> Option<[f32; 12]> {
        // The scene's view time is the moment's; the level's clock is the
        // still's plus it (`advance_level`).
        let clock = blam_sim::game::game_time::STILL_TIME + time;
        let (fired, place) = self.flights.slot_at(clock, self.slot, self.slots)?;
        let since = clock - fired;
        let scale = match self.times.delay_progress(self.event, since) {
            Some(age) => 1.0 - transition_function_evaluate(self.falloff, age),
            None => {
                let age = self.times.age(self.event, since)?;
                if self.times.duration(self.event).is_some_and(|duration| duration > 0.0) {
                    1.0 - transition_function_evaluate(self.falloff, age)
                } else {
                    1.0
                }
            }
        };
        if scale <= 0.0 {
            return None;
        }
        let mut transform = place;
        transform[..9].iter_mut().for_each(|axis| *axis *= scale);
        Some(transform)
    }
}

/// Each slot of each of `parts` as a flare source of `flares` (owner
/// [`FlareOwner::Projectile`], placed where its projectiles are fired), and
/// the motion that carries its quad: the source's index and its
/// [`InstanceMotion`], for the compose to hang on the quad's instance.
pub fn add_projectile_flares(flares: &mut Halo3Flares, parts: &[ProjectileFlare], p: &mut dyn TagProvider) -> Vec<(u32, Arc<dyn InstanceMotion>)> {
    let mut moving = Vec::new();
    for flare in parts {
        let tag = match flares.tags.iter().position(|tag| tag.path.eq_ignore_ascii_case(&flare.flare)) {
            Some(known) => known as u32,
            None => match p.read_tag("lens_flare", &flare.flare) {
                Ok(file) => {
                    flares.tags.push(Halo3FlareTag::read(&flare.flare, &file.root()));
                    (flares.tags.len() - 1) as u32
                }
                Err(error) => {
                    flares.warnings.push(format!("lens flare {}: {error:?}", flare.flare));
                    continue;
                }
            },
        };
        let falloff = flares.tags[tag as usize].falloff;
        let slots = crate::app::model_preview::next::effects::systems::SetFlight::slots_for(&flare.flights.part);
        for slot in 0..slots {
            moving.push((flares.sources.len() as u32, Arc::new(ProjectileFlareMotion {
                flights: Arc::clone(&flare.flights),
                slot,
                slots,
                times: Arc::clone(&flare.times),
                event: flare.event,
                falloff,
            }) as Arc<dyn InstanceMotion>));
            flares.sources.push(FlareSource {
                owner: FlareOwner::Projectile { object: flare.object, part: flare.part, slot: slot as u32 },
                tag,
                position: flare.flights.origin(),
                forward: [0.0, 0.0, 1.0],
                tint: [1.0; 3],
                scale: 1.0,
            });
        }
    }
    moving
}

/// The skies' `lens_flare` attachments at their markers, a sky object at
/// the origin with scale 1 (`create_sky_object`). A sky need not have one:
/// riverworld's sun is its sky model's own geometry (`sundisk`, `sun_ring`,
/// `sun_lines`, `sun_halves`), and of the kit's Halo 3 skies only
/// `s3d_powerhouse`'s `sky_settlement` hangs a flare (`sun_flare`).
fn sky_flare_sources(level: &Level, table: &mut FlareTable, out: &mut Halo3Flares, p: &mut dyn TagProvider) {
    for (sky_index, sky) in level.scenario.skies.iter().enumerate() {
        let Some(r) = &sky.sky else { continue };
        let Some((definition, model)) = halo3_object_definition(p, r, &mut out.warnings) else { continue };
        // The variant an unnamed sky object takes (`model_find_variant_by_name`:
        // the default, else the first): its regions decide which markers exist.
        let variant = definition.variant_index("").and_then(|i| definition.variants.get(i));
        let regions = model.as_ref().map(|m| m.region_mask(variant)).unwrap_or_default();
        for (attachment_index, attachment) in definition.attachments.iter().enumerate() {
            if !is_flare(&attachment.kind) {
                continue;
            }
            let at = match &model {
                Some(m) => m.marker(&attachment.marker, &regions),
                None => attachment.marker.is_empty().then_some(IDENTITY_TRANSFORM),
            };
            let Some(at) = at.map(|local| compose(&IDENTITY_TRANSFORM, &local)) else { continue };
            let Some(tag) = table.get(p, &attachment.kind.path, &mut out.warnings) else { continue };
            out.sources.push(FlareSource {
                owner: FlareOwner::Sky { sky: sky_index as u32, attachment: attachment_index as u32 },
                tag,
                position: [at[9], at[10], at[11]],
                forward: normalize3([at[0], at[1], at[2]]),
                tint: [1.0; 3],
                scale: 1.0,
            });
        }
    }
}

/// One flare's occlusion patch on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg(test)]
pub struct FlareProbe {
    /// The source's index in [`Halo3Flares::sources`].
    pub source: u32,
    /// The patch centre, pixels from the target's top-left corner.
    pub center: [f32; 2],
    /// Half its width and height, pixels.
    pub half: [f32; 2],
    /// The patch's depth as the depth buffer holds it (reversed: 1 near).
    pub depth: f32,
}

/// Where world point `p` lands in `view`'s target: pixels from the top-left
/// and buffer depth, or none behind the eye. The renderer's shaders keep
/// OpenGL's clip space and append `y = −y` (B-2), so row = (ndc y + 1) / 2 ×
/// height; depth is `z / w` (direct) or `(z / w + 1) / 2` (the GL form).
#[cfg(test)]
pub fn project(view: &View, p: [f32; 3]) -> Option<([f32; 2], f32)> {
    crate::app::model_preview::next::effects::flare_occlusion::project(view, p)
}

/// The patch of every flare that tests occlusion and is in front of the eye
/// (`lens_flare_render_occlusion`): its centre pushed `occlusion offset
/// distance` along its direction, its radius the drawn one (× distance
/// where the reflection asks) × the inner share, as a square on screen.
#[cfg(test)]
pub fn flare_probes(flares: &Halo3Flares, view: &View) -> Vec<FlareProbe> {
    let mut out = Vec::new();
    for (index, source) in flares.sources.iter().enumerate().take(MAX_FLARES) {
        let tag = &flares.tags[source.tag as usize];
        if !tag.tests_occlusion {
            continue;
        }
        let to_eye: [f32; 3] = std::array::from_fn(|i| view.position[i] - source.position[i]);
        let offset = match tag.offset_direction {
            FlareOffset::TowardViewer => normalize3(to_eye),
            FlareOffset::MarkerForward => source.forward,
            FlareOffset::None => [0.0; 3],
        };
        let center: [f32; 3] = std::array::from_fn(|i| source.position[i] + offset[i] * tag.occlusion_offset);
        let distance = dot3(view.forward, std::array::from_fn(|i| center[i] - view.position[i]));
        if distance <= 0.0 {
            continue;
        }
        let mut radius = tag.radius_at(source.scale);
        if tag.radius_by_distance {
            radius *= distance;
        }
        radius *= tag.inner_share;
        let Some((pixel, depth)) = project(view, center) else { continue };
        let half = (view.sphere_pixels(&BoundingSphere { center, radius }) * 0.5).max(0.5);
        out.push(FlareProbe { source: index as u32, center: pixel, half: [half; 2], depth });
    }
    out
}

/// What `lens_flares_render` makes of a resolved fraction: 0 at or under
/// 0.05 when tested, else through the falloff transition; a flare that does
/// not test is whole.
#[cfg(test)]
pub fn flare_visibility(tag: &Halo3FlareTag, fraction: Option<f32>) -> f32 {
    if !tag.tests_occlusion {
        return transition_function_evaluate(tag.falloff, 1.0);
    }
    let fraction = fraction.unwrap_or(0.0);
    if fraction <= MINIMUM_VISIBLE {
        return 0.0;
    }
    transition_function_evaluate(tag.falloff, fraction)
}

/// The standalone resolve's source: one fragment per probe over a
/// `count` × 1 viewport, the shared taps ([`flare_taps_wgsl`]).
#[cfg(test)]
fn resolve_wgsl() -> String {
    format!(
        r"
struct Params {{ header: vec4<u32>, flares: array<vec4<f32>, 512> }}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}}

@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    let index = u32(at.x);
    if (index >= params.header.y) {{ return vec4<f32>(0.0, 0.0, 0.0, 0.0); }}
    let rect = params.flares[index * 2u];
    let depth = params.flares[index * 2u + 1u].x;
    let taps = flare_occlusion_taps(rect.xy, rect.zw, depth, params.header.x);
    return vec4<f32>(flare_occlusion_visible(taps), taps.y / taps.z, taps.x, 1.0);
}}
{taps}",
        taps = flare_taps_wgsl("scene_depth", true)
    )
}

/// The occlusion resolve: a pipeline and its target.
#[cfg(test)]
pub struct FlareResolve {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    /// `MAX_FLARES` × 1, [`RESOLVE_FORMAT`].
    pub target: GpuTexture,
}

/// Bytes of the resolve's uniform block: a header and two vectors a flare.
#[cfg(test)]
const PARAMS_BYTES: u64 = 16 + (MAX_FLARES as u64) * 32;

#[cfg(test)]
impl FlareResolve {
    #[cfg(test)]
    pub fn new(gpu: &Gpu) -> Result<Self, String> {
        with_error_scope(gpu, || {
            let device = &gpu.device;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("flare occlusion resolve"),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(resolve_wgsl())),
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flare occlusion resolve"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flare occlusion resolve"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flare occlusion resolve"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: RESOLVE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            let params = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flare occlusion resolve"),
                size: PARAMS_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let size = wgpu::Extent3d { width: MAX_FLARES as u32, height: 1, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("flare occlusion"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: RESOLVE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let target = GpuTexture { texture, view, format: RESOLVE_FORMAT, size: [MAX_FLARES as u32, 1, 1], mips: 1 };
            Self { pipeline, layout, params, target }
        })
        .map_err(|error| error.to_string())
    }

    /// A view of `depth`'s depth aspect, as the resolve binds it.
    #[cfg(test)]
    pub fn depth_view(depth: &wgpu::Texture) -> wgpu::TextureView {
        depth.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() })
    }

    /// Record the resolve of `probes` (at most [`MAX_FLARES`]) against
    /// `depth` into [`Self::target`]: texel `i` is probe `i`'s (fraction,
    /// share of taps on screen, passed taps, 1). Run it after the opaque
    /// depth is final; the flares' own pass then `textureLoad`s its texel
    /// in the same frame.
    #[cfg(test)]
    pub fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, probes: &[FlareProbe]) {
        let count = probes.len().min(MAX_FLARES);
        let mut words: Vec<u32> = vec![0; (PARAMS_BYTES / 4) as usize];
        words[0] = RESOLVE_TAPS;
        words[1] = count as u32;
        for (i, probe) in probes.iter().take(count).enumerate() {
            let at = 4 + i * 8;
            for (k, v) in [probe.center[0], probe.center[1], probe.half[0], probe.half[1], probe.depth].into_iter().enumerate() {
                words[at + k] = v.to_bits();
            }
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 0, &bytes);
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flare occlusion resolve"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flare occlusion resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_viewport(0.0, 0.0, count as f32, 1.0, 0.0, 1.0);
            pass.draw(0..3, 0..1);
        }
    }
}

// ---------------------------------------------------------------------------
// GPU: flares in the level frame (round 2)
//
// Two stages after the transparents, both drawing a quad per flare source
// ([`FLARE`]; the source's index in the pick id, its position, forward and
// scale in the instance transform):
//
// 1. the resolve ([`FLARE_RESOLVE`]): each quad covers texel `index` of the
//    256 × 1 occlusion target and writes (fraction, share on screen, passed
//    taps, 1) from 16 × 16 taps of the scene depth over its patch: what
//    [`FlareResolve`] does, inside the frame;
// 2. the draw ([`FLARE_DRAW`]): reflection 0 as a camera-facing quad of the
//    drawn radius at the flare, its visibility read back from that texel
//    in the vertex stage (0 at or under 0.05 when tested, else through the
//    falloff transition, sampled at 17 points), shaded by
//    `lens_flare.hlsl`'s pixel rule (`pow(c, power)·c` legacy or
//    `pow(c.g, power)`, × `1 − modulation`, plus `c·tint`; × brightness ×
//    exposure), added into the first lit target.
//
// Not done: reflections past the first, their screen-axis offsets and
// rotation (`flare_scale`/`center_rotation` were not reduced), the light
// colour tint, fades by distance and angle.

use super::level_frame::{Halo3Layer, Halo3Slot, constant_texture};
use super::shadows::{DRAW_HEADER_WGSL, Halo3LightingRig, RECORDS_WGSL, RigTargets, block, wgsl_stage};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
use blam_sim::math::bounds::Aabb;
use crate::app::model_preview::next::scene::DrawableTags;
use crate::app::model_preview::next::scene::EntryName;
use crate::app::model_preview::next::scene::FadeRange;
use crate::app::model_preview::next::scene::Instance;
use crate::app::model_preview::next::scene::InstanceLighting;
use crate::app::model_preview::next::scene::MaterialEntry;
use crate::app::model_preview::next::scene::MaterialId;
use crate::app::model_preview::next::scene::MaterialPasses;
use crate::app::model_preview::next::scene::MeshDesc;
use crate::app::model_preview::next::scene::MeshEntry;
use crate::app::model_preview::next::scene::MeshId;
use crate::app::model_preview::next::scene::MeshPart;
use crate::app::model_preview::next::scene::PartKind;
use crate::app::model_preview::next::scene::PassRef;
use crate::app::model_preview::next::scene::PickId;
use crate::app::model_preview::next::scene::VertexKind;
use crate::app::model_preview::next::scene::VertexLayout;
use crate::app::model_preview::next::stages::{ClearValues, StageDesc, TargetRef};

/// Flare quads, drawn only by the flare stages.
pub const FLARE: DrawableTags = DrawableTags::FLARE;
/// The occlusion resolve, into the occlusion target.
pub const FLARE_RESOLVE: EntryName = EntryName("halo3_flare_resolve");
/// Reflection 0, added into the lit target.
pub const FLARE_DRAW: EntryName = EntryName("halo3_flare_draw");

fn flare_block_wgsl() -> String {
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    // x, y: radius bounds; z: occlusion offset distance; w: inner share.
    shape: vec4<f32>,
    // x: offset (0 toward the viewer, 1 marker forward, 2 none); y: radius
    // by distance; z: tests occlusion; w: legacy H3 flares.
    modes: vec4<f32>,
    // Reflection colour; w: brightness.
    color: vec4<f32>,
    // x: 1 − modulation factor; y: tint power.
    modulation: vec4<f32>,
    // The falloff transition at 0, 1/16, ..., 1.
    falloff: array<vec4<f32>, 5>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
"
    )
}

/// What every flare shader reads of its record.
const FLARE_RECORD_WGSL: &str = r"
fn flare_index(r: Record) -> u32 {
    return r.ids.w & 0x0fffffffu;
}

fn flare_center(r: Record) -> vec3<f32> {
    return vec3<f32>(r.row0.w, r.row1.w, r.row2.w);
}

fn flare_axis(r: Record) -> vec3<f32> {
    return vec3<f32>(r.row0.x, r.row1.x, r.row2.x);
}

fn drawn_radius(scale: f32, w: f32) -> f32 {
    var radius = (draw.shape.y - draw.shape.x) * scale + draw.shape.x;
    if (draw.modes.y > 0.5) {
        radius = radius * w;
    }
    return radius;
}
";

/// The resolve's source.
pub fn flare_resolve_source() -> String {
    format!(
        r"{block}@group(1) @binding(0) var zbuffer: texture_2d<f32>;
{RECORDS_WGSL}{FLARE_RECORD_WGSL}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) center: vec3<f32>,
    @location(1) @interpolate(flat) forward: vec3<f32>,
    @location(2) @interpolate(flat) scale: f32,
}};

@vertex
fn vs_resolve(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    let r = records[i];
    let index = f32(flare_index(r));
    let axis = flare_axis(r);
    var out: VsOut;
    out.clip = vec4<f32>((index + position.x * 0.5 + 0.5) / {count}.0 * 2.0 - 1.0, position.y, 0.0, 1.0);
    out.center = flare_center(r);
    out.scale = length(axis);
    out.forward = axis / max(out.scale, 1e-6);
    return out;
}}

@fragment
fn fs_resolve(i: VsOut) -> @location(0) vec4<f32> {{
    var dir = vec3<f32>(0.0);
    if (draw.modes.x < 0.5) {{
        dir = normalize(draw.eye.xyz - i.center);
    }} else if (draw.modes.x < 1.5) {{
        dir = i.forward;
    }}
    let c = i.center + dir * draw.shape.z;
    let clip = draw.view_proj * vec4<f32>(c, 1.0);
    if (clip.w <= 1e-6) {{
        return vec4<f32>(0.0);
    }}
    // A negative share is Reach's occlusion box (`lens_flare_render_internal`,
    // X 0x826A8CE0): from the inner share toward the whole flare as its
    // on-screen width + height falls under 600 px.
    var share = draw.shape.w;
    let full = drawn_radius(i.scale, clip.w);
    if (share < 0.0) {{
        let row_x = vec3<f32>(draw.view_proj[0].x, draw.view_proj[1].x, draw.view_proj[2].x);
        let row_y0 = vec3<f32>(draw.view_proj[0].y, draw.view_proj[1].y, draw.view_proj[2].y);
        let pixels = full * (length(row_x) * draw.params.y + length(row_y0) * draw.params.z) / clip.w;
        share = -share + (1.0 + share) * (1.0 - clamp(pixels / 600.0, 0.0, 1.0));
    }}
    let radius = full * share;
    let row_y = vec3<f32>(draw.view_proj[0].y, draw.view_proj[1].y, draw.view_proj[2].y);
    let extent = max(radius * length(row_y) * draw.params.z * 0.5 / clip.w, 0.5);
    let ndc = clip.xyz / clip.w;
    var depth = ndc.z;
    if (draw.params.x > 0.5) {{
        depth = ndc.z * 0.5 + 0.5;
    }}
    let center = vec2<f32>((ndc.x + 1.0) * 0.5 * draw.params.y, (ndc.y + 1.0) * 0.5 * draw.params.z);
    // Ares' share: passed pixels over the whole area (`expected_pixel_count`
    // is the unclipped rectangle), so an off-screen tap counts as hidden.
    let taps = flare_occlusion_taps(center, vec2<f32>(extent), depth, {taps}u);
    return vec4<f32>(flare_occlusion_visible(taps), taps.y / taps.z, taps.x, 1.0);
}}
{shared}",
        block = flare_block_wgsl(),
        count = MAX_FLARES,
        taps = RESOLVE_TAPS,
        shared = flare_taps_wgsl("zbuffer", false),
    )
}

/// The draw's source.
pub fn flare_draw_source() -> String {
    format!(
        r"{block}@group(1) @binding(0) var bitmap: texture_2d<f32>;
@group(1) @binding(1) var bitmap_sampler: sampler;
@group(1) @binding(2) var occlusion: texture_2d<f32>;
{RECORDS_WGSL}{FLARE_RECORD_WGSL}
fn falloff_at(k: u32) -> f32 {{
    return draw.falloff[k / 4u][k % 4u];
}}

fn falloff(x: f32) -> f32 {{
    let t = clamp(x, 0.0, 1.0) * 16.0;
    let k = u32(floor(t));
    return mix(falloff_at(k), falloff_at(min(k + 1u, 16u)), t - floor(t));
}}

struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) visible: f32,
}};

@vertex
fn vs_draw(@location(0) position: vec3<f32>, @location(2) uv: vec2<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    let r = records[i];
    let index = flare_index(r);
    let clip = draw.view_proj * vec4<f32>(flare_center(r), 1.0);
    var out: VsOut;
    out.uv = uv;
    out.visible = 0.0;
    out.clip = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    if (clip.w <= 1e-6 || index >= {count}u) {{
        return out;
    }}
    var fraction = 1.0;
    if (draw.modes.z > 0.5) {{
        fraction = textureLoad(occlusion, vec2<i32>(i32(index), 0), 0).r;
    }}
    if (draw.modes.z > 0.5 && fraction <= {minimum}) {{
        return out;
    }}
    out.visible = falloff(fraction);
    let radius = drawn_radius(length(flare_axis(r)), clip.w);
    let row_x = vec3<f32>(draw.view_proj[0].x, draw.view_proj[1].x, draw.view_proj[2].x);
    let row_y = vec3<f32>(draw.view_proj[0].y, draw.view_proj[1].y, draw.view_proj[2].y);
    let extent = vec2<f32>(radius * length(row_x), radius * length(row_y)) / clip.w;
    let ndc = clip.xy / clip.w + position.xy * extent;
    out.clip = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    return out;
}}

@fragment
fn fs_draw(i: VsOut) -> @location(0) vec4<f32> {{
    let c = textureSampleLevel(bitmap, bitmap_sampler, i.uv, 0.0);
    let power = vec4<f32>(draw.modulation.y);
    var nth = pow(c.gggg, power);
    if (draw.modes.w > 0.5) {{
        nth = pow(c, power) * c;
    }}
    let tint = vec4<f32>(draw.color.rgb, 1.0);
    let color = nth * draw.modulation.x + c * tint;
    let brightness = draw.color.w * draw.eye.w * i.visible;
    return vec4<f32>(color.rgb * brightness, 0.0);
}}
",
        block = flare_block_wgsl(),
        count = MAX_FLARES,
        minimum = MINIMUM_VISIBLE,
    )
}

/// The quad: (±1, ±1, 0) with texture coordinates, position at location 0
/// and the coordinates at location 2 (TEXCOORD0's).
pub fn flare_quad(material: MaterialId) -> MeshDesc {
    let corners = [([-1.0f32, -1.0], [0.0f32, 1.0]), ([1.0, -1.0], [1.0, 1.0]), ([1.0, 1.0], [1.0, 0.0]), ([-1.0, 1.0], [0.0, 0.0])];
    let vertices: Vec<u8> = corners.iter().flat_map(|(p, uv)| [p[0], p[1], 0.0, uv[0], uv[1]]).flat_map(|v| v.to_le_bytes()).collect();
    MeshDesc {
        layout: flare_layout(),
        vertices: std::sync::Arc::from(vertices),
        indices: std::sync::Arc::from(vec![0u32, 1, 2, 0, 2, 3]),
        parts: vec![MeshPart { index_start: 0, index_count: 6, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb { min: [-1.0, -1.0, 0.0], max: [1.0, 1.0, 0.0] },
    }
}

fn flare_layout() -> VertexLayout {
    VertexLayout {
        stride: 20,
        attributes: vec![
            VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 },
            VertexAttribute { location: 2, format: VertexFormat::Float32x2, offset: 12 },
        ],
    }
}

/// One flare tag's passes.
pub struct FlareMaterial {
    uniforms: Vec<u8>,
    bitmap: MaterialTexture,
    targets: RigTargets,
    resolve: (ShaderStage, ShaderStage),
    draw: (ShaderStage, ShaderStage),
}

impl FlareMaterial {
    /// The block both passes read: shape, modes, colour, modulation and the
    /// falloff transition at 17 points.
    pub fn uniforms_of(tag: &Halo3FlareTag) -> Vec<u8> {
        let mode = match tag.offset_direction {
            FlareOffset::TowardViewer => 0.0,
            FlareOffset::MarkerForward => 1.0,
            FlareOffset::None => 2.0,
        };
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        let brightness = tag.brightness[1].clamp(0.0, 1.0);
        let mut values = vec![tag.radius[0], tag.radius[1], tag.occlusion_offset, tag.inner_share];
        values.extend([mode, flag(tag.radius_by_distance), flag(tag.tests_occlusion), flag(tag.legacy)]);
        values.extend([tag.color[0], tag.color[1], tag.color[2], brightness]);
        values.extend([1.0 - tag.modulation, tag.tint_power, 0.0, 0.0]);
        values.extend((0..20).map(|k| if k <= 16 { transition_function_evaluate(tag.falloff, k as f32 / 16.0) } else { 0.0 }));
        block(&values)
    }
}

impl MaterialPasses for FlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let (stages, state) = if entry == FLARE_RESOLVE {
            let mut state = PassState { depth_write: false, cull: CullKey::NONE, ..PassState::opaque() };
            state.write_mask[1..].fill(0);
            (&self.resolve, state)
        } else if entry == FLARE_DRAW {
            let mut state = PassState { depth_write: false, cull: CullKey::NONE, ..PassState::blended(BlendKey::additive()) };
            state.write_mask[1..].fill(0);
            (&self.draw, state)
        } else {
            return None;
        };
        Some(PassRef { vertex: stages.0.id(), fragment: Some(stages.1.id()), layout: flare_layout().id(), interface: None, state })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.resolve.0, &self.resolve.1, &self.draw.0, &self.draw.1].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let point = SamplerState::point_clamp();
        if entry == FLARE_RESOLVE {
            vec![MaterialTexture::frame(self.targets.depth, point)]
        } else {
            vec![self.bitmap.clone(), MaterialTexture::frame(self.targets.flare_occlusion(), point)]
        }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        self.uniforms.clone()
    }
}

/// Add a quad per flare source (at most [`MAX_FLARES`]) to the rig's layer,
/// with a material per flare tag.
pub(super) fn add_flare_quads(rig: &mut Halo3LightingRig, layer: &mut Halo3Layer, flares: &Halo3Flares, source: &crate::core::source::TagSource) {
    let resolve: std::sync::Arc<str> = std::sync::Arc::from(flare_resolve_source());
    let draw: std::sync::Arc<str> = std::sync::Arc::from(flare_draw_source());
    let quad = flare_quad(MaterialId(0));
    let clamp = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], ..SamplerState::wrap() };
    let mut meshes: Vec<Option<u32>> = vec![None; flares.tags.len()];
    for (index, s) in flares.sources.iter().enumerate().take(MAX_FLARES) {
        let Some(tag) = flares.tags.get(s.tag as usize) else { continue };
        let mesh = *meshes[s.tag as usize].get_or_insert_with(|| {
            let bitmap = match &tag.bitmap {
                Some(path) => super::level_frame::BitmapSource {
                    source: source.clone(),
                    path: path.clone(),
                    image: tag.bitmap_index,
                    kind: crate::core::shader_interface::TextureKind::D2,
                }
                .texture(clamp),
                None => constant_texture(crate::core::shader_interface::TextureKind::D2, [255; 4]),
            };
            layer.materials.push(MaterialEntry {
                passes: std::sync::Arc::new(FlareMaterial {
                    uniforms: FlareMaterial::uniforms_of(tag),
                    bitmap,
                    targets: rig.targets.clone(),
                    resolve: (wgsl_stage("halo3 flare resolve", &resolve, "vs_resolve"), wgsl_stage("halo3 flare resolve", &resolve, "fs_resolve")),
                    draw: (wgsl_stage("halo3 flare draw", &draw, "vs_draw"), wgsl_stage("halo3 flare draw", &draw, "fs_draw")),
                }),
            });
            let mut desc = quad.clone();
            desc.parts[0].material = MaterialId((layer.materials.len() - 1) as u32);
            layer.meshes.push(MeshEntry { desc });
            (layer.meshes.len() - 1) as u32
        });
        let k = s.scale.max(1e-6);
        let f = normalize3(s.forward);
        let f = if dot3(f, f) > 0.5 { f } else { [1.0, 0.0, 0.0] };
        let side = if f[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
        let l = normalize3(super::objects::cross3(side, f));
        let u = super::objects::cross3(f, l);
        let p = s.position;
        layer.instances.push(Instance {
            mesh: MeshId(mesh),
            transform: [f[0] * k, f[1] * k, f[2] * k, l[0] * k, l[1] * k, l[2] * k, u[0] * k, u[1] * k, u[2] * k, p[0], p[1], p[2]],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: FLARE,
            pick: PickId::new(10, index as u32),
        });
        rig.flare_quads.push((layer.instances.len() - 1) as u32);
    }
    rig.stats.flares = rig.flare_quads.len();
}

/// This frame's flare stages: the resolve into the occlusion target, then
/// the draw.
pub(super) fn flare_stages(rig: &Halo3LightingRig, instance_base: u32, view: &View) -> Vec<(Halo3Slot, StageDesc)> {
    if rig.flare_quads.is_empty() {
        return Vec::new();
    }
    let visible: Vec<(u32, f32)> = rig.flare_quads.iter().map(|&local| (instance_base + local, 1.0)).collect();
    let mut resolve = rig.volume_stage("halo3 flare resolve", (FLARE, FLARE_RESOLVE), view, visible.clone(), vec![rig.targets.flare_occlusion()]);
    resolve.clear = Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None });
    let lit = rig.targets.lit.first().copied().unwrap_or(TargetRef::Hdr);
    let draw = rig.volume_stage("halo3 flare draw", (FLARE, FLARE_DRAW), view, visible, vec![lit]);
    vec![(Halo3Slot::AfterTransparents, resolve), (Halo3Slot::AfterTransparents, draw)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::readback::read_back;
    use crate::app::model_preview::next::harness::device::gpu_for;
    use blam_tags::math::RealPoint3d;

    fn tag() -> Halo3FlareTag {
        Halo3FlareTag {
            path: "f".into(),
            tests_occlusion: true,
            first_person_only: false,
            falloff: 0,
            occlusion_offset: 0.0,
            offset_direction: FlareOffset::TowardViewer,
            inner_share: 1.0,
            radius: [1.0, 1.0],
            radius_by_distance: false,
            bitmap: None,
            bitmap_index: 0,
            color: [1.0; 3],
            modulation: 0.0,
            tint_power: 4.0,
            brightness: [1.0; 2],
            legacy: false,
        }
    }

    #[test]
    fn a_flare_projects_where_the_view_puts_it() {
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([200, 100]);
        let (pixel, depth) = project(&view, [10.0, 0.0, 0.0]).expect("in front");
        assert!((pixel[0] - 100.0).abs() < 1e-3 && (pixel[1] - 50.0).abs() < 1e-3, "{pixel:?}");
        assert!((0.0..1.0).contains(&depth));
        let (nearer, near_depth) = project(&view, [5.0, 0.0, 0.0]).unwrap();
        assert!(near_depth > depth, "reversed: nearer is deeper in the buffer");
        assert_eq!(nearer, pixel);
        assert!(project(&view, [-10.0, 0.0, 0.0]).is_none(), "behind the eye");
        let flares = Halo3Flares {
            tags: vec![tag(), Halo3FlareTag { inner_share: 0.25, ..tag() }, Halo3FlareTag { tests_occlusion: false, ..tag() }],
            sources: (0..3)
                .map(|t| FlareSource { owner: FlareOwner::Light(t), tag: t, position: [10.0, 0.0, 0.0], forward: [1.0, 0.0, 0.0], tint: [1.0; 3], scale: 1.0 })
                .collect(),
            warnings: Vec::new(),
        };
        let probes = flare_probes(&flares, &view);
        assert_eq!(probes.len(), 2, "a flare with no occlusion test has no patch");
        assert!((probes[0].half[0] - 4.0 * probes[1].half[0]).abs() < 1e-3, "the inner share shrinks the patch");
        assert_eq!(flare_visibility(&flares.tags[2], None), 1.0);
        assert_eq!(flare_visibility(&flares.tags[0], Some(0.05)), 0.0, "0.05 or less is not drawn");
        assert!((flare_visibility(&flares.tags[0], Some(0.5)) - 0.5).abs() < 1e-6, "linear falloff");
    }

    /// An effect flare at the still's moment: whole when its event has no
    /// duration; `1 − falloff(0)` when it lasts: linear gives 1, `one`
    /// (function 6, the table's row reads 255 at 0) gives 0, so that flare
    /// is not created (the control that the falloff is read).
    #[test]
    fn effect_flares_follow_the_engine() {
        assert_eq!(effect_flare_scale(0, false), 1.0);
        assert_eq!(effect_flare_scale(0, true), 1.0);
        assert_eq!(effect_flare_scale(6, true), 0.0);
        for f in 0..8u8 {
            assert_eq!(effect_flare_scale(f, false), 1.0, "no duration: no age input");
        }
    }

    /// `render_object`'s flare scale (Ares `render_objects.cpp:1805-1835`):
    /// primary × secondary, each named function's value, an inactive one 0
    /// (no flare); no names is 1. An effect starts with no primary or an
    /// active one, its flare parts taking `scale_a`/`scale_b` only where
    /// their scale flags say. Controls: the old rule (any name is off)
    /// would give 0 for the active `power` and `on`; an unnamed secondary
    /// does not zero the scale.
    #[test]
    fn attachment_scales_read_the_objects_functions_at_rest() {
        let functions = |name: &str| match name {
            "power" => (0.5, true),
            "on" => (1.0, true),
            "dim" => (0.25, true),
            "off" => (0.75, false),
            _ => (0.0, false),
        };
        let scales = |primary: &str, secondary: &str| AttachmentScales { primary: primary.into(), secondary: secondary.into() };
        assert_eq!(AttachmentScales::default().flare_scale(functions), 1.0, "no names: whole");
        assert_eq!(scales("power", "").flare_scale(functions), 0.5, "an active primary is its value");
        assert_eq!(scales("", "on").flare_scale(functions), 1.0, "an active secondary alone");
        assert_eq!(scales("power", "dim").flare_scale(functions), 0.125, "primary × secondary");
        assert_eq!(scales("off", "").flare_scale(functions), 0.0, "inactive reads 0, whatever its value");
        assert_eq!(scales("power", "off").flare_scale(functions), 0.0, "an inactive secondary zeroes it");
        assert_eq!(scales("missing", "").flare_scale(functions), 0.0, "a name the object lacks");

        assert!(AttachmentScales::default().effect_starts(functions));
        assert!(scales("power", "off").effect_starts(functions), "only the primary decides");
        assert!(!scales("off", "on").effect_starts(functions));
        assert_eq!(scales("power", "").effect_scales(functions), [0.5, 1.0]);
        assert_eq!(scales("", "dim").effect_scales(functions), [1.0, 0.25]);

        let part = |scales: [bool; 2]| EffectFlarePart {
            flare: TagRef { group: "lens_flare".into(), path: "f".into() },
            marker: String::new(),
            lasts: false,
            scales,
            placement: ([0.0; 3], 0.0, 0.0),
            world_oriented: false,
        };
        assert_eq!(effect_part_scale(&part([false, false]), [0.5, 0.25]), 1.0, "the part takes neither");
        assert_eq!(effect_part_scale(&part([true, false]), [0.5, 0.25]), 0.5);
        assert_eq!(effect_part_scale(&part([false, true]), [0.5, 0.25]), 0.25);
        assert_eq!(effect_part_scale(&part([true, true]), [0.5, 0.25]), 0.125);
    }

    const OCCLUDER_WGSL: &str = r"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);
}
";

    /// The resolve measures what share of each patch the scene hides: an
    /// occluder at depth 0.5 over the left half of a 256² target; patches
    /// behind it (depth 0.25) read 0 over it, 1 clear of it, 0.5 straddling
    /// its edge; a patch in front of it (0.75) reads 1; a patch half off the
    /// screen counts its off-screen taps as hidden (Ares' expected count).
    #[test]
    fn the_resolve_counts_the_hidden_share_of_each_patch() {
        let Some(gpu) = gpu_for("the_resolve_counts_the_hidden_share_of_each_patch") else { return };
        let size = 256u32;
        let format = wgpu::TextureFormat::Depth32Float;
        let depth = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare test depth"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("occluder"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(OCCLUDER_WGSL)),
        });
        let occluder = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("occluder"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let resolve = FlareResolve::new(gpu).expect("the resolve pipeline builds");
        let depth_view = FlareResolve::depth_view(&depth);
        let probe = |x: f32, y: f32, d: f32| FlareProbe { source: 0, center: [x, y], half: [8.0, 8.0], depth: d };
        let probes = [
            probe(64.0, 128.0, 0.25),  // behind the occluder: hidden
            probe(192.0, 128.0, 0.25), // clear of it
            probe(128.0, 128.0, 0.25), // across its edge
            probe(64.0, 128.0, 0.75),  // in front of it
            probe(250.0, 128.0, 0.25), // half off the screen, clear
        ];
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare test") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("occluder"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&occluder);
            pass.set_scissor_rect(0, 0, size / 2, size);
            pass.draw(0..3, 0..1);
        }
        resolve.encode(gpu, &mut encoder, &depth_view, &probes);
        gpu.queue.submit([encoder.finish()]);
        let bytes = read_back(gpu, &resolve.target.texture, wgpu::TextureAspect::All, 0, 0);
        let texel = |i: usize| -> [f32; 4] { std::array::from_fn(|k| f32::from_le_bytes(bytes[(i * 4 + k) * 4..(i * 4 + k) * 4 + 4].try_into().unwrap())) };
        let fractions: Vec<f32> = (0..probes.len()).map(|i| texel(i)[0]).collect();
        println!("flare fractions {fractions:?}, off-screen share {}", texel(4)[1]);
        assert_eq!(fractions[0], 0.0, "hidden");
        assert_eq!(fractions[1], 1.0, "clear");
        assert_eq!(fractions[2], 0.5, "half across the edge");
        assert_eq!(fractions[3], 1.0, "in front of the occluder");
        // Ares divides by the whole rectangle (`expected_pixel_count`, not
        // clipped): the off-screen columns count as hidden. The control: the
        // on-screen share alone (the old rule) would read 1.
        assert!((fractions[4] - 0.875).abs() < 1e-6, "off-screen taps count as hidden: {}", fractions[4]);
        assert_ne!(fractions[4], 1.0);
        assert!((texel(4)[1] - 0.875).abs() < 1e-6, "14 of 16 columns are on screen: {}", texel(4)[1]);
        assert_eq!(texel(5), [0.0; 4], "texels past the count stay clear");
    }

    /// A kit level and its provider, or `None` (skip printed).
    fn kit_level(path: &str) -> Option<(Level, crate::app::model_preview::next::level::provider::SourceProvider)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join(format!("{}.scenario", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, path, None, &CreationOptions::default()).expect("the level loads");
        Some((level, provider))
    }

    /// F11-SUN: riverworld's sun is no lens flare. Its sky scenery hangs no
    /// `lens_flare`, so the sky makes no flare source; the sun is the sky
    /// render model's own parts (`sundisk`, `sun_ring`, `sun_lines`,
    /// `sun_halves`, drawn as transparents). The control: `s3d_powerhouse`'s
    /// sky hangs `m30_settlement_sun_flare` on its `sun_flare` marker, and
    /// the same walk finds it, owned by sky 0, away from the origin.
    #[test]
    fn a_sky_makes_a_flare_only_when_it_hangs_one() {
        let Some((river, mut river_provider)) = kit_level("levels\\multi\\riverworld\\riverworld") else { return };
        let mut table = FlareTable::default();
        let mut out = Halo3Flares::default();
        sky_flare_sources(&river, &mut table, &mut out, &mut river_provider);
        let sky_model = river_provider.read_tag("render_model", "levels\\multi\\riverworld\\sky\\sky").expect("riverworld's sky model");
        let methods: Vec<String> = elements(&sky_model.root(), "materials").iter().filter_map(|m| m.read_tag_ref_path("render method")).collect();
        println!("riverworld: {} sky flares ({:?}); sky model methods {methods:?}", out.sources.len(), out.warnings);
        assert!(out.sources.is_empty(), "riverworld's sky hangs no lens flare");
        for part in ["sundisk", "sun_ring", "sun_lines", "sun_halves"] {
            assert!(methods.iter().any(|m| m.ends_with(part)), "the sun is the sky model's {part}");
        }

        let Some((power, mut power_provider)) = kit_level("levels\\multi\\s3d_powerhouse\\s3d_powerhouse") else { return };
        let mut table = FlareTable::default();
        let mut out = Halo3Flares::default();
        sky_flare_sources(&power, &mut table, &mut out, &mut power_provider);
        println!(
            "s3d_powerhouse: {} sky flares {:?} at {:?} ({:?})",
            out.sources.len(),
            table.tags.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            out.sources.iter().map(|s| s.position).collect::<Vec<_>>(),
            out.warnings
        );
        assert_eq!(out.sources.len(), 1, "the control: s3d_powerhouse's sky hangs its sun flare");
        assert_eq!(out.sources[0].owner, FlareOwner::Sky { sky: 0, attachment: 0 });
        assert!(table.tags[out.sources[0].tag as usize].path.ends_with("m30_settlement_sun_flare"));
        // sky_settlement's render model has no `sun_flare` marker: the game
        // falls back to the object's root node (`internal_object_get_markers_by_string_id`).
        assert!(dot3(out.sources[0].position, out.sources[0].position) < 1e-6, "at the sky object's root: its model has no sun_flare marker");
    }

    /// F14-GLOW: no parked vehicle in riverworld makes a lens flare at rest.
    /// In the game an idle, empty warthog, mongoose or banshee shows no
    /// glow: their flares and flare-carrying effects all hang on functions
    /// that read 0 with nobody in the driver's seat (warthog `headlights`
    /// effect on `headlights` = `driver_seat_power` × `flashlights_allowed`
    /// and `tail_lights` flare; mongoose `headlights` effect on
    /// `driver_seat_power`; banshee `running_lights` and `pod_flare` flares
    /// on `driver_seat_power`). The scale names were read at the tag's root,
    /// where the block is not, so every attachment read as unscaled and the
    /// effects' flares (warthog `fx_headlight`, mongoose `fx_headlights`) and
    /// the banshee's flares drew at 1.
    ///
    /// Prints, per vehicle definition, every attachment with its kind,
    /// marker, scale names and their values at rest, and the flares made.
    /// Controls: the root holds no `attachments` block (the old read); with
    /// every function forced on, each of the three vehicles makes flares.
    #[test]
    fn riverworld_parked_vehicles_make_no_flares_at_rest() {
        use super::super::objects::{Halo3ObjectInputs, halo3_level_objects};
        use blam_sim::geometry::geometry_sampling::object_struct;
        use blam_sim::objects::object_placement::ObjectType;
        let Some((level, mut provider)) = kit_level("levels\\multi\\riverworld\\riverworld") else { return };
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();

        // The read: the warthog's names come from its `object` struct.
        {
            let warthog = provider.read_tag("vehicle", "objects\\vehicles\\warthog\\warthog").expect("the warthog reads");
            assert!(elements(&warthog.root(), "attachments").is_empty(), "control: the tag's root holds no attachments block");
            let object = object_struct(warthog.root(), 0).expect("the warthog's object struct");
            let names = read_attachment_scales(&object);
            let primaries: Vec<&str> = names.iter().map(|n| n.primary.as_str()).collect();
            assert_eq!(primaries, ["headlights", "headlights", "tail_lights", "sound_engine_power", "sound_engine_power", "sound_engine_power"]);
        }

        let vehicles: Vec<usize> = (0..objects.objects.len()).filter(|&i| objects.objects[i].kind == ObjectType::Vehicle).collect();
        let mut listed = std::collections::HashSet::new();
        for &v in &vehicles {
            let Some(definition) = objects.definition_of(v) else { continue };
            if !listed.insert(path_of(v)) {
                continue;
            }
            let names = attachment_scales(&mut provider, &definition.tag);
            println!("{} (object {v}):", definition.tag.path);
            for (k, a) in definition.attachments.iter().enumerate() {
                let n = names.get(k).cloned().unwrap_or_default();
                let at = |name: &str| objects.function_at_rest(v, name, OBJECT_FUNCTION_TIME);
                println!(
                    "  [{k}] {}:{} at {:?}: primary {:?} = {:?}, secondary {:?} = {:?}",
                    a.kind.group,
                    a.kind.path,
                    a.marker,
                    n.primary,
                    at(&n.primary),
                    n.secondary,
                    at(&n.secondary)
                );
            }
        }

        let object_of = |owner: FlareOwner| match owner {
            FlareOwner::Object { object, .. } | FlareOwner::Effect { object, .. } => Some(object as usize),
            _ => None,
        };
        let on_vehicles = |flares: &Halo3Flares| -> Vec<(String, FlareOwner, String)> {
            flares
                .sources
                .iter()
                .filter_map(|s| object_of(s.owner).filter(|o| vehicles.contains(o)).map(|o| (path_of(o), s.owner, flares.tags[s.tag as usize].path.clone())))
                .collect()
        };
        let at_rest = halo3_flare_sources(&level, &objects, &Halo3Lights::default(), 0.0, &mut provider);
        let lit = on_vehicles(&at_rest);
        println!("riverworld: {} vehicles, {} flares at rest on them: {lit:?} ({:?})", vehicles.len(), lit.len(), at_rest.warnings);
        assert!(at_rest.warnings.iter().all(|w| !w.contains("attachment scales")), "every definition's names read: {:?}", at_rest.warnings);
        assert!(lit.is_empty(), "no parked vehicle makes a flare at rest: {lit:?}");

        // Control: the same attachments with every function on draw.
        let forced = flare_sources_with(&level, &objects, &Halo3Lights::default(), 0.0, &mut provider, true, &|_: usize, _: &str| (1.0, true));
        let lit = on_vehicles(&forced);
        println!("with every function on: {} flares on vehicles: {lit:?}", lit.len());
        for vehicle in ["objects\\vehicles\\warthog\\warthog", "objects\\vehicles\\mongoose\\mongoose", "objects\\vehicles\\banshee\\banshee"] {
            assert!(lit.iter().any(|(path, ..)| path == vehicle), "control: {vehicle} makes flares when its functions are on");
        }
        assert!(
            lit.iter().any(|(path, owner, _)| path.ends_with("warthog") && matches!(owner, FlareOwner::Effect { .. })),
            "control: the warthog's headlights effect makes its flares"
        );
        assert!(
            lit.iter().any(|(path, owner, flare)| path.ends_with("banshee") && matches!(owner, FlareOwner::Object { .. }) && flare.ends_with("running_lights")),
            "control: the banshee's running lights"
        );
    }
}
