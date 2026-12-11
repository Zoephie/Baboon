//! A Halo 3 level's layers composed into its scene, on the load's worker,
//! and their per-frame values. Owned by B-10.
//!
//! After the structure (`scene_build::dress_halo3`), in the frame's order
//! (`c_player_view::render`, MCC `0x180285378`; digest §2):
//!
//! 1. B-7's placed objects (`halo3_level_objects`, lit by E-H's `Sh9Light`,
//!    their cubemaps from E-H's cluster lists), meshed and shaded by B-5's
//!    `Halo3ObjectMeshes`. They draw in the frame's own albedo, static
//!    lighting and sorted transparents stages (tag `OBJECT`); B-5's lit entry
//!    answers both [`STATIC_LIGHTING`] and [`TRANSPARENT`] through
//!    [`ObjectEntries`], so blended object parts sort with the structure's.
//! 2. B-8's layers through [`Halo3LayerMaterials`]: water (stage 5),
//!    runtime decals (albedo pass 0, static lighting pass 1), decorators
//!    (the albedo stage's first draw), patchy fog (in the transparents'
//!    sort).
//! 3. B-7's lighting rig ([`Halo3LightingRig`]) over everything above:
//!    caster mirrors, shadow boxes, expensive-light volumes and flare quads
//!    as a layer, and per view ([`Halo3Frame::per_view`]) its stages: per
//!    caster a shadow map and its apply (`c_lightmap_shadows_view::render`,
//!    Ares `render/render_lightmap_shadows.cpp`), per expensive light its
//!    shadow map and volume (`c_lights_view`, `render/render_lights.cpp`),
//!    and the flares' occlusion resolve and draw; the rig's three targets
//!    after the frame's own ([`Halo3Frame::targets`]). The lights' scale is
//!    `m_light_intensity_scale = illum_render_scale × g_render_light_intensity
//!    (1) × scripted (1)` (Ares `render_view.inl:143`, set from
//!    `get_illum_render_scale` in `render_player_view.cpp:1109`).
//!
//!    W4: the flocks' settled boids join the placed objects before they are
//!    meshed (`effects::flocks`, [`Halo3Frame::flocks`]), so they mesh, light,
//!    cast shadows and fade as objects do.
//!
//! 4. FX's particles ([`compose_effects`]): every created object's
//!    attached systems that start at rest ([`HALO3_EFFECT_OBJECTS`]: effect
//!    scenery, and scenery such as riverworld's man cannons) (as the object preview loads them, lit by
//!    the object's `Sh9Light` through `ravi_constants`) and the skya's
//!    weather effects (`effect_new_weather`, at the camera), each run to
//!    `STILL_TIME`; drawn by a per-view particle stage at
//!    [`Halo3Slot::Transparents`] with its own visible set: the scenery
//!    always, a weather effect while the camera's cluster names its setting
//!    (`change_pvs` takes every PVS cluster's; the view globals keep only
//!    the camera's cluster, so the camera's alone is read).
//!
//!    W3's distortion: when the particles hold distortion systems, the
//!    per-view closure adds the half-size accumulate before the particle
//!    stage and the copy + apply after the transparents; the distortion
//!    target sits after the rig's three.
//!
//! W4's level gates (tests `w4::*`): decals, decorators, water, patchy fog
//! and the lighting rig each change a kit level's pixels, flocks are placed
//! and drawn on guardian, colour grading changes s3d_reactor.
//!
//! The host draws an immutable `Arc<LevelScene>`, so what changes each
//! frame changes through interior mutability: the level state's view
//! globals and last view (every Halo 3 material reads them per draw), and
//! patchy fog's sheets ([`Halo3Frame::update`]), from
//! `debug_frame::visible_level`.

use std::sync::{Arc, Mutex};

use blam_sim::cubemaps::cubemap::ClusterCubemaps;
use blam_sim::decorators::decorator_bake::decorator_bake_inputs_load;
use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::scenario::scenario_level_assembly::Halo3LevelAssembly;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_runtime_decals::runtime_decal_inputs_load;
use blam_sim::tag_files::TagProvider;

use super::provider::SourceProvider;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::decorators::{decorator_models_load, halo3_decorators_layer};
use crate::app::model_preview::next::games::halo3::decals::halo3_decals_layer;
use crate::app::model_preview::next::games::halo3::level_frame::{
    Halo3LayerMaterials, Halo3LevelState, Halo3Scene, Halo3Slot, LevelSource, STATIC_LIGHTING, TRANSPARENT, halo3_view_projection,
    layer_targets,
};
use crate::app::model_preview::next::games::halo3::materials::{Halo3LevelObjectState, LIT};
use crate::app::model_preview::next::games::halo3::object_frame::Halo3ObjectMeshes;
use crate::app::model_preview::next::games::halo3::objects::{
    Halo3ObjectInputs, Halo3ObjectModel, PlacedObjects, halo3_level_objects, halo3_place_object_meshes,
};
use crate::app::model_preview::next::games::halo3::flares::{Halo3Flares, halo3_flare_sources};
use crate::app::model_preview::next::games::halo3::lights::{Halo3Lights, LightCaps, halo3_level_lights, structure_marker_light_palettes_load};
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
use crate::app::model_preview::next::games::halo3::shadows::{Halo3LightingRig, RigFrame, RigTargets, ShadowSettings};
use crate::app::model_preview::next::games::halo3::sky;
use crate::app::model_preview::next::games::halo3::transparents::{
    Layer, PatchyFog, PatchyFogGlobals, PatchyFogSetting, PatchyFogWeighted, patchy_fog_constants, patchy_fog_layer,
};
use crate::app::model_preview::next::games::halo3::water::{WaterSetup, halo3_water_layer_with, water_inputs_load, water_volumes_load};
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, MaterialPasses, PassRef, RegionMask, Scene, VertexKind};
use crate::app::model_preview::next::scene::mesh::MeshId;
use crate::app::model_preview::next::stages::{StageDesc, StageView, TargetDesc};
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::model_preview::next::effects::layer::{EffectsLayer, LayerCounts as EffectCounts, SetFeed, particle_stage};
use crate::app::model_preview::next::effects::scenery::{EffectSceneryLoader, SceneryObjects};
use crate::app::model_preview::next::effects::systems::{ParticleSet, STILL_TIME};
use crate::app::model_preview::next::effects::weather::{halo3_weather, weather_set};
use crate::app::model_preview::next::games::halo3::effects::skya_weather_effects;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::effects::distortion::{
    DistortionResolution, DistortionTargets, apply_stages, distortion_shaders, distortion_target, half_distortion_stage,
};
use crate::app::model_preview::next::effects::flocks::{FlockPlacement, append_flock_creatures, flock_instances_read, level_flock_creatures};
use crate::app::model_preview::next::games::halo3::level_frame::SCENE_COPY;
use crate::app::model_preview::next::stages::TargetRef;
use blam_sim::render::render_objects_static_lighting::ravi_constants;

/// The flocks' generator seed: the same level shows the same flocks.
pub const FLOCK_SEED: u64 = 0x0F10_C4B0_1D5E_ED00;

/// Drawables of each kind in a scene (instances by tag).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayerCounts {
    pub objects: usize,
    pub decals: usize,
    pub decorators: usize,
    pub water: usize,
    pub patchy_fog: usize,
}

impl LayerCounts {
    /// The instances of `scene` whose tags are each kind's (`instances`:
    /// which to count; all when `None`).
    pub fn of(scene: &Scene, instances: Option<&[u32]>) -> Self {
        let mut out = Self::default();
        let mut count = |tags: DrawableTags| {
            out.objects += usize::from(tags.intersects(DrawableTags::OBJECT));
            out.decals += usize::from(tags.intersects(DrawableTags::DECAL.union(DrawableTags::DECAL_LIT)));
            out.decorators += usize::from(tags.intersects(DrawableTags::DECORATOR));
            out.water += usize::from(tags.intersects(DrawableTags::WATER));
            out.patchy_fog += usize::from(tags.intersects(DrawableTags::PATCHY_FOG));
        };
        match instances {
            Some(list) => list.iter().filter_map(|&i| scene.instances.get(i as usize)).for_each(|i| count(i.tags)),
            None => scene.instances.iter().for_each(|i| count(i.tags)),
        }
        out
    }
}

/// B-5's object materials as the level frame asks for them: its lit entry
/// ([`LIT`]) answers the frame's [`STATIC_LIGHTING`] (opaque parts) and
/// [`TRANSPARENT`] (blended parts, in the shared sort); every per-draw
/// answer is the inner material's.
pub struct ObjectEntries {
    pub inner: Arc<dyn MaterialPasses>,
    /// Added to the inner material's sort offset: the sky's
    /// [`sky::SKY_SORT_OFFSET`], else 0.
    pub sort_bias: f32,
}

impl ObjectEntries {
    fn map(entry: EntryName) -> EntryName {
        if entry == STATIC_LIGHTING || entry == TRANSPARENT { LIT } else { entry }
    }
}

impl MaterialPasses for ObjectEntries {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(Self::map(entry), vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(Self::map(entry))
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.inner.uniforms(Self::map(entry))
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(Self::map(entry))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(Self::map(entry), draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.inner.draw_textures(Self::map(entry), draw)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.inner.draw_uniforms(Self::map(entry), draw)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset() + self.sort_bias
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(Self::map(entry))
    }
}

/// Patchy fog's per-frame state. Its quad was built for `built` (the scene
/// is immutable once built): each frame draws it with `View_Projection` =
/// this view's projection × `built`'s view, which puts the quad at this
/// view's screen corners at view depth 1 (the quad is fixed in the built
/// camera's frame). Its `world_space` varying stays the built quad's, so
/// the eye terms are written against `built` ([`built_eye_constants`]): the
/// view ray the height fade and the sun term read is `built`'s ray through
/// the pixel, a known difference while the camera has turned since the load
/// (a move alone is exact).
pub struct PatchyFogDraw {
    pub fog: PatchyFog,
    pub settings: Vec<PatchyFogSetting>,
    pub built: View,
}

/// What a Halo 3 level updates each frame (the decorators and every
/// explicit material read the view's globals per draw from the level state;
/// patchy fog's sheets move with the camera).
#[derive(Default)]
pub struct Halo3Frame {
    pub patchy_fog: Option<Mutex<PatchyFogDraw>>,
    /// Stages made per view (object shadows: a stage per caster with its
    /// own view; expensive lights), added to the frame at their slots by
    /// `LevelScene::frame` from the level view's last view.
    pub per_view: Vec<PerViewStages>,
    /// Targets the per-view stages draw into, appended to the frame's own
    /// when it has exactly the count given (the rig's: object shadow, light
    /// shadow, flare occlusion after `halo3_frame`'s seven).
    pub targets: Option<(u32, Vec<TargetDesc>)>,
    /// FX's particles, also captured by `per_view`.
    pub effects: Option<Arc<Halo3Effects>>,
    /// The flocks' boids placed as creatures with the objects (W4).
    pub flocks: Option<FlockPlacement>,
    /// The sky objects' instances, by sky index (F8-SKY): the view keeps
    /// only its `skies[0]`'s ([`Self::keep_visible_sky`]).
    pub skies: sky::SkyInstances,
}

/// The level's particles (module doc, step 4).
pub struct Halo3Effects {
    /// Each effect scenery set's place and scene instances.
    pub scenery: Vec<([f32; 3], Vec<u32>)>,
    /// Each weather effect's skya setting and scene instances.
    pub weather: Vec<(u16, Vec<u32>)>,
    pub feeds: Vec<Arc<SetFeed>>,
    pub counts: EffectCounts,
}

impl Halo3Effects {
    /// The instances drawn while the camera's cluster has skya setting
    /// `setting`: every effect scenery set's, and the weather of that setting.
    pub fn drawn(&self, setting: Option<u16>) -> Vec<(u32, f32)> {
        let scenery = self.scenery.iter().flat_map(|(_, list)| list.iter());
        let weather = self.weather.iter().filter(|(at, _)| Some(*at) == setting).flat_map(|(_, list)| list.iter());
        scenery.chain(weather).map(|&instance| (instance, 1.0)).collect()
    }
}

/// The skya setting of the camera's cluster (E-H's `get_atmosphere_setting`).
fn camera_setting(state: &Halo3LevelState) -> Option<u16> {
    let cluster = state.view().cluster?;
    let (_, selections) = state.clusters.iter().find(|(bsp, _)| *bsp == cluster.bsp)?;
    selections.atmosphere.get(usize::from(cluster.cluster)).copied().flatten()
}

/// The lighting rig and what its stages are made from each view.
pub struct LevelRig {
    pub rig: Halo3LightingRig,
    pub objects: Halo3LevelObjects,
    pub lights: Halo3Lights,
    pub flares: Halo3Flares,
    /// The scene index of the rig layer's first instance.
    pub base: u32,
}

impl LevelRig {
    /// This view's rig stages: shadows (default throttles), expensive
    /// lights at the view's light scale, flares.
    pub fn stages(&self, view: &View, state: &Halo3LevelState) -> Vec<(Halo3Slot, StageDesc)> {
        let caps = LightCaps { intensity_scale: state.view().camera_fx.illum_scale(), time: state.frame_time(), ..LightCaps::default() };
        let shadows = ShadowSettings::default();
        let frame = RigFrame { objects: &self.objects, lights: &self.lights, view, shadows: &shadows, caps: &caps, flares: true };
        self.rig.frame_stages(self.base, &frame)
    }
}

/// A source of per-view stages (see [`Halo3Frame::per_view`]).
pub type PerViewStages = Box<dyn Fn(&View) -> Vec<(Halo3Slot, StageDesc)> + Send + Sync>;

fn flat(m: &[[f32; 4]; 4]) -> Vec<f32> {
    m.iter().flatten().copied().collect()
}

impl Halo3Frame {
    /// Keep in `visible` only the sky object of the view's `skies[0]`
    /// (`state.view().sky`, after `state.update_view`): `expand_sky_object`
    /// draws that one sky; with no visible cluster seeing a sky, none.
    pub fn keep_visible_sky(&self, visible: &mut VisibleSet, state: &Halo3LevelState) {
        sky::keep_visible_sky(visible, &self.skies, state.view().sky);
    }

    /// This frame's values for `view` (the level view's camera at its
    /// size), after `state.update_view`, the moment held: [`Self::update_at`]
    /// with no step.
    pub fn update(&self, state: &Halo3LevelState, view: &View) {
        self.update_at(state, view, 0.0);
    }

    /// [`Self::update`] with the wind drifting the sheets for `dt` seconds:
    /// the live view's step between its frames (`debug_frame::advance_level`).
    /// A still view holds one moment (the preview's rule for every animated
    /// layer, never the wall clock: that made two draws of one frame differ
    /// by 30,000 px on guardian), so a still passes 0 and only the camera's
    /// own movement moves the sheets.
    pub fn update_at(&self, state: &Halo3LevelState, view: &View, dt: f32) {
        let Some(fog) = &self.patchy_fog else { return };
        let Ok(mut fog) = fog.lock() else { return };
        let weights = setting_weights(state, fog.settings.len());
        let weighted = PatchyFogWeighted::accumulate(&fog.settings, &weights);
        let draws = weighted.draws(&fog.fog.globals);
        let spacing = fog.fog.globals.distance_between_sheets;
        fog.fog.state.advance(view, weighted.wind_direction, spacing, dt);
        let shown = if draws { weighted } else { PatchyFogWeighted { density: 0.0, ..weighted } };
        let mut constants = patchy_fog_constants(view, &fog.fog.globals, &shown, &fog.fog.state);
        built_eye_constants(&mut constants, &fog.built, view);
        // The quad is fixed in the built camera's frame: this projection of
        // that camera's view puts it at this view's screen corners.
        let fixed = View { view: fog.built.view, ..*view };
        constants.push(("View_Projection".into(), flat(&halo3_view_projection(&fixed))));
        let borrowed: Vec<(&str, &[f32])> = constants.iter().map(|(n, v)| (n.as_str(), v.as_slice())).collect();
        fog.fog.material.set_values(&borrowed);
    }
}

/// Patchy fog's eye terms for a quad built at `built` and drawn from `view`.
/// The pixel stage takes its view ray as `normalize(world_space −
/// eye_position)`, and `world_space` is the built quad's corner (the
/// vertex stage passes the vertex through). With this view's eye that ray
/// points from wherever the camera now stands toward the built camera's
/// quad, a direction unrelated to the pixel once the camera has moved (from
/// guardian's clusters the starting camera's quad sits ~95 units off and
/// 23 up, so every sheet's height fade read heights above the fog). So
/// `eye_position` stays the built eye, which makes the ray the built
/// camera's ray through the pixel (this view's own while the camera has not
/// turned since the load), and the height fade's base moves to this eye:
/// the shader's height is `ray.z · d + eye_position.z`, so `attenuation_data.x`
/// (the full-intensity height) takes `built.z − view.z`, which gives
/// `exp(k · (full − (ray.z · d + view.z)))`, the engine's height at this eye
/// (`render_patchy_fog.cpp`'s constants, D.5.4).
pub fn built_eye_constants(constants: &mut [(String, Vec<f32>)], built: &View, view: &View) {
    let lift = built.position[2] - view.position[2];
    for (name, value) in constants.iter_mut() {
        match name.as_str() {
            "eye_position" => *value = vec![built.position[0], built.position[1], built.position[2], 1.0],
            "attenuation_data" => {
                if let Some(full) = value.first_mut() {
                    *full += lift;
                }
            }
            _ => {}
        }
    }
}

/// The view's cluster weights by skya setting: the camera cluster's setting
/// alone (as the level frame's atmosphere weighs it).
fn setting_weights(state: &Halo3LevelState, count: usize) -> Vec<f32> {
    let mut weights = vec![0.0; count];
    let globals = state.view();
    let setting = globals.cluster.and_then(|c| {
        let (_, selections) = state.clusters.iter().find(|(bsp, _)| *bsp == c.bsp)?;
        selections.atmosphere.get(usize::from(c.cluster)).copied().flatten()
    });
    if let Some(slot) = setting.and_then(|s| weights.get_mut(usize::from(s))) {
        *slot = 1.0;
    }
    weights
}

/// What composing added.
#[derive(Default)]
pub struct Halo3Composed {
    pub placed: PlacedObjects,
    pub frame: Halo3Frame,
    /// Stages the layer materials name (registered with the frame).
    pub shaders: Vec<ShaderStage>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    /// The lighting rig, also captured by `frame.per_view`.
    pub rig: Option<Arc<LevelRig>>,
    /// Wall time per step.
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

fn add(scene: &mut Halo3Scene, layer: Layer, notes: &mut Vec<String>) {
    notes.extend(layer.notes.iter().cloned());
    scene.add_layer(layer.into());
}

/// Compose `level`'s objects and B-8's layers into `scene` (module doc).
pub fn compose_halo3_layers(
    level: &Level,
    assembly: &Halo3LevelAssembly,
    source: &LevelSource,
    state: &Arc<Halo3LevelState>,
    scene: &mut Halo3Scene,
) -> Halo3Composed {
    let mut out = Halo3Composed::default();
    let mut timings = super::scene_build::Timings::start();
    let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let tag_source = source.tag_source();

    // 1. Objects (B-7 placed, B-5 meshed and shaded).
    let lighting: Vec<Sh9Light> = assembly.object_lights.iter().map(|l| l.light).collect();
    let cubemaps: Vec<Option<ClusterCubemaps>> = assembly.bsps.iter().map(|b| b.cubemaps.clone()).collect();
    let mut objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &lighting, cubemaps: &cubemaps }, &mut provider);
    out.notes.extend(objects.warnings.iter().cloned());
    // The flocks' settled boids, creatures beside the placed objects
    // (`effects::flocks`), so they mesh, light, cast and fade as objects do.
    match provider.read_tag("scenario", &level.scenario.path) {
        Ok(tag) => {
            let instances = flock_instances_read(&tag.root());
            drop(tag);
            let mut warnings = Vec::new();
            let creatures = level_flock_creatures(level, &instances, &mut provider, FLOCK_SEED, &mut warnings);
            let mut placed = append_flock_creatures(&mut objects, &creatures, level, &cubemaps, &mut provider);
            placed.warnings.extend(warnings);
            out.notes.extend(placed.warnings.iter().cloned());
            out.frame.flocks = Some(placed);
        }
        Err(error) => out.notes.push(format!("flocks: {}: {error:?}", level.scenario.path)),
    }
    let first_material = scene.scene.materials.len();
    let (first_instance, first_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
    let mut shaders = Halo3Shaders::new(&tag_source);
    {
        // Each object's change colours, sphere and device values reach its
        // draws through its instance's pick id (B-5's shared materials).
        let mut meshes = Halo3ObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct, Some(Arc::from(objects.lights.clone())))
            .with_objects(Halo3LevelObjectState::of(&objects))
            // Placed objects fog and expose as the level's view does, as the
            // sky does (every render method's fog, `render_method_submit`).
            .with_level(Arc::clone(state));
        let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask| -> Vec<(MeshId, [f32; 12])> { meshes.build(s, m, r) };
        out.placed = halo3_place_object_meshes(&mut scene.scene, &objects, &mut build);
        out.notes.extend(meshes.notes.iter().cloned());
    }
    for entry in &mut scene.scene.materials[first_material..] {
        entry.passes = Arc::new(ObjectEntries { inner: Arc::clone(&entry.passes), sort_bias: 0.0 });
    }
    scene.record_span("halo3 objects", first_instance, first_mesh);
    timings.step("objects (placed, meshed, shaded)");

    // 1b. The sky objects (`create_sky_objects`; `sky` module doc), after
    // the placed objects, meshed apart so their materials are their own and
    // their transparents take the sky's sort offset.
    let mut sky_warnings = Vec::new();
    let skies = sky::append_sky_objects(&mut objects, level, &state.skies, &mut provider, &mut sky_warnings);
    out.notes.extend(sky_warnings);
    let first_material = scene.scene.materials.len();
    let (first_instance, first_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
    {
        // The sky's render methods fog as their flags say with the view's
        // atmosphere and draw at the view's exposure, as every render
        // method does (`render_method_submit_volatile_per_shader`):
        // riverworld's dome takes `haze_skydome` (setting 1), its blue
        // (F10-SKYATM).
        let mut meshes = Halo3ObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct, Some(Arc::from(objects.lights.clone())))
            .with_objects(Halo3LevelObjectState::of(&objects))
            .with_level(Arc::clone(state));
        let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask| -> Vec<(MeshId, [f32; 12])> { meshes.build(s, m, r) };
        out.frame.skies = sky::place_sky_objects(&mut scene.scene, &objects, &skies, &mut build);
        out.notes.extend(meshes.notes.iter().map(|n| format!("sky: {n}")));
    }
    for entry in &mut scene.scene.materials[first_material..] {
        entry.passes = Arc::new(ObjectEntries { inner: Arc::clone(&entry.passes), sort_bias: sky::SKY_SORT_OFFSET });
    }
    scene.record_span("halo3 sky", first_instance, first_mesh);
    timings.step("sky objects");

    // 2. B-8's layers.
    let targets = layer_targets();
    let mut materials = Halo3LayerMaterials::new(&tag_source, &source.definitions_root, Arc::clone(state));
    let mut explicit = Halo3Shaders::new(&tag_source);
    let water = water_inputs_load(&mut provider, level);
    // W5: the tessellated patch, under-water fog and the cull flip.
    let water_setup = WaterSetup { volumes: water_volumes_load(&mut provider, level), state: Some(Arc::clone(state)), ..WaterSetup::default() };
    add(scene, halo3_water_layer_with(level, &water, &mut materials, &targets, water_setup, Some(&mut explicit)), &mut out.notes);
    timings.step("water");
    let systems = runtime_decal_inputs_load(&mut provider, level);
    add(scene, halo3_decals_layer(&assembly.decals, &systems, &mut materials, &targets), &mut out.notes);
    timings.step("decals");
    let decorator_inputs = decorator_bake_inputs_load(&mut provider, level);
    let models = decorator_models_load(&mut provider, &decorator_inputs);
    out.notes.extend(models.warnings.iter().cloned());
    let sun = |bsp: u8, _cluster: u16| sky::camera_bsp_sun(level, &state.skies, Some(bsp));
    let layer = halo3_decorators_layer(
        &assembly.decorators,
        &decorator_inputs,
        &models,
        &mut explicit,
        &mut materials,
        &targets,
        &Some(Arc::clone(state)),
        &sun,
    );
    add(scene, layer, &mut out.notes);
    timings.step("decorators");
    if let Some(skya) = &assembly.atmosphere {
        match provider.read_tag(&skya.tag.group, &skya.tag.path) {
            Ok(tag) => {
                let root = tag.root();
                let globals = PatchyFogGlobals::read(&root);
                let settings = PatchyFogSetting::read_all(&root);
                let built = super::scene_build::starting_camera(&scene.scene).view([1280, 720]);
                let first_mesh = scene.scene.meshes.len() as u32;
                if let Some((layer, mut fog)) = patchy_fog_layer(&mut explicit, &mut materials, &targets, Some(Arc::clone(state)), globals, &built, &mut out.notes) {
                    fog.mesh = MeshId(fog.mesh.0 + first_mesh);
                    add(scene, layer, &mut out.notes);
                    out.frame.patchy_fog = Some(Mutex::new(PatchyFogDraw { fog, settings, built }));
                }
            }
            Err(error) => out.notes.push(format!("patchy fog: {}: {error:?}", skya.tag.path)),
        }
    }
    out.notes.extend(materials.failures.iter().cloned());
    out.shaders = std::mem::take(&mut materials.stages);
    timings.step("patchy fog");

    // 4. FX's particles (before the rig, which takes no particle as a caster).
    let first_fx = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
    let effects = compose_effects(level, assembly, source, &mut provider, &mut scene.scene, &mut out.notes);
    scene.record_span("effects", first_fx.0, first_fx.1);
    // W3's distortion target sits after the rig's targets.
    let distortion = TargetRef::Frame(RigTargets::halo3().base + RigTargets::descs().len() as u32);
    if let Some(effects) = effects {
        let effects = Arc::new(effects);
        let bends = effects.counts.distortions > 0;
        if bends {
            scene.shaders.extend(distortion_shaders());
        }
        let (lit, depth, fx_state, made) = (targets.lit[0], targets.depth, Arc::clone(state), Arc::clone(&effects));
        out.frame.per_view.push(Box::new(move |view: &View| {
            let instances = made.drawn(camera_setting(&fx_state));
            if instances.is_empty() {
                return Vec::new();
            }
            let visible = VisibleSet { instances, objects: Vec::new() };
            let mut stages = Vec::new();
            if bends {
                // W3: `submit_distortions` at the game's half size, before the particles.
                stages.push((Halo3Slot::Transparents, half_distortion_stage(distortion, view, Some(visible.clone()))));
            }
            let mut stage = particle_stage(lit, depth);
            stage.view = Some(Arc::new(StageView { view: *view, visible: Some(visible), viewport: None }));
            stages.push((Halo3Slot::Transparents, stage));
            if bends {
                // `apply_distortions`: after the transparents and patchy fog,
                // before the rig's flares (this closure is pushed before the rig's).
                let targets = DistortionTargets { color: lit, copy: SCENE_COPY, distortion };
                stages.extend(apply_stages(&targets, DistortionResolution::Half).into_iter().map(|s| (Halo3Slot::AfterTransparents, s)));
            }
            stages
        }));
        out.frame.effects = Some(effects);
    }
    timings.step("effects (scenery and weather particles)");

    // 3. B-7's lighting rig, over every caster above.
    let (palettes, palette_warnings) = structure_marker_light_palettes_load(level, &mut provider);
    out.notes.extend(palette_warnings);
    let lights = halo3_level_lights(level, &palettes, Some(&objects), &mut provider);
    out.notes.extend(lights.warnings.iter().cloned());
    let flares = halo3_flare_sources(level, &objects, &lights, 0.0, &mut provider);
    out.notes.extend(flares.warnings.iter().cloned());
    let targets = RigTargets::halo3();
    let base_targets = targets.base;
    let mut rig = Halo3LightingRig::new(&scene.scene, &objects, &lights, &flares, &tag_source, targets);
    let base = scene.scene.instances.len() as u32;
    scene.add_layer(rig.take_layer());
    let rig = Arc::new(LevelRig { rig, objects, lights, flares, base });
    let mut descs = RigTargets::descs();
    descs.push(distortion_target());
    out.frame.targets = Some((base_targets, descs));
    let (made, state) = (Arc::clone(&rig), Arc::clone(state));
    out.frame.per_view.push(Box::new(move |view: &View| made.stages(view, &state)));
    out.rig = Some(rig);
    timings.step("lights, flares and the lighting rig");
    out.timings = timings.done();
    out
}

/// Which created objects start their attached effects in a Halo 3 or ODST
/// level: every one. `object_new` runs `attachments_new` for every object
/// (Ares `objects.cpp:2268`), which runs `attachments_update` for all but
/// effect scenery (`objects.cpp:10430`); it starts each `effect` attachment
/// looping whose `primary scale` is unset or active (`objects.cpp:10586`).
/// Riverworld's man cannons are plain scenery (`man_cannon.scenery` under
/// `levels\multi\riverworld\fx`, a null model attaching the effect);
/// FX's effect-scenery-only rule (`SceneryObjects::of_game`) left them
/// dark. Objects whose effects all name a scale (vehicles' engines, weapons'
/// charge) start none.
pub const HALO3_EFFECT_OBJECTS: SceneryObjects = SceneryObjects::Attached;

/// FX's particle sets of `level` attached to `scene` (module doc, step 4),
/// or `None` with nothing to draw.
fn compose_effects(
    level: &Level,
    assembly: &Halo3LevelAssembly,
    source: &LevelSource,
    provider: &mut SourceProvider,
    scene: &mut Scene,
    notes: &mut Vec<String>,
) -> Option<Halo3Effects> {
    let tag_source = source.tag_source();
    // A still: each set at full detail, whatever the camera. Every created
    // object's attached effects, not effect scenery's alone (F11-OBJECTS:
    // [`HALO3_EFFECT_OBJECTS`]).
    let mut loader = EffectSceneryLoader::new(&tag_source, source.game).with_objects(HALO3_EFFECT_OBJECTS);
    let mut sets: Vec<ParticleSet> = loader.sets(level, STILL_TIME, None);
    notes.extend(loader.notes.iter().cloned());
    for set in &mut sets {
        if let Some(light) = set.object.and_then(|object| assembly.object_lights.get(object as usize)) {
            set.lighting = ravi_constants(&light.light, 1.0);
        }
    }
    let scenery_sets = sets.len();
    let built = super::scene_build::starting_camera(scene).view([1280, 720]);
    let mut weather_settings = Vec::new();
    if let Some(skya) = &assembly.atmosphere {
        match provider.read_tag(&skya.tag.group, &skya.tag.path) {
            Ok(tag) => {
                let effects = skya_weather_effects(&tag.root());
                // Every cluster's setting: which draws is picked per view.
                let clusters: Vec<(usize, u16)> = assembly
                    .bsps
                    .iter()
                    .enumerate()
                    .flat_map(|(slot, bsp)| (0..bsp.atmosphere_settings.len() as u16).map(move |cluster| (slot, cluster)))
                    .collect();
                let reader = TagReader::new(&tag_source);
                for weather in halo3_weather(assembly, &effects, &clusters) {
                    match weather_set(&reader, &source.definitions_root, source.game, &weather.effect.path, built.position) {
                        Ok(mut set) => {
                            set.advance_still(STILL_TIME);
                            weather_settings.push(weather.setting);
                            sets.push(set);
                        }
                        Err(why) => notes.push(why),
                    }
                }
            }
            Err(error) => notes.push(format!("weather: {}: {error:?}", skya.tag.path)),
        }
    }
    if sets.is_empty() {
        return None;
    }
    let origins: Vec<[f32; 3]> = sets.iter().map(ParticleSet::origin).collect();
    let layer = EffectsLayer::attach(sets, scene, &built, Some(layer_targets().depth));
    notes.extend(layer.notes.iter().cloned());
    let scenery = (0..scenery_sets).map(|set| (origins[set], layer.instances_of(set).to_vec())).collect();
    let weather = weather_settings.iter().enumerate().map(|(k, &setting)| (setting, layer.instances_of(scenery_sets + k).to_vec())).collect();
    Some(Halo3Effects { scenery, weather, feeds: layer.feeds.clone(), counts: layer.counts })
}

/// The slots a composed scene's stages sit in, for reports.
pub fn slot_names(stages: &[(Halo3Slot, StageDesc)]) -> Vec<(Halo3Slot, &'static str)> {
    stages.iter().map(|(slot, stage)| (*slot, stage.name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::stages::executor::tests::{cube, material, place};
    use crate::app::model_preview::next::scene::PartKind;
    use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;

    /// F11-OBJECTS: riverworld's man cannons (plain scenery attaching an
    /// unscaled effect) get particle sets under the compose's rule
    /// ([`HALO3_EFFECT_OBJECTS`]); control: FX's effect-scenery-only rule
    /// gives them none. No parked vehicle starts an effect (every vehicle
    /// effect names a scale: engines on `driver_seat_power`, boost). Prints
    /// the counts.
    #[test]
    fn riverworld_man_cannons_start_their_effects() {
        use crate::app::model_preview::next::effects::systems::STILL_TIME;
        use blam_sim::objects::object_placement::{CreationOptions, ObjectType};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let names = |objects: SceneryObjects| -> Vec<String> {
            let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(objects);
            let sets = loader.sets(&level, STILL_TIME, None);
            println!("riverworld {objects:?}: {} sets; notes {:?}; names {:?}", sets.len(), loader.notes, sets.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
            sets.into_iter().map(|s| s.name.to_ascii_lowercase()).collect()
        };
        let placed_cannons = level
            .objects
            .iter()
            .filter(|o| level.scenario.placements[o.placement as usize].definition.as_ref().is_some_and(|d| d.path.to_ascii_lowercase().contains("man_cannon\\")))
            .count();
        let ours = names(HALO3_EFFECT_OBJECTS);
        let cannons = ours.iter().filter(|n| n.contains("man_cannon")).count();
        let vehicles = level
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| level.scenario.placements[o.placement as usize].kind == ObjectType::Vehicle)
            .filter(|(i, _)| ours.iter().any(|n| n.ends_with(&format!("(object {i})"))))
            .count();
        println!("riverworld: {placed_cannons} man cannon objects created, {cannons} man cannon sets, {vehicles} vehicle sets");
        assert!(placed_cannons > 0, "riverworld creates its man cannons");
        assert!(cannons > 0, "the man cannons' effects start");
        assert_eq!(vehicles, 0, "a parked vehicle's effects all name a scale");
        let fx = names(SceneryObjects::EffectScenery);
        assert!(!fx.iter().any(|n| n.contains("man_cannon")), "control: the effect-scenery rule leaves the man cannons dark");
    }

    /// The object alias hands the frame's lit entries to B-5's lit entry,
    /// and nothing else: albedo stays albedo, an unknown entry is unknown.
    #[test]
    fn object_entries_map_the_frame_entries_to_the_lit_one() {
        assert_eq!(ObjectEntries::map(STATIC_LIGHTING), LIT);
        assert_eq!(ObjectEntries::map(TRANSPARENT), LIT);
        let albedo = crate::app::model_preview::next::games::halo3::level_frame::ALBEDO;
        assert_eq!(ObjectEntries::map(albedo), albedo);
        assert_ne!(ObjectEntries::map(EntryName("water")), LIT);
    }

    /// Counts follow the tags, and a list counts only what it names.
    #[test]
    fn layer_counts_follow_the_tags() {
        let mut scene = Scene::default();
        scene.meshes.push(cube(crate::app::model_preview::next::scene::MaterialId(0), PartKind::Opaque, 1.0));
        scene.materials.push(material([1.0; 4]));
        for tags in [DrawableTags::OBJECT, DrawableTags::DECAL, DrawableTags::DECAL_LIT, DrawableTags::DECORATOR, DrawableTags::STRUCTURE] {
            let mut instance = place(0, IDENTITY_TRANSFORM, 0);
            instance.tags = tags;
            scene.instances.push(instance);
        }
        let all = LayerCounts::of(&scene, None);
        assert_eq!(all, LayerCounts { objects: 1, decals: 2, decorators: 1, water: 0, patchy_fog: 0 });
        let some = LayerCounts::of(&scene, Some(&[0, 4]));
        assert_eq!(some, LayerCounts { objects: 1, ..Default::default() });
    }

    /// Patchy fog's eye terms: the pixel stage's height for sheet distance
    /// `d` is `ray.z · d + eye_position.z` with `ray = normalize(world_space
    /// − eye_position)` and `world_space` the built quad's corner, faded by
    /// `exp(k · (attenuation_data.x − height))`. Drawn from a camera moved
    /// (not turned) from the built one, the written constants give the
    /// engine's fade at the new eye: the ray through the corner from there,
    /// the height above the new eye. The control, this view's own eye and
    /// height, reads a ray toward the far quad and another fade.
    #[test]
    fn patchy_fog_eye_terms_follow_a_moved_camera() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo3::transparents::patchy_fog_quad;
        use blam_tags::math::RealPoint3d;
        let camera = |x: f32, y: f32, z: f32| FreeCamera { position: RealPoint3d { x, y, z }, yaw: 0.8, pitch: -0.35, fov_y: 1.2, speed: 1.0 }.view([480, 270]);
        let (built, view) = (camera(-61.0, -74.0, 40.0), camera(8.0, -10.0, 17.0));
        let quad = patchy_fog_quad(&built, 100.0);
        // The bottom-left corner (vertex 1, 24 bytes each): its ray looks
        // down, while the ray from the moved eye to it climbs toward the
        // built camera.
        let corner: [f32; 3] = std::array::from_fn(|k| f32::from_le_bytes(quad.vertices[24 + k * 4..24 + k * 4 + 4].try_into().expect("four bytes")));
        let (full, k) = (8.5_f32, 0.55_f32);
        let globals = PatchyFogGlobals { distance_between_sheets: 2.0, ..PatchyFogGlobals::default() };
        let weighted = PatchyFogWeighted { full_intensity_height: full, half_intensity_height: full + std::f32::consts::LN_2 / k, density: 1.0, ..PatchyFogWeighted::default() };
        let state = crate::app::model_preview::next::games::halo3::transparents::PatchyFogState::default();
        let shader_fade = |constants: &[(String, Vec<f32>)], d: f32| {
            let get = |name: &str| constants.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).expect(name);
            let (eye, attenuation) = (get("eye_position"), get("attenuation_data"));
            let ray: [f32; 3] = std::array::from_fn(|i| corner[i] - eye[i]);
            let length = ray.iter().map(|v| v * v).sum::<f32>().sqrt();
            (attenuation[1] * (attenuation[0] - (ray[2] / length * d + eye[2]))).exp().min(1.0)
        };
        // The engine's: the pixel's ray from this eye (the same turn as the
        // built camera's, so the built ray through the corner).
        let ray: [f32; 3] = std::array::from_fn(|i| corner[i] - built.position[i]);
        let length = ray.iter().map(|v| v * v).sum::<f32>().sqrt();
        let engine = |d: f32| (k * (full - (ray[2] / length * d + view.position[2]))).exp().min(1.0);
        let own = patchy_fog_constants(&view, &globals, &weighted, &state);
        let mut written = own.clone();
        built_eye_constants(&mut written, &built, &view);
        for d in [2.0_f32, 8.0, 16.0] {
            let (want, got, control) = (engine(d), shader_fade(&written, d), shader_fade(&own, d));
            println!("d {d}: engine {want:e}, written {got:e}, this eye's own {control:e}");
            assert!((got - want).abs() <= want * 1e-3 + 1e-12, "the written terms give the engine's fade ({got} vs {want})");
            // At d 2 the own terms read 0.007 against 0.018; at 16, 0.001 against 1.
            assert!((control - want).abs() > want * 0.3, "the control must disagree ({control} vs {want})");
        }
        // Unmoved, the terms are this view's own.
        let mut same = patchy_fog_constants(&built, &globals, &weighted, &state);
        let before = same.clone();
        built_eye_constants(&mut same, &built, &built);
        assert_eq!(same, before);
    }

    /// FX's level gate: spacecamp's effect scenery (guardian places none) drawn through the Halo 3
    /// frame changes the picture, and the control (the same frame with the
    /// particle stage's visible set emptied) draws exactly the frame without
    /// the particle stage. Cameras sit a few units back from each of the
    /// first effect scenery sets, looking at it; the gate needs one that
    /// shows its particles. Prints the counts.
    #[test]
    fn spacecamp_particles_change_the_level_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
        use crate::core::game::GameId;
        const SIZE: [u32; 2] = [640, 360];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/dlc/spacecamp/spacecamp.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("spacecamp_particles_change_the_level_picture") else {
            return;
        };
        let request = LevelRequest {
            tags_root: tags,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\dlc\\spacecamp\\spacecamp".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("spacecamp loads");
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level has its game frame");
        let effects = halo3.frame.effects.as_ref().expect("spacecamp composes its effect scenery's particles");
        println!("spacecamp effects: {:?}, {} scenery sets, {} weather", effects.counts, effects.scenery.len(), effects.weather.len());
        assert!(effects.counts.drawn > 0, "spacecamp's effect scenery draws particles");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The frame drawn from `camera`, the particle stage as `keep` says:
        // 0 dropped, 1 kept, 2 kept with nothing visible.
        let mut draw = |camera: FreeCamera, keep: u8| -> Vec<u8> {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            assert!(frame.stages.iter().any(|stage| stage.name == "particles"), "the per-view particle stage is in the frame");
            match keep {
                0 => frame.stages.retain(|stage| stage.name != "particles"),
                2 => {
                    for stage in frame.stages.iter_mut().filter(|stage| stage.name == "particles") {
                        stage.view = Some(Arc::new(StageView { view: camera.view(SIZE), visible: Some(VisibleSet::default()), viewport: None }));
                    }
                }
                _ => {}
            }
            let targets = SceneTargets::new(gpu, SIZE);
            let view = camera.view(SIZE);
            let mut last = Vec::new();
            for _ in 0..12 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible.visible, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                if keep == 1 && !shot.stats.errors.is_empty() {
                    println!("  errors {:?}", shot.stats.errors);
                }
                last = shot.ldr;
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count();
        let mut best = 0;
        for (place, _) in effects.scenery.iter().filter(|(_, list)| !list.is_empty()).take(6) {
            let camera = FreeCamera { position: engine_point([place[0] - 6.0, place[1], place[2] + 1.5]), yaw: 0.0, pitch: -0.2, fov_y: 1.2, speed: 1.0 };
            let with = draw(camera, 1);
            let without = draw(camera, 0);
            let empty = draw(camera, 2);
            let changed = differing(&with, &without);
            let control = differing(&empty, &without);
            println!("  at {place:?}: particles change {changed} px; the empty control {control} px");
            assert!(control <= 4, "the stage with nothing visible must draw nothing ({control} px differ)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the particles change the picture (best {best} px)");
    }

    // -----------------------------------------------------------------
    // W4's level gates: each layer's pixels, the lighting rig, flocks and
    // colour grading on kit levels, each with a control that must disagree.

    mod w4 {
        use super::*;
        use crate::app::model_preview::next::scene::bounds::Aabb;
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::camera::View;
        use crate::app::model_preview::next::effects::flocks::flock_instances_read;
        use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxValues, ColorGrading, camera_fx_values};
        use crate::app::model_preview::next::level::halo3_compose::LayerCounts;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::DrawableTags;
        use blam_sim::tag_files::TagProvider;
        use std::sync::Arc;
        use crate::app::model_preview::next::games::halo3::level_frame::halo3_frame;
        use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
        use crate::app::model_preview::next::scene::PickId;
        use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
        use crate::core::game::GameId;

        const SIZE: [u32; 2] = [480, 270];

        /// The Halo 3 kit level `scenario` and a GPU, or `None` (printed) when either is missing.
        fn kit_level(scenario: &str, test: &str) -> Option<(Arc<LoadedLevel>, &'static Gpu)> {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
                return None;
            }
            let gpu = device::gpu_for(test)?;
            let request = LevelRequest {
                tags_root: tags,
                game: GameId::Halo3,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            Some((load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}")), gpu))
        }

        /// The level's frame from `camera` (after the view update), drawn with
        /// the visible instances `keep` keeps; `frame_of` builds the frame
        /// (the level's own when `None`).
        fn shoot(
            loaded: &LoadedLevel,
            gpu: &'static Gpu,
            caches: &mut ResourceCaches,
            camera: FreeCamera,
            frame_of: Option<&dyn Fn(&View) -> FrameDesc>,
            keep: &dyn Fn(u32) -> bool,
        ) -> Vec<u8> {
            shoot_counted(loaded, gpu, caches, camera, frame_of, keep).0
        }

        /// [`shoot`], with the last frame's stats.
        fn shoot_counted(
            loaded: &LoadedLevel,
            gpu: &'static Gpu,
            caches: &mut ResourceCaches,
            camera: FreeCamera,
            frame_of: Option<&dyn Fn(&View) -> FrameDesc>,
            keep: &dyn Fn(u32) -> bool,
        ) -> (Vec<u8>, crate::app::model_preview::next::stages::executor::FrameStats) {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let view = camera.view(SIZE);
            let frame = match frame_of {
                Some(make) => make(&view),
                None => loaded.scene.frame(DebugColour::Game),
            };
            let mut set = visible.visible;
            set.instances.retain(|(i, _)| keep(*i));
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = (Vec::new(), Default::default());
            for _ in 0..12 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &set, caches, &view, encoder, &targets));
                if !shot.stats.errors.is_empty() {
                    println!("  errors {:?}", shot.stats.errors);
                }
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = (shot.ldr, shot.stats);
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        }

        fn differing(a: &[u8], b: &[u8]) -> usize {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count()
        }

        /// Pixels differing by more than `tolerance` in some channel.
        fn differing_by(a: &[u8], b: &[u8], tolerance: u8) -> usize {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| (0..3).any(|k| x[k].abs_diff(y[k]) > tolerance)).count()
        }

        /// A camera `back` units behind `at` (along −x), `up` above, looking at it.
        fn camera_at(at: [f32; 3], back: f32, up: f32) -> FreeCamera {
            let pitch = -(up / back).atan();
            FreeCamera { position: engine_point([at[0] - back, at[1], at[2] + up]), yaw: 0.0, pitch, fov_y: 1.2, speed: 1.0 }
        }

        /// Up to `n` scene instances tagged `tags`, and where each stands:
        /// its mesh's bounds placed by its transform, centred. Decals,
        /// decorators and patchy fog keep world-space vertices under the
        /// identity transform, so the transform alone puts every one at the
        /// origin.
        fn tagged(loaded: &LoadedLevel, tags: DrawableTags, n: usize) -> Vec<(u32, [f32; 3])> {
            let scene = &loaded.scene.scene;
            scene
                .instances
                .iter()
                .enumerate()
                .filter(|(_, i)| i.tags.intersects(tags))
                .map(|(k, i)| (k as u32, scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform).center()))
                .step_by(7)
                .take(n)
                .collect()
        }

        /// A camera `back` units off `at` along `side` (a unit vector in the
        /// ground plane), `up` above, aimed at it.
        fn camera_toward(at: [f32; 3], side: [f32; 2], back: f32, up: f32) -> FreeCamera {
            let yaw = (-side[1]).atan2(-side[0]);
            let pitch = -(up / back).atan();
            FreeCamera { position: engine_point([at[0] + side[0] * back, at[1] + side[1] * back, at[2] + up]), yaw, pitch, fov_y: 1.2, speed: 1.0 }
        }

        /// No cameras beyond the layer's own.
        fn no_cameras(_: &LoadedLevel) -> Vec<FreeCamera> {
            Vec::new()
        }

        /// Cameras square on to the largest decals: 2.5 units out along the
        /// decal's normal (its first vertex's, `decal_layout`'s `NORMAL0` at
        /// byte 20), looking back at its centre, the pitch kept off the
        /// vertical. The layer's own cameras stand 4 units off on four
        /// sides and 2.5 up, which leaves a wall decal behind its wall from
        /// three of them and a floor decal at a grazing 32°; guardian's
        /// stains are 0.4 to 1.2 units across. Prints each decal's size and
        /// pass.
        fn decal_cameras(loaded: &LoadedLevel) -> Vec<FreeCamera> {
            let scene = &loaded.scene.scene;
            let tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
            let mut decals: Vec<(f32, u32)> = scene
                .instances
                .iter()
                .enumerate()
                .filter(|(_, i)| i.tags.intersects(tags))
                .map(|(k, i)| (scene.meshes[i.mesh.0 as usize].desc.bounds.radius(), k as u32))
                .collect();
            decals.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut cameras = Vec::new();
            for &(radius, index) in decals.iter().take(6) {
                let instance = &scene.instances[index as usize];
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                let float = |at: usize| desc.vertices.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes(b.try_into().expect("four bytes")));
                let normal = [float(20), float(24), float(28)];
                let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if length < 1e-3 {
                    continue;
                }
                let toward = normal.map(|v| -v / length);
                let pitch = toward[2].clamp(-1.0, 1.0).asin().clamp(-1.4, 1.4);
                let yaw = if toward[0].abs() + toward[1].abs() > 1e-3 { toward[1].atan2(toward[0]) } else { 0.0 };
                let look = [yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin()];
                let centre = desc.bounds.transformed(&instance.transform).center();
                let position: [f32; 3] = std::array::from_fn(|k| centre[k] - look[k] * 2.5);
                println!("  decal {index}: radius {radius}, tags {:?}, at {centre:?}, normal {normal:?}", instance.tags);
                cameras.push(FreeCamera { position: engine_point(position), yaw, pitch, fov_y: 1.2, speed: 1.0 });
            }
            cameras
        }

        /// Cameras inside the clusters whose atmosphere setting draws patchy
        /// fog (`Patchy Fog` set, sheet density above 0.001: the callback's
        /// test, `render_patchy_fog.cpp:221-224`). Patchy fog draws for the
        /// camera's cluster's setting alone (`setting_weights`), so a camera
        /// outside them sees none. Each camera takes the starting camera's
        /// turn (the quad's: its view ray is the built camera's,
        /// [`built_eye_constants`]), and stands over the middle of the
        /// cluster's placed instances, as low as the cluster allows toward
        /// the setting's full-intensity height (`sea level` + `full intensity
        /// height`: the height fade halves every `half − full` above it, so
        /// a camera far above sees nothing), then at the middle. The lowest
        /// over the fog come first, at most 10.
        fn patchy_fog_cameras(loaded: &LoadedLevel) -> Vec<FreeCamera> {
            let Some(halo3) = loaded.scene.halo3.as_ref() else { return Vec::new() };
            let Some(settings) = halo3.frame.patchy_fog.as_ref().and_then(|fog| fog.lock().ok().map(|fog| fog.settings.clone())) else { return Vec::new() };
            // The pass reads the scene depth and the fog bitmap: a missing
            // one binds white, and a white depth (the near plane) leaves
            // every sheet behind the scene (`explicit_sampler_name`).
            if let Some(fog) = halo3.frame.patchy_fog.as_ref().and_then(|fog| fog.lock().ok()) {
                let textures = &fog.fog.material.textures;
                let keys: Vec<String> = textures.iter().map(|t| format!("{}#{}", t.key.tag, t.key.image)).collect();
                println!("  patchy fog binds {keys:?}");
                let depth = crate::app::model_preview::next::stages::TargetRef::Depth;
                assert!(textures.iter().any(|t| t.frame_target() == Some(depth)), "patchy fog does not bind the scene depth: {keys:?}");
                assert!(!textures.iter().any(|t| t.key.tag.starts_with("<frame:")), "patchy fog binds a missing texture: {keys:?}");
            }
            let fogged =|setting: u16| settings.get(usize::from(setting)).filter(|s| s.enabled && s.patchy && s.sheet_density > 0.001);
            let start = crate::app::next::level::scene_build::starting_camera(&loaded.scene.scene);
            let scene = &loaded.scene.scene;
            let mut cameras: Vec<(f32, FreeCamera)> = Vec::new();
            for (bsp, selections) in &halo3.state.clusters {
                for (cluster, setting) in selections.atmosphere.iter().enumerate() {
                    let Some(fog) = setting.and_then(fogged) else { continue };
                    let Some(listed) = loaded.scene.bucket_instances.get(&(*bsp, cluster as u16)) else { continue };
                    let bounds = listed.iter().filter_map(|&i| scene.instances.get(i as usize)).fold(Aabb::EMPTY, |all, i| {
                        all.union(scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform))
                    });
                    if bounds.is_empty() {
                        continue;
                    }
                    let top = fog.sea_level + fog.full_intensity_height;
                    let centre = bounds.center();
                    let low = (top + 1.5).clamp(bounds.min[2] + 1.0, centre[2].max(bounds.min[2] + 1.0));
                    println!(
                        "  patchy fog cluster {bsp}:{cluster} (setting {setting:?}, density {}, full intensity at z {top}) about {centre:?}, z {}..{}",
                        fog.sheet_density, bounds.min[2], bounds.max[2]
                    );
                    for z in [low, centre[2]] {
                        let camera = FreeCamera { position: engine_point([centre[0], centre[1], z]), ..start };
                        if !cameras.iter().any(|(_, c)| *c == camera) {
                            cameras.push(((z - top).max(0.0), camera));
                        }
                    }
                }
            }
            cameras.sort_by(|a, b| a.0.total_cmp(&b.0));
            cameras.into_iter().take(10).map(|(_, camera)| camera).collect()
        }

        /// One layer's pixel control: from cameras at some of its instances
        /// (from four sides each), and those `extra` gives, the frame with the
        /// layer's instances drawn changes at least `bar` pixels against the
        /// frame without them; the control, the same frame drawn twice,
        /// changes at most 4. Prints what it saw.
        fn layer_changes_the_picture(levels: &[&str], tags: DrawableTags, what: &str, bar: usize, test: &str, extra: &dyn Fn(&LoadedLevel) -> Vec<FreeCamera>) {
            let mut seen = None::<usize>;
            for scenario in levels {
                let Some((loaded, gpu)) = kit_level(scenario, test) else { return };
                let counts = LayerCounts::of(&loaded.scene.scene, None);
                println!("{scenario}: {counts:?}");
                let layer: Vec<u32> = (0..loaded.scene.scene.instances.len() as u32).filter(|&i| loaded.scene.scene.instances[i as usize].tags.intersects(tags)).collect();
                if layer.is_empty() {
                    continue;
                }
                let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                // The transform's place first (what water's gate was seen from),
                // then each instance's bounds from four sides, the starting
                // camera and the layer's own.
                let placed: Vec<(u32, [f32; 3])> = tagged(&loaded, tags, 4);
                let mut cameras: Vec<FreeCamera> = Vec::new();
                for (i, _) in &placed {
                    let t = loaded.scene.scene.instances[*i as usize].transform;
                    let camera = camera_at([t[9], t[10], t[11]], 6.0, 1.5);
                    if !cameras.contains(&camera) {
                        cameras.push(camera);
                    }
                }
                for (_, at) in &placed {
                    for side in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                        cameras.push(camera_toward(*at, side, 4.0, 2.5));
                    }
                }
                cameras.push(crate::app::next::level::scene_build::starting_camera(&loaded.scene.scene));
                cameras.extend(extra(loaded.as_ref()));
                let mut best = 0;
                for camera in cameras {
                    let (with, drawn) = shoot_counted(&loaded, gpu, &mut caches, camera, None, &|_| true);
                    let again = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
                    let (without, left) = shoot_counted(&loaded, gpu, &mut caches, camera, None, &|i| !layer.contains(&i));
                    let (changed, control) = (differing(&with, &without), differing(&with, &again));
                    let cluster = loaded.scene.halo3.as_ref().and_then(|h| h.state.view().cluster);
                    // Whether the layer drew at all: its draws and instances
                    // are the difference the two frames record.
                    println!(
                        "  {what} at {:?} (cluster {cluster:?}): {changed} px; the redrawn control {control} px; the layer's draws {}, instances {}, triangles {} (without pass {}, layout mismatches {}, missing textures {}, failed pipelines {})",
                        camera.position,
                        i64::from(drawn.draws) - i64::from(left.draws),
                        drawn.instances as i64 - left.instances as i64,
                        drawn.triangles as i64 - left.triangles as i64,
                        drawn.parts_without_pass,
                        drawn.layout_mismatches,
                        drawn.missing_textures,
                        drawn.pipelines_failed,
                    );
                    assert!(control <= 4, "the same frame twice must agree ({control} px)");
                    best = best.max(changed);
                    if best >= bar {
                        break;
                    }
                }
                seen = Some(seen.unwrap_or(0).max(best));
                if best >= bar {
                    break;
                }
            }
            let Some(best) = seen else { panic!("no level of {levels:?} draws any {what}") };
            assert!(best >= bar, "{what}: no camera saw them change the picture (best {best} px, bar {bar})");
        }

        #[test]
        fn halo3_decals_change_the_level_picture() {
            let tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
            layer_changes_the_picture(&["levels\\multi\\guardian\\guardian", "levels\\multi\\riverworld\\riverworld"], tags, "decals", 30, "halo3_decals_change_the_level_picture", &decal_cameras);
        }

        /// What lets the post-albedo decals show: the structure's opaque lit
        /// passes read the albedo stage's target back (`albedo_texture.Load`,
        /// `get_albedo_and_normal`), as the game's do. Counts the structure
        /// materials whose static lighting binds the albedo target; the
        /// control, their albedo entry, must bind it nowhere (it writes it).
        #[test]
        fn halo3_structure_lit_passes_read_the_albedo_target() {
            use crate::app::model_preview::next::games::halo3::level_frame::{ALBEDO, ALBEDO_TARGET};
            use crate::app::model_preview::next::scene::MaterialId;
            let Some((loaded, _gpu)) = kit_level("levels\\multi\\guardian\\guardian", "halo3_structure_lit_passes_read_the_albedo_target") else { return };
            let scene = &loaded.scene.scene;
            let mut materials: Vec<MaterialId> = scene
                .instances
                .iter()
                .filter(|i| i.tags.intersects(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE)))
                .flat_map(|i| scene.meshes[i.mesh.0 as usize].desc.parts.iter().map(|p| p.material))
                .collect();
            materials.sort_by_key(|m| m.0);
            materials.dedup();
            let reads = |entry: EntryName| {
                materials
                    .iter()
                    .filter(|m| scene.materials[m.0 as usize].passes.textures(entry).iter().any(|t| t.frame_target() == Some(ALBEDO_TARGET)))
                    .count()
            };
            let (lit, albedo) = (reads(STATIC_LIGHTING), reads(ALBEDO));
            println!("guardian: {} structure materials; static lighting reads the albedo target in {lit}, the albedo entry in {albedo}", materials.len());
            assert!(lit > 0, "no structure lit pass reads the albedo target");
            assert_eq!(albedo, 0, "the albedo entry writes the target it would read");
        }

        #[test]
        fn halo3_decorators_change_the_level_picture() {
            layer_changes_the_picture(
                &["levels\\multi\\guardian\\guardian", "levels\\multi\\riverworld\\riverworld"],
                DrawableTags::DECORATOR,
                "decorators",
                100,
                "halo3_decorators_change_the_level_picture",
                &no_cameras,
            );
        }

        #[test]
        fn halo3_water_changes_the_level_picture() {
            layer_changes_the_picture(&["levels\\multi\\riverworld\\riverworld", "levels\\multi\\zanzibar\\zanzibar"], DrawableTags::WATER, "water", 200, "halo3_water_changes_the_level_picture", &no_cameras);
        }

        #[test]
        fn halo3_patchy_fog_changes_the_level_picture() {
            layer_changes_the_picture(
                &[
                    "levels\\multi\\guardian\\guardian",
                    // Narrows: one setting, density 100, full intensity
                    // below z 55 (sea -10 + 65), so the whole level is in it.
                    "levels\\multi\\chill\\chill",
                    "levels\\multi\\snowbound\\snowbound",
                    "levels\\multi\\isolation\\isolation",
                    "levels\\multi\\construct\\construct",
                    "levels\\multi\\deadlock\\deadlock",
                    "levels\\solo\\010_jungle\\010_jungle",
                ],
                DrawableTags::PATCHY_FOG,
                "patchy fog",
                200,
                "halo3_patchy_fog_changes_the_level_picture",
                &patchy_fog_cameras,
            );
        }

        /// The level's frame built by hand: its per-view stages but the last
        /// `drop_last` closures (the rig is pushed last), with `post`.
        fn frame_with(loaded: &LoadedLevel, view: &View, post: &crate::app::model_preview::next::games::halo3::camera_fx::PostChain, drop_last: usize) -> FrameDesc {
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let mut stages = halo3.stages.clone();
            let keep = halo3.frame.per_view.len().saturating_sub(drop_last);
            for made in &halo3.frame.per_view[..keep] {
                stages.extend(made(view));
            }
            let mut frame = halo3_frame(post, &stages, &halo3.shaders);
            if let Some((base, targets)) = &halo3.frame.targets
                && frame.targets.len() == *base as usize
            {
                frame.targets.extend(targets.iter().cloned());
            }
            frame
        }

        /// The lighting rig (object shadows, expensive lights, flares) on
        /// guardian changes the picture: the frame with the rig's per-view
        /// stages and layer against the frame without them; the control, the
        /// hand-built frame with the rig kept, draws exactly the level's own.
        #[test]
        fn halo3_lighting_rig_changes_the_level_picture() {
            let Some((loaded, gpu)) = kit_level("levels\\multi\\guardian\\guardian", "halo3_lighting_rig_changes_the_level_picture") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let rig = halo3.rig.as_ref().expect("guardian composes its rig");
            println!("guardian rig: {} objects, rig layer from instance {}", rig.objects.objects.len(), rig.base);
            let base = rig.base;
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let casters: Vec<[f32; 3]> = rig.objects.objects.iter().filter(|o| o.casts_shadow).map(|o| o.sphere.center).step_by(5).take(5).collect();
            let mut cameras: Vec<FreeCamera> = casters.iter().map(|at| camera_at(*at, 5.0, 3.0)).collect();
            cameras.push(crate::app::next::level::scene_build::starting_camera(&loaded.scene.scene));
            let mut best = 0;
            for camera in cameras {
                let own = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
                let kept = shoot(&loaded, gpu, &mut caches, camera, Some(&|v: &View| frame_with(&loaded, v, &halo3.state.view().camera_fx.post_chain(), 0)), &|_| true);
                let without = shoot(&loaded, gpu, &mut caches, camera, Some(&|v: &View| frame_with(&loaded, v, &halo3.state.view().camera_fx.post_chain(), 1)), &|i| i < base);
                let (changed, control) = (differing(&own, &without), differing(&own, &kept));
                println!("  rig at {:?}: {changed} px; the hand-built control {control} px", camera.position);
                assert!(control <= 4, "the hand-built frame must be the level's own ({control} px)");
                best = best.max(changed);
            }
            assert!(best >= 50, "the rig changed no camera's picture (best {best} px)");
        }

        /// Guardian's flocks are placed as creatures: as many boids as the
        /// engine's rules give (every placed flock's `boid count` maximum,
        /// computed here from the tag), each drawn; from a camera at a boid,
        /// the picture with them against without them changes; the control,
        /// removing no instance, changes nothing.
        #[test]
        fn guardian_flocks_are_placed_and_drawn() {
            let Some((loaded, gpu)) = kit_level("levels\\multi\\guardian\\guardian", "guardian_flocks_are_placed_and_drawn") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let flocks = halo3.frame.flocks.as_ref().expect("composing reads the flocks");
            let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
            let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
            let tag = provider.read_tag("scenario", &loaded.level.scenario.path).expect("the scenario reads");
            let instances = flock_instances_read(&tag.root());
            let expected: usize = instances
                .iter()
                .filter(|f| f.has_definition && f.creature.is_some() && !f.not_initially_created && !f.sources.is_empty() && f.bsp.is_some_and(|b| loaded.level.active.contains(b)))
                .map(|f| usize::try_from(f.boid_count.1).unwrap_or(0))
                .sum();
            println!("guardian flocks: {} read, placement {flocks:?}, expected {expected} boids", instances.len());
            assert!(expected > 0, "guardian places flocks");
            assert_eq!(flocks.objects as usize, expected);
            assert_eq!(flocks.drawn, flocks.objects, "every boid creature has a model");
            let rig = halo3.rig.as_ref().expect("rig");
            let boids: Vec<PickId> = (flocks.first_object..flocks.first_object + flocks.objects).map(PickId::object).collect();
            let drawn: Vec<u32> = (0..loaded.scene.scene.instances.len() as u32).filter(|&i| boids.contains(&loaded.scene.scene.instances[i as usize].pick)).collect();
            assert!(!drawn.is_empty(), "the boids' meshes are in the scene");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let mut best = 0;
            for object in rig.objects.objects[flocks.first_object as usize..].iter().step_by(4).take(5) {
                let camera = camera_at(object.sphere.center, 2.5, 0.5);
                let with = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
                let without = shoot(&loaded, gpu, &mut caches, camera, None, &|i| !drawn.contains(&i));
                let control = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
                let (changed, same) = (differing(&with, &without), differing(&with, &control));
                println!("  boid at {:?}: {changed} px; control {same} px", object.sphere.center);
                assert!(same <= 4);
                best = best.max(changed);
            }
            assert!(best >= 20, "no camera saw a boid (best {best} px)");
        }

        /// Colour grading on s3d_reactor (the kit's grading tags are MCC's
        /// s3d levels): the level's grading layer through the composite
        /// changes the picture against the identity LUT; the control, grading
        /// enabled with no block, differs by at most a byte or two per channel.
        #[test]
        fn s3d_reactor_color_grading_changes_the_picture() {
            let Some((loaded, gpu)) = kit_level("levels\\multi\\s3d_reactor\\s3d_reactor", "s3d_reactor_color_grading_changes_the_picture") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let state = &halo3.state;
            let layers: Vec<_> = state.camera_fx.scenario.iter().chain(state.camera_fx.palette.iter().filter_map(|(_, l)| l.as_ref())).collect();
            let graded = layers.iter().find(|l| l.grading.value.enabled).copied().copied().expect("s3d_reactor names a grading tag");
            println!("s3d_reactor grading: {:?}", graded.grading.value);
            let values = camera_fx_values(Some(&graded), state.camera_fx.scenario.as_ref(), state.camera_fx.default.as_ref(), None);
            assert!(values.grading.enabled);
            let identity = CameraFxValues { grading: ColorGrading::OFF, ..values };
            let plain = CameraFxValues { grading: ColorGrading { enabled: true, ..ColorGrading::OFF }, ..values };
            let camera = crate::app::next::level::scene_build::starting_camera(&loaded.scene.scene);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let level: &LoadedLevel = &loaded;
            let mut draw = |v: CameraFxValues| shoot(level, gpu, &mut caches, camera, Some(&move |view: &View| frame_with(level, view, &v.post_chain(), 0)), &|_| true);
            let (with, without, control) = (draw(values), draw(identity), draw(plain));
            let changed = differing_by(&with, &without, 2);
            let same = differing_by(&control, &without, 2);
            println!("  grading changes {changed} px; the no-block control {same} px");
            assert!(same <= (SIZE[0] * SIZE[1] / 100) as usize, "an enabled grading with no block is about the identity ({same} px)");
            assert!(changed >= 1000, "grading changed {changed} px");
        }

        /// F8-SKY's gate: riverworld from its first player spawn (where the
        /// frame's clear showed through) draws its sky object. The frame
        /// with the sky object's instances differs from the frame without
        /// them on many pixels; the control, the same frame twice, agrees.
        /// The view's visible set holds only its `skies[0]`'s instances.
        #[test]
        fn riverworld_sky_draws_from_the_spawn() {
            let Some((loaded, gpu)) = kit_level("levels\\multi\\riverworld\\riverworld", "riverworld_sky_draws_from_the_spawn") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level");
            let skies = halo3.frame.skies.clone();
            let camera = loaded.start_camera();
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk);
            let sky = halo3.state.view().sky;
            let in_sky = |i: u32| skies.iter().any(|(_, r)| r.contains(&i));
            let of_visible_sky = |i: u32| skies.iter().any(|(s, r)| Some(*s) == sky && r.contains(&i));
            let seen: Vec<u32> = visible.visible.instances.iter().map(|(i, _)| *i).filter(|&i| in_sky(i)).collect();
            println!(
                "riverworld: sky objects {skies:?}, the view's sky {sky:?}, {} sky instances visible, camera {:?}",
                seen.len(),
                camera.position
            );
            assert!(!skies.is_empty(), "riverworld's sky is made an object");
            assert!(sky.is_some(), "the spawn's clusters see a sky");
            assert!(!seen.is_empty(), "the view draws its sky");
            assert!(seen.iter().all(|&i| of_visible_sky(i)), "only the view's skies[0] draws");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let with = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
            let again = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
            let without = shoot(&loaded, gpu, &mut caches, camera, None, &|i| !in_sky(i));
            let (changed, control) = (differing(&with, &without), differing(&with, &again));
            println!("riverworld: the sky changes {changed} px of {}; the same frame twice {control} px", SIZE[0] * SIZE[1]);
            assert!(control <= 4, "the same frame twice must agree ({control} px)");
            assert!(changed * 20 >= (SIZE[0] * SIZE[1]) as usize, "the sky must cover the open sky above the spawn ({changed} px)");
        }

        /// F10-SKYATM's gate: riverworld's sky, drawn alone from the spawn
        /// looking up (the lead's level shot camera), is the game's blue day
        /// sky: its dome fogs with its custom setting (`haze_skydome`), whose
        /// inscatter at sky distance outshines the dome's dark constant
        /// colour and its stars. Over the pixels the sky covers, the mean
        /// blue clears the floor and leads red; the control, the same frame
        /// with every render method unfogged (`set_fog_disabled`), is the
        /// dark navy night sky below the floor.
        #[test]
        fn riverworld_sky_fogs_blue_with_its_custom_setting() {
            const BLUE_FLOOR: f32 = 110.0;
            let Some((loaded, gpu)) = kit_level("levels\\multi\\riverworld\\riverworld", "riverworld_sky_fogs_blue_with_its_custom_setting") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level");
            let skies = halo3.frame.skies.clone();
            let in_sky = |i: u32| skies.iter().any(|(_, r)| r.contains(&i));
            let mut camera = loaded.start_camera();
            (camera.position.x, camera.position.y, camera.position.z) = (78.09, -56.76, 2.8);
            (camera.yaw, camera.pitch) = (-1.32, 0.45);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let empty = shoot(&loaded, gpu, &mut caches, camera, None, &|_| false);
            let fogged = shoot(&loaded, gpu, &mut caches, camera, None, &in_sky);
            halo3.state.set_fog_disabled(true);
            let unfogged = shoot(&loaded, gpu, &mut caches, camera, None, &in_sky);
            halo3.state.set_fog_disabled(false);
            let covered: Vec<usize> = fogged
                .as_chunks::<4>()
                .0
                .iter()
                .zip(empty.as_chunks::<4>().0)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| i)
                .collect();
            let mean = |shot: &[u8]| -> [f32; 3] {
                let pixels = shot.as_chunks::<4>().0;
                let mut sum = [0.0f32; 3];
                for &i in &covered {
                    for (s, c) in sum.iter_mut().zip(pixels[i]) {
                        *s += f32::from(c);
                    }
                }
                sum.map(|s| s / covered.len().max(1) as f32)
            };
            let (with, without) = (mean(&fogged), mean(&unfogged));
            println!(
                "riverworld sky: {} px covered of {}; mean rgb fogged {with:?}, unfogged {without:?} (floor {BLUE_FLOOR})",
                covered.len(),
                SIZE[0] * SIZE[1]
            );
            assert!(covered.len() * 4 >= (SIZE[0] * SIZE[1]) as usize, "looking up, the sky fills the picture ({} px)", covered.len());
            assert!(with[2] >= BLUE_FLOOR && with[2] > with[0], "the fogged sky is bright blue: {with:?}");
            assert!(without[2] < BLUE_FLOOR, "the control: unfogged, the dome is the dark night sky: {without:?}");
        }
    }
}
