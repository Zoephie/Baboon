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

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::decorators::{decorator_models_load, decorator_sun, halo3_decorators_layer};
use crate::app::model_preview::next::games::halo3::decals::{halo3_decals_layer, place_decal_clusters};
use crate::app::model_preview::next::games::halo3::level_frame::{
    Halo3LayerMaterials, Halo3LevelState, Halo3Scene, Halo3Slot, LevelSource, SKY_TRANSPARENT, STATIC_LIGHTING, TRANSPARENT, halo3_view_projection,
    layer_targets,
};
use crate::app::model_preview::next::games::halo3::materials::{Halo3LevelObjectState, LIT};
use crate::app::model_preview::next::games::halo3::object_frame::Halo3ObjectMeshes;
use crate::app::model_preview::next::games::halo3::objects::{PlacedObjects, halo3_level_objects, halo3_place_object_meshes_except};
use blam_sim::objects::object_placement::Halo3ObjectInputs;
use blam_sim::objects::object_definitions::Halo3ObjectModel;
use crate::app::model_preview::next::games::halo3::flares::halo3_flare_sources;
use blam_sim::render::render_lens_flares::Halo3Flares;
use blam_sim::render::render_lights::LightCaps;
use blam_sim::objects::lights::{Halo3Lights, halo3_level_lights, structure_marker_light_palettes_load};
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
use crate::app::model_preview::next::games::halo3::shadows::{Halo3LightingRig, RigFrame, RigTargets};
use blam_sim::render::render_lightmap_shadows::ShadowSettings;
use crate::app::model_preview::next::games::halo3::sky;
use crate::app::model_preview::next::games::halo3::transparents::{
    Layer, PATCHY_FOG_WORLD, PatchyFog, PatchyFogGlobals, PatchyFogSetting, PatchyFogWeighted, patchy_fog_constants, patchy_fog_layer,
    patchy_fog_world_transform,
};
use crate::app::model_preview::next::games::halo3::water::{WaterSetup, halo3_water_layer_with, water_inputs_load};
use blam_sim::physics::water_physics::water_volumes_load;
use blam_sim::effects::ripples::Halo3Ripples;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_objects::RegionMask;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::StageDesc;
use blam_render::render::TargetDesc;
use blam_render::render::render_visibility::VisibleSet;
use crate::app::model_preview::next::effects::layer::{EffectsLayer, LayerCounts as EffectCounts, SetFeed};
use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
use crate::app::model_preview::next::effects::sorted::{SortedEntry, ViewSorted, sort_effects};
use crate::app::model_preview::next::effects::scenery::{EffectSceneryLoader, SceneryObjects};
use crate::app::model_preview::next::effects::systems::ParticleSet;
use blam_sim::game::game_time::STILL_TIME;
use crate::app::model_preview::next::effects::weather::{halo3_weather, weather_set};
use blam_sim::sky_atm::atmosphere::skya_weather_effects;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::effects::distortion::{
    DistortionResolution, DistortionTargets, apply_stages, distortion_shaders, distortion_target, half_distortion_stage,
};
use crate::app::model_preview::next::effects::flocks::{FlockPlacement, append_flock_creatures, flock_instances_read, level_flock_creatures};
use crate::app::model_preview::next::games::halo3::level_frame::SCENE_COPY;
use blam_render::render::TargetRef;
use blam_sim::render::render_objects_static_lighting::ravi_constants;
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::camera_fx::PostChainOf as _;

#[cfg(test)]
thread_local! {
    /// ODST-PURPLE's control: the decorators get the sky's sun as
    /// `sky::SkyLight::sun` stores it, `(intensity, direction)`, the order
    /// they were given before the fix (its direction as their sun colour).
    /// Per thread, so other tests loading levels at once keep the fix.
    pub static DECORATOR_SUN_AS_STORED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The flocks' generator seed: the same level shows the same flocks.
pub const FLOCK_SEED: u64 = 0x0F10_C4B0_1D5E_ED00;

/// Drawables of each kind in a scene (instances by tag).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(test)]
pub struct LayerCounts {
    pub objects: usize,
    pub decals: usize,
    pub decorators: usize,
    pub water: usize,
    pub patchy_fog: usize,
}

#[cfg(test)]
impl LayerCounts {
    /// The instances of `scene` whose tags are each kind's (`instances`:
    /// which to count; all when `None`).
    #[cfg(test)]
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
    /// A sky object's material: its blended parts answer [`SKY_TRANSPARENT`]
    /// (the sky's own sort, first in the transparents), not [`TRANSPARENT`].
    pub sky: bool,
}

/// An entry no material answers.
const NO_ENTRY: EntryName = EntryName("");

impl ObjectEntries {
    fn map_for(sky: bool, entry: EntryName) -> EntryName {
        let transparent = if sky { SKY_TRANSPARENT } else { TRANSPARENT };
        if entry == STATIC_LIGHTING || entry == transparent {
            LIT
        } else if entry == TRANSPARENT || entry == SKY_TRANSPARENT {
            NO_ENTRY
        } else {
            entry
        }
    }

    fn map(&self, entry: EntryName) -> EntryName {
        Self::map_for(self.sky, entry)
    }
}

impl MaterialPasses for ObjectEntries {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(self.map(entry), vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(self.map(entry))
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.inner.uniforms(self.map(entry))
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(self.map(entry))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(self.map(entry), draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.inner.draw_textures(self.map(entry), draw)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.inner.draw_uniforms(self.map(entry), draw)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset() + self.sort_bias
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(self.map(entry))
    }

    /// The object's albedo stencil value (`materials::object_albedo_stencil`).
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(self.map(entry))
    }
}

/// Patchy fog's per-frame state. Its quad was built for `built` (the scene
/// is immutable once built): each frame draws it with
/// [`patchy_fog_view_projection`] and its vertex stage takes `world_space`
/// through [`patchy_fog_world_transform`], so it is this view's own quad.
/// Where the translation could not be patched, `world_space` stays the
/// built quad's and the eye terms are written against `built`
/// ([`built_eye_constants`]): the view ray is then `built`'s ray through
/// the pixel, a known difference while the camera has turned since the
/// load (a move alone is exact).
pub struct PatchyFogDraw {
    pub fog: PatchyFog,
    pub settings: Vec<PatchyFogSetting>,
    pub built: View,
    /// The quad's material in the scene, which moves its sort point to each
    /// view's own ([`ViewSorted::follow`], each [`Halo3Frame::update_at`]).
    pub sort: Arc<ViewSorted>,
}

/// Put patchy fog's quad material (`layer`'s one) under a
/// [`ViewSorted`] sorting `distance` ahead of each view, following
/// `built` until the first update. The engine queues the quad every frame
/// at the render camera's `position + forward × Transparent sort distance`
/// (`c_player_view::queue_patchy_fog`, MCC `0x18068BFB0`, Ares
/// `render_player_view.cpp:936`); the scene's quad is built once, for the
/// starting camera, whose sort point from another view could put the fog
/// after nearer transparents.
fn view_sorted_fog(layer: &mut Layer, distance: f32, built: &View) -> Arc<ViewSorted> {
    let point = layer.scene.meshes.first().and_then(|mesh| mesh.desc.parts.first()).and_then(|part| part.sort).map_or(built.position, |sort| sort.position);
    let entry = &mut layer.scene.materials[0];
    // Queued with its plane (`ViewSorted::plane`): the plane split orders
    // it against the structure's planes and the points about it.
    let mut sorted = ViewSorted::new(Arc::clone(&entry.passes), point, distance);
    sorted.plane = true;
    let sort = Arc::new(sorted);
    sort.follow(built);
    entry.passes = sort.clone();
    sort
}

/// Put the materials of `scene`'s particle instances from `first` on
/// (the effects just composed) into the shared transparent sort
/// ([`crate::app::model_preview::next::effects::sorted`]): they answer
/// [`TRANSPARENT`] with their particle pass, writing the lit pass's first
/// target alone (`fs_particle` has one output), as their own stage did.
fn sort_effects_with_the_scene(scene: &mut Scene, first: u32) {
    sort_effects(scene, first, SortedEntry { sorted: TRANSPARENT, own: PARTICLE_ENTRY }, 1, |_, tags| tags.intersects(DrawableTags::PARTICLES));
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
    /// The effects' water ripples (H3-RIPPLE), run with the level's clock.
    pub ripples: Option<Arc<Halo3Ripples>>,
}

/// The level's particles (module doc, step 4).
pub struct Halo3Effects {
    /// Each effect scenery set's place and scene instances.
    pub scenery: Vec<([f32; 3], Vec<u32>)>,
    /// Each weather effect's skya setting and scene instances.
    pub weather: Vec<(u16, Vec<u32>)>,
    pub feeds: Vec<Arc<SetFeed>>,
    pub counts: EffectCounts,
    /// The started attachments' light volumes and beams (FX-AUDIT:
    /// `event_generate_part`'s `ltvl` and `beam` parts), drawn in every view.
    pub volumes: Option<crate::app::model_preview::next::games::halo3::level_volumes::Halo3LevelVolumes>,
    /// The started attachments' area screen effects (H3-SCREENFX: `sefc`
    /// parts), sampled each view into its camera fx.
    pub screen: Option<blam_sim::effects::screen_effect::Halo3LevelScreen>,
}

impl Halo3Effects {
    /// The instances drawn while the camera's cluster has skya setting
    /// `setting`: every effect scenery set's, and the weather of that setting.
    pub fn drawn(&self, setting: Option<u16>) -> Vec<(u32, f32)> {
        let scenery = self.scenery.iter().flat_map(|(_, list)| list.iter());
        let weather = self.weather.iter().filter(|(at, _)| Some(*at) == setting).flat_map(|(_, list)| list.iter());
        let volumes = self.volumes.iter().flat_map(|volumes| volumes.instances.iter());
        scenery.chain(weather).chain(volumes).map(|&instance| (instance, 1.0)).collect()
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
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub flares: Halo3Flares,
    /// The scene index of the rig layer's first instance.
    pub base: u32,
    /// The level clock the lights' fades last ticked at (`None`: a still).
    pub ticked: std::sync::Mutex<Option<f32>>,
}

impl LevelRig {
    /// The lights' fades for the view's moment: a still (time 0) draws
    /// every pick at full fade; a moving clock ticks
    /// `fade_and_process_highest_priority_visible_lights` once per frame
    /// (each new time), so lights entering and leaving the pick fade as the
    /// game's do.
    fn tick_light_fades(&self, view: &View, caps: &LightCaps, time: f32) {
        let mut ticked = self.ticked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if time <= 0.0 {
            if ticked.take().is_some() {
                self.lights.reset_fades();
            }
            return;
        }
        if *ticked != Some(time) {
            self.lights.tick_fades(view, caps);
            *ticked = Some(time);
        }
    }

    /// This view's rig stages: shadows (default throttles), expensive
    /// lights at the view's light scale, flares.
    pub fn stages(&self, view: &View, state: &Halo3LevelState) -> Vec<(Halo3Slot, StageDesc)> {
        let caps = LightCaps { intensity_scale: state.view().camera_fx.illum_scale(), time: state.frame_time(), ..LightCaps::default() };
        self.tick_light_fades(view, &caps, caps.time);
        // The simple lights every lit pass of this view reads
        // (`simple_lights.fx`), the expensive ones drawn by the rig below.
        state.set_simple_lights(view_simple_lights(&self.lights, view, &caps));
        // The shadows: the casters the walk's collection keeps, and the
        // view's fog for the apply's inscatter.
        let shadows = ShadowSettings { collected: state.shadow_collection(), ..ShadowSettings::default() };
        let globals = state.view();
        let fog = state.fog_constants(crate::app::model_preview::next::games::halo3::level_frame::Fog::View, &globals);
        self.rig.set_view_fog(fog, globals.camera_fx.g_exposure());
        let frame = RigFrame { objects: &self.objects, lights: &self.lights, view, shadows: &shadows, caps: &caps, flares: true };
        self.rig.frame_stages(self.base, &frame)
    }
}

/// The simple lights `view` draws of `lights` (`Halo3Lights::for_view`'s
/// pick, ordered and capped as `fade_and_process_highest_priority_visible_lights`),
/// as the lit passes read them.
pub fn view_simple_lights(lights: &Halo3Lights, view: &View, caps: &LightCaps) -> blam_sim::render::render_lights::SimpleLightRows {
    lights.for_view(view, caps).simple_rows()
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

    /// Add to `visible` the effects the view draws (`state.view()`'s camera
    /// cluster's skya setting, after `state.update_view`): every effect
    /// scenery set and that setting's weather. They draw in the shared
    /// transparent sort from the frame's visible set
    /// (`sort_effects_with_the_scene`); the layer filter hides them as it hides the rest.
    pub fn add_effects(&self, visible: &mut VisibleSet, state: &Halo3LevelState) {
        let Some(effects) = &self.effects else { return };
        let drawn = effects.drawn(camera_setting(state));
        let known: std::collections::HashSet<u32> = visible.instances.iter().map(|&(i, _)| i).collect();
        visible.instances.extend(drawn.into_iter().filter(|(i, _)| !known.contains(i)));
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
        fog.sort.follow(view);
        let weights = setting_weights(state, fog.settings.len());
        let weighted = PatchyFogWeighted::accumulate(&fog.settings, &weights);
        let draws = weighted.draws(&fog.fog.globals);
        let spacing = fog.fog.globals.distance_between_sheets;
        fog.fog.state.advance(view, weighted.wind_direction, spacing, dt);
        let shown = if draws { weighted } else { PatchyFogWeighted { density: 0.0, ..weighted } };
        let mut constants = patchy_fog_constants(view, &fog.fog.globals, &shown, &fog.fog.state);
        let world = patchy_fog_world_transform(&fog.built, view);
        if fog.fog.material.pass.interface.as_ref().and_then(|i| i.block.as_ref()).is_some_and(|b| b.members.iter().any(|m| m.name == PATCHY_FOG_WORLD)) {
            // The vertex stage takes `world_space` through the transform:
            // every pixel's view ray is this view's own.
            constants.push((PATCHY_FOG_WORLD.into(), flat(&world)));
        } else {
            built_eye_constants(&mut constants, &fog.built, view);
        }
        constants.push(("View_Projection".into(), flat(&patchy_fog_view_projection(&fog.built, view))));
        let borrowed: Vec<(&str, &[f32])> = constants.iter().map(|(n, v)| (n.as_str(), v.as_slice())).collect();
        fog.fog.material.set_values(&borrowed);
    }
}

/// The `View_Projection` patchy fog's quad, built for `built`, draws with
/// from `view`: `view`'s own times [`patchy_fog_world_transform`], which
/// takes the built quad to `view`'s own (the engine un-projects each view's
/// screen corners, `render_patchy_fog.cpp`). The quad's corners land on
/// this view's screen corners at view depth 1 and each pixel's texcoord is
/// its own place on the screen (the depth read's `0.5 + 0.5 · texcoord`,
/// [`PATCHY_FOG_WINDOW_BOUNDS`]). The quad was once drawn with `built`'s
/// view under `view`'s projection: at another aspect or field of view than
/// the built 1280 × 720 camera's (a Retina viewport) it ran past or short
/// of the screen's edges and the depth was read from a point scaled about
/// the centre: fog cut-outs displaced from every silhouette (guardian at
/// 2460 × 1568).
///
/// [`PATCHY_FOG_WINDOW_BOUNDS`]: crate::app::model_preview::next::games::halo3::transparents::PATCHY_FOG_WINDOW_BOUNDS
pub fn patchy_fog_view_projection(built: &View, view: &View) -> blam_sim::render::render_view::Mat4 {
    blam_sim::render::render_view::mat_mul(&halo3_view_projection(view), &patchy_fog_world_transform(built, view))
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
    /// `(cluster, instance)` listings of instances a visible cluster draws
    /// whole: the decal systems in every cluster they reach.
    pub whole: Vec<((u8, u16), u32)>,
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
    let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
    let tag_source = source.tag_source();

    // 1. Objects (B-7 placed, B-5 meshed and shaded).
    let lighting: Vec<Sh9Light> = assembly.object_lights.iter().map(|l| l.light).collect();
    let cubemaps: Vec<Option<ClusterCubemaps>> = assembly.bsps.iter().map(|b| b.cubemaps.clone()).collect();
    let mut objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &lighting, cubemaps: &cubemaps }, &provider);
    out.notes.extend(objects.warnings.iter().cloned());
    // A placed-dead biped with no stored pose freezes in its idle frame 0
    // (`objects::halo3_dead_rest_clip`).
    crate::app::model_preview::next::games::halo3::objects::halo3_dead_rest_poses(&tag_source, source.game, &level.scenario, &mut objects, &mut out.notes);
    // The flocks' settled boids, creatures beside the placed objects
    // (`effects::flocks`), so they mesh, light, cast and fade as objects do.
    match provider.read_tag("scenario", &level.scenario.path) {
        Ok(tag) => {
            let instances = flock_instances_read(&tag.root());
            drop(tag);
            let mut warnings = Vec::new();
            let creatures = level_flock_creatures(level, &instances, &provider, FLOCK_SEED, &mut warnings);
            let mut placed = append_flock_creatures(&mut objects, &creatures, level, &cubemaps, &provider);
            placed.warnings.extend(warnings);
            out.notes.extend(placed.warnings.iter().cloned());
            out.frame.flocks = Some(placed);
        }
        Err(error) => out.notes.push(format!("flocks: {}: {error:?}", level.scenario.path)),
    }
    // The objects hanging from a sky draw with it (`scenario_sky::sky_children`).
    let sky_children = blam_sim::scenario::scenario_sky::sky_children(level, &objects);
    let first_material = scene.scene.materials.len();
    let (first_instance, first_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
    let mut shaders = Halo3Shaders::new(&tag_source);
    // Devices at their position (built into their meshes), and the gear
    // machines turning on the clock (the cyberdyne jump fans).
    let device_animations = crate::app::model_preview::next::games::halo3::device_animation::halo3_device_poses(&tag_source, &provider, &mut objects, &mut out.notes);
    {
        // Each object's change colours, sphere, device values and turning
        // pose reach its draws through its instance's pick id (B-5's shared
        // materials).
        let mut meshes = Halo3ObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct, Some(Arc::from(objects.lights.clone())))
            .with_objects(Halo3LevelObjectState::of_animated(&objects, &device_animations))
            // Placed objects fog and expose as the level's view does, as the
            // sky does (every render method's fog, `render_method_submit`).
            .with_level(Arc::clone(state));
        let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> { meshes.build_posed(s, m, r, pose) };
        out.placed = halo3_place_object_meshes_except(&mut scene.scene, &objects, &sky_children.iter().map(|&(o, _)| o).collect::<Vec<_>>(), &mut build);
        out.notes.extend(meshes.notes.iter().cloned());
    }
    for entry in &mut scene.scene.materials[first_material..] {
        entry.passes = Arc::new(ObjectEntries { inner: Arc::clone(&entry.passes), sort_bias: 0.0, sky: false });
    }
    scene.record_span("halo3 objects", first_instance, first_mesh);
    timings.step("objects (placed, meshed, shaded)");

    // 1b. The sky objects (`create_sky_objects`; `sky` module doc), after
    // the placed objects, meshed apart so their materials are their own and
    // their transparents take the sky's sort offset.
    let mut sky_warnings = Vec::new();
    let skies = sky::append_sky_objects(&mut objects, level, &state.skies, &provider, &mut sky_warnings);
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
        let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> { meshes.build_posed(s, m, r, pose) };
        out.frame.skies = sky::place_sky_objects(&mut scene.scene, &objects, &skies, &sky_children, &mut build);
        out.notes.extend(meshes.notes.iter().map(|n| format!("sky: {n}")));
    }
    for entry in &mut scene.scene.materials[first_material..] {
        entry.passes = Arc::new(ObjectEntries { inner: Arc::clone(&entry.passes), sort_bias: sky::SKY_SORT_OFFSET, sky: true });
    }
    scene.record_span("halo3 sky", first_instance, first_mesh);
    timings.step("sky objects");

    // 2. B-8's layers.
    let targets = layer_targets();
    let mut materials = Halo3LayerMaterials::new(&tag_source, &source.definitions_root, Arc::clone(state));
    let mut explicit = Halo3Shaders::new(&tag_source);
    let water = water_inputs_load(&provider, level);
    // W5: the tessellated patch, under-water fog and the cull flip.
    let mut water_setup = WaterSetup { volumes: water_volumes_load(&provider, level), state: Some(Arc::clone(state)), ..WaterSetup::default() };
    // H3-RIPPLE: the started attachments' `rwrd` parts over the water feed
    // the ripple ring; its two surfaces follow W3's distortion target.
    // FX-AUDIT G.2: colliders that `collide with media` meet this water.
    // And placed objects, for colliders that `collide with scenery`,
    // `vehicles` or `bipeds` (CE-FX-AUDIT, `next::effects::object_collision`).
    // The assembly's, when its object lighting placed them.
    let placed_objects: Arc<dyn blam_sim::physics::collisions::ObjectColliders> =
        match &assembly.object_colliders {
            Some(objects) => Arc::clone(objects),
            None => {
                let built = crate::app::model_preview::next::effects::object_collision::ObjectCollision::build(level, &tag_source, source.game);
                out.notes.push(format!("effect scenery: {} object collision BSPs placed", built.len()));
                Arc::new(built)
            }
        };
    let mut effect_loader = EffectSceneryLoader::new(&tag_source, source.game)
        .with_objects(HALO3_EFFECT_OBJECTS)
        .with_water(Arc::new(water_setup.volumes.clone()))
        .with_object_collision(placed_objects);
    let ripples = crate::app::model_preview::next::games::halo3::ripples::load_ripples(&mut effect_loader, level, &provider, &water_setup.volumes, &mut out.notes, blam_sim::effects::ripples::RippleRules::Halo3);
    if let Some(ripples) = &ripples {
        let first = RigTargets::halo3().base + RigTargets::descs().len() as u32 + 1;
        crate::app::model_preview::next::games::halo3::ripples::wire_ripples(ripples, &mut water_setup, &provider, &tag_source, TargetRef::Frame(first), TargetRef::Frame(first + 1));
    }
    out.frame.ripples = ripples.map(Arc::new);
    add(scene, halo3_water_layer_with(level, &water, &mut materials, &targets, water_setup, Some(&mut explicit)), &mut out.notes);
    timings.step("water");
    let systems = runtime_decal_inputs_load(&provider, level);
    add(scene, halo3_decals_layer(&assembly.decals, &systems, &mut materials, &targets), &mut out.notes);
    // Each decal system in every cluster its collision point's sphere
    // reaches, drawn when any is visible (`decals::place_decal_clusters`).
    if let Some(span) = scene.spans.last().map(|span| span.instances.clone()) {
        out.whole = place_decal_clusters(level, &assembly.decals, &systems, &mut scene.scene, span);
    }
    timings.step("decals");
    let decorator_inputs = decorator_bake_inputs_load(&provider, level);
    let models = decorator_models_load(&provider, &decorator_inputs);
    out.notes.extend(models.warnings.iter().cloned());
    // ODST-PURPLE: each cluster's decorators take the sun of the cluster's
    // zone-set visible sky as `(direction, colour)` (`decorator_sun`, as
    // `render_decorators` binds it). The sky's sun is stored `(intensity,
    // direction)` (`sky::SkyLight::sun`); passed as it was, the sun's
    // direction became its colour: sc110's (−0.39, −0.59, 0.71) drew the
    // `still + sun light only` decorators (tire, kelp, rocks) violet.
    #[cfg(test)]
    let as_stored = DECORATOR_SUN_AS_STORED.get();
    #[cfg(not(test))]
    let as_stored = false;
    let sun = |bsp: u8, cluster: u16| {
        let sky = level.portals.visible_sky(blam_sim::structures::structure_bsp_constants::ClusterReference { bsp, cluster });
        let sun = decorator_sun(sky, &state.skies);
        if as_stored { sun.map(|(direction, colour)| (colour, direction)) } else { sun }
    };
    // The level's winds by Halo 3's rule (`games::halo3::decorators`, "Wind").
    let decorator_wind = {
        use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, WindRule};
        use blam_render::rasterizer::Filter;
        use blam_render::rasterizer::SamplerState;
        use crate::app::model_preview::next::games::halo3::transparents::LayerMaterials as _;
        let bilinear = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
        let mut texture = |path: &str| materials.bitmap(path, bilinear);
        Arc::new(H4DecoratorWind::read_gen3(&provider, &level.scenario.path, WindRule::Halo3, &mut texture))
    };
    let layer = halo3_decorators_layer(
        &assembly.decorators,
        &decorator_inputs,
        &models,
        &mut explicit,
        &mut materials,
        &targets,
        &Some(Arc::clone(state)),
        &sun,
        source.game == crate::core::game::GameId::Halo3Odst,
        Some(&decorator_wind),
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
                let distance = globals.transparent_sort_distance;
                if let Some((mut layer, mut fog)) = patchy_fog_layer(&mut explicit, &mut materials, &targets, Some(Arc::clone(state)), globals, &built, &mut out.notes) {
                    fog.mesh = MeshId(fog.mesh.0 + first_mesh);
                    let sort = view_sorted_fog(&mut layer, distance, &built);
                    add(scene, layer, &mut out.notes);
                    out.frame.patchy_fog = Some(Mutex::new(PatchyFogDraw { fog, settings, built, sort }));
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
    let effects = compose_effects(level, assembly, source, &mut provider, &mut scene.scene, &mut out.notes, &mut effect_loader);
    scene.record_span("effects", first_fx.0, first_fx.1);
    sort_effects_with_the_scene(&mut scene.scene, first_fx.0);
    // W3's distortion target sits after the rig's targets.
    let distortion = TargetRef::Frame(RigTargets::halo3().base + RigTargets::descs().len() as u32);
    if let Some(effects) = effects {
        let effects = Arc::new(effects);
        let bends = effects.counts.distortions > 0;
        if bends {
            scene.shaders.extend(distortion_shaders());
        }
        let (lit, fx_state, made) = (targets.lit[0], Arc::clone(state), Arc::clone(&effects));
        out.frame.per_view.push(Box::new(move |view: &View| {
            let instances = made.drawn(camera_setting(&fx_state));
            if instances.is_empty() {
                return Vec::new();
            }
            // The fogging particles' `v_atmosphere_constant_*`: the view's
            // (`restore_default_atmosphere_constants`), as its lit passes have.
            // and the view's exposure (`v_exposure`, `v_alt_exposure`), as
            // the level's own materials are exposed at.
            let globals = fx_state.view();
            let fog = fx_state.fog_constants(crate::app::model_preview::next::games::halo3::level_frame::Fog::View, &globals);
            let exposure = [globals.camera_fx.g_exposure()[0], globals.camera_fx.g_alt_exposure()[1]];
            for feed in &made.feeds {
                feed.set_view_terms(Some(fog), Some(exposure));
            }
            if let Some(volumes) = &made.volumes {
                volumes.feed.set_view_terms(Some(fog), Some(exposure));
            }
            // The particles draw in the shared transparent sort, from the
            // frame's visible set ([`Halo3Frame::add_effects`]).
            let visible = VisibleSet { instances, objects: Vec::new() };
            let mut stages = Vec::new();
            if bends {
                // W3: `submit_distortions` at the game's half size, before the transparents.
                stages.push((Halo3Slot::Transparents, half_distortion_stage(distortion, view, Some(visible))));
            }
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
    let (palettes, palette_warnings) = structure_marker_light_palettes_load(level, &provider);
    out.notes.extend(palette_warnings);
    let lights = halo3_level_lights(level, &palettes, Some(&objects), &provider);
    out.notes.extend(lights.warnings.iter().cloned());
    let mut flares = halo3_flare_sources(level, &objects, &lights, 0.0, &provider);
    // PROJ: the flares of projectiles' own effects, which ride their flights.
    let projectile_flares = effect_loader.projectile_flares(level, blam_sim::game::game_time::STILL_TIME);
    let moving_flares = crate::app::model_preview::next::games::halo3::flares::add_projectile_flares(&mut flares, &projectile_flares, &provider);
    out.notes.extend(flares.warnings.iter().cloned());
    let targets = RigTargets::halo3();
    let base_targets = targets.base;
    // The turning gears' casters turn with them (`PosedShadowGenerate`).
    let devices: Option<crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations> =
        device_animations.iter().any(Option::is_some).then(|| device_animations.into());
    let mut rig = Halo3LightingRig::with_devices(&scene.scene, &objects, devices.as_ref(), &lights, &flares, &tag_source, targets);
    let base = scene.scene.instances.len() as u32;
    scene.add_layer(rig.take_layer());
    hang_moving_flares(&mut scene.scene, base, moving_flares);
    let rig = Arc::new(LevelRig { rig, objects, lights, flares, base, ticked: std::sync::Mutex::new(None) });
    let mut descs = RigTargets::descs();
    descs.push(distortion_target());
    if out.frame.ripples.is_some() {
        // H3-RIPPLE: the ripple passes' height and slope, named in the water's setup.
        descs.extend(crate::app::model_preview::next::games::halo3::water::ripple_target_descs());
    }
    out.frame.targets = Some((base_targets, descs));
    let (made, state) = (Arc::clone(&rig), Arc::clone(state));
    out.frame.per_view.push(Box::new(move |view: &View| made.stages(view, &state)));
    out.rig = Some(rig);
    timings.step("lights, flares and the lighting rig");
    out.timings = timings.done();
    out
}

/// Hang each moving flare's motion on its quad ([`Scene::moving`]): the
/// rig layer from `base` picks its quads by their source's index
/// (`add_flare_quads`' `PickId::new(10, source)`).
fn hang_moving_flares(scene: &mut Scene, base: u32, moving: Vec<(u32, Arc<dyn blam_render::render::render_scene::InstanceMotion>)>) {
    for (source, motion) in moving {
        let pick = blam_render::render::render_instance::PickId::new(10, source);
        let quad = scene.instances.iter().enumerate().skip(base as usize).find(|(_, instance)| instance.pick == pick && instance.tags.intersects(DrawableTags::FLARE));
        if let Some((index, _)) = quad {
            scene.moving.insert(index as u32, motion);
        }
    }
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
    provider: &mut blam_sim::tag_files::BackendTags,
    scene: &mut Scene,
    notes: &mut Vec<String>,
    loader: &mut EffectSceneryLoader<'_>,
) -> Option<Halo3Effects> {
    let tag_source = source.tag_source();
    // A still: each set at full detail, whatever the camera. Every created
    // object's attached effects, not effect scenery's alone (F11-OBJECTS:
    // [`HALO3_EFFECT_OBJECTS`]); `loader` is the compose's, which read the
    // ripple parts first (H3-RIPPLE).
    let mut sets: Vec<ParticleSet> = loader.sets(level, STILL_TIME, None);
    notes.extend(loader.notes.iter().cloned());
    for set in &mut sets {
        if let Some(light) = set.object.and_then(|object| assembly.object_lights.get(object as usize)) {
            set.lighting = ravi_constants(&light.light, 1.0);
            set.diffuse = light.diffuse;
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
                // The structure the `gpu occlusion` weather hides under, read
                // once from the scene's structure (H3-WEATHER).
                let mut shelter: Option<Arc<crate::app::model_preview::next::effects::weather::WeatherShelter>> = None;
                for weather in halo3_weather(assembly, &effects, &clusters) {
                    match weather_set(&reader, &source.definitions_root, source.game, &weather.effect.path, built.position) {
                        Ok(mut set) => {
                            if set.systems().iter().any(|system| system.weather_occluded()) {
                                let shared = shelter.get_or_insert_with(|| Arc::new(crate::app::model_preview::next::effects::weather::WeatherShelter::from_scene(scene)));
                                set.shelter = Some(Arc::clone(shared));
                            }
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
    // FX-AUDIT: the same started attachments' light volumes and beams
    // (`event_generate_part`, halo3.dll 0x180154288), lit beams by the
    // object's probe as its sets are.
    use crate::app::model_preview::next::games::halo3::level_volumes::{Halo3LevelVolumes, LevelPart};
    let notes_read = loader.notes.len();
    let parts: Vec<LevelPart> = loader
        .effect_parts(level, STILL_TIME)
        .into_iter()
        .map(|(object, mut part)| {
            if let (LevelPart::Beam(beam), Some(light)) = (&mut part, assembly.object_lights.get(object)) {
                beam.lighting = ravi_constants(&light.light, 1.0);
            }
            part
        })
        .collect();
    // H3-SCREENFX: and their area screen effects.
    let screen = blam_sim::effects::screen_effect::Halo3LevelScreen::read(loader.screen_effects(level, STILL_TIME), &crate::app::model_preview::load::TagReader::new(&tag_source), &level.scenario.path);
    notes.extend(loader.notes.iter().skip(notes_read).cloned());
    if sets.is_empty() && parts.is_empty() && screen.is_none() {
        return None;
    }
    // H4-MANCANNON: every set pulses under the level's throttle.
    let throttle = crate::app::model_preview::next::effects::systems::level_particle_throttle(&crate::app::model_preview::load::TagReader::new(&tag_source), &level.scenario.path, source.game);
    for set in &mut sets {
        set.set_throttle(throttle);
    }
    let origins: Vec<[f32; 3]> = sets.iter().map(ParticleSet::origin).collect();
    let layer = EffectsLayer::attach(sets, scene, &built, Some(layer_targets().depth));
    notes.extend(layer.notes.iter().cloned());
    let scenery = (0..scenery_sets).map(|set| (origins[set], layer.instances_of(set).to_vec())).collect();
    let weather = weather_settings.iter().enumerate().map(|(k, &setting)| (setting, layer.instances_of(scenery_sets + k).to_vec())).collect();
    let volumes = Halo3LevelVolumes::attach(parts, scene, Some(layer_targets().depth));
    if let Some(volumes) = &volumes {
        notes.extend(volumes.notes.iter().cloned());
    }
    Some(Halo3Effects { scenery, weather, feeds: layer.feeds.clone(), counts: layer.counts, volumes, screen })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render::tests::cube;
    use blam_render::render::render::tests::material;
    use blam_render::render::render::tests::place;
    use blam_render::render::render_mesh::PartKind;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;

    /// F11-OBJECTS: riverworld's man cannons (plain scenery attaching an
    /// unscaled effect) get particle sets under the compose's rule
    /// ([`HALO3_EFFECT_OBJECTS`]); control: FX's effect-scenery-only rule
    /// gives them none. No parked vehicle starts an effect (every vehicle
    /// effect names a scale: engines on `driver_seat_power`, boost). Prints
    /// the counts.
    #[test]
    fn riverworld_man_cannons_start_their_effects() {
        use blam_sim::game::game_time::STILL_TIME;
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
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let level = level_load(&provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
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
        assert_eq!(ObjectEntries::map_for(false, STATIC_LIGHTING), LIT);
        assert_eq!(ObjectEntries::map_for(false, TRANSPARENT), LIT);
        let albedo = crate::app::model_preview::next::games::halo3::level_frame::ALBEDO;
        assert_eq!(ObjectEntries::map_for(false, albedo), albedo);
        assert_ne!(ObjectEntries::map_for(false, EntryName("water")), LIT);
        // A placed object's blended parts are in the scene's sort, not the
        // sky's; the sky's are in its own sort, not the scene's.
        assert_ne!(ObjectEntries::map_for(false, SKY_TRANSPARENT), LIT);
        assert_eq!(ObjectEntries::map_for(true, SKY_TRANSPARENT), LIT);
        assert_ne!(ObjectEntries::map_for(true, TRANSPARENT), LIT);
        assert_eq!((ObjectEntries::map_for(true, STATIC_LIGHTING), ObjectEntries::map_for(true, albedo)), (LIT, albedo));
    }

    /// Counts follow the tags, and a list counts only what it names.
    #[test]
    fn layer_counts_follow_the_tags() {
        let mut scene = Scene::default();
        scene.meshes.push(cube(blam_render::render_methods::render_method_submit::MaterialId(0), PartKind::Opaque, 1.0));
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

    /// A material answering `entry` alone, with the plain pass.
    struct Answers(EntryName);

    impl MaterialPasses for Answers {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            use blam_render::render::render_plain::MATERIAL;
            use blam_render::render::render_plain::PlainMaterial;
            (entry == self.0).then(|| PlainMaterial::new([1.0; 4]).pass(MATERIAL, vertex)).flatten()
        }
    }

    /// The level's effects sort with patchy fog and the scene's
    /// transparents, as the engine's one `c_transparency_renderer` holds
    /// them: from the user's guardian camera, a particle 150 units ahead
    /// draws before the fog (sorted 100 ahead) and the man cannon's beam,
    /// 45 ahead, after it, all in the shared sort, and a particle writes
    /// the lit pass's first target alone. The control, the old frame (a
    /// particle stage of its own before the sort), draws both particles
    /// first and the fog over the beam.
    #[test]
    fn effects_sort_with_patchy_fog_in_the_shared_transparent_sort() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::effects::layer::particle_stage;
        use blam_sim::render::camera_fx_settings::CameraFxValues;
        use crate::app::model_preview::next::games::halo3::level_frame::{SCENE_DRAWABLES, TRANSPARENTS_STAGE, halo3_frame};
        use blam_sim::math::bounds::translation;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_stages::TargetFormats;
        use blam_render::render::render::plan_frame;
        use blam_render::render::FrameDesc;
        use blam_render::render::TargetRef;
        use blam_tags::math::RealPoint3d;
        let view = FlyingCamera { position: RealPoint3d { x: -0.14, y: 0.19, z: 17.29 }, yaw: 3.15, pitch: -0.32, fov_y: 1.2, speed: 1.0 }.view([2460, 1568]);
        let ahead = |d: f32| -> [f32; 3] { std::array::from_fn(|k| view.position[k] + view.forward[k] * d) };
        let mut scene = Scene::default();
        scene.materials.push(MaterialEntry { passes: Arc::new(Answers(TRANSPARENT)) });
        let particle: Arc<dyn MaterialPasses> = Arc::new(Answers(PARTICLE_ENTRY));
        scene.materials.push(MaterialEntry { passes: Arc::clone(&particle) });
        scene.meshes.push(cube(MaterialId(0), PartKind::Transparent, 1.0));
        scene.meshes.push(cube(MaterialId(1), PartKind::Transparent, 1.0));
        // 0: the fog, 1: the beam, 2: a far particle.
        for (mesh, tags, d) in [(0, DrawableTags::PATCHY_FOG.union(DrawableTags::SKY), 100.0), (1, DrawableTags::PARTICLES, 45.0), (1, DrawableTags::PARTICLES, 150.0)] {
            let mut instance = place(mesh, translation(ahead(d)), 0);
            instance.tags = tags;
            instance.cluster = None;
            scene.instances.push(instance);
        }
        let visible = VisibleSet { instances: vec![(0, 1.0), (1, 1.0), (2, 1.0)], objects: Vec::new() };
        let post = CameraFxValues::default().post_chain();
        // The draws' instances, stage by stage, in order.
        let drawn = |frame: &FrameDesc, scene: &Scene| -> Vec<u32> {
            let plan = plan_frame(frame, scene, &visible, &view, &TargetFormats::scene(frame));
            // Per record (a batch draws `count` records, merged instances).
            plan.stages.iter().flat_map(|stage| stage.batches.iter()).flat_map(|b| plan.record_instances[b.first as usize..(b.first + b.count) as usize].to_vec()).collect()
        };
        // Control: the old frame, the particles in their own stage.
        let mut old = halo3_frame(&post, &[(Halo3Slot::Transparents, particle_stage(TargetRef::Hdr, TargetRef::Depth))], &[]);
        old.stages.iter_mut().filter(|s| s.name == TRANSPARENTS_STAGE).for_each(|s| s.select.tags = SCENE_DRAWABLES);
        assert_eq!(drawn(&old, &scene), vec![2, 1, 0], "the control draws the fog last, over the beam");
        // The shared sort.
        sort_effects_with_the_scene(&mut scene, 0);
        let frame = halo3_frame(&post, &[], &[]);
        assert_eq!(drawn(&frame, &scene), vec![2, 0, 1], "far particle, fog, beam");
        let pass = scene.materials[1].passes.pass(TRANSPARENT, VertexKind::World).expect("the particle answers the sort");
        let own = particle.pass(PARTICLE_ENTRY, VertexKind::World).expect("its own pass");
        assert_eq!(pass.state.write_mask[0], own.state.write_mask[0]);
        assert!(pass.state.write_mask[1..].iter().all(|&m| m == 0), "{:?}", pass.state.write_mask);
        assert!(scene.materials[0].passes.pass(PARTICLE_ENTRY, VertexKind::World).is_none(), "the fog is not wrapped");
    }

    /// Patchy fog sorts `Transparent sort distance` ahead of the view that
    /// draws it (`queue_patchy_fog`), not of the camera its quad was built
    /// for. A guardian case: the quad built for a starting camera that looks
    /// away, drawn from the user's camera over the man cannon with the beam
    /// 45 units ahead and a sort distance of 100. The fog must draw first
    /// (farther), its key exactly −100. The control, the built material
    /// with no correction (the old sort), puts the fog after the beam,
    /// which it then covered wherever the scene behind was far.
    #[test]
    fn patchy_fog_sorts_its_distance_ahead_of_each_view() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo3::transparents::patchy_fog_quad;
        use blam_render::render::render_sort::SortKey;
        use blam_render::render::render_sort::back_to_front;
        use blam_tags::math::RealPoint3d;
        let built = FlyingCamera { position: RealPoint3d { x: -40.0, y: -6.0, z: 2.0 }, yaw: 0.2, pitch: 0.1, fov_y: 1.2, speed: 1.0 }.view([1280, 720]);
        let view = FlyingCamera { position: RealPoint3d { x: -0.18, y: 0.45, z: 17.29 }, yaw: 3.30, pitch: -0.25, fov_y: 1.2, speed: 1.0 }.view([2460, 1568]);
        let distance = 100.0;
        let quad = patchy_fog_quad(&built, distance);
        let point = quad.parts[0].sort.expect("the quad has a sort point").position;
        let beam: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * 45.0);
        let plain = material([1.0; 4]).passes;
        let key = |passes: &dyn MaterialPasses, at: [f32; 3]| SortKey::new(&view, passes.sort_layer(), at, passes.sort_offset());
        // Control: the built point, no correction. 0 is the beam, 1 the fog.
        let old = [key(plain.as_ref(), beam), key(plain.as_ref(), point)];
        println!("old fog key {} beam key {}", old[1].z_sort, old[0].z_sort);
        assert_eq!(back_to_front(&old), vec![0, 1], "the control draws the fog after the beam");
        let sorted = ViewSorted::new(Arc::clone(&plain), point, distance);
        sorted.follow(&view);
        let new = [key(plain.as_ref(), beam), key(&sorted, point)];
        assert_eq!(back_to_front(&new), vec![1, 0], "the fog draws before the beam");
        assert!((new[1].z_sort + distance).abs() < 1e-3, "the fog sorts its distance ahead: {}", new[1].z_sort);
        // From the built camera itself, no correction is needed.
        sorted.follow(&built);
        assert!(sorted.sort_offset().abs() < 1e-3, "{}", sorted.sort_offset());
    }

    /// Patchy fog reads the depth at `0.5 + 0.5 · texcoord`, so each
    /// pixel's texcoord must be its own place on the screen. The quad built
    /// for the 1280 × 720 starting camera (fov 1.2), drawn from a camera of
    /// another place, turn, field of view (0.9) and size (2460 × 1568, a
    /// Retina viewport), lands every texcoord on its own pixel, at the
    /// corners and at off-centre points, within 0.1 px (f32). The control, the
    /// built view under this view's projection (the old draw), misses by
    /// tens of pixels at the edges.
    #[test]
    fn patchy_fog_texcoords_land_on_their_own_pixels_at_any_view_size() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::render_view::mat_vec;
        use crate::app::model_preview::next::games::halo3::transparents::patchy_fog_quad;
        use blam_tags::math::RealPoint3d;
        let built = FlyingCamera { position: RealPoint3d { x: -61.0, y: -74.0, z: 40.0 }, yaw: 0.8, pitch: -0.35, fov_y: 1.2, speed: 1.0 }.view([1280, 720]);
        let size = [2460u32, 1568];
        let view = FlyingCamera { position: RealPoint3d { x: 7.62, y: -3.20, z: 19.14 }, yaw: 2.1, pitch: 0.2, fov_y: 0.9, speed: 1.0 }.view(size);
        let quad = patchy_fog_quad(&built, 100.0);
        let corner = |i: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(quad.vertices[i * 24 + k * 4..i * 24 + k * 4 + 4].try_into().expect("four bytes"))) };
        let texcoord = |i: usize| -> [f32; 2] { std::array::from_fn(|k| f32::from_le_bytes(quad.vertices[i * 24 + 16 + k * 4..i * 24 + 20 + k * 4].try_into().expect("four bytes"))) };
        // Corners 0..4 are (−1, 1), (−1, −1), (1, −1), (1, 1): a point of the
        // planar quad at texcoord t is the bilinear blend.
        let at = |t: [f32; 2]| -> ([f32; 3], [f32; 2]) {
            let (u, v) = ((t[0] + 1.0) / 2.0, (t[1] + 1.0) / 2.0);
            let lerp = |a: [f32; 3], b: [f32; 3], s: f32| -> [f32; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s) };
            let bottom = lerp(corner(1), corner(2), u);
            let top = lerp(corner(0), corner(3), u);
            (lerp(bottom, top, v), t)
        };
        let [w, h] = size.map(|n| n as f32);
        // The pixel a point draws at (stored clip, y turned: row 0 at clip
        // y +1) against the pixel whose depth it reads.
        let miss = |m: &blam_sim::render::render_view::Mat4, (p, t): ([f32; 3], [f32; 2])| -> f32 {
            let clip = mat_vec(m, [p[0], p[1], p[2], 1.0]);
            let drawn = [(clip[0] / clip[3] + 1.0) / 2.0 * w, (1.0 - clip[1] / clip[3]) / 2.0 * h];
            let read = [(0.5 + 0.5 * t[0]) * w, (0.5 + 0.5 * t[1]) * h];
            ((drawn[0] - read[0]).powi(2) + (drawn[1] - read[1]).powi(2)).sqrt()
        };
        let mut points: Vec<([f32; 3], [f32; 2])> = (0..4).map(|i| (corner(i), texcoord(i))).collect();
        points.extend([[0.6, -0.3], [-0.9, 0.85], [0.95, 0.95], [-0.2, -0.97]].map(at));
        let ours = patchy_fog_view_projection(&built, &view);
        let old = halo3_view_projection(&View { view: built.view, ..view });
        let worst = |m| points.iter().map(|&p| miss(m, p)).fold(0.0f32, f32::max);
        let (ours_worst, old_worst) = (worst(&ours), worst(&old));
        println!("the farthest a texcoord lands from its own pixel: ours {ours_worst} px, the view's own projection {old_worst} px");
        // f32 through an inverted frame 60 units off: 0.02 px measured.
        assert!(ours_worst < 0.1, "every texcoord on its own pixel: {ours_worst} px");
        assert!(old_worst > 40.0, "the control misses at the edges: {old_worst} px");
        // Drawn from the built camera itself, the transform is the identity.
        let unmoved = patchy_fog_world_transform(&built, &built);
        let identity = blam_sim::render::render_view::MAT4_IDENTITY;
        assert!((0..4).all(|c| (0..4).all(|r| (unmoved[c][r] - identity[c][r]).abs() < 1e-4)), "{unmoved:?}");
    }

    /// The pass's view ray, `normalize(world_space − eye_position)` with
    /// `world_space` the patched vertex stage's (the built quad's corner
    /// through [`patchy_fog_world_transform`]) and `eye_position` this view's,
    /// is the engine's: the ray through the same texcoord of this view's own
    /// quad (`render_patchy_fog.cpp` un-projects each view's corners), for a
    /// view of another place, turn, field of view and size than the built
    /// one, at the corners and off-centre. The control, the built quad's
    /// point from the built eye (the old terms), turns away by degrees.
    #[test]
    fn patchy_fog_view_rays_are_the_views_own() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::render_view::mat_vec;
        use crate::app::model_preview::next::games::halo3::transparents::patchy_fog_quad;
        use blam_tags::math::RealPoint3d;
        let built = FlyingCamera { position: RealPoint3d { x: -61.0, y: -74.0, z: 40.0 }, yaw: 0.8, pitch: -0.35, fov_y: 1.2, speed: 1.0 }.view([1280, 720]);
        let view = FlyingCamera { position: RealPoint3d { x: 7.62, y: -3.20, z: 19.14 }, yaw: 2.1, pitch: 0.2, fov_y: 0.9, speed: 1.0 }.view([2460, 1568]);
        let point = |quad: &blam_render::render::render_mesh::MeshDesc, t: [f32; 2]| -> [f32; 3] {
            let corner = |i: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(quad.vertices[i * 24 + k * 4..i * 24 + k * 4 + 4].try_into().expect("four bytes"))) };
            let (u, v) = ((t[0] + 1.0) / 2.0, (t[1] + 1.0) / 2.0);
            let lerp = |a: [f32; 3], b: [f32; 3], s: f32| -> [f32; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s) };
            lerp(lerp(corner(1), corner(2), u), lerp(corner(0), corner(3), u), v)
        };
        let ray = |p: [f32; 3], eye: [f32; 3]| -> [f32; 3] {
            let d: [f32; 3] = std::array::from_fn(|k| p[k] - eye[k]);
            let l = d.iter().map(|x| x * x).sum::<f32>().sqrt();
            d.map(|x| x / l)
        };
        let angle = |a: [f32; 3], b: [f32; 3]| (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0).acos().to_degrees();
        let (built_quad, own_quad) = (patchy_fog_quad(&built, 100.0), patchy_fog_quad(&view, 100.0));
        let world = patchy_fog_world_transform(&built, &view);
        let (mut ours_worst, mut old_worst) = (0.0f32, f32::INFINITY);
        for t in [[-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [0.6, -0.3], [-0.9, 0.85]] {
            let engine = ray(point(&own_quad, t), view.position);
            let b = point(&built_quad, t);
            let moved = mat_vec(&world, [b[0], b[1], b[2], 1.0]);
            let ours = ray([moved[0] / moved[3], moved[1] / moved[3], moved[2] / moved[3]], view.position);
            let old = ray(b, built.position);
            ours_worst = ours_worst.max(angle(ours, engine));
            old_worst = old_worst.min(angle(old, engine));
        }
        println!("the view ray against the engine's: ours at most {ours_worst}°, the built terms at least {old_worst}°");
        // f32 through an inverted frame 60 units off: 0.02° measured.
        assert!(ours_worst < 0.1, "every ray the engine's: {ours_worst}°");
        assert!(old_worst > 1.0, "the control turns away: {old_worst}°");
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
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo3::transparents::patchy_fog_quad;
        use blam_tags::math::RealPoint3d;
        let camera = |x: f32, y: f32, z: f32| FlyingCamera { position: RealPoint3d { x, y, z }, yaw: 0.8, pitch: -0.35, fov_y: 1.2, speed: 1.0 }.view([480, 270]);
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
    /// frame's shared transparent sort changes the picture, and the control
    /// (the particles visible but not selected by the sort) draws exactly
    /// the frame without them in the visible set. Cameras sit a few units back from each of the
    /// first effect scenery sets, looking at it; the gate needs one that
    /// shows its particles. Prints the counts.
    #[test]
    fn spacecamp_particles_change_the_level_picture() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use blam_render::render::FrameDesc;
        use blam_render::render::run_frame;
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
            kit_root: None,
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
        // The frame drawn from `camera`, the particles as `keep` says: 0 out
        // of the visible set, 1 drawn, 2 visible but not selected by the
        // shared transparent sort that draws them.
        let mut draw = |camera: FlyingCamera, keep: u8| -> Vec<u8> {
            use crate::app::model_preview::next::games::halo3::level_frame::{SCENE_DRAWABLES, TRANSPARENTS_SELECT, TRANSPARENTS_STAGE};
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            assert!(!frame.stages.iter().any(|stage| stage.name == "particles"), "no particle stage of their own");
            let sort = frame.stages.iter_mut().find(|stage| stage.name == TRANSPARENTS_STAGE).expect("the shared transparent sort");
            assert_eq!(sort.select.tags, TRANSPARENTS_SELECT, "the shared sort selects the particles");
            match keep {
                0 => visible.visible.instances.retain(|&(i, _)| !loaded.scene.scene.instances[i as usize].tags.intersects(DrawableTags::PARTICLES)),
                2 => sort.select.tags = SCENE_DRAWABLES,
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
            let camera = FlyingCamera { position: engine_point([place[0] - 6.0, place[1], place[2] + 1.5]), yaw: 0.0, pitch: -0.2, fov_y: 1.2, speed: 1.0 };
            let with = draw(camera, 1);
            let without = draw(camera, 0);
            let empty = draw(camera, 2);
            let changed = differing(&with, &without);
            let control = differing(&empty, &without);
            println!("  at {place:?}: particles change {changed} px; the empty control {control} px");
            assert!(control <= 4, "the sort without the particles must draw nothing of them ({control} px differ)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the particles change the picture (best {best} px)");
    }

    // -----------------------------------------------------------------
    // W4's level gates: each layer's pixels, the lighting rig, flocks and
    // colour grading on kit levels, each with a control that must disagree.

    mod w4 {
        use super::*;
        use blam_sim::math::bounds::Aabb;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::render_view::View;
        use crate::app::model_preview::next::effects::flocks::flock_instances_read;
        use blam_sim::render::camera_fx_settings::{CameraFxValues, camera_fx_values};
        use blam_sim::render::color_grading::ColorGrading;
        use crate::app::model_preview::next::level::halo3_compose::LayerCounts;
        use blam_render::render::render_instance::DrawableTags;
        use std::sync::Arc;
        use crate::app::model_preview::next::games::halo3::level_frame::halo3_frame;
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
        use blam_render::render::render_instance::PickId;
        use blam_render::render::FrameDesc;
        use blam_render::render::run_frame;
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
                kit_root: None,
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
            camera: FlyingCamera,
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
            camera: FlyingCamera,
            frame_of: Option<&dyn Fn(&View) -> FrameDesc>,
            keep: &dyn Fn(u32) -> bool,
        ) -> (Vec<u8>, blam_render::render::render::FrameStats) {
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
        fn camera_at(at: [f32; 3], back: f32, up: f32) -> FlyingCamera {
            let pitch = -(up / back).atan();
            FlyingCamera { position: engine_point([at[0] - back, at[1], at[2] + up]), yaw: 0.0, pitch, fov_y: 1.2, speed: 1.0 }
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
        fn camera_toward(at: [f32; 3], side: [f32; 2], back: f32, up: f32) -> FlyingCamera {
            let yaw = (-side[1]).atan2(-side[0]);
            let pitch = -(up / back).atan();
            FlyingCamera { position: engine_point([at[0] + side[0] * back, at[1] + side[1] * back, at[2] + up]), yaw, pitch, fov_y: 1.2, speed: 1.0 }
        }

        /// No cameras beyond the layer's own.
        fn no_cameras(_: &LoadedLevel) -> Vec<FlyingCamera> {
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
        fn decal_cameras(loaded: &LoadedLevel) -> Vec<FlyingCamera> {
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
                cameras.push(FlyingCamera { position: engine_point(position), yaw, pitch, fov_y: 1.2, speed: 1.0 });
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
        fn patchy_fog_cameras(loaded: &LoadedLevel) -> Vec<FlyingCamera> {
            let Some(halo3) = loaded.scene.halo3.as_ref() else { return Vec::new() };
            let Some(settings) = halo3.frame.patchy_fog.as_ref().and_then(|fog| fog.lock().ok().map(|fog| fog.settings.clone())) else { return Vec::new() };
            // The pass reads the scene depth and the fog bitmap: a missing
            // one binds white, and a white depth (the near plane) leaves
            // every sheet behind the scene (`explicit_sampler_name`).
            if let Some(fog) = halo3.frame.patchy_fog.as_ref().and_then(|fog| fog.lock().ok()) {
                let textures = &fog.fog.material.textures;
                let keys: Vec<String> = textures.iter().map(|t| format!("{}#{}", t.key.tag, t.key.image)).collect();
                println!("  patchy fog binds {keys:?}");
                let depth = blam_render::render::TargetRef::Depth;
                assert!(textures.iter().any(|t| t.frame_target() == Some(depth)), "patchy fog does not bind the scene depth: {keys:?}");
                assert!(!textures.iter().any(|t| t.key.tag.starts_with("<frame:")), "patchy fog binds a missing texture: {keys:?}");
            }
            let fogged =|setting: u16| settings.get(usize::from(setting)).filter(|s| s.enabled && s.patchy && s.sheet_density > 0.001);
            let start = crate::app::next::level::scene_build::starting_camera(&loaded.scene.scene);
            let scene = &loaded.scene.scene;
            let mut cameras: Vec<(f32, FlyingCamera)> = Vec::new();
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
                        let camera = FlyingCamera { position: engine_point([centre[0], centre[1], z]), ..start };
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
        fn layer_changes_the_picture(levels: &[&str], tags: DrawableTags, what: &str, bar: usize, test: &str, extra: &dyn Fn(&LoadedLevel) -> Vec<FlyingCamera>) {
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
                let mut cameras: Vec<FlyingCamera> = Vec::new();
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
            use blam_render::render_methods::render_method_submit::MaterialId;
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
            let mut cameras: Vec<FlyingCamera> = casters.iter().map(|at| camera_at(*at, 5.0, 3.0)).collect();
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
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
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

        /// H3-TOWERSHADOW: riverworld's antennae mast (a crate placed at
        /// (55.22, −93.37), lightmap shadow mode `always`) casts its shadow
        /// on the ground from the user's camera: ground points along its
        /// shadow darken against the control without the rig's stages
        /// (Shadows off). `BABOON_TOWER_OUT=<dir>` writes both pictures.
        #[test]
        fn riverworld_antennae_mast_casts_its_shadow() {
            use blam_sim::render::render_lightmap_shadows::ShadowSettings;
            use crate::app::model_preview::next::games::halo3::shadows::halo3_shadow_casters;
            let Some((loaded, gpu)) = kit_level("levels\\multi\\riverworld\\riverworld", "riverworld_antennae_mast_casts_its_shadow") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let rig = halo3.rig.as_ref().expect("riverworld composes its rig");
            let camera = FlyingCamera { position: engine_point([56.72, -88.14, 8.78]), yaw: -1.5, pitch: -0.7, fov_y: 1.2, speed: 1.0 };
            let view = camera.view(SIZE);
            let objects = &rig.objects;
            const MAST: [f32; 2] = [55.22, -93.37];
            let mut mast = None;
            for (i, o) in objects.objects.iter().enumerate() {
                let c = o.sphere.center;
                if (c[0] - 55.3).hypot(c[1] + 93.8) > 4.0 {
                    continue;
                }
                let def = o.definition.and_then(|d| objects.definitions.get(d as usize));
                let light = &objects.lights[o.light as usize];
                let path = def.map(|d| format!("{:?}", d.tag)).unwrap_or_default();
                println!(
                    "object {i} {path} kind {:?} parent {:?} casts {} centre {c:?} r {} reduce {:?} mode {:?} contrast {} direction {:?} at {:?}",
                    o.kind,
                    o.parent,
                    o.casts_shadow,
                    o.sphere.radius,
                    def.map(|d| d.reduce_to_l1),
                    def.map(|d| d.lightmap_shadow_mode),
                    light.sample.contrast,
                    light.shadow_direction,
                    &o.transform[9..12]
                );
                if path.contains("antennae_mast") && o.parent.is_none() && (o.transform[9] - MAST[0]).hypot(o.transform[10] - MAST[1]) < 0.1 {
                    mast = Some(i);
                }
            }
            let mast = mast.expect("the antennae mast is placed at (55.22, -93.37)");
            let frame = halo3_shadow_casters(objects, &view, &ShadowSettings::default());
            println!("fade scale {}", frame.fade_scale);
            for c in &frame.casters {
                println!("  caster {} alpha {} side {} box {:?}", c.object, c.alpha, c.map_side, c.bounds);
            }
            let o = &objects.objects[mast];
            let direction = objects.lights[o.light as usize].shadow_direction;
            let base = [o.transform[9], o.transform[10], o.transform[11]];
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let with = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
            let without = shoot(&loaded, gpu, &mut caches, camera, Some(&|v: &View| frame_with(&loaded, v, &halo3.state.view().camera_fx.post_chain(), 1)), &|i| i < rig.base);
            let control = shoot(&loaded, gpu, &mut caches, camera, Some(&|v: &View| frame_with(&loaded, v, &halo3.state.view().camera_fx.post_chain(), 1)), &|i| i < rig.base);
            if let Ok(dir) = std::env::var("BABOON_TOWER_OUT") {
                for (name, shot) in [("with", &with), ("without", &without)] {
                    image::save_buffer(format!("{dir}/{name}.png"), shot, SIZE[0], SIZE[1], image::ExtendedColorType::Rgba8).expect("writes");
                }
            }
            // Ground points the mast's upper half throws along its shadow
            // direction (down to its base's height), each a 3×3 mean.
            let luma = |shot: &[u8], p: [f32; 2]| -> f32 {
                let pixels = shot.as_chunks::<4>().0;
                let mut sum = 0.0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let x = (p[0] as i32 + dx).clamp(0, SIZE[0] as i32 - 1) as usize;
                        let y = (p[1] as i32 + dy).clamp(0, SIZE[1] as i32 - 1) as usize;
                        let c = pixels[y * SIZE[0] as usize + x];
                        sum += 0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]);
                    }
                }
                sum / 9.0
            };
            let top = o.sphere.radius * 1.6;
            let (mut samples, mut darker, mut ratio_sum) = (0, 0, 0.0);
            for k in 0..16 {
                let t = top * (0.4 + 0.6 * k as f32 / 15.0);
                let s = t / -direction[2];
                let ground = [base[0] + direction[0] * s, base[1] + direction[1] * s, base[2]];
                let Some((pixel, _)) = crate::app::model_preview::next::games::halo3::flares::project(&view, ground) else { continue };
                if !(1.0..SIZE[0] as f32 - 1.0).contains(&pixel[0]) || !(1.0..SIZE[1] as f32 - 1.0).contains(&pixel[1]) {
                    continue;
                }
                let (a, b) = (luma(&with, pixel), luma(&without, pixel));
                samples += 1;
                ratio_sum += a / b.max(1.0);
                darker += usize::from(a < b * 0.9);
                println!("  ground {ground:?} at {pixel:?}: with {a:.1}, without {b:.1}");
            }
            let changed_control = differing(&without, &control);
            println!("mast {mast}: {darker} of {samples} ground points darker by 10%+, mean ratio {:.3}; control {changed_control} px", ratio_sum / samples.max(1) as f32);
            assert!(changed_control <= 4, "the control frame is repeatable ({changed_control} px)");
            assert!(frame.casters.iter().any(|c| c.object as usize == mast), "the mast is a caster this frame");
            assert!(samples >= 8, "the shadow's ground points are on screen ({samples})");
            assert!(darker * 2 >= samples, "the mast's shadow darkens the ground along its direction: {darker} of {samples}");
        }

        /// F16 issue 13, the user's case: deadlock's territory stand
        /// (`objects\multi\territories\territory_static`, crates[69])
        /// (radius 1.1) on the grate floor of cluster 9 threw its X-shaped
        /// shadow through that floor onto the concrete 1.8 m below, seen from
        /// cluster 25. The game finds casters only through the clusters the
        /// camera's walk reaches that list them
        /// (`collect_objects_and_lights_from_regions`): from below the stand is
        /// not collected, from the grate floor it is. The control, the frustum
        /// rule alone (no collection), casts it from below. From above, that
        /// rule takes every caster in view, clusters the walk never reaches
        /// included, and more casters than the throttle's cap push the fade
        /// scale up (`settle_fade_scale`) until the stand fades out: there the
        /// control must show a larger fade scale than the collection's.
        #[test]
        fn deadlock_flag_stand_casts_no_shadow_into_the_room_below() {
            use blam_sim::render::render_lightmap_shadows::{ShadowFrame, ShadowSettings};
            use crate::app::model_preview::next::games::halo3::shadows::halo3_shadow_casters;
            let Some((loaded, _gpu)) = kit_level("levels\\multi\\deadlock\\deadlock", "deadlock_flag_stand_casts_no_shadow_into_the_room_below") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let objects = &halo3.rig.as_ref().expect("deadlock composes its rig").objects;
            let stand = objects
                .objects
                .iter()
                .enumerate()
                .filter(|(i, o)| o.parent.is_none() && format!("{:?}", objects.definition_of(*i).map(|d| &d.tag)).contains("territory_static"))
                .find(|(_, o)| (o.transform[9] + 12.87).hypot(o.transform[10] - 7.84) < 0.5)
                .map(|(i, o)| (i as u32, o.sphere))
                .expect("the X-shaped stand stands on the grate at (-12.87, 7.84)");
            let tag = objects.definition_of(stand.0 as usize).map(|d| format!("{:?}", d.tag)).unwrap_or_default();
            println!("stand: object {} {tag} sphere {:?}", stand.0, stand.1);
            // Per rule (the walk's collection, then the frustum alone): whether
            // the stand casts, and the settled fade scale.
            let casts_from = |camera: FlyingCamera| -> [(bool, f32); 2] {
                let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk);
                let collected = halo3.state.shadow_collection();
                let view = camera.view(SIZE);
                println!("from {:?}: start {:?}, clusters {:?}, collected {:?}", camera.position, visible.start, visible.clusters, collected);
                let rules = [ShadowSettings { collected, ..ShadowSettings::default() }, ShadowSettings::default()];
                rules.map(|settings| {
                    let frame: ShadowFrame = halo3_shadow_casters(objects, &view, &settings);
                    let casts = frame.casters.iter().any(|c| c.object == stand.0);
                    let listed: Vec<u32> = frame.casters.iter().map(|c| c.object).collect();
                    println!("  collection {}: fade scale {}, casters {listed:?}, stand casts {casts}", settings.collected.is_some(), frame.fade_scale);
                    (casts, frame.fade_scale)
                })
            };
            let below = FlyingCamera { position: engine_point([-15.17, 7.43, 12.54]), yaw: 0.35, pitch: -0.45, fov_y: 1.2, speed: 1.0 };
            let above = FlyingCamera { position: engine_point([-15.5, 7.5, 14.9]), yaw: 0.0, pitch: -0.6, fov_y: 1.2, speed: 1.0 };
            let [walked, frustum] = casts_from(below);
            assert!(!walked.0, "from the room below the walk does not collect the stand");
            assert!(frustum.0, "the control: the frustum rule alone casts it from below");
            let [walked, frustum] = casts_from(above);
            assert!(walked.0, "from the grate floor it stands on, it casts");
            assert!(frustum.0 || frustum.1 > walked.1, "the frustum rule drops it only by a larger fade scale: {frustum:?} vs {walked:?}");
        }

        /// F16 issue 10, the user's case: isolation's ghost in the thick green
        /// fog showed hard black regions and speckles where its shadow fell.
        /// The target holds `pixel·extinction + inscatter`; `shadow_apply.hlsl`
        /// writes the box's inscatter with `darken` as alpha, so the blend
        /// leaves `pixel·darken·extinction + inscatter` and a shadow in fog
        /// keeps the fog's colour. Pixels round the ghost darkened below 40%
        /// of the shadowless frame: few with the inscatter, many in the
        /// control (the same rig, the apply's fog cleared: no inscatter).
        #[test]
        fn isolation_ghost_shadow_keeps_the_fog_colour() {
            let Some((loaded, gpu)) = kit_level("levels\\multi\\isolation\\isolation", "isolation_ghost_shadow_keeps_the_fog_colour") else { return };
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let rig = halo3.rig.as_ref().expect("isolation composes its rig");
            let camera = FlyingCamera { position: engine_point([4.74, -7.44, -9.80]), yaw: 3.27, pitch: -0.3, fov_y: 1.2, speed: 1.0 };
            let view = camera.view(SIZE);
            let ghost = rig
                .objects
                .objects
                .iter()
                .enumerate()
                .filter(|(i, o)| o.parent.is_none() && format!("{:?}", rig.objects.definition_of(*i).map(|d| &d.tag)).contains("ghost"))
                .map(|(_, o)| o.sphere)
                .min_by(|a, b| (a.center[0] + 1.35).hypot(a.center[1] + 1.95).total_cmp(&(b.center[0] + 1.35).hypot(b.center[1] + 1.95)))
                .expect("isolation places a ghost");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let post = halo3.state.view().camera_fx.post_chain();
            let with = shoot(&loaded, gpu, &mut caches, camera, None, &|_| true);
            let cleared = |v: &View| {
                let frame = frame_with(&loaded, v, &post, 0);
                rig.rig.set_view_fog(blam_sim::sky_atm::atmosphere::DISABLED, [1.0; 4]);
                frame
            };
            let control = shoot(&loaded, gpu, &mut caches, camera, Some(&cleared), &|_| true);
            let without = shoot(&loaded, gpu, &mut caches, camera, Some(&|v: &View| frame_with(&loaded, v, &post, 1)), &|i| i < rig.base);
            if let Ok(dir) = std::env::var("BABOON_GHOST_OUT") {
                for (name, shot) in [("with", &with), ("control", &control), ("without", &without)] {
                    image::save_buffer(format!("{dir}/{name}.png"), shot, SIZE[0], SIZE[1], image::ExtendedColorType::Rgba8).expect("writes");
                }
            }
            // The ghost's sphere on screen, doubled (its shadow lies round it).
            let (centre, _) = crate::app::model_preview::next::games::halo3::flares::project(&view, ghost.center).expect("the ghost is ahead");
            let reach = view.sphere_pixels(&ghost).max(8.0);
            let luma = |c: &[u8; 4]| 0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]);
            let blackened = |shot: &[u8]| -> usize {
                let (a, b) = (shot.as_chunks::<4>().0, without.as_chunks::<4>().0);
                let mut n = 0;
                for y in 0..SIZE[1] as usize {
                    for x in 0..SIZE[0] as usize {
                        if (x as f32 - centre[0]).hypot(y as f32 - centre[1]) <= reach {
                            let k = y * SIZE[0] as usize + x;
                            n += usize::from(luma(&a[k]) < 0.4 * luma(&b[k]) && luma(&b[k]) > 8.0);
                        }
                    }
                }
                n
            };
            let (fixed, old) = (blackened(&with), blackened(&control));
            println!("ghost at {centre:?} reach {reach}: blackened pixels with inscatter {fixed}, control {old}");
            assert!(old >= 50, "the control reproduces the black shadow in the fog ({old} px)");
            assert!(fixed * 5 <= old, "the inscatter keeps the fog's colour over the shadow: {fixed} vs {old} px");
        }
    }

    /// H3-SPLASH, the user's case: 010_jungle (BSP 010_bsp_030), from
    /// `-6.42, 4.74, -7.85` looking down at the waterfall's pool, the
    /// splash's particles were cut along straight lines: the pool's sheet
    /// (`waterfall_030`, alpha blended, its cluster parts each with a
    /// `part sorting position` plane) drew part by part in the shared
    /// transparent sort, and the parts sorted nearer than the splash's
    /// emitters by distance drew over them. The engine's plane split
    /// (`sort_plane_and_point`) orders a point by the side of the plane it
    /// is on. Asserted: every waterfall part drawn carries its record's
    /// plane, the splash's emitters sort as points, and fewer pool parts
    /// that the splash lies above draw after it than by distance alone
    /// (the control, the order before the split).
    #[test]
    fn jungle_waterfall_pool_sorts_under_its_splash() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo3::level_frame::TRANSPARENTS_STAGE;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use blam_sim::math::bounds::dot;
        use blam_sim::math::bounds::length;
        use blam_sim::math::bounds::plane_distance;
        use blam_sim::math::bounds::sub;
        use blam_sim::math::bounds::transform_point;
        use blam_render::render::render_stages::TargetFormats;
        use blam_render::render::render::plan_frame;
        use blam_render::render::render_sort::SortKey;
        use crate::core::game::GameId;
        const SIZE: [u32; 2] = [1280, 720];
        const SPLASH: [f32; 3] = [-7.5, 5.9, -10.0];
        let scenario = "levels\\solo\\010_jungle\\010_jungle";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(5)),
        };
        let loaded = load_level(request).expect("010_jungle loads");
        assert!(loaded.level.bsps.iter().any(|b| b.structure.materials.iter().any(|m| m.path.to_string().ends_with("waterfall_030"))), "BSP 5 is 010_bsp_030, with the waterfall");
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level");
        let scene = &loaded.scene.scene;
        let waterfall = |material: u32| {
            halo3.material_origin.get(material as usize).and_then(|&(bsp, local)| loaded.level.bsps.iter().find(|b| b.index == bsp)?.structure.materials.get(usize::from(local))).is_some_and(|m| m.path.to_string().ends_with("waterfall_030"))
        };
        let camera = FlyingCamera { position: engine_point([-6.42, 4.74, -7.85]), yaw: 2.3, pitch: -0.7, ..loaded.start_camera() };
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(3.0));
        let frame = loaded.scene.frame(DebugColour::Game);
        let view = camera.view(SIZE);
        let plan = plan_frame(&frame, scene, &visible.visible, &view, &TargetFormats::scene(&frame));
        let stage = frame.stages.iter().position(|s| s.name == TRANSPARENTS_STAGE).expect("the shared transparent sort");
        // (instance, mesh part) of each record of the shared sort, in order.
        let drawn: Vec<(u32, u32, u32)> = plan.stages[stage]
            .batches
            .iter()
            .flat_map(|b| plan.record_instances[b.first as usize..(b.first + b.count) as usize].iter().map(move |&i| (i, b.mesh.0, b.part)))
            .collect();
        let part_of = |&(_, mesh, part): &(u32, u32, u32)| scene.meshes[mesh as usize].desc.parts[part as usize].clone();
        let sort_point = |entry: &(u32, u32, u32)| transform_point(&scene.instances[entry.0 as usize].transform, part_of(entry).sort.map_or([0.0; 3], |s| s.position));
        let sheet: Vec<usize> = (0..drawn.len()).filter(|&k| waterfall(part_of(&drawn[k]).material.0)).collect();
        let splash: Vec<usize> = (0..drawn.len())
            .filter(|&k| scene.instances[drawn[k].0 as usize].tags.intersects(DrawableTags::PARTICLES) && length(sub(sort_point(&drawn[k]), SPLASH)) < 2.5)
            .collect();
        println!("shared sort: {} records, {} of the waterfall, {} of the splash", drawn.len(), sheet.len(), splash.len());
        assert!(!sheet.is_empty() && !splash.is_empty(), "the pool and its splash are in the shared sort");
        for &k in &sheet {
            let plane = part_of(&drawn[k]).sort.and_then(|s| s.plane).expect("a waterfall part carries its sorting record's plane");
            assert!(plane.radius > 1e-4, "with a radius: the engine sorts it as a plane");
        }
        assert!(splash.iter().all(|&k| part_of(&drawn[k]).sort.is_some_and(|s| s.plane.is_none())), "an emitter sorts as a point");
        // Pool parts (planes facing up) with the splash's emitter above
        // them: drawn after it, the part covers the splash.
        let key = |entry: &(u32, u32, u32)| {
            let passes = &scene.materials[part_of(entry).material.0 as usize].passes;
            SortKey::new(&view, passes.sort_layer(), sort_point(entry), passes.sort_offset())
        };
        let (mut split, mut by_distance, mut pairs) = (0, 0, 0);
        for &p in &sheet {
            let plane = part_of(&drawn[p]).sort.and_then(|s| s.plane).expect("checked above").plane;
            let n = [plane[0], plane[1], plane[2]];
            if dot(n, [0.0, 0.0, 1.0]).abs() < 0.7 * length(n) {
                continue;
            }
            for &e in &splash {
                let above = |q: [f32; 3]| plane_distance(&plane, q) >= 0.0;
                if above(sort_point(&drawn[e])) != above(view.position) || key(&drawn[p]).layer != key(&drawn[e]).layer {
                    continue;
                }
                pairs += 1;
                split += usize::from(p > e);
                by_distance += usize::from(key(&drawn[p]).z_sort > key(&drawn[e]).z_sort);
            }
        }
        println!("pool part / emitter pairs {pairs}: the part draws over the emitter in {split} with the split, {by_distance} by distance");
        assert!(by_distance > 0, "the control: by distance some pool parts drew over the splash");
        assert!(split < by_distance, "the plane split draws the splash over the pool it lies above");
    }
}
