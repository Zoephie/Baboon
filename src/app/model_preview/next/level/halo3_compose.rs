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
//! 4. FX's particles ([`compose_effects`]): every created effect scenery
//!    object's attached systems (as the object preview loads them, lit by
//!    the object's `Sh9Light` through `ravi_constants`) and the skya's
//!    weather effects (`effect_new_weather`, at the camera), each run to
//!    `STILL_TIME`; drawn by a per-view particle stage at
//!    [`Halo3Slot::Transparents`] with its own visible set: the scenery
//!    always, a weather effect while the camera's cluster names its setting
//!    (`change_pvs` takes every PVS cluster's; the view globals keep only
//!    the camera's cluster, so the camera's alone is read).
//!
//! The host draws an immutable `Arc<LevelScene>`, so what changes each
//! frame changes through interior mutability: the level state's view
//! globals and last view (every Halo 3 material reads them per draw), and
//! patchy fog's sheets ([`Halo3Frame::update`]), from
//! `debug_frame::visible_level`.

use std::sync::{Arc, Mutex};
use std::time::Instant;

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
use crate::app::model_preview::next::games::halo3::water::{halo3_water_layer, water_inputs_load};
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, MaterialPasses, PassRef, RegionMask, Scene, VertexKind};
use crate::app::model_preview::next::scene::mesh::MeshId;
use crate::app::model_preview::next::stages::{StageDesc, StageView, TargetDesc};
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::model_preview::next::effects::layer::{EffectsLayer, LayerCounts as EffectCounts, SetFeed, particle_stage};
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::effects::systems::{ParticleSet, STILL_TIME};
use crate::app::model_preview::next::effects::weather::{halo3_weather, weather_set};
use crate::app::model_preview::next::games::halo3::effects::skya_weather_effects;
use crate::app::model_preview::load::TagReader;
use blam_sim::render::render_objects_static_lighting::ravi_constants;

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
        self.inner.sort_offset()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(Self::map(entry))
    }
}

/// Patchy fog's per-frame state. Its quad was built for `built` (the scene
/// is immutable once built): each frame draws it with `View_Projection` =
/// this view's projection × `built`'s view, which puts the quad at this
/// view's screen corners at view depth 1 (the quad is fixed in the built
/// camera's frame). Its `world_space` varying stays the built quad's: the
/// view vector the height fade reads is `built`'s, a known difference while
/// the camera has turned since the load.
pub struct PatchyFogDraw {
    pub fog: PatchyFog,
    pub settings: Vec<PatchyFogSetting>,
    pub built: View,
    last: Option<Instant>,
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
        let caps = LightCaps { intensity_scale: state.view().camera_fx.illum_scale(), ..LightCaps::default() };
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
    /// This frame's values for `view` (the level view's camera at its
    /// size), after `state.update_view`.
    pub fn update(&self, state: &Halo3LevelState, view: &View) {
        let Some(fog) = &self.patchy_fog else { return };
        let Ok(mut fog) = fog.lock() else { return };
        let now = Instant::now();
        let dt = fog.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.25));
        fog.last = Some(now);
        let weights = setting_weights(state, fog.settings.len());
        let weighted = PatchyFogWeighted::accumulate(&fog.settings, &weights);
        let draws = weighted.draws(&fog.fog.globals);
        let spacing = fog.fog.globals.distance_between_sheets;
        fog.fog.state.advance(view, weighted.wind_direction, spacing, dt);
        let shown = if draws { weighted } else { PatchyFogWeighted { density: 0.0, ..weighted } };
        let mut constants = patchy_fog_constants(view, &fog.fog.globals, &shown, &fog.fog.state);
        // The quad is fixed in the built camera's frame: this projection of
        // that camera's view puts it at this view's screen corners.
        let fixed = View { view: fog.built.view, ..*view };
        constants.push(("View_Projection".into(), flat(&halo3_view_projection(&fixed))));
        let borrowed: Vec<(&str, &[f32])> = constants.iter().map(|(n, v)| (n.as_str(), v.as_slice())).collect();
        fog.fog.material.set_values(&borrowed);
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
    let objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &lighting, cubemaps: &cubemaps }, &mut provider);
    out.notes.extend(objects.warnings.iter().cloned());
    let first_material = scene.scene.materials.len();
    let (first_instance, first_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
    {
        let mut shaders = Halo3Shaders::new(&tag_source);
        // Each object's change colours, sphere and device values reach its
        // draws through its instance's pick id (B-5's shared materials).
        let mut meshes = Halo3ObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct, Some(Arc::from(objects.lights.clone())))
            .with_objects(Halo3LevelObjectState::of(&objects));
        let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask| -> Vec<(MeshId, [f32; 12])> { meshes.build(s, m, r) };
        out.placed = halo3_place_object_meshes(&mut scene.scene, &objects, &mut build);
        out.notes.extend(meshes.notes.iter().cloned());
    }
    for entry in &mut scene.scene.materials[first_material..] {
        entry.passes = Arc::new(ObjectEntries { inner: Arc::clone(&entry.passes) });
    }
    scene.record_span("halo3 objects", first_instance, first_mesh);
    timings.step("objects (placed, meshed, shaded)");

    // 2. B-8's layers.
    let targets = layer_targets();
    let mut materials = Halo3LayerMaterials::new(&tag_source, &source.definitions_root, Arc::clone(state));
    let water = water_inputs_load(&mut provider, level);
    add(scene, halo3_water_layer(level, &water, &mut materials, &targets), &mut out.notes);
    timings.step("water");
    let systems = runtime_decal_inputs_load(&mut provider, level);
    add(scene, halo3_decals_layer(&assembly.decals, &systems, &mut materials, &targets), &mut out.notes);
    timings.step("decals");
    let mut explicit = Halo3Shaders::new(&tag_source);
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
                    out.frame.patchy_fog = Some(Mutex::new(PatchyFogDraw { fog, settings, built, last: None }));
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
    if let Some(effects) = effects {
        let effects = Arc::new(effects);
        let (lit, depth, fx_state, made) = (targets.lit[0], targets.depth, Arc::clone(state), Arc::clone(&effects));
        out.frame.per_view.push(Box::new(move |view: &View| {
            let instances = made.drawn(camera_setting(&fx_state));
            if instances.is_empty() {
                return Vec::new();
            }
            let mut stage = particle_stage(lit, depth);
            stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
            vec![(Halo3Slot::Transparents, stage)]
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
    out.frame.targets = Some((base_targets, RigTargets::descs()));
    let (made, state) = (Arc::clone(&rig), Arc::clone(state));
    out.frame.per_view.push(Box::new(move |view: &View| made.stages(view, &state)));
    out.rig = Some(rig);
    timings.step("lights, flares and the lighting rig");
    out.timings = timings.done();
    out
}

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
    // A still: each set at full detail, whatever the camera.
    let mut loader = EffectSceneryLoader::new(&tag_source, source.game);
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
}
