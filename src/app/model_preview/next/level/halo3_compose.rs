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
use crate::app::model_preview::next::stages::{StageDesc, TargetDesc};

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
        Some(Arc::clone(state)),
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
}
