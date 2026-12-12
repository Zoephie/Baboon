//! Weather.
//!
//! **Halo 3 and ODST** (`c_atmosphere_fog_interface::change_pvs`, Ares
//! `sky_atm/atmosphere.cpp:1001-1131`): single-screen, every cluster active
//! in the camera's PVS whose atmosphere palette entry names a setting with a
//! `Weather effect` starts that effect once per setting index
//! (`effect_new_weather`, attached to the camera), however many clusters
//! share it; a setting no active cluster names has its effect deleted. So
//! weather draws where the PVS holds a weathered cluster and nowhere else.
//! [`weather_for_clusters`] picks the effects (B-8's `weather_effects`);
//! [`weather_set`] reads one as the GL preview reads an attached effect, on
//! a stand-in object whose one attachment is the effect (the object
//! definition from the game's own schema, nothing else set), its locations
//! at the object's origin, and the set follows the camera.
//!
//! **Halo CE** (`weather_particle_systems_render`, MCC `0x531430`; blam-sim
//! `effects::weather_halo1`): the fog region or cluster the camera is in
//! picks a `weather palette` entry; its system's still population fills a
//! box around the camera, clipped to the view and kept out of the weather
//! polyhedra. [`CeWeatherLayer`] draws those sprites as screen-facing quads
//! of the type's sprite bitmap in its framebuffer blend.
//!
//! **Reach**: weather is `rain_definition` through the scenario's `weather
//! palette` (1-reach §9), which the research did not trace; not drawn.
//!
//! A weather system's level of detail is its cluster's atmosphere effect
//! weight, not its distance (`c_particle_location::calc_lod_amount`, see
//! [`weather_set`]).
//!
//! Not done (named): Halo CE's `parallel to direction` and `perpendicular to
//! direction` render modes draw screen facing; its `subtract` and `component
//! min` blends draw alpha blended; `nonlinear tint` and the fade modes are
//! not read; a type whose sequence has no sprites draws its whole first
//! bitmap; under water the weather still draws.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::effects::weather_halo1::{
    WeatherParticleType, WeatherPolyhedron, WeatherSimulation, WeatherSprite, WeatherTypePopulation, WeatherWind, WeatherWindState, weather_sprites_for_view, weather_still_population,
};
use blam_sim::scenario::scenario_level_assembly::Halo3LevelAssembly;
use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1BspAssembly, Halo1LevelAssembly};
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::TagRef;
use blam_tags::bitmap::BitmapDefinition;
use blam_tags::{TagFieldData, TagFile, TagReferenceData};

use super::layer::{PARTICLES, add_part, placeholder_mesh};
use super::material::{CornerFeed, MaterialFeed, ParticleMaterial};
use super::scenery::fog_sprite;
use super::shader::PARTICLE_ENTRY;
use crate::app::model_preview::ce::blend::FramebufferBlend;
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::next::games::halo_ce::level_view::CeLevelView;
use crate::app::model_preview::next::games::halo_ce::object_sprites::{CeFedSprites, RunLook, effect_sprite, sprite_records};
use super::shader::pack_corners;
use super::systems::{ParticleSet, view_frame_of};
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::sprites::screen_axes;
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::effects::marker_name;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::effects::{WeatherEffect, weather_effects};
use crate::app::model_preview::next::scene::bounds::{Aabb, translation};
use crate::app::model_preview::next::scene::material::{MaterialEntry, StorageData};
use crate::app::model_preview::next::scene::{MaterialId, Scene};
use crate::app::model_preview::particles::{ParticleCorner, SpriteShader, read_particles, sprite_frame};
use crate::core::game::GameId;
use crate::core::shader_translate::SamplerKind;

// ---------------------------------------------------------------- Halo 3, ODST

/// The weather `change_pvs` starts for the `active` clusters (each a slot in
/// the assembly's BSPs and a cluster index), where `setting` gives a
/// cluster's atmosphere setting index: one effect per distinct setting that
/// has one, in the order first met.
pub fn weather_for_clusters(setting: impl Fn(usize, u16) -> Option<u16>, effects: &[Option<TagRef>], active: &[(usize, u16)]) -> Vec<WeatherEffect> {
    weather_effects(effects, active.iter().map(|&(bsp, cluster)| setting(bsp, cluster)))
}

/// [`weather_for_clusters`] over a Halo 3 or ODST assembly's per-cluster
/// settings (E-H's `atmosphere_settings`).
pub fn halo3_weather(assembly: &Halo3LevelAssembly, effects: &[Option<TagRef>], active: &[(usize, u16)]) -> Vec<WeatherEffect> {
    let setting = |bsp: usize, cluster: u16| assembly.bsps.get(bsp).and_then(|b| b.atmosphere_settings.get(usize::from(cluster)).copied().flatten());
    weather_for_clusters(setting, effects, active)
}

/// `render_setup_tiling_constants`' smallest vertical field of view
/// (`standard_vertical_field_of_view`, MCC `0x1821D88CC`), radians.
pub const TILE_SMALLEST_FOV_Y: f32 = 0.759_203_3;

/// The lens a weather tile is laid for: the view's vertical half-angle's
/// tangent and its width over its height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileLens {
    pub tan_half_fov_y: f32,
    pub aspect: f32,
}

impl TileLens {
    /// `view`'s, read off its projection (`f / aspect`, `f` on the
    /// diagonal, `f = 1 / tan(fov_y / 2)`).
    pub fn of(view: &View) -> Self {
        let p = &view.projection;
        let f = p[1][1];
        let aspect = if p[0][0].abs() > 0.0 { f / p[0][0] } else { 1.0 };
        Self { tan_half_fov_y: if f.abs() > 0.0 { 1.0 / f } else { 1.0 }, aspect }
    }
}

/// A camera-attached system's tile (`render_setup_tiling_constants`, Ares
/// `render/render.cpp:543`, MCC `0x18066AAE0`): a box along the view from
/// `near` to `far` ahead, as wide and high as the view's frustum at `far`
/// (the field of view no narrower than [`TILE_SMALLEST_FOV_Y`]), in the
/// view's forward, left and up. `particle_update.hlsl`'s `wrap_to_tile`
/// puts each particle back inside it every update
/// (`frac(position · world_to_tile)` through `tile_to_world`), so the flakes
/// stay in the world and the ones the view leaves come round in front of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherTile {
    /// The box's corner (`world_center`): `near` ahead, then right and down
    /// by half its width and height.
    pub corner: [f32; 3],
    /// Forward, left and up.
    pub axes: [[f32; 3]; 3],
    /// Its depth, width and height (`tile_size`).
    pub size: [f32; 3],
}

impl WeatherTile {
    /// The tile from `eye` looking along `forward` with `up`, for a system
    /// whose LOD runs from `near` to `far`.
    pub fn new(eye: [f32; 3], forward: [f32; 3], up: [f32; 3], [near, far]: [f32; 2], lens: TileLens) -> Self {
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let left = cross(up, forward);
        let length = (left[0] * left[0] + left[1] * left[1] + left[2] * left[2]).sqrt().max(1e-12);
        let left = left.map(|v| v / length);
        let half_height = lens.tan_half_fov_y.max((TILE_SMALLEST_FOV_Y * 0.5).tan()) * far;
        let half_width = lens.aspect * half_height;
        let size = [far - near, half_width * 2.0, half_height * 2.0];
        let corner = std::array::from_fn(|k| eye[k] + forward[k] * near - left[k] * half_width - up[k] * half_height);
        Self { corner, axes: [forward, left, up], size }
    }

    /// `wrap_to_tile`: `position` put back inside the box, moved by whole
    /// box sizes along its axes (a point inside stays where it is).
    pub fn wrap(&self, position: [f32; 3]) -> [f32; 3] {
        let away: [f32; 3] = std::array::from_fn(|k| position[k] - self.corner[k]);
        let mut out = self.corner;
        for (axis, size) in self.axes.iter().zip(self.size) {
            if size.abs() <= 0.0 {
                continue;
            }
            let along = (away[0] * axis[0] + away[1] * axis[1] + away[2] * axis[2]) / size;
            let wrapped = (along - along.floor()) * size;
            for k in 0..3 {
                out[k] += axis[k] * wrapped;
            }
        }
        out
    }
}

/// `g_max_weather_occlusion_height` (MCC `0x18110FF50`): the weather
/// occlusion box's height, centred on the camera.
pub const WEATHER_OCCLUSION_HEIGHT: f32 = 20.0;

/// `k_shadow_resolution` (Ares `rasterizer_globals.cpp:174`): the weather
/// occlusion map's texels a side.
pub const WEATHER_OCCLUSION_RESOLUTION: usize = 512;

/// The grid the shelter's triangles are bucketed in, world units a side.
const SHELTER_CELL: f32 = 2.0;

/// What the weather occlusion view draws (`c_occlusion_view::render`,
/// MCC `0x1806F9220`): `c_structure_renderer::render_occlusions` (MCC
/// `0x180690F10`), every opaque instance and cluster part of the structure
/// (`render_cluster_parts` with the shadow-casting mask: a transparent
/// material's part carries no such bit; a water surface is skipped), no
/// objects (`_visibility_collection_ignore_objects_bit`). World-space
/// triangles, bucketed by x and y.
///
/// `[deviation]`: the game draws the parts its lightmap-shadow visibility
/// collection finds from the camera's cluster within the box's radius; this
/// takes every part of the level. The `shadow_generate` entry's alpha test
/// is not read: an alpha-tested grate shelters whole.
pub struct WeatherShelter {
    triangles: Vec<[[f32; 3]; 3]>,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

impl WeatherShelter {
    /// The shelter of `triangles` (world space).
    pub fn from_triangles(triangles: Vec<[[f32; 3]; 3]>) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let cell = |v: f32| (v / SHELTER_CELL).floor() as i32;
        for (index, t) in triangles.iter().enumerate() {
            // Seen from above, an upright triangle covers no texel.
            let area = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
            if area.abs() < 1e-9 || t.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            let (x0, x1) = (t.iter().map(|v| v[0]).fold(f32::MAX, f32::min), t.iter().map(|v| v[0]).fold(f32::MIN, f32::max));
            let (y0, y1) = (t.iter().map(|v| v[1]).fold(f32::MAX, f32::min), t.iter().map(|v| v[1]).fold(f32::MIN, f32::max));
            for cx in cell(x0)..=cell(x1) {
                for cy in cell(y0)..=cell(y1) {
                    cells.entry((cx, cy)).or_default().push(index as u32);
                }
            }
        }
        Self { triangles, cells }
    }

    /// The structure's and instanced geometry's opaque triangles in `scene`
    /// (its instances tagged structure or instance, not water; parts drawn
    /// opaque; instanced streams left out).
    pub fn from_scene(scene: &Scene) -> Self {
        use crate::app::model_preview::next::level::scene_build::mesh_vertex_position;
        use crate::app::model_preview::next::scene::DrawableTags;
        use crate::app::model_preview::next::scene::bounds::transform_point;
        use crate::app::model_preview::next::scene::mesh::PartKind;
        let mut triangles = Vec::new();
        for instance in &scene.instances {
            if !instance.tags.intersects(DrawableTags(DrawableTags::STRUCTURE.0 | DrawableTags::INSTANCE.0)) || instance.tags.intersects(DrawableTags::WATER) {
                continue;
            }
            let Some(entry) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
            let desc = &entry.desc;
            if desc.stream_instances().is_some() {
                continue;
            }
            for part in desc.parts.iter().filter(|part| part.kind == PartKind::Opaque) {
                let start = part.index_start as usize;
                let end = (start + part.index_count as usize).min(desc.indices.len());
                for tri in desc.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0 {
                    triangles.push(std::array::from_fn(|k| transform_point(&instance.transform, mesh_vertex_position(desc, tri[k] as usize))));
                }
            }
        }
        Self::from_triangles(triangles)
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// The highest surface at `(x, y)` between `low` and `high` (the
    /// occlusion view's depth test, nearest the eye above, the box's planes
    /// clipping), if any.
    pub fn height_at(&self, x: f32, y: f32, low: f32, high: f32) -> Option<f32> {
        let key = ((x / SHELTER_CELL).floor() as i32, (y / SHELTER_CELL).floor() as i32);
        let mut best: Option<f32> = None;
        for &index in self.cells.get(&key).into_iter().flatten() {
            let [a, b, c] = self.triangles[index as usize];
            let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            let u = ((x - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (y - a[1])) / det;
            let v = ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / det;
            if u < 0.0 || v < 0.0 || u + v > 1.0 {
                continue;
            }
            let z = a[2] + u * (b[2] - a[2]) + v * (c[2] - a[2]);
            if z >= low && z <= high && best.is_none_or(|h| z > h) {
                best = Some(z);
            }
        }
        best
    }
}

/// One view's weather occlusion map (`render_weather_occlusion` drawing
/// `c_occlusion_view`, sampled by `particle_update.hlsl`'s
/// `update_particle_state_collision`): an orthographic depth map looking
/// straight down (`effect_update_weather_occlusion`'s box: forward down,
/// up the world's forward) over a square `2 × half_width` a side centred on
/// the camera, [`WEATHER_OCCLUSION_RESOLUTION`] texels a side, its depth
/// running from [`WEATHER_OCCLUSION_HEIGHT`]/2 above the camera to as far
/// below; read bilinear, clamped. A particle is hidden where the map's depth
/// is nearer the top than its own (`occlusion_z < weather_space_pos.z`):
/// below the highest surface over it. A texel with nothing drawn holds the
/// far depth `[inferred: the shadow target's clear]`. Its texels are worked
/// out as particles read them.
pub struct OcclusionMap<'a> {
    shelter: &'a WeatherShelter,
    /// The box's lower x and y corner.
    corner: [f32; 2],
    texel: f32,
    low: f32,
    high: f32,
    heights: HashMap<(usize, usize), f32>,
}

impl<'a> OcclusionMap<'a> {
    /// The map around `camera` (world space), the box `half_width` out
    /// either side (`effect_update_weather_occlusion`: the widest occluding
    /// system's `LOD out distance × 1.5`).
    pub fn new(shelter: &'a WeatherShelter, camera: [f32; 3], half_width: f32) -> Self {
        let half_height = WEATHER_OCCLUSION_HEIGHT * 0.5;
        Self {
            shelter,
            corner: [camera[0] - half_width, camera[1] - half_width],
            texel: 2.0 * half_width / WEATHER_OCCLUSION_RESOLUTION as f32,
            low: camera[2] - half_height,
            high: camera[2] + half_height,
            heights: HashMap::new(),
        }
    }

    /// Texel `(i, j)`'s height: the surface drawn at its centre, else the
    /// box's floor (the far depth).
    fn texel_height(&mut self, i: usize, j: usize) -> f32 {
        let (corner, texel, low, high, shelter) = (self.corner, self.texel, self.low, self.high, self.shelter);
        *self.heights.entry((i, j)).or_insert_with(|| {
            let x = corner[0] + (i as f32 + 0.5) * texel;
            let y = corner[1] + (j as f32 + 0.5) * texel;
            shelter.height_at(x, y, low, high).unwrap_or(low)
        })
    }

    /// The map's height at `(x, y)`, bilinear between texel centres and
    /// clamped at its edges (the sampler's `clamp`, `bilinear`).
    pub fn height(&mut self, x: f32, y: f32) -> f32 {
        let last = WEATHER_OCCLUSION_RESOLUTION - 1;
        let axis = |v: f32, corner: f32, texel: f32| -> (usize, usize, f32) {
            let t = (v - corner) / texel - 0.5;
            let floor = t.floor();
            let fraction = t - floor;
            let at = |k: f32| (k.max(0.0) as usize).min(last);
            (at(floor), at(floor + 1.0), fraction)
        };
        let (i0, i1, fx) = axis(x, self.corner[0], self.texel);
        let (j0, j1, fy) = axis(y, self.corner[1], self.texel);
        let h00 = self.texel_height(i0, j0);
        let h10 = self.texel_height(i1, j0);
        let h01 = self.texel_height(i0, j1);
        let h11 = self.texel_height(i1, j1);
        let bottom = h00 + (h10 - h00) * fx;
        let top = h01 + (h11 - h01) * fx;
        bottom + (top - bottom) * fy
    }

    /// Whether a particle at `position` (world space) is hidden.
    pub fn sheltered(&mut self, position: [f32; 3]) -> bool {
        position[2] < self.height(position[0], position[1])
    }
}

/// An object of `game` that attaches `effect` and nothing else: the object
/// definition from the game's schema under `definitions`, one `attachments`
/// element whose type is the effect, at no marker, under no function.
pub(in crate::app::model_preview) fn stand_in_object(definitions: &Path, game: GameId, effect: &str) -> Result<TagFile, String> {
    let schema = definitions.join(game.as_str()).join("object.json");
    let mut tag = TagFile::new(&schema).map_err(|error| format!("{}: {error}", schema.display()))?;
    {
        let mut root = tag.root_mut();
        let mut field = root.field_mut("attachments").ok_or("the object definition has no attachments")?;
        let mut block = field.as_block_mut().ok_or("the object's attachments are not a block")?;
        block.add_element();
    }
    tag.root_mut()
        .field_path_mut("attachments[0]/type")
        .ok_or("an attachment has no type")?
        .set(TagFieldData::TagReference(TagReferenceData { group_tag_and_name: Some((u32::from_be_bytes(*b"effe"), effect.to_owned())) }))
        .map_err(|_| "the attachment's type would not take the effect".to_owned())?;
    Ok(tag)
}

/// A marker at the object's origin for each name `effect`'s locations use
/// (and the attachment's own, no name), so every location lands there.
fn origin_markers(reader: &TagReader, effect: &str) -> Result<Vec<RenderModelPreviewMarker>, String> {
    let tag = reader.load(effect, "effect", *b"effe").map_err(|error| error.to_string())?;
    let mut names = vec![String::new()];
    for location in elements(tag.root(), "locations") {
        let name = marker_name(location, "marker name");
        if !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    // `build_common_effect_vectors`' named directions (as the GL preview's
    // `effect_vector` and `axes_of_vector` lay them): `gravity` looks down
    // and `up` up, so an emitter's offset along its forward axis goes where
    // the effect means it (snowbound's snow: an offset of −1 along
    // `gravity`'s forward, a unit above the camera).
    let axes_of = |name: &str| -> [[f32; 3]; 3] {
        if name.eq_ignore_ascii_case("gravity") {
            [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        } else if name.eq_ignore_ascii_case("up") {
            [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]
        } else {
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        }
    };
    Ok(names
        .into_iter()
        .map(|name| RenderModelPreviewMarker {
            axes: axes_of(&name),
            name,
            node_index: 0,
            position: [0.0; 3],
            scale: 1.0,
            only_under: None,
        })
        .collect())
}

/// `effect`'s systems as the GL preview reads an attached effect, on a stand-in
/// object at `camera`, following the camera (module doc).
pub(in crate::app::model_preview) fn weather_set(reader: &TagReader, definitions: &Path, game: GameId, effect: &str, camera: [f32; 3]) -> Result<ParticleSet, String> {
    let object = stand_in_object(definitions, game, effect)?;
    let markers = origin_markers(reader, effect)?;
    let frame = |marker: &RenderModelPreviewMarker| (MarkerFrame { axes: marker.axes, position: marker.position, node: marker.node_index, bind: None }, 0);
    // `c_particle_location::calc_lod_amount` (Ares
    // `effects/particle_location.cpp:302`, MCC `0x180496980`): a weather
    // system (`effect_new_weather` sets `_system_is_weather_bit`, Ares
    // `effects.cpp:4719`) takes no distance LOD; its amount is its location
    // cluster's atmosphere setting's `m_effect_weight`
    // (`get_cluster_weight_for_effects`, `sky_atm/atmosphere.cpp:723`), which
    // `compute_cluster_weights` (`:529`) gives 1 to the camera cluster's
    // setting when it is the only one near (and with
    // `lock effects to nearest cluster`), and a share of the cluster weights
    // otherwise. The level draws a weather set only while the camera's
    // cluster names its setting (weight 1 there), so its systems run whole.
    let systems: Vec<_> = read_particles(reader, &object, 0, &markers, frame).into_iter().map(|system| Arc::new(system.weather())).collect();
    if systems.is_empty() {
        return Err(format!("weather {effect}: no particle system read"));
    }
    let mut set = ParticleSet::new(format!("weather {effect}"), systems, translation(camera));
    set.follows_camera = true;
    // Nothing for the weather to land on but the structure, which the
    // particles do not collide with here: a ground far below.
    set.ground = -1.0e9;
    Ok(set)
}

// ---------------------------------------------------------------- Halo CE

/// A weather type's look: its sprite bitmap, and its sequences' sprite
/// frames (left, top, width, height).
struct CeWeatherLook {
    image: Arc<Image>,
    frames: Vec<Vec<[f32; 4]>>,
}

/// A weather type's `framebuffer blend function` (its list number).
fn weather_blend(definition: &WeatherParticleType) -> FramebufferBlend {
    FramebufferBlend::from_list_number(definition.blend_function)
}

/// `t`'s look, or why it has none.
fn ce_weather_look(reader: &TagReader, t: &WeatherParticleType) -> Result<CeWeatherLook, String> {
    let bitmap = t.sprite_bitmap.as_ref().ok_or("no sprite bitmap")?;
    let tag = reader.load(&bitmap.path, "bitmap", *b"bitm").map_err(|error| error.to_string())?;
    let definition = BitmapDefinition::from_tag(&tag);
    let first = definition.sequences.iter().find_map(|sequence| sequence.sprites.first().map(|sprite| sprite.bitmap_index));
    let first = first.or_else(|| definition.sequences.first().map(|sequence| sequence.first_bitmap_index.max(0))).unwrap_or(0);
    // Only the sprites on the one bitmap the look binds.
    let frames: Vec<Vec<[f32; 4]>> = definition
        .sequences
        .iter()
        .map(|sequence| sequence.sprites.iter().filter(|sprite| sprite.bitmap_index == first).map(sprite_frame).collect())
        .collect();
    let (image, _, _) = read_gen3_bitmap(reader, &bitmap.path, first, SamplerKind::Texture2D).ok_or("the sprite bitmap did not decode")?;
    Ok(CeWeatherLook { image, frames })
}

/// The quads of `sprites` (`weather_sprites_for_view`'s) of `population`
/// of `definition`, as `weather_particle_system_render` (MCC `0x530580`)
/// hands each to `build_sprite`: its `render mode` (screen facing, or
/// parallel or perpendicular to the particle's velocity, or its
/// acceleration with `render direction source` 1; a zero direction is
/// world up, `0xC4764C`), turned by its rotation, its radius out, its
/// sprite frame, its colour with alpha times its distance fade and the
/// `framebuffer fade mode`'s facing fade (`build_sprite_compute_vertex_fade`,
/// as `ce::effects` draws a turned particle). Each is a strip (left bottom,
/// right bottom, left top, right top: `[x, y, z, u, v]`) and its colour
/// (red, green, blue, alpha).
pub(in crate::app::model_preview) fn ce_weather_strips(
    definition: &WeatherParticleType,
    population: &WeatherTypePopulation,
    sprites: &[WeatherSprite],
    frames: &[Vec<[f32; 4]>],
    view: &ViewFrame,
) -> Vec<([[f32; 5]; 4], [f32; 4])> {
    use crate::app::model_preview::ce::options::{CeOption as _, FadeMode, ParticleOrientation};
    let mode = ParticleOrientation::from_number(usize::from(definition.render_mode)).unwrap_or_default();
    let fade_mode = FadeMode::from_number(usize::from(definition.fade_mode)).unwrap_or_default();
    let mut strips = Vec::with_capacity(sprites.len());
    for sprite in sprites {
        let Some(particle) = population.particles.get(sprite.particle) else { continue };
        let direction = if definition.render_direction_source == 1 { particle.acceleration } else { particle.velocity };
        let direction = if direction.iter().all(|&axis| axis == 0.0) { [0.0, 0.0, 1.0] } else { direction };
        let to_particle = normalize_or(std::array::from_fn(|k| sprite.position[k] - view.eye[k]));
        let (across, up) = crate::app::model_preview::ce::effects::ce_sprite_basis(mode, direction, to_particle, view);
        let mut fade = sprite.fade;
        if mode != ParticleOrientation::ScreenFacing {
            let normal = normalize_or(cross3(across, up));
            let facing = (0..3).map(|k| to_particle[k] * normal[k]).sum::<f32>().abs();
            match fade_mode {
                FadeMode::None => {}
                FadeMode::WhenPerpendicular => fade *= facing,
                FadeMode::WhenParallel => fade *= 1.0 - facing,
            }
        }
        let (sin, cos) = particle.rotation.sin_cos();
        let side: [f32; 3] = std::array::from_fn(|k| across[k] * cos + up[k] * sin);
        let lift: [f32; 3] = std::array::from_fn(|k| up[k] * cos - across[k] * sin);
        let frame = frames
            .get(particle.sequence)
            .filter(|sequence| !sequence.is_empty())
            .map_or([0.0, 0.0, 1.0, 1.0], |sequence| sequence[(particle.sprite.max(0.0) as usize) % sequence.len()]);
        let [left, top, width, height] = frame;
        let [alpha, red, green, blue] = particle.color;
        let color = [red, green, blue, (alpha * fade).clamp(0.0, 1.0)];
        let radius = particle.radius;
        let corner = |x: f32, y: f32| {
            let place: [f32; 3] = std::array::from_fn(|k| sprite.position[k] + (side[k] * x + lift[k] * y) * radius);
            let uv = [left + width * (x + 1.0) * 0.5, top + height * (1.0 - y) * 0.5];
            [place[0], place[1], place[2], uv[0], uv[1]]
        };
        strips.push(([corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)], color));
    }
    strips
}

fn normalize_or(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 0.0 { v.map(|axis| axis / length) } else { v }
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// [`ce_weather_strips`] as a triangle list (two a sprite).
pub(in crate::app::model_preview) fn ce_weather_corners(
    definition: &WeatherParticleType,
    population: &WeatherTypePopulation,
    sprites: &[WeatherSprite],
    frames: &[Vec<[f32; 4]>],
    view: &ViewFrame,
) -> Vec<ParticleCorner> {
    let normal = view.forward.map(|axis| -axis);
    ce_weather_strips(definition, population, sprites, frames, view)
        .into_iter()
        .flat_map(|(strip, color)| super::scenery::ce_world_corners(strip, color, &crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM, normal))
        .collect()
}

/// The frame rate the weather steps at: MCC's default 60. The game moves
/// it once a rendered frame (`weather_particle_system_update` from the
/// render, its drift a frame's), so a rate must be chosen.
pub const CE_WEATHER_FRAME_RATE: f32 = 60.0;

/// The drawn palette entry's types, their corners per view: placed around
/// the camera (`weather_sprites_for_view`), clipped to the view's sides and
/// kept out of the BSP's weather polyhedra; their particles run on the
/// level clock (blam-sim's `WeatherSimulation`: §D.1.5 motion in the
/// palette entry's wind, §D.1.6).
pub struct CeWeatherFeed {
    definitions: Vec<WeatherParticleType>,
    frames: Vec<Vec<Vec<[f32; 4]>>>,
    /// Each type's sprite image.
    images: Vec<Arc<Image>>,
    polyhedra: Vec<WeatherPolyhedron>,
    /// The level's view fog (the `effect` vertex shaders' fog block).
    fog: Option<Arc<CeLevelView>>,
    state: Mutex<CeWeatherState>,
}

struct CeWeatherState {
    simulation: WeatherSimulation,
    view: Option<View>,
    parts: Vec<StorageData>,
}

impl CeWeatherFeed {
    /// Every type's sprite records for `view` (`build_sprite` into the
    /// `effect` shader, `CeFedSprites`), each corner's alpha times the
    /// view's vertex fog.
    fn records_for(&self, simulation: &WeatherSimulation, view: &View) -> Vec<StorageData> {
        let frame = view_frame_of(view);
        // The frustum's four sides (`View::frustum`'s first four, facing out:
        // inside where n·p − d < 0).
        let sides: Vec<[f32; 4]> = view.frustum().into_iter().take(4).collect();
        let fog = self.fog.as_ref().map(|level| level.fog(view).vertex_constants());
        self.definitions
            .iter()
            .zip(&simulation.populations)
            .zip(&self.frames)
            .zip(&self.images)
            .map(|(((definition, population), frames), image)| {
                let sprites = weather_sprites_for_view(definition, population, frame.eye, frame.forward, &sides, &self.polyhedra);
                let mut floats = Vec::new();
                for (strip, color) in ce_weather_strips(definition, population, &sprites, frames, &frame) {
                    let mut sprite = effect_sprite(Arc::clone(image), weather_blend(definition), definition.nonlinear_tint, None, [color; 4], strip);
                    if let Some(fog) = &fog {
                        fog_sprite(&mut sprite, fog);
                    }
                    sprite_records(&sprite, &mut floats);
                }
                StorageData::new(Arc::from(floats.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()))
            })
            .collect()
    }

    /// Run the weather to `time` seconds on the level clock (0 the still)
    /// and drop the corners kept for the last view when it moved. A time
    /// already reached (a paused clock) changes nothing; an earlier one
    /// starts again from the still.
    pub fn advance_to(&self, time: f32) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.simulation.time == time {
            return;
        }
        state.simulation.advance_to(&self.definitions, time);
        state.view = None;
    }
}

impl CornerFeed for CeWeatherFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.view.as_ref() != Some(view) {
            state.parts = self.records_for(&state.simulation, view);
            state.view = Some(*view);
        }
        state.parts.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }
}

/// Halo CE's weather for a camera's cluster (module doc).
pub struct CeWeatherLayer {
    /// The palette entry drawn and its BSP's slot in the assembly, `None`
    /// where the camera's region and cluster name none.
    pub palette: Option<(usize, u16)>,
    pub feed: Option<Arc<CeWeatherFeed>>,
    instances: Vec<u32>,
    /// What was left out, and why.
    pub notes: Vec<String>,
}

/// The assembly's BSP that holds `cluster`, and its slot.
fn bsp_of(assembly: &Halo1LevelAssembly, cluster: ClusterReference) -> Option<(usize, &Halo1BspAssembly)> {
    assembly.bsps.iter().enumerate().find(|(_, bsp)| bsp.index == cluster.bsp)
}

impl CeWeatherLayer {
    /// The weather a camera at `camera` in `cluster` sees, its population
    /// drawn from `seed`: a material, placeholder mesh and instance per type
    /// into `scene` (tagged [`PARTICLES`], drawn by the particle stage, at
    /// most one quad per particle). Halo CE's weather fades by distance,
    /// not against the depth, so it reads none.
    pub(in crate::app::model_preview) fn build(
        reader: &TagReader,
        assembly: &Halo1LevelAssembly,
        cluster: ClusterReference,
        camera: [f32; 3],
        seed: u32,
        scene: &mut Scene,
        fog: Option<Arc<CeLevelView>>,
    ) -> Self {
        let mut layer = Self { palette: None, feed: None, instances: Vec::new(), notes: Vec::new() };
        let (palette, _under_water) = assembly.weather_palette_for_view(cluster, camera);
        let (Some(palette), Some((slot, bsp))) = (palette, bsp_of(assembly, cluster)) else {
            return layer;
        };
        layer.palette = Some((slot, palette));
        let Some(system) = bsp.weather_systems.get(usize::from(palette)).copied().flatten().and_then(|index| assembly.weather_systems.get(index)) else {
            layer.notes.push(format!("weather palette entry {palette} has no system"));
            return layer;
        };
        let (mut definitions, mut populations, mut frames) = (Vec::new(), Vec::new(), Vec::new());
        let mut looks = Vec::new();
        for (definition, population) in system.types.iter().zip(weather_still_population(system, camera[2], seed)) {
            match ce_weather_look(reader, definition) {
                Ok(look) => {
                    looks.push((definition.clone(), Arc::clone(&look.image), population.particles.len()));
                    definitions.push(definition.clone());
                    populations.push(population);
                    frames.push(look.frames);
                }
                Err(why) => layer.notes.push(format!("weather type {}: {why}", definition.name)),
            }
        }
        // The palette entry's wind (§D.1.6); none without a wind tag.
        let wind = bsp.weather_palette.get(usize::from(palette)).and_then(|entry| {
            entry.wind_definition.map(|definition| WeatherWind { definition, direction: entry.wind_direction, magnitude: entry.wind_magnitude, state: WeatherWindState::new(seed) })
        });
        let simulation = WeatherSimulation::new(populations, wind, seed, CE_WEATHER_FRAME_RATE);
        let feed = Arc::new(CeWeatherFeed {
            definitions,
            frames,
            images: looks.iter().map(|(_, image, _)| Arc::clone(image)).collect(),
            polyhedra: bsp.weather_polyhedra.clone(),
            fog,
            state: Mutex::new(CeWeatherState { simulation, view: None, parts: Vec::new() }),
        });
        let reach = Aabb { min: camera, max: camera };
        for (part, (definition, image, particles)) in looks.into_iter().enumerate() {
            let fed = Arc::clone(&feed) as Arc<dyn CornerFeed>;
            let look = RunLook::Effect { blend: weather_blend(&definition), nonlinear: definition.nonlinear_tint, mode: 0 };
            let sort_offset = if definition.sort_bias { -0.25 } else { 0.0 };
            scene.materials.push(MaterialEntry { passes: Arc::new(CeFedSprites::new(PARTICLE_ENTRY, look, image, None, fed, part, sort_offset)) });
            let material = MaterialId(scene.materials.len() as u32 - 1);
            let capacity = (particles * 6) as u32;
            layer.instances.push(add_part(scene, placeholder_mesh(capacity, material, camera, reach), Some((cluster.bsp, cluster.cluster))));
        }
        layer.feed = Some(feed);
        layer
    }

    /// The layer's instances, for a frame's visible set (the weather follows
    /// the camera: no fixed bounds to cull by).
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::effects::weather_halo1::WeatherSystemDefinition;

    fn tag(path: &str) -> TagRef {
        TagRef { group: "effect".into(), path: path.into() }
    }

    /// Weather starts for the clusters the PVS holds whose setting has an
    /// effect, once per setting, and for no other: a PVS of unweathered
    /// clusters starts none, and a cluster outside the PVS adds nothing.
    #[test]
    fn weather_draws_where_the_active_clusters_say() {
        // BSP slot 0: clusters 0 and 1 snow (setting 1), 2 clear (setting 0),
        // 3 none; slot 1: cluster 0 rain (setting 2).
        let settings: Vec<Vec<Option<u16>>> = vec![vec![Some(1), Some(1), Some(0), None], vec![Some(2)]];
        let setting = |bsp: usize, cluster: u16| settings.get(bsp).and_then(|b| b.get(usize::from(cluster)).copied().flatten());
        let effects = vec![None, Some(tag("snow")), Some(tag("rain"))];
        let snow = weather_for_clusters(setting, &effects, &[(0, 0), (0, 1), (0, 2)]);
        assert_eq!(snow, vec![WeatherEffect { setting: 1, effect: tag("snow") }], "two snowy clusters start one snow");
        assert!(weather_for_clusters(setting, &effects, &[(0, 2), (0, 3)]).is_empty(), "clear clusters start nothing");
        let both = weather_for_clusters(setting, &effects, &[(1, 0), (0, 3), (0, 1)]);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].effect, tag("rain"), "in the order first met");
        assert!(weather_for_clusters(setting, &effects, &[(0, 9), (5, 0)]).is_empty(), "no such cluster, no weather");
    }

    fn snow() -> (WeatherSystemDefinition, WeatherTypePopulation) {
        let t = WeatherParticleType {
            name: "flakes".into(),
            fade_distance: [0.0, 1.0, 3.5, 4.5],
            fade_height: [-500.0, -499.0, 500.0, 600.0],
            particle_count: (4.0, 4.0),
            particle_radius: (0.2, 0.3),
            color_lower: [0.5, 1.0, 1.0, 1.0],
            color_upper: [0.5, 1.0, 1.0, 1.0],
            sequences: vec![(1, false)],
            ..WeatherParticleType::default()
        };
        let system = WeatherSystemDefinition { tag: TagRef::default(), types: vec![t] };
        let population = weather_still_population(&system, 0.0, 1).remove(0);
        (system, population)
    }

    /// Halo CE's weather runs on the level clock: falling snow in a wind
    /// gives other corners a second on; a paused clock (the same time)
    /// keeps the corners, and going back to 0 gives the still's again.
    /// Control: the same feed with no physics, no acceleration and no wind
    /// moves only by the drift (0.001 a frame), far less than the fall.
    #[test]
    fn ce_weather_moves_on_the_level_clock() {
        use blam_sim::effects::weather_halo1::{AIR_DENSITY, MASS_OF_DENSITY, WeatherPointPhysics, WeatherWindDefinition};
        let feed_of = |physics: bool| {
            let (mut system, _) = snow();
            if physics {
                let density = 0.03;
                system.types[0].point_physics = Some(WeatherPointPhysics {
                    mass_over_radius_cubed: density * MASS_OF_DENSITY,
                    air_buoyancy: 1.0 - 2.0 * density / (density + AIR_DENSITY),
                    air_friction: 8000.0,
                    ..WeatherPointPhysics::default()
                });
            }
            let populations = weather_still_population(&system, 0.0, 1);
            let wind = physics.then(|| WeatherWind {
                definition: WeatherWindDefinition { velocity: (0.6, 1.0), variation_area: [0.87, 0.35], local_variation_weight: 0.5, local_variation_rate: 1.5, damping: 0.7 },
                direction: [1.0, 0.0, 0.0],
                magnitude: 1.0,
                state: WeatherWindState::new(1),
            });
            let simulation = WeatherSimulation::new(populations, wind, 1, CE_WEATHER_FRAME_RATE);
            let white = Arc::new(Image::Flat(crate::app::model_preview::materials::TextureImage { rgba: Arc::new(vec![255; 4].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }));
            CeWeatherFeed {
                definitions: system.types.clone(),
                frames: vec![Vec::new()],
                images: system.types.iter().map(|_| Arc::clone(&white)).collect(),
                polyhedra: Vec::new(),
                fog: None,
                state: Mutex::new(CeWeatherState { simulation, view: None, parts: Vec::new() }),
            }
        };
        let camera = crate::app::model_preview::next::camera::FreeCamera { position: blam_tags::math::RealPoint3d { x: 0.1, y: 0.1, z: 0.1 }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([640, 360]);
        let places = |feed: &CeWeatherFeed| -> Vec<u8> { feed.corners(0, &view).bytes.to_vec() };
        let positions = |feed: &CeWeatherFeed| -> Vec<[f32; 3]> { feed.state.lock().unwrap().simulation.populations[0].particles.iter().map(|p| p.position).collect() };
        let feed = feed_of(true);
        let still = places(&feed);
        let still_positions = positions(&feed);
        assert!(!still.is_empty(), "snow in view");
        feed.advance_to(1.0);
        let later = places(&feed);
        assert_ne!(later, still, "a second on, the snow has moved");
        feed.advance_to(1.0);
        assert_eq!(places(&feed), later, "paused: the same corners");
        feed.advance_to(0.0);
        assert_eq!(places(&feed), still, "back to 0: the still");
        // How far the particles went in a second, against the control's drift.
        let moved = |feed: &CeWeatherFeed, from: &[[f32; 3]]| -> f32 {
            let now = positions(feed);
            // Box-local positions wrap at 4.5: take the shorter way round.
            let gap = |a: f32, b: f32| { let d = (a - b).abs(); d.min(4.5 - d) };
            now.iter().zip(from).map(|(a, b)| (0..3).map(|k| gap(a[k], b[k]).powi(2)).sum::<f32>().sqrt()).sum::<f32>() / now.len().max(1) as f32
        };
        feed.advance_to(1.0);
        let fall = moved(&feed, &still_positions);
        let control = feed_of(false);
        let control_still = positions(&control);
        control.advance_to(1.0);
        let drift = moved(&control, &control_still);
        assert!((drift - 0.06).abs() < 0.01, "control: only the drift, 60 frames × 0.001: {drift}");
        assert!(fall > 4.0 * drift, "the snow falls and blows ({fall}) beyond the drift ({drift})");
    }

    /// Each visible flake is one screen-facing quad around its place, its
    /// radius out along the view's axes, its alpha faded; a shelter around
    /// the camera leaves no quad.
    #[test]
    fn ce_weather_quads_face_the_screen_where_it_is_not_sheltered() {
        let (system, population) = snow();
        let view = ViewFrame { eye: [0.1, 0.1, 0.1], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let sprites = weather_sprites_for_view(&system.types[0], &population, view.eye, view.forward, &[], &[]);
        assert!(!sprites.is_empty());
        let frames = vec![vec![[0.5, 0.0, 0.5, 0.5]]];
        let corners = ce_weather_corners(&system.types[0], &population, &sprites, &frames, &view);
        assert_eq!(corners.len(), sprites.len() * 6);
        for (quad, sprite) in corners.chunks(6).zip(&sprites) {
            let particle = &population.particles[sprite.particle];
            for corner in quad {
                let off: Vec<f32> = (0..3).map(|k| corner.place[k] - sprite.position[k]).collect();
                assert!(off[0].abs() < 1e-5, "facing the screen: no depth offset");
                let reach = (off[1] * off[1] + off[2] * off[2]).sqrt();
                assert!((reach - particle.radius * 2f32.sqrt()).abs() < 1e-4, "a corner sits √2 radii out");
                assert!((0.5..=1.0).contains(&corner.sprite[0]) && (0.0..=0.5).contains(&corner.sprite[1]), "inside its frame");
                assert!((corner.color[3] - 0.5 * sprite.fade).abs() < 1e-6);
            }
        }
        let shelter = WeatherPolyhedron {
            center: [0.0; 3],
            radius: 1.0,
            planes: vec![[1.0, 0.0, 0.0, -100.0], [-1.0, 0.0, 0.0, -100.0], [0.0, 1.0, 0.0, -100.0], [0.0, -1.0, 0.0, -100.0], [0.0, 0.0, 1.0, -100.0], [0.0, 0.0, -1.0, -100.0]],
        };
        let sheltered = weather_sprites_for_view(&system.types[0], &population, view.eye, view.forward, &[], &[shelter]);
        assert!(ce_weather_corners(&system.types[0], &population, &sheltered, &frames, &view).is_empty());
    }

    /// `wrap_to_tile`: a point inside the box stays put; one outside comes
    /// back inside, moved by whole box sizes along its axes; the box is the
    /// frustum's width and height at `far`, from `near` ahead, and a lens
    /// narrower than the game's smallest takes the smallest.
    #[test]
    fn weather_tile_wraps_into_the_view_box() {
        let lens = TileLens { tan_half_fov_y: 1.0, aspect: 2.0 };
        // Looking down +x, up +z: left is +y.
        let tile = WeatherTile::new([10.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.5, 3.0], lens);
        assert_eq!(tile.size, [2.5, 12.0, 6.0]);
        assert_eq!(tile.axes[1], [0.0, 1.0, 0.0]);
        assert_eq!(tile.corner, [10.5, -6.0, -3.0]);
        let inside = [12.0, 1.0, -2.0];
        assert_eq!(tile.wrap(inside), inside, "a point inside stays");
        let behind = [9.0, 1.0, -2.0];
        let wrapped = tile.wrap(behind);
        assert!((wrapped[0] - 11.5).abs() < 1e-5 && wrapped[1] == 1.0 && wrapped[2] == -2.0, "behind the eye comes round one depth ahead: {wrapped:?}");
        let far_off = [10.0 + 100.0, -40.0, 33.0];
        let back = tile.wrap(far_off);
        for (k, (lo, hi)) in [(10.5, 13.0), (-6.0, 6.0), (-3.0, 3.0)].into_iter().enumerate() {
            assert!(back[k] >= lo - 1e-4 && back[k] <= hi + 1e-4, "axis {k}: {back:?}");
        }
        for (k, size) in [2.5, 12.0, 6.0].into_iter().enumerate() {
            let steps = (far_off[k] - back[k]) / size;
            assert!((steps - steps.round()).abs() < 1e-3, "moved by whole boxes on axis {k}");
        }
        // The control: another eye's box puts the same point elsewhere.
        let other = WeatherTile::new([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.5, 3.0], lens);
        assert_ne!(other.wrap(behind), wrapped);
        let narrow = WeatherTile::new([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.5, 3.0], TileLens { tan_half_fov_y: 0.01, aspect: 1.0 });
        assert!((narrow.size[2] - 2.0 * 3.0 * (TILE_SMALLEST_FOV_Y * 0.5).tan()).abs() < 1e-5, "no narrower than the game's smallest field of view");
    }

    /// The user's s3d_turf view (camera (10.82, −2.60, 2.64), cluster 43,
    /// up the street): snow_turf's flakes fill the tile in front of the
    /// view. Its main system holds its `max count` (1750: on the card, past
    /// the processor's 512), and every flake drawn sits in its tile; the
    /// control, the same set held round the camera without the tile (the
    /// old reading), draws a small part of that.
    #[test]
    fn s3d_turf_snow_fills_the_view_tile() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::effects::systems::STILL_TIME;
        use blam_tags::math::RealPoint3d;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("fx/scenery_fx/weather/snow/snow_turf/snow_turf.effect");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let reader = TagReader::new(&source);
        let effect = "fx\\scenery_fx\\weather\\snow\\snow_turf\\snow_turf";
        let camera = FreeCamera { position: RealPoint3d { x: 10.82, y: -2.60, z: 2.64 }, yaw: 1.57, pitch: 0.3, fov_y: 0.0, speed: 1.0 };
        let view = camera.view([1280, 720]);
        let eye = view.position;
        let mut set = weather_set(&reader, &definitions, GameId::Halo3, effect, eye).expect("the snow reads");
        set.advance_still(STILL_TIME);
        let counts: Vec<usize> = (0..set.len()).map(|i| set.particle_count(i)).collect();
        let tiles: Vec<Option<[f32; 2]>> = set.systems().iter().map(|s| s.weather_tile()).collect();
        println!("snow_turf: particles per system {counts:?}, tiles {tiles:?}");
        assert_eq!(tiles[0], Some([0.5, 3.0]), "the flakes' tile is their LOD in and out");
        assert!(counts[0] > 512, "a weather system on the card is not held to the processor's pool: {counts:?}");
        let frame = view_frame_of(&view);
        set.follow_camera(&view);
        let quads = set.quads(&frame);
        // Flakes on screen: a quad's centre inside the view's clip volume
        // (every quad is drawn; the card clips what is off screen).
        let on_screen = |quads: &[crate::app::model_preview::next::effects::systems::SystemQuads]| -> Vec<usize> {
            quads
                .iter()
                .map(|q| {
                    q.corners
                        .chunks(6)
                        .filter(|quad| {
                            let center: [f32; 3] = std::array::from_fn(|k| quad.iter().map(|c| c.place[k]).sum::<f32>() / 6.0);
                            let [x, y, _, w] = view.clip(center);
                            w > 0.0 && x.abs() <= w && y.abs() <= w
                        })
                        .count()
                })
                .collect()
        };
        let drawn = on_screen(&quads);
        let lens = TileLens::of(&view);
        let tile = WeatherTile::new(eye, frame.forward, frame.up, [0.5, 3.0], lens);
        for quad in quads[0].corners.chunks(6) {
            let center: [f32; 3] = std::array::from_fn(|k| quad.iter().map(|c| c.place[k]).sum::<f32>() / 6.0);
            let away: [f32; 3] = std::array::from_fn(|k| center[k] - tile.corner[k]);
            for (axis, size) in tile.axes.iter().zip(tile.size) {
                let along = away[0] * axis[0] + away[1] * axis[1] + away[2] * axis[2];
                assert!(along >= -0.05 && along <= size + 0.05, "a flake outside its tile: {center:?}");
            }
        }
        // The control: the old reading, the flakes round the camera untiled.
        let mut held = weather_set(&reader, &definitions, GameId::Halo3, effect, eye).expect("the snow reads");
        held.advance_still(STILL_TIME);
        let old = on_screen(&held.quads(&frame));
        println!("snow_turf: flakes drawn per system, tiled {drawn:?}, untiled {old:?}");
        assert!(drawn[0] > 2 * old[0].max(1), "the tile brings the flakes in front of the view: {drawn:?} against {old:?}");
        // The flakes stay in the world: a small turn moves only those the
        // box leaves.
        let turned = FreeCamera { yaw: 1.60, ..camera }.view([1280, 720]);
        set.follow_camera(&turned);
        let again = set.quads(&view_frame_of(&turned));
        // Each flake by its quad's centre (its place: a corner turns with the
        // view, and the wrap re-expresses a place in the turned box's axes,
        // so a kept flake matches to rounding, not bit for bit).
        let centres = |corners: &[ParticleCorner]| -> Vec<[f32; 3]> { corners.chunks(6).map(|q| std::array::from_fn(|k| q.iter().map(|c| c.place[k]).sum::<f32>() / 6.0)).collect() };
        let before = centres(&quads[0].corners);
        let after = centres(&again[0].corners);
        let near = |a: &[f32; 3], b: &[f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        let kept = after.iter().filter(|a| before.iter().any(|b| near(a, b))).count();
        println!("snow_turf: {kept} of {} flakes where they were after a small turn", before.len());
        assert!(kept * 2 > before.len(), "most flakes stay put in the world");
        // The control: a turn of half a circle puts most flakes elsewhere.
        let behind = FreeCamera { yaw: 1.57 + std::f32::consts::PI, ..camera }.view([1280, 720]);
        set.follow_camera(&behind);
        let away = centres(&set.quads(&view_frame_of(&behind))[0].corners);
        let stayed = away.iter().filter(|a| before.iter().any(|b| near(a, b))).count();
        println!("snow_turf: {stayed} of {} flakes where they were after turning round", before.len());
        assert!(stayed * 2 < before.len(), "turning round brings the flakes round in front");
    }

    /// Two triangles making a flat square at height `z`, `half` out from
    /// `(cx, cy)`.
    fn roof(cx: f32, cy: f32, half: f32, z: f32) -> Vec<[[f32; 3]; 3]> {
        let (a, b, c, d) = ([cx - half, cy - half, z], [cx + half, cy - half, z], [cx + half, cy + half, z], [cx - half, cy + half, z]);
        vec![[a, b, c], [a, c, d]]
    }

    /// The weather occlusion map: under a roof inside the box a flake
    /// hides; above it, beside it under open sky, or over a floor it shows;
    /// a roof above the box's top (ten units over the camera) is clipped and
    /// shelters nothing (the control); an upright wall covers no texel.
    #[test]
    fn weather_occlusion_hides_what_is_under_a_roof() {
        let camera = [0.0, 0.0, 2.0];
        let mut triangles = roof(0.0, 0.0, 2.0, 5.0);
        triangles.extend(roof(0.0, 0.0, 50.0, 0.0));
        triangles.push([[3.0, -1.0, 0.0], [3.0, 1.0, 0.0], [3.0, 0.0, 8.0]]);
        let shelter = WeatherShelter::from_triangles(triangles);
        let mut map = OcclusionMap::new(&shelter, camera, 4.5);
        assert!(map.sheltered([0.0, 0.0, 3.0]), "under the roof");
        assert!(map.sheltered([1.0, -1.0, 4.9]), "just under the roof");
        assert!(!map.sheltered([0.0, 0.0, 6.0]), "above the roof");
        assert!(!map.sheltered([3.5, 0.0, 3.0]), "beside the roof, over the floor");
        assert!(!map.sheltered([3.0, 0.0, 3.0]), "an upright wall shelters nothing");
        assert!(map.sheltered([3.5, 0.0, -0.5]), "under the floor");
        assert!((map.height(0.0, 0.0) - 5.0).abs() < 1e-4);
        // Past the box's edge the sampler clamps to the edge texel.
        assert!((map.height(40.0, 0.0) - 0.0).abs() < 1e-4);
        // The control: the same roof above the box's top shelters nothing.
        let high = WeatherShelter::from_triangles(roof(0.0, 0.0, 2.0, 12.5));
        let mut clipped = OcclusionMap::new(&high, camera, 4.5);
        assert!(!clipped.sheltered([0.0, 0.0, 3.0]), "a roof past the box's top is clipped");
        let low = WeatherShelter::from_triangles(roof(0.0, 0.0, 2.0, 11.5));
        assert!(OcclusionMap::new(&low, camera, 4.5).sheltered([0.0, 0.0, 3.0]), "inside the box it shelters");
    }

    /// Sidewinder's snow (`gpu occlusion (weather only)`, the one kit
    /// weather that sets it) under a roof a unit over the camera: every
    /// flake drawn is above the roof; the control, the same set with no
    /// shelter, draws flakes below it. s3d_turf's snow sets no occlusion,
    /// so it never reads one.
    #[test]
    fn sidewinder_snow_hides_under_a_roof() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::effects::systems::STILL_TIME;
        use blam_tags::math::RealPoint3d;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/dlc/sidewinder/sky/snow_sidewinder.effect");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let reader = TagReader::new(&source);
        let turf = weather_set(&reader, &definitions, GameId::Halo3, "fx\\scenery_fx\\weather\\snow\\snow_turf\\snow_turf", [0.0; 3]).expect("turf's snow reads");
        assert!(!turf.systems().iter().any(|s| s.weather_occluded()), "s3d_turf's snow is not occluded in the game either");
        let effect = "levels\\dlc\\sidewinder\\sky\\snow_sidewinder";
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.4, fov_y: 0.0, speed: 1.0 };
        let view = camera.view([1280, 720]);
        let frame = view_frame_of(&view);
        let roof_z = 1.0;
        let drawn_below = |shelter: Option<Arc<WeatherShelter>>| -> (usize, usize) {
            let mut set = weather_set(&reader, &definitions, GameId::Halo3, effect, view.position).expect("the snow reads");
            assert!(set.systems().iter().any(|s| s.weather_occluded()), "sidewinder's snow is occluded");
            set.shelter = shelter;
            set.advance_still(STILL_TIME);
            set.follow_camera(&view);
            let quads = set.quads(&frame);
            let centres: Vec<[f32; 3]> = quads.iter().flat_map(|q| q.corners.chunks(6).map(|quad| std::array::from_fn(|k| quad.iter().map(|c| c.place[k]).sum::<f32>() / 6.0))).collect();
            (centres.len(), centres.iter().filter(|c| c[2] < roof_z - 0.01).count())
        };
        let shelter = Arc::new(WeatherShelter::from_triangles(roof(0.0, 0.0, 40.0, roof_z)));
        let (open_total, open_below) = drawn_below(None);
        let (roofed_total, roofed_below) = drawn_below(Some(shelter));
        println!("sidewinder snow: open {open_total} flakes ({open_below} below the roof line), roofed {roofed_total} ({roofed_below} below)");
        assert!(open_below > 0, "the control draws flakes below the roof line");
        assert_eq!(roofed_below, 0, "under the roof nothing is drawn");
        assert!(roofed_total > 0, "above the roof the snow still falls");
    }

    /// A weather type's blend is its list number's own (alpha-multiply add
    /// for c10's swamp bugs), not alpha blend; a number past the list
    /// blends as alpha blend.
    #[test]
    fn ce_weather_blends_are_their_list_numbers() {
        let mut definition = WeatherParticleType::default();
        for (number, blend) in [(0, FramebufferBlend::AlphaBlend), (3, FramebufferBlend::Add), (4, FramebufferBlend::Subtract), (7, FramebufferBlend::AlphaMultiplyAdd), (9, FramebufferBlend::AlphaBlend)] {
            definition.blend_function = number;
            assert_eq!(weather_blend(&definition), blend, "{number}");
        }
    }

    /// CE-FX-AUDIT: a weather type drawn `parallel to direction` (b30's
    /// water debris, c10's rain) lies along its particle's velocity, and
    /// with `fade when perpendicular` fades as it turns to face the eye
    /// (`build_sprite`). Control: screen facing, the same particle's quad
    /// lies in the view's plane and keeps its alpha.
    #[test]
    fn ce_weather_parallel_lies_along_its_velocity() {
        let (system, mut population) = snow();
        let view = ViewFrame { eye: [0.1, 0.1, 0.1], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let mut definition = system.types[0].clone();
        definition.render_direction_source = 0;
        for particle in &mut population.particles {
            particle.velocity = [0.0, 0.0, -3.0];
            particle.rotation = 0.0;
        }
        let sprites = weather_sprites_for_view(&definition, &population, view.eye, view.forward, &[], &[]);
        assert!(!sprites.is_empty());
        let frames = vec![vec![[0.0, 0.0, 1.0, 1.0]]];
        let along = |strip: &[[f32; 5]; 4]| [strip[1][0] - strip[0][0], strip[1][1] - strip[0][1], strip[1][2] - strip[0][2]];
        definition.render_mode = 1;
        definition.fade_mode = 1;
        let parallel = ce_weather_strips(&definition, &population, &sprites, &frames, &view);
        definition.render_mode = 0;
        definition.fade_mode = 0;
        let facing = ce_weather_strips(&definition, &population, &sprites, &frames, &view);
        for ((p, p_color), (f, f_color)) in parallel.iter().zip(&facing) {
            let a = along(p);
            assert!(a[0].abs() < 1e-4 && a[1].abs() < 1e-4 && a[2].abs() > 1e-3, "across runs along the fall: {a:?}");
            let b = along(f);
            assert!(b[2].abs() < 1e-4 && b[1].abs() > 1e-3, "control: screen facing runs along the view's right: {b:?}");
            assert!(p_color[3] <= f_color[3] + 1e-6, "fading when perpendicular takes alpha off");
        }
    }

    /// Snowbound's sky names weather; its clusters are counted by whether
    /// their setting starts any, and a stand-in object reads the snow as
    /// particle systems that run, follow the camera and draw around it.
    #[test]
    fn snowbound_weather_starts_and_follows_the_camera() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::games::halo3::effects::skya_weather_effects;
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::effects::layer::EffectsLayer;
        use crate::app::model_preview::next::effects::shader::CORNER_BYTES;
        use crate::app::model_preview::next::effects::systems::STILL_TIME;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        use blam_tags::math::RealPoint3d;
        use blam_sim::scenario::scenario_level_assembly::halo3_level_assembly;
        use blam_sim::tag_files::TagProvider as _;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/snowbound/snowbound.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: "levels\\multi\\snowbound\\snowbound".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("snowbound loads");
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let assembly = halo3_level_assembly(&loaded.level, &mut provider);
        let skya = assembly.atmosphere.as_ref().expect("snowbound has an atmosphere").tag.clone();
        let skya = provider.read_tag(&skya.group, &skya.path).expect("the sky reads");
        let effects = skya_weather_effects(&skya.root());
        let mut weathered = 0;
        let mut clear = 0;
        let mut first = None;
        for (slot, bsp) in assembly.bsps.iter().enumerate() {
            for cluster in 0..bsp.atmosphere_settings.len() as u16 {
                let started = halo3_weather(&assembly, &effects, &[(slot, cluster)]);
                if started.is_empty() {
                    clear += 1;
                } else {
                    weathered += 1;
                    first = first.or_else(|| started.first().cloned());
                }
            }
        }
        println!("snowbound: {} settings with weather, {weathered} clusters weathered, {clear} clear", effects.iter().flatten().count());
        let snow = first.expect("some cluster of snowbound starts its weather");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let reader = TagReader::new(&source);
        let camera = [0.0, 0.0, 10.0];
        let mut set = weather_set(&reader, &definitions, GameId::Halo3, &snow.effect.path, camera).expect("the snow reads");
        set.advance_still(STILL_TIME);
        println!("snowbound: {} has {} systems", snow.effect.path, set.len());
        let looking = |eye: [f32; 3]| FreeCamera { position: RealPoint3d { x: eye[0], y: eye[1], z: eye[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([640, 360]);
        let mut scene = Scene::default();
        let layer = EffectsLayer::attach(vec![set], &mut scene, &looking(camera), Some(TargetRef::Depth));
        println!("snowbound: {:?}, notes {:?}", layer.counts, layer.notes);
        assert!(!layer.instances().is_empty(), "the snow has systems to draw");
        // Every drawn part's corners for a view, by the material's own feed.
        let places = |view: &View| -> Vec<[f32; 3]> {
            let feed = &layer.feeds[0];
            (0..feed.with_set(|set| set.len()))
                .flat_map(|part| {
                    let data = feed.corners(part, view);
                    data.bytes.as_chunks::<CORNER_BYTES>().0.iter().map(|v| std::array::from_fn(|k| f32::from_le_bytes(v[k * 4..k * 4 + 4].try_into().expect("four bytes")))).collect::<Vec<[f32; 3]>>()
                })
                .collect()
        };
        let here = places(&looking(camera));
        println!("snowbound: {} corners", here.len());
        assert!(!here.is_empty(), "the snow draws at the still's moment");
        // The control: the same systems with their distance LOD (not marked
        // weather), seen from their own place (inside `LOD in distance`),
        // emit nothing.
        let object = stand_in_object(&definitions, GameId::Halo3, &snow.effect.path).expect("the stand-in");
        let markers = origin_markers(&reader, &snow.effect.path).expect("the markers");
        let frame = |marker: &RenderModelPreviewMarker| (MarkerFrame { axes: marker.axes, position: marker.position, node: marker.node_index, bind: None }, 0);
        let plain: Vec<_> = read_particles(&reader, &object, 0, &markers, frame).into_iter().map(Arc::new).collect();
        let mut by_distance = ParticleSet::new("control".to_owned(), plain, translation(camera));
        by_distance.advance_to(STILL_TIME, camera);
        let view_frame = view_frame_of(&looking(camera));
        let control: usize = by_distance.quads(&view_frame).iter().map(|q| q.corner_count()).sum();
        assert_eq!(control, 0, "a distance LOD at the camera emits nothing: the weather rule is what draws");
        let mean = |points: &[[f32; 3]]| -> [f32; 3] { std::array::from_fn(|k| points.iter().map(|p| p[k]).sum::<f32>() / points.len() as f32) };
        let moved = [camera[0] + 100.0, camera[1], camera[2]];
        let there = places(&looking(moved));
        let (a, b) = (mean(&here), mean(&there));
        assert!((b[0] - a[0] - 100.0).abs() < 1.0, "the weather follows the camera: {a:?} then {b:?}");
    }
}
