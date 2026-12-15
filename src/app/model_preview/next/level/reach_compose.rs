//! A Reach level composed into the level view's scene, on the load's
//! worker (LV-R), as `halo3_compose` composes Halo 3's: R-E's
//! `reach_level_assembly` and R-B's level frame (`reach::level_frame`, the
//! stage table of 4-reach-digest.md section 2; Ares `c_player_view::render`
//! as its map).
//!
//! What the scene holds, in order:
//!
//! 1. **Structure** (`reach::level`): every cluster's and placed instance's
//!    parts, each lit by R-E's draw bindings: per pixel (the Lbsp's
//!    dual-vMF maps and scalar), per vertex (the block as a storage buffer,
//!    the cluster's probes from its record's offset), its probe, or the
//!    default (`static_sh` with the sky's `default dual vmf` and sun).
//! 2. **Objects** (`reach::objects`): B-7's placements meshed with Reach's
//!    materials, each lit by R-E's sample of its ultimate parent
//!    (`construct_analytical_light_from_dualvmf` over its analytical light);
//!    their pre-lighting decals in the albedo decals' stage.
//! 3. **The sky**: the scenario's `skies[0]` object at the origin (only the
//!    frame's first sky draws, `expand_sky_object`), lit by its own
//!    `default dual vmf` and sun.
//! 4. **The screen fog** (`reach::screen_fog`, stage 12): explicit 128's fog
//!    table and strip, their constants per view from R-E's atmosphere.
//!
//! Every Reach material shares one light table (objects, the sky, then the
//! instances' probes) and the exposure of the camera effects of the view's
//! camera cluster (`camera_fx_values` over R-E's chain, the palette's bloom
//! override by Reach's rule, `reach_bloom_override_applies`), made per
//! view ([`ReachPart::frame`], `setup_camera_fx_parameters` once a view;
//! the starting camera's cluster until the level view names one with
//! [`ReachPart::set_frame_cluster`]). The frame is
//! `reach_level_frame_with_bloom`: the bloom chain of those camera effects
//! (`postprocess_player_view`, `reach_bloom_chain`) and Reach's composite
//! adding it.
//!
//! Cubemaps by checksum: every structure and object draw binds its
//! instance's image of its BSP's cubemap bitmap at the method's dynamic
//! environment maps (`ReachCubemapTable`: a placed instance's `cubemap
//! sample 0`, a cluster's first list element, else the cluster's), the
//! default cube where there is none.
//!
//! 5. **Lighting** (R-L, [`ReachLighting`]): object shadows into the mask
//!    (`reach::shadows`, stage 7), the `stli` screen-space lights
//!    (`reach::lights`, stage 10) and the lens flares (`reach::flares`, stage
//!    16), each made per view from the last view
//!    ([`ReachPart::set_frame_view`]); their targets (Halo 3's rig's three,
//!    then the shadow map) after the frame's own.
//!
//! 6. **Planar fog** (`reach::patchy_fog`, stage 12, explicit 142): the
//!    zone set's structure designs' fogs, per view (the camera's fog full
//!    screen).
//! 7. **Effect scenery** (W11's loader, stage 14 with the rain) and its
//!    distortion (W3: accumulated with the transparents, applied after the
//!    particles, before the flares).
//!
//! 8. **Patchy fog** (`reach::patchy`, explicit 56): the prepass into two
//!    noise surfaces and the apply onto the accumulation, before the sorted
//!    transparents, per view from the view's atmosphere.
//! 9. **Flocks** (W4's `effects::flocks`): the settled boids appended to the
//!    placed objects before they are meshed, so they mesh, light and cast as
//!    objects; **instance imposters** (W8's `reach::imposters`) after the
//!    decorators.
//!
//! W6's lighting is wired: the SSAO (stage 7) and the mask onto the
//! single-pass output (stage 8, explicit 144) in the shadows' stages, the
//! inlined lights into every material's `simple_lights`, the re-render
//! lights' maps and draws at stage 10 (their targets after the shadow map).
//!
//! Exposure per view reaches the structure, object and sky materials, the
//! fogs, the decorators, the `stli` lights, the rain and the decal and
//! water layers ([`ReachPart::view_camera_fx`]); effect scenery keeps the
//! starting camera's.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use blam_sim::scenario::scenario_level_assembly_reach::{ReachLevelAssembly, reach_bloom_override_applies};
use crate::app::model_preview::next::games::reach::level_frame::{DISTORTION_TARGET, ReachBloomSettings, reach_bloom_chain, reach_level_frame_with_bloom};
use crate::app::model_preview::next::games::reach::object_frame::reach_bloomed_composite_stage;
use crate::app::model_preview::next::games::reach::patchy_fog::{ReachPlanarFogs, reach_planar_fogs_load};
use blam_sim::scenario::scenario_lightmap_reach::ReachInstanceLighting;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_tags::render_model::GeometryPartType;

use super::debug_frame::material_colour;
use super::scene_build::{InstanceOrigin, LevelScene, MeshOrigin, Timings, build_level_scene, starting_camera};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxLayer, CameraFxValues, PaletteOverride, camera_fx_values};
use crate::app::model_preview::next::games::halo3::decals::halo3_decals_layer;
use crate::app::model_preview::next::games::halo3::level_frame::{Halo3LayerMaterials, Halo3LevelState, LevelSource};
use crate::app::model_preview::next::games::halo3::transparents::{FrameSlot, Layer, LayerTargets};
use crate::app::model_preview::next::games::halo3::water::{WaterFrame, WaterSetup, WaterSwitches};
use crate::app::model_preview::next::games::reach::water::{ReachWaterSetup, reach_underwater_fog, reach_water_layer_with};
use blam_sim::structures::structure_runtime_decals::{RuntimeDecalInputs, runtime_decal_inputs_load};
use crate::app::model_preview::next::games::halo3::objects::{
    Halo3ObjectInputs, Halo3ObjectModel, PlacedObjects, cluster_at, halo3_level_objects, halo3_object_definition, halo3_place_object_meshes,
};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use crate::app::model_preview::next::games::reach::level::{
    BspBindings, ReachPartLighting, ReachStructureBuilder, StructureBuildStats, cluster_part_lighting, instance_part_lighting, reach_level_vertices,
};
use crate::app::model_preview::next::games::reach::flares::{ReachFlares, reach_flare_sources};
use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO_TARGET, LEVEL_TAGS, NORMAL_TARGET, ReachSlot, SHADOW_MASK_TARGET, frame_targets};
use crate::app::model_preview::next::games::reach::lights::{LightTargets, ReachInlineLights, ReachLights, ReachRerenderLights, reach_screen_lights, reach_simple_lights};
use crate::app::model_preview::next::games::reach::shadows::{ReachShadowSettings, ReachShadows, ReachSsao, ShadowTargets, SsaoTargets, reach_shadow_objects, single_pass_mask_apply_shader};
use blam_sim::structures::structure_lighting_info_reach::MaxLightKind;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_frame::Halo3Layer;
use crate::app::model_preview::next::stages::{TargetDesc, TargetRef};
use crate::app::model_preview::next::games::reach::materials::{ReachCubemapTable, ReachMaterial};
use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, albedo_decals_stage};
use crate::app::model_preview::next::games::reach::objects::{ReachObjectMeshes, level_analytical_light, level_object_lights, reach_pass_light};
use crate::app::model_preview::next::games::reach::decorators::{decorator_stage, reach_decorators_layer};
use crate::app::model_preview::next::games::reach::screen_fog::{ReachScreenFog, SCREEN_FOG_TAGS, fog_table_stage, screen_fog_stage, screen_quad_mesh};
use crate::app::model_preview::next::games::reach::shaders::{ReachExplicit, ReachShaders};
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::Aabb;
use crate::app::model_preview::next::scene::DrawableTags;
use crate::app::model_preview::next::scene::FadeRange;
use crate::app::model_preview::next::scene::Instance;
use crate::app::model_preview::next::scene::InstanceLighting;
use crate::app::model_preview::next::scene::MaterialEntry;
use crate::app::model_preview::next::scene::MaterialId;
use crate::app::model_preview::next::scene::MeshDesc;
use crate::app::model_preview::next::scene::MeshEntry;
use crate::app::model_preview::next::scene::MeshId;
use crate::app::model_preview::next::scene::MeshPart;
use crate::app::model_preview::next::scene::PartKind;
use crate::app::model_preview::next::scene::PickId;
use crate::app::model_preview::next::scene::RegionMask;
use crate::app::model_preview::next::scene::Scene;
use crate::app::model_preview::next::scene::SortPoint;
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};
use blam_sim::render::render_exposure::stops_exposure;
use crate::app::model_preview::reach::lighting::{ReachObjectLighting, reach_object_lighting};

/// The pick kind of the composed sky (B-8's kinds are 3–6, the rig's 10–12).
const SKY_PICK_KIND: u8 = 13;
/// The pick kind of the screen fog's quad.
const SCREEN_FOG_PICK_KIND: u8 = 14;

/// What the Reach frame adds to a level's scene.
pub struct ReachPart {
    /// The placed objects' table, flocks appended (P3-F2: the seed of a
    /// single-object build, and the editor's object markers).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub objects: Arc<crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects>,
    /// Every Reach material of the structure and objects (the gates' controls
    /// reach them: cubemaps off, exposure).
    pub materials: Vec<Arc<ReachMaterial>>,
    /// Instances on a placed cubemap whose shader samples a dynamic
    /// environment map (what the cubemap gate frames).
    #[allow(dead_code)]
    pub cubemap_instances: Vec<u32>,
    /// The level's cubemaps by checksum, as every material binds them.
    #[allow(dead_code)]
    pub cubemaps: Option<Arc<ReachCubemapTable>>,
    /// Stages layers added, by slot.
    pub stages: Vec<(ReachSlot, StageDesc)>,
    /// Stages the layers' materials name (registered with the frame).
    pub shaders: Vec<ShaderStage>,
    /// Reach's composite at the level's screen settings.
    pub composite: ShaderStage,
    #[allow(dead_code)]
    pub structure: StructureBuildStats,
    #[allow(dead_code)]
    pub placed: PlacedObjects,
    /// The camera effects the frame's exposure comes from.
    #[allow(dead_code)]
    pub camera_fx: CameraFxValues,
    /// Entries in the shared light table.
    #[allow(dead_code)]
    pub lights: usize,
    /// Layer names, in the order added (`InstanceOrigin::Layer::layer`).
    #[allow(dead_code)]
    pub layers: Vec<&'static str>,
    /// What was left out, and why.
    #[allow(dead_code)]
    pub notes: Vec<String>,
    /// Wall time per step.
    pub timings: Vec<(&'static str, std::time::Duration)>,
    /// Shadows, `stli` lights and flares, made per view.
    pub lighting: Option<Arc<ReachLighting>>,
    /// The view the next frame draws from ([`Self::set_frame_view`]).
    pub view: Mutex<Option<View>>,
    /// The rain drops' instances (FX-R): added to every visible set after the cull.
    pub rain: Vec<(u32, f32)>,
    /// The camera effects and stored atmosphere index of each cluster.
    pub view_table: ReachViewTable,
    /// The camera cluster the next frame's camera effects come from
    /// ([`Self::set_frame_cluster`]); `None` keeps the starting camera's.
    pub frame_cluster: Mutex<Option<ClusterReference>>,
    /// The next frame's culled set ([`Self::set_frame_visible`]): its
    /// faded instances draw stippled (`reach::stipple`).
    pub frame_visible: Mutex<Option<crate::app::model_preview::next::scene::VisibleSet>>,
    /// The clusters the next frame's walk reached ([`Self::set_frame_clusters`]):
    /// the imposters draw only theirs; `None` every cluster.
    pub frame_clusters: Mutex<Option<Vec<(u8, u16)>>>,
    /// Each scenario sky's object instances, by sky index: a view draws only
    /// its `skies[0]`'s ([`Self::keep_visible_sky`]).
    pub skies: Vec<(u16, std::ops::Range<u32>)>,
    /// The exposure the materials and fogs last took, in stops.
    pub applied_stops: Mutex<Option<f32>>,
    /// The view's auto exposure (`c_exposure`), metered from the exposure
    /// surface ([`Self::meter_exposure`]); `None` until a frame is metered.
    pub exposure: Mutex<Option<crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter>>,
    /// The screen fog, whose atmosphere and exposure follow the view.
    pub screen_fog: Option<Arc<ReachScreenFog>>,
    /// The planar fogs, made per view.
    pub planar_fogs: Option<Arc<ReachPlanarFogs>>,
    /// Effect scenery's particle counts (W11).
    #[allow(dead_code)]
    pub effect_scenery: crate::app::model_preview::next::effects::layer::LayerCounts,
    /// Effect scenery's sets, which the live view runs on its clock
    /// (`debug_frame::advance_level`); a still holds them at `STILL_TIME`.
    pub effect_feeds: Vec<Arc<crate::app::model_preview::next::effects::layer::SetFeed>>,
    /// The view's particle collision heap the feeds run together with on
    /// the live clock (REACH-FX-AUDIT, `particles::collision_heap`). The
    /// feeds are the composed level's, shared by its views, so one heap
    /// stands for them all.
    pub(in crate::app::model_preview) collision_heap: Option<Arc<blam_sim::effects::particles::collision_heap::CollisionHeap>>,
    /// The same started attachments' light volumes and beams (RH-FX), whose
    /// exposure, fog and clock follow the view.
    pub effect_parts: Option<Arc<crate::app::model_preview::next::games::reach::level_effects::ReachLevelParts>>,
    /// The started effects' cheap particles (RH-FX), drawn in stage 14,
    /// whose exposure and clock follow the view.
    pub effect_cheap: Option<Arc<crate::app::model_preview::next::games::reach::level_cheap::ReachLevelCheap>>,
    /// The scene instances of the started effects' particle systems, light
    /// volumes and beams, each in its object's cluster: the view keeps them
    /// by the game's effect rule, not the portal walk
    /// ([`Self::keep_visible_effects`]).
    pub effect_instances: Vec<u32>,
    /// The Fog layer hidden: the blended parts' own fog off too
    /// ([`Self::set_fog_hidden`]).
    pub fog_hidden: std::sync::atomic::AtomicBool,
    /// The area screen effects (RH-FX), sampled per view into the exposure
    /// and the composite.
    pub screen_effects: Option<Arc<crate::app::model_preview::next::games::reach::level_screen::ReachLevelScreen>>,
    /// The instance imposters (W8), made per view.
    pub imposters: Option<Arc<crate::app::model_preview::next::games::reach::imposters::ReachImposters>>,
    /// The instance groups' MOPPs: the static lighting's instanced geometry
    /// in the game's collection order (`games::reach::instance_order`,
    /// applied by `debug_frame::walk_level`).
    pub instance_order: Option<Arc<crate::app::model_preview::next::games::reach::instance_order::ReachInstanceOrder>>,
    /// The patchy fog (explicit 56), made per view.
    pub patchy: Option<Arc<crate::app::model_preview::next::games::reach::patchy::ReachPatchyFog>>,
    /// The flocks' boids placed with the objects (W4).
    #[allow(dead_code)]
    pub flocks: Option<crate::app::model_preview::next::effects::flocks::FlockPlacement>,
    /// The exposure every decorator block reads (stops, `f32` bits).
    pub decorator_stops: Option<Arc<AtomicU32>>,
    /// The view every decorator block's LOD stencil follows (set per frame).
    pub decorator_view: Option<Arc<std::sync::Mutex<Option<View>>>>,
    /// The decorators' wind, whose BSP follows the frame's camera cluster.
    pub decorator_wind: Option<Arc<crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind>>,
    /// The rain drops' feed, whose exposure follows the view.
    pub rain_feed: Option<Arc<crate::app::model_preview::next::effects::rain_reach::RainFeed>>,
    /// The exposure the level objects' effect shields read (stops, `f32`
    /// bits; `games::reach::level_shield`).
    pub shield_stops: Option<Arc<AtomicU32>>,
    /// The state the decal and water layers' materials read their exposure
    /// from (its camera effects follow the view).
    pub layer_state: Option<Arc<Halo3LevelState>>,
    /// The effects' water ripples (REACH-RIPPLE, `reach::ripples`), run on
    /// the level's clock (`debug_frame::advance_level`); their surfaces
    /// follow the patchy fog's ([`ripple_targets`]).
    pub ripples: Option<Arc<crate::app::model_preview::next::games::halo3::ripples::Halo3Ripples>>,
}

/// Per cluster, what a view in it takes (`setup_camera_fx_parameters`,
/// `sample_atmosphere`): the camera effects of its palette entry (one set a
/// palette index) and its stored atmosphere index.
#[derive(Debug, Clone, Default)]
pub struct ReachViewTable {
    /// The cluster the starting camera is in.
    pub start: Option<ClusterReference>,
    /// The camera effects of a view in no cluster.
    pub outside: CameraFxValues,
    /// Per palette index (`None`: a cluster with none), its camera effects.
    pub by_palette: Vec<(Option<u16>, CameraFxValues)>,
    /// Per `(bsp, cluster)`: its palette index and stored atmosphere index.
    pub clusters: std::collections::HashMap<(u8, u16), (Option<u16>, Option<i16>)>,
}

impl ReachViewTable {
    /// Every active BSP's clusters over `assembly`.
    pub fn build(assembly: &ReachLevelAssembly, start: Option<ClusterReference>) -> Self {
        let mut out = Self { start, outside: reach_camera_fx(assembly, None), ..Self::default() };
        for bsp in &assembly.bsps {
            let count = bsp.camera_fx.len().max(bsp.atmosphere.len());
            for c in 0..count {
                let palette = bsp.camera_fx.get(c).copied().flatten();
                let atmosphere = bsp.atmosphere.get(c).copied().flatten();
                let cluster = ClusterReference { bsp: bsp.index, cluster: c as u16 };
                if !out.by_palette.iter().any(|(p, _)| *p == palette) {
                    out.by_palette.push((palette, reach_camera_fx(assembly, Some(cluster))));
                }
                out.clusters.insert((bsp.index, c as u16), (palette, atmosphere));
            }
        }
        out
    }

    /// The camera effects of a view in `cluster`.
    pub fn camera_fx(&self, cluster: Option<ClusterReference>) -> CameraFxValues {
        let Some(c) = cluster else { return self.outside };
        let palette = self.clusters.get(&(c.bsp, c.cluster)).and_then(|(p, _)| *p);
        self.by_palette.iter().find(|(p, _)| *p == palette).map_or(self.outside, |(_, v)| *v)
    }

    /// The stored atmosphere index of `cluster`.
    pub fn atmosphere(&self, cluster: Option<ClusterReference>) -> Option<i16> {
        cluster.and_then(|c| self.clusters.get(&(c.bsp, c.cluster))).and_then(|(_, a)| *a)
    }
}

impl ReachPart {
    /// The view the next frame's per-view stages draw from (the level view
    /// calls it where it makes the frame's visible set).
    pub fn set_frame_view(&self, view: View) {
        if let Ok(mut held) = self.view.lock() {
            *held = Some(view);
        }
        // The water's cull and underwater constants follow the camera.
        if let Some(state) = &self.layer_state {
            state.set_frame_view(view);
        }
    }

    /// The camera cluster the next frame's camera effects and screen fog
    /// come from (the level view calls it with the cluster its portal walk
    /// starts in).
    pub fn set_frame_cluster(&self, cluster: Option<ClusterReference>) {
        if let Ok(mut held) = self.frame_cluster.lock() {
            *held = cluster;
        }
        // The decorators' wind is the camera BSP's (`render_decorators`).
        if let Some(wind) = &self.decorator_wind
            && let Ok(mut bsp) = wind.camera_bsp.lock()
        {
            *bsp = cluster.map(|c| c.bsp);
        }
    }

    /// The Fog layer hidden (`host::layers`): the blended parts' own fog
    /// off with the screen fog.
    pub fn set_fog_hidden(&self, hidden: bool) {
        self.fog_hidden.store(hidden, Ordering::Relaxed);
    }

    /// The clusters the next frame's portal walk reached (`None`: every
    /// cluster, the all-clusters view).
    pub fn set_frame_clusters(&self, clusters: Option<Vec<(u8, u16)>>) {
        if let Ok(mut held) = self.frame_clusters.lock() {
            *held = clusters;
        }
    }

    /// Keep in `visible` only the view's `skies[0]`: the attached sky of the
    /// first cluster, in the walk's order, that has one (`clusters`; Halo 3's
    /// rule, [`crate::app::model_preview::next::games::halo3::sky::visible_sky`]).
    /// MCC Reach: `calculate_sky_object_cluster_visibility` (the 360's
    /// 0x8320cd00) lists a sky object only in the clusters whose zone-set
    /// attached sky index is its own, `sky_object_try_and_add_to_collection`
    /// (0x83037398) keeps the main view collection's first met, and
    /// `expand_sky_object_into_real_object` (0x83036a18) draws that one.
    pub fn keep_visible_sky(&self, level: &Level, visible: &mut crate::app::model_preview::next::scene::VisibleSet, clusters: &[ClusterReference]) {
        use crate::app::model_preview::next::games::halo3::sky;
        sky::keep_visible_sky(visible, &self.skies, sky::visible_sky(level, clusters));
    }

    /// Add to the culled set what the sorted transparents draw from it
    /// beyond the walk's instances: patchy fog's apply
    /// ([`crate::app::model_preview::next::games::reach::patchy::ReachPatchyFog::add_visible`]).
    pub fn add_frame_drawables(&self, visible: &mut crate::app::model_preview::next::scene::VisibleSet) {
        if let Some(patchy) = &self.patchy {
            patchy.add_visible(visible);
        }
    }

    /// FALLS-3: keep in `visible` the started effects' instances
    /// ([`Self::effect_instances`]) by the game's rule, not the portal walk's.
    /// MCC Reach's `effect_update` (reach_tag_test `0x14036F080`) marks an
    /// effect invisible unless its location's cluster is in the camera's
    /// PVS (`scenario_location_potentially_visible_local`, `0x14008C090`;
    /// in the editor the camera cluster's zone-set PVS row, Ares
    /// `game_compute_pvs`), and an invisible effect's systems do not render
    /// (`effect_should_render`). Each emitter is then tested against the
    /// view's frustum alone (Ares `c_particle_emitter::submit`:
    /// `projections[0].volume`) as the view's quads are made
    /// (`particles::sim::emitter_drawn`), not here and not by the walk's
    /// portal volumes. `start` is the camera cluster:
    /// `None` keeps none; a level without a stored PVS keeps the walk's.
    pub fn keep_visible_effects(&self, level: &Level, scene: &Scene, visible: &mut crate::app::model_preview::next::scene::VisibleSet, start: Option<ClusterReference>, view: &View) {
        use crate::app::model_preview::next::scene::cull::instance_sphere;
        if self.effect_instances.is_empty() {
            return;
        }
        let effects: std::collections::HashSet<u32> = self.effect_instances.iter().copied().collect();
        // A level without a stored PVS keeps the walk's pick.
        let row = match start {
            Some(start) => match level.portals.pvs_row(start) {
                Some(row) => row,
                None => return,
            },
            None => Vec::new(),
        };
        visible.instances.retain(|(i, _)| !effects.contains(i));
        for &index in &self.effect_instances {
            let Some(instance) = scene.instances.get(index as usize) else { continue };
            let Some((bsp, cluster)) = instance.cluster else { continue };
            if !row.contains(&ClusterReference { bsp, cluster }) {
                continue;
            }
            // No instance-wide frustum test: an instance's bounds are its
            // system's quads at the compose still, which a falls' streaks
            // fall far past (the user's f15 shots 432–434: the right falls cut
            // off as the camera only turned). The game tests each emitter as
            // it submits (`c_particle_emitter::submit`, emitter + location
            // bounding radius), which the particle field does as it makes
            // the view's quads (`particles::sim::emitter_drawn`).
            let Some(sphere) = instance_sphere(scene, index) else { continue };
            let alpha = instance.fade.alpha(view, &sphere);
            if alpha > 0.0 {
                visible.instances.push((index, alpha));
            }
        }
    }

    /// The culled set the next frame draws (the level view calls it after
    /// its cull): the stipple splits its faded instances.
    pub fn set_frame_visible(&self, visible: &crate::app::model_preview::next::scene::VisibleSet) {
        if let Ok(mut held) = self.frame_visible.lock() {
            *held = Some(visible.clone());
        }
    }

    /// The view's camera effects (the frame cluster's, else the starting
    /// camera's), its exposure handed to every material and fog that takes
    /// one per view, the screen fog's atmosphere index the cluster's.
    /// The area screen effects' sample from the frame's view, where the
    /// level has any and a view is set.
    fn screen_settings(&self) -> Option<blam_sim::effects::screen_effect::Gen3ScreenSettings> {
        let screen = self.screen_effects.as_ref()?;
        let view = self.view.lock().ok().and_then(|held| *held)?;
        Some(screen.settings(&view))
    }

    /// A live view's exposure update, once a frame: one meter update for
    /// each exposure surface read back since the last frame (`measured`,
    /// oldest first), as Halo 3's (`Halo3LevelState::meter_exposure`): Reach
    /// runs the same `s_real_exposure_parameter::calculate_new_value`
    /// (X360 0x82732F20: target `prev + brightness − measured`, clamped into
    /// `[min, max]`, the 60-entry history, `min(blend speed, |e − t| ×
    /// 0.05)`). Nothing for a fixed level.
    /// Before the view is first shown: [`ExposureMeter::snap`] instead of
    /// the game's adaptation (FIRST-FRAME). Returns whether the view may
    /// show (a fixed level always may).
    ///
    /// [`ExposureMeter::snap`]: crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter::snap
    pub fn snap_exposure(&self, measured: &[f32]) -> bool {
        let cluster = self.frame_cluster.lock().ok().and_then(|held| *held).or(self.view_table.start);
        let exposure = self.view_table.camera_fx(cluster).exposure;
        if !exposure.auto {
            return true;
        }
        let Ok(mut meter) = self.exposure.lock() else { return true };
        let meter = meter.get_or_insert_with(crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter::reach);
        meter.snap(&exposure, measured);
        meter.settled
    }

    pub fn meter_exposure(&self, measured: &[f32]) {
        let cluster = self.frame_cluster.lock().ok().and_then(|held| *held).or(self.view_table.start);
        let exposure = self.view_table.camera_fx(cluster).exposure;
        if !exposure.auto {
            return;
        }
        if let Ok(mut meter) = self.exposure.lock() {
            meter.get_or_insert_with(crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter::reach).step(&exposure, measured);
        }
    }

    /// Settle an auto level's exposure for a still view
    /// (`ExposureMeter::settle`): `measure(e)` draws the view at `e` stops
    /// and reads its exposure surface. Returns the settled stops; `None`
    /// for a fixed level.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn settle_exposure(&self, mut measure: impl FnMut(f32) -> Option<f32>) -> Option<f32> {
        let cluster = self.frame_cluster.lock().ok().and_then(|held| *held).or(self.view_table.start);
        let exposure = self.view_table.camera_fx(cluster).exposure;
        if !exposure.auto {
            return None;
        }
        let mut meter = self.exposure.lock().ok()?.take().unwrap_or_else(crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter::reach);
        let settled = meter.settle(&exposure, |e| {
            if let Ok(mut held) = self.exposure.lock() {
                let mut at = crate::app::model_preview::next::games::halo3::camera_fx::ExposureMeter::reach();
                at.exposure = e;
                *held = Some(at);
            }
            measure(e)
        });
        if let Ok(mut held) = self.exposure.lock() {
            *held = Some(meter);
        }
        Some(settled)
    }

    pub fn view_camera_fx(&self) -> CameraFxValues {
        let cluster = self.frame_cluster.lock().ok().and_then(|held| *held).or(self.view_table.start);
        let mut values = self.view_table.camera_fx(cluster);
        // An auto level's metered exposure (`c_camera_fx_values::update` →
        // `calculate_new_value`): what `stops` takes once the view has
        // metered a frame.
        values.metered = self.exposure.lock().ok().and_then(|meter| meter.as_ref().map(|m| m.exposure));
        // The area screen effects' stops expose every pass with the camera
        // effects' (RH-FX, `games::reach::level_screen`).
        let screen = self.screen_settings();
        let stops = crate::app::model_preview::next::games::reach::level_screen::view_stops(values.stops(), screen.as_ref());
        let atmosphere = self.view_table.atmosphere(cluster);
        if let Some(fog) = &self.screen_fog {
            fog.set_view(atmosphere, stops);
        }
        if let Some(patchy) = &self.patchy {
            patchy.set_view(atmosphere, stops);
        }
        // The decal and water layers read `g_exposure` from the state's
        // camera effects.
        if let Some(state) = &self.layer_state {
            state.set_camera_fx(values);
        }
        if let Ok(mut applied) = self.applied_stops.lock()
            && *applied != Some(stops)
        {
            for material in &self.materials {
                material.set_exposure_stops(stops);
            }
            if let Some(fogs) = &self.planar_fogs {
                fogs.set_exposure_stops(stops);
            }
            if let Some(decorators) = &self.decorator_stops {
                decorators.store(stops.to_bits(), Ordering::Relaxed);
            }
            // The imposters' `k_ps_wetness_coefficients.y` (1.3 · exposure).
            if let Some(imposters) = &self.imposters {
                imposters.set_exposure_stops(stops);
            }
            if let Some(lighting) = &self.lighting {
                lighting.lights.set_exposure(stops_exposure(stops)[0]);
            }
            if let Some(rain) = &self.rain_feed {
                rain.set_exposure_stops(stops);
            }
            if let Some(shields) = &self.shield_stops {
                shields.store(stops.to_bits(), Ordering::Relaxed);
            }
            *applied = Some(stops);
        }
        values
    }

    /// The frame a Reach level draws in the game colouring: with the last
    /// view, the lighting's and the planar fog's stages at their slots; the
    /// bloom of the view's camera effects; the lighting's targets after the
    /// frame's own whenever it is composed.
    pub fn frame(&self) -> FrameDesc {
        let view = self.view.lock().ok().and_then(|held| *held);
        let values = self.view_camera_fx();
        let mut stages = self.stages.clone();
        if let (Some(lighting), Some(view)) = (&self.lighting, view.as_ref()) {
            stages.extend(lighting.stages(view));
        }
        if let (Some(imposters), Some(view)) = (&self.imposters, view.as_ref()) {
            let clusters = self.frame_clusters.lock().ok().and_then(|held| held.clone());
            stages.extend(imposters.stages_in(view, clusters.as_deref()));
        }
        if let (Some(decorators), Some(view)) = (&self.decorator_view, view.as_ref()) {
            *decorators.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(*view);
        }
        // Reach's particle fog: the screen fog's table constants and fog
        // light for this view, at its exposure (`v_exposure.x`).
        let view_stops = crate::app::model_preview::next::games::reach::level_screen::view_stops(values.stops(), self.screen_settings().as_ref());
        if let (Some(fog), Some(view)) = (&self.screen_fog, view.as_ref()) {
            let values = fog.values(view);
            let lit = values.lut != [[0.0; 4]; 4];
            let particle_fog = lit.then(|| crate::app::model_preview::next::effects::shader::ReachParticleFog {
                lut: values.lut,
                light: [values.vectors[4], values.vectors[5], values.vectors[6]],
                exposure: values.exposure[0],
            });
            for feed in &self.effect_feeds {
                feed.set_reach_fog(particle_fog);
            }
            // FALLS-3: the blended structure and object parts' own vertex fog
            // (`ReachMaterial::set_fog`), the same values.
            let hidden = self.fog_hidden.load(Ordering::Relaxed);
            for material in &self.materials {
                material.set_fog((lit && !hidden).then_some(values));
            }
            // The light volumes and beams at the view's exposure and fog.
            if let Some(parts) = &self.effect_parts {
                parts.feed.set_view_terms(view_stops, particle_fog);
            }
            if let Some(cheap) = &self.effect_cheap {
                cheap.feed.set_stops(view_stops);
            }
        } else {
            if let Some(parts) = &self.effect_parts {
                parts.feed.set_view_terms(view_stops, None);
            }
            if let Some(cheap) = &self.effect_cheap {
                cheap.feed.set_stops(view_stops);
            }
        }
        if let (Some(fogs), Some(view)) = (&self.planar_fogs, view.as_ref()) {
            stages.extend(fogs.stages(view).into_iter().map(|stage| (ReachSlot::Fog, stage)));
        }
        if let (Some(patchy), Some(view)) = (&self.patchy, view.as_ref()) {
            stages.extend(patchy.stages(view));
        }
        let bloom = reach_bloom_chain(&ReachBloomSettings::from_camera_fx(&values));
        // The area screen effects' composite (RH-FX), else the level's.
        // Its settings move as the camera moves near an effect: constants
        // of one shader (`reach_screen_composite_stage`).
        let (composite, constants) = match (&self.screen_effects, self.screen_settings()) {
            (Some(screen), Some(settings)) => {
                let (stage, constants) = screen.composite(&settings);
                (stage, Some(constants))
            }
            _ => (self.composite.clone(), None),
        };
        let mut frame = reach_level_frame_with_bloom(composite.id(), stages, &bloom);
        if let Some(constants) = constants
            && let Some(stage) = frame.stages.iter_mut().find(|stage| stage.kind.full_screen_shader() == Some(composite.id()))
        {
            stage.kind = crate::app::model_preview::next::stages::StageKind::FullScreenWith { fragment: composite.id(), constants: Arc::from(constants) };
        }
        // The stipple pattern, and the faded instances' stages
        // (`rasterizer_stipple_*`): the imposters and decorators test it too.
        if let Some(view) = view.as_ref() {
            use crate::app::model_preview::next::games::reach::stipple::{StippleSets, insert_stipple_stages};
            let visible = self.frame_visible.lock().ok().and_then(|held| held.clone()).unwrap_or_default();
            insert_stipple_stages(&mut frame, view, &StippleSets::split(&visible));
            // Far instances single-pass, the rest two-pass (IGORDER; MCC's
            // visible entry bit 4).
            if let Some(order) = &self.instance_order {
                order.split_single_pass(&mut frame, view, &visible);
            }
        }
        // The patchy surfaces sit after the lighting's targets, the ripple
        // surfaces after both (REACH-RIPPLE: listed with the ripples).
        let ripples = self.ripples.is_some();
        if self.lighting.is_some() || self.patchy.is_some() || ripples {
            frame.targets.extend(lighting_targets());
        }
        if self.patchy.is_some() || ripples {
            frame.targets.extend(crate::app::model_preview::next::games::reach::patchy::patchy_target_descs());
        }
        if ripples {
            frame.targets.extend(crate::app::model_preview::next::games::halo3::water::ripple_target_descs());
        }
        frame.shaders.push(composite);
        frame.shaders.extend(self.shaders.iter().cloned());
        frame
    }
}

/// Shadows, `stli` lights and flares (module doc, step 5).
pub struct ReachLighting {
    pub shadows: ReachShadows,
    pub lights: ReachLights,
    pub flares: ReachFlares,
    /// Inlined `stli` lights (type 2): every material's `simple_lights`.
    pub inline: Arc<ReachInlineLights>,
    /// Re-render `stli` lights (type 4): their maps and draws at stage 10.
    pub rerender: Arc<ReachRerenderLights>,
}

impl ReachLighting {
    /// `view`'s stages: the shadow maps and prisms, the SSAO (stage 7) and
    /// the mask onto the single-pass output (8), the screen-space lights,
    /// the inline lights' constants and the re-render lights (10), the
    /// flares (16).
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let mut out = self.shadows.stages(view);
        out.extend(self.lights.stages(view));
        self.inline.set_view(view);
        out.extend(self.rerender.stages(view, rerender_map_target()));
        out.extend(self.flares.stages(view));
        out
    }
}

/// The lighting's targets after the frame's own: the rig's three (its
/// object and light shadow maps, unused here, and the flare occlusion),
/// Reach's shadow map, the SSAO's three, the re-render lights' map.
pub fn lighting_targets() -> Vec<TargetDesc> {
    let mut out = ReachFlares::targets();
    out.push(ShadowTargets::map_desc());
    out.extend(SsaoTargets::descs());
    out.push(ReachRerenderLights::map_desc());
    out
}

fn shadow_map_target_index() -> u32 {
    frame_targets().len() as u32 + ReachFlares::targets().len() as u32
}

/// Where the lighting's shadow map sits.
pub fn shadow_map_target() -> TargetRef {
    TargetRef::Frame(shadow_map_target_index())
}

/// The SSAO's targets after the shadow map.
pub fn ssao_targets() -> SsaoTargets {
    let base = shadow_map_target_index() + 1;
    SsaoTargets { depth: TargetRef::Depth, mask: SHADOW_MASK_TARGET, low: TargetRef::Frame(base), mask0: TargetRef::Frame(base + 1), mask1: TargetRef::Frame(base + 2) }
}

/// The re-render lights' shadow map, after the SSAO's.
pub fn rerender_map_target() -> TargetRef {
    TargetRef::Frame(shadow_map_target_index() + 1 + SsaoTargets::descs().len() as u32)
}

/// The ripple passes' height and slope surfaces (REACH-RIPPLE: 800²,
/// `water::ripple_target_descs`), after the patchy fog's two.
pub fn ripple_targets() -> (TargetRef, TargetRef) {
    let base = frame_targets().len() as u32 + lighting_targets().len() as u32 + crate::app::model_preview::next::games::reach::patchy::patchy_target_descs().len() as u32;
    (TargetRef::Frame(base), TargetRef::Frame(base + 1))
}

/// The patchy fog's two surfaces, after the lighting's targets.
pub fn patchy_targets() -> crate::app::model_preview::next::games::reach::patchy::PatchyTargets {
    let base = frame_targets().len() as u32 + lighting_targets().len() as u32;
    crate::app::model_preview::next::games::reach::patchy::PatchyTargets {
        buffers: [TargetRef::Frame(base), TargetRef::Frame(base + 1)],
        depth: TargetRef::Depth,
        color: TargetRef::Hdr,
    }
}

/// The parts of a Reach structure mesh: lightmap-only and water parts left
/// out (`part_is_renderable`; water is stage 11's), each part's material
/// from `material`.
fn structure_parts(mesh: &blam_sim::geometry::geometry_definitions::LevelMesh, mut material: impl FnMut(&blam_sim::geometry::geometry_definitions::LevelPart) -> u32) -> Vec<MeshPart> {
    mesh.parts
        .iter()
        .filter(|part| part.part_type != GeometryPartType::LightmapOnly && !part.part_flags.is_water_surface)
        .map(|part| MeshPart {
            index_start: part.index_start,
            index_count: part.index_count,
            material: MaterialId(material(part)),
            kind: if part.part_flags.transparent { PartKind::Transparent } else { PartKind::Opaque },
            // The record's plane, which the cluster and instance
            // transparents hand `add_element` (MCC `0x180255B1C`,
            // `0x180253328`).
            sort: part.sort.map(|s| SortPoint {
                position: [s.position.x, s.position.y, s.position.z],
                farther: 0.0,
                plane: Some(crate::app::model_preview::next::scene::SortPlane { plane: [s.plane.i, s.plane.j, s.plane.k, s.plane.d], radius: s.radius }),
            }),
        })
        .collect()
}

/// The sky light a structure draw reads (REACH-LM): MCC Reach's
/// `render_cluster_mesh_part` (Sapien `0x140B65910`) and the fallback of
/// `update_cluster_instance_stream_and_determine_lighting_attributes`
/// (`0x140B67CA0`) set the analytical light by the sky's id (`sky |
/// 0xFFBEEF00`, `set_lightmap_analytical_light_by_id` `0x140B7DAC0`), which
/// takes the sky render model's sun as it is (`sky_analytical_light_and_dual_vmf_get`
/// `0x140B7BD50`: direction at +548, colour at +560) and scales it by the
/// view's weather (`set_lightmap_analytical_light_constants` `0x140B7C990`):
/// [`level_analytical_light`], not the object rule's blend toward the vMF
/// lobes ([`sky_light`], `reach_pass_light`), which turned forge_halo's sun
/// blue. `base`'s dual vMF is kept. `sky` is the BSP's
/// ([`structure_sky_index`]).
fn structure_sky_light(assembly: &ReachLevelAssembly, sky: usize, base: &ReachObjectLighting, weather_sun_scale: f32) -> ReachObjectLighting {
    ReachObjectLighting { gel_sky: u8::try_from(sky).ok(), ..level_analytical_light(base, assembly.skies.get(sky).and_then(|s| s.sun), weather_sun_scale) }
}

/// The sky whose sun a structure draw of `bsp` reads (CAVE-SUN): MCC Reach
/// Sapien `render_cluster_mesh_part` (`0x140B65910`) and the fallback of
/// `0x140B67CA0` pass `*(u16 *)(scenario structure bsps[bsp] + 82) |
/// 0xFFBEEF00` (+82 is the reference's `default sky`, a short block index,
/// −1 for none); `set_lightmap_analytical_light_by_id` (`0x140B7DAC0`)
/// keeps its low byte and `sky_analytical_light_and_dual_vmf_get`
/// (`0x140B7BD50`) takes skies[`byte % sky count`] (X360
/// `update_current_gel_texture` reads the gel by the same rule). So a BSP
/// with no default sky reads sky `255 % count`, not sky 0. `None` with no
/// skies.
pub(crate) fn structure_sky_index(level: &Level, bsp: u8) -> Option<usize> {
    let count = level.scenario.skies.len();
    if count == 0 {
        return None;
    }
    let word = level.scenario.bsps.get(usize::from(bsp)).and_then(|b| b.default_sky).unwrap_or(u16::MAX);
    Some(usize::from(word & 0xFF) % count)
}

/// The sky's pass light: its `default dual vmf` with its sun (1-reach
/// §3.6–3.7, `get_0th_scenario_sky_light`), the preview's default sample
/// where the sky has none.
fn sky_light(assembly: &ReachLevelAssembly) -> ReachObjectLighting {
    sky_light_at(assembly, 0)
}

/// [`sky_light`] for the scenario's sky `k`: each sky object is lit by its
/// own render model's default dual vMF and sun.
fn sky_light_at(assembly: &ReachLevelAssembly, k: usize) -> ReachObjectLighting {
    let sky = assembly.skies.get(k);
    match sky.and_then(|s| s.dual_vmf) {
        Some(terms) => reach_pass_light(&terms, sky.and_then(|s| s.sun)),
        None => reach_object_lighting(0.0),
    }
}

/// The camera effects a view in `cluster` holds: each parameter over the
/// cluster's, the scenario's and the globals' tags, then the cluster
/// palette entry's overrides, its bloom override by Reach's rule.
pub fn reach_camera_fx(assembly: &ReachLevelAssembly, cluster: Option<ClusterReference>) -> CameraFxValues {
    let chain = assembly.camera_fx_chain(cluster);
    let layer = |settings: Option<&blam_sim::render::camera_fx_settings::CameraFxSettings>| settings.map(CameraFxLayer::from_tag);
    let (own, scenario, default) = (layer(chain.cluster), layer(chain.scenario), layer(chain.default));
    let palette = chain.palette_entry.map(|e| PaletteOverride {
        force_exposure: e.force_exposure,
        force_auto_exposure: e.force_auto_exposure,
        override_exposure_bounds: e.override_exposure_bounds,
        override_inherent_bloom: reach_bloom_override_applies(e),
        forced_exposure: e.forced_exposure,
        exposure_min: e.exposure_bounds.0,
        exposure_max: e.exposure_bounds.1,
        inherent_bloom: e.inherent_bloom,
        bloom_intensity: e.bloom_intensity,
    });
    camera_fx_values(own.as_ref(), scenario.as_ref(), default.as_ref(), palette.as_ref())
}

/// `level`'s scene with Reach's frame (module doc), from R-E's `assembly`.
/// The lead's `LevelScene` carries it as `reach`.
pub fn build_reach_level_scene(level: &Level, source: &LevelSource, assembly: &ReachLevelAssembly) -> LevelScene {
    let mut out = build_level_scene(level);
    let part = dress_reach(level, &mut out, source, assembly);
    out.reach = Some(part);
    out
}

/// Replace `out`'s plain meshes and materials with Reach's, instance for
/// instance, then add the objects and the sky.
pub fn dress_reach(level: &Level, out: &mut LevelScene, source: &LevelSource, assembly: &ReachLevelAssembly) -> ReachPart {
    let mut timings = Timings::start();
    let mut notes: Vec<String> = assembly.warnings.iter().map(|w| format!("assembly: {w}")).collect();
    let tag_source = source.tag_source();
    let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
    let mut shaders = ReachShaders::new(&tag_source);

    // The light table: the objects' (by object index), the sky's, then the
    // instances' probes as the structure walk finds them.
    let mut objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
    notes.extend(objects.warnings.iter().map(|w| format!("objects: {w}")));
    // The flocks' settled boids (W4's `effects::flocks`, the same field
    // names in Reach) join the objects before they are meshed, lit by the
    // default sample (a boid has no created index: `level_object_lights`
    // falls back).
    let flocks = {
        use crate::app::model_preview::next::effects::flocks::{append_flock_creatures, flock_instances_read, level_flock_creatures};
        use blam_sim::tag_files::TagProvider;
        match provider.read_tag("scenario", &level.scenario.path) {
            Ok(tag) => {
                let instances = flock_instances_read(&tag.root());
                drop(tag);
                let mut warnings = Vec::new();
                let creatures = level_flock_creatures(level, &instances, &mut provider, super::halo3_compose::FLOCK_SEED, &mut warnings);
                let mut placed = append_flock_creatures(&mut objects, &creatures, level, &[], &mut provider);
                placed.warnings.extend(warnings);
                notes.extend(placed.warnings.iter().map(|w| format!("flocks: {w}")));
                notes.push(format!("flocks: {} flocks, {} boids placed, {} drawn", instances.len(), placed.objects, placed.drawn));
                Some(placed)
            }
            Err(error) => {
                notes.push(format!("flocks: {}: {error:?}", level.scenario.path));
                None
            }
        }
    };
    // Devices at their position (built into their meshes), and the gear
    // machines turning on the clock (`halo3::device_animation`).
    let device_animations: crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations =
        crate::app::model_preview::next::games::halo3::device_animation::halo3_device_poses(&tag_source, &mut provider, &mut objects, &mut notes).into();
    // The scenario's chocolate mountain (each object's type's adjustment).
    let mountain = {
        let mut warnings = Vec::new();
        let m = crate::app::model_preview::next::games::halo3::chocolate_mountain::chocolate_mountain_load(&mut provider, level, &mut warnings);
        notes.extend(warnings.iter().map(|w| format!("chocolate mountain: {w}")));
        m
    };
    let mut lights: Vec<ReachObjectLighting> = level_object_lights(&objects, assembly, mountain.as_ref());
    let sky_index = lights.len() as u32;
    lights.push(sky_light(assembly));
    timings.step("reach objects placed, lights");

    // 1. Structure.
    // Re-render lights redraw the structure with each material's
    // `dynamic_light` pass: translated only where the level has any.
    let rerender_lights = reach_simple_lights(assembly, MaxLightKind::Rerender);
    let mut builder = ReachStructureBuilder::new(&tag_source, &source.definitions_root).with_dynamic_lights(!rerender_lights.is_empty());
    let mut meshes: Vec<MeshEntry> = Vec::new();
    let mut mesh_origins: Vec<MeshOrigin> = Vec::new();
    let mut shared: std::collections::HashMap<(u8, u16), Arc<[u8]>> = std::collections::HashMap::new();
    // The view's weather sun scale (`s_rain_parameters` +0x114, FX-R's
    // `dim_point_light`) at the starting camera, as the rain layer samples
    // its rain: 1 with no rain (forge_halo has no weather palette; m10's
    // entry 0 is off).
    let weather_sun_scale = {
        let position = starting_camera(&out.scene).view([1280, 720]).position;
        blam_sim::effects::rain_reach::reach_weather_load(&mut provider, level, &mut Vec::new()).sample(position).dim_point_light
    };
    crate::app::model_preview::next::games::reach::objects::set_object_weather(&mut lights[..sky_index as usize], weather_sun_scale);
    // The light a structure draw lit by no record reads (cluster parts,
    // the default-lit instances): [`structure_sky_light`].
    // One per sky the BSPs read ([`structure_sky_index`]).
    let mut structure_skies: Vec<(u8, u32)> = Vec::new();
    let mut sky_entries: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
    for b in &assembly.bsps {
        let Some(sky) = structure_sky_index(level, b.index) else { continue };
        let entry = *sky_entries.entry(sky).or_insert_with(|| {
            lights.push(structure_sky_light(assembly, sky, &lights[sky_index as usize], weather_sun_scale));
            lights.len() as u32 - 1
        });
        structure_skies.push((b.index, entry));
    }
    let mut instances = std::mem::take(&mut out.scene.instances);
    // Each lightmapped instance's analytical light (`level_analytical_light`),
    // by its record's `analytical light index`, one light per index.
    let mut instance_lights: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut analytical_entries: std::collections::HashMap<i32, Option<u32>> = std::collections::HashMap::new();
    // Light table entries of omni uber lights (`is_uber_light_directional` 0).
    let mut omni_lights: std::collections::HashSet<u32> = std::collections::HashSet::new();
    // Each structure instance's index, its draws' `unique_id` context.
    let mut unique_ids: std::collections::HashMap<u32, u16> = std::collections::HashMap::new();
    for (i, instance) in instances.iter_mut().enumerate() {
        let Some(origin) = out.origins.get(i).copied() else { continue };
        if let InstanceOrigin::Instance { index, .. } = origin {
            unique_ids.insert(i as u32, index);
        }
        let (bsp_index, mesh_index) = match origin {
            InstanceOrigin::Layer { .. } => continue,
            InstanceOrigin::Cluster { bsp, cluster } => {
                let Some(b) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let Some(mesh) = b.structure.clusters.get(usize::from(cluster)).and_then(|c| c.mesh) else { continue };
                (bsp, mesh)
            }
            InstanceOrigin::Instance { bsp, index } => {
                let Some(b) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let info = &b.structure.instances[usize::from(index)];
                let definition = info.definition.and_then(|d| b.structure.definitions.get(usize::from(d)));
                let Some(mesh) = definition.and_then(|d| d.mesh).or(info.mesh) else { continue };
                (bsp, mesh)
            }
        };
        let (Some(loaded), Some(bsp)) = (level.bsps.iter().find(|b| b.index == bsp_index), assembly.bsp(bsp_index)) else { continue };
        let Some(mesh) = loaded.geometry.meshes.get(usize::from(mesh_index)) else { continue };
        let bounds = out.scene.meshes.get(instance.mesh.0 as usize).map_or(Aabb::EMPTY, |m| m.desc.bounds);
        let method = |material: u16| loaded.structure.materials.get(usize::from(material));
        let first_material = out.material_base.iter().find(|(b, _)| *b == bsp_index).map_or(0, |&(_, first)| first);
        let colour = |material: u16| material_colour(first_material + u32::from(material));
        let indices: Arc<[u32]> = Arc::from(mesh.indices.as_slice());
        let base = shared.entry((bsp_index, mesh_index)).or_insert_with(|| Arc::from(reach_level_vertices(mesh, None))).clone();
        let mut push = |desc: MeshDesc| {
            meshes.push(MeshEntry { desc });
            mesh_origins.push(MeshOrigin { bsp: bsp_index, mesh: mesh_index, layer: None });
            MeshId(meshes.len() as u32 - 1)
        };
        match origin {
            InstanceOrigin::Layer { .. } => continue,
            InstanceOrigin::Cluster { cluster, .. } => {
                let mut per_vertex = None;
                let parts = structure_parts(mesh, |part| {
                    let foliage = method(part.material).is_some_and(|m| m.group == "shader_foliage");
                    let lighting = cluster_part_lighting(part, &bsp.lighting, usize::from(cluster), foliage);
                    if matches!(lighting, ReachPartLighting::PerVertex { .. }) {
                        per_vertex = bsp.lighting.clusters.get(usize::from(cluster)).copied().flatten();
                    }
                    builder.request(bsp_index, part.material, method(part.material), lighting, Halo3Vertex::World, part.part_flags.cannot_render_two_pass, colour(part.material))
                });
                instance.mesh = push(MeshDesc { layout: crate::app::model_preview::next::games::reach::level::reach_level_layout(), vertices: base, indices, parts, streams: Vec::new(), bounds });
                // `render_method_submit_dynamic_cubemap`: the cluster list's first image.
                instance.cubemap = bsp.cubemaps.cluster_image(usize::from(cluster));
                instance.lighting = match (per_vertex, bsp.lighting.per_pixel.is_some()) {
                    // The offset rides as its bits (`level_uniform` reads it back signed).
                    (Some(binding), _) => InstanceLighting::PerVertex { bsp: bsp_index, offset: binding.offset as u32 },
                    (None, true) => InstanceLighting::PerPixel { bsp: bsp_index },
                    (None, false) => InstanceLighting::None,
                };
            }
            InstanceOrigin::Instance { index, .. } => {
                let index = usize::from(index);
                let (record, analytical) = bsp.lighting.instances.get(index).map_or((None, 0), |(record, light)| (Some(record), *light));
                let uvs = loaded
                    .lightmap
                    .as_ref()
                    .and_then(|l| l.per_instance_uvs.get(index))
                    .filter(|u| !u.uvs.is_empty() && u.uvs.len() == mesh.vertices.len());
                let lighting = instance_part_lighting(record, uvs.is_some(), bsp.lighting.per_pixel.is_some());
                // Its `cubemap sample 0` (M `0x14081F390`).
                instance.cubemap = bsp.instance_cubemaps.get(index).copied().flatten().map(|sample| sample.bitmap_index);
                let parts = structure_parts(mesh, |part| {
                    builder.request(bsp_index, part.material, method(part.material), lighting, Halo3Vertex::Rigid, part.part_flags.cannot_render_two_pass, colour(part.material))
                });
                let vertices = match (lighting, uvs) {
                    (ReachPartLighting::PerPixel, Some(uvs)) => Arc::from(reach_level_vertices(mesh, Some(&uvs.uvs))),
                    _ => base,
                };
                instance.mesh = push(MeshDesc { layout: crate::app::model_preview::next::games::reach::level::reach_level_layout(), vertices, indices, parts, streams: Vec::new(), bounds });
                instance.lighting = match (lighting, record) {
                    (ReachPartLighting::Probe, Some(ReachInstanceLighting::Probe { terms, .. })) => {
                        let sun = assembly.analytical_light(analytical).map(|a| (a.vector, a.colour));
                        lights.push(ReachObjectLighting {
                            gel_sky: crate::app::model_preview::next::games::reach::gel::gel_sky(analytical, assembly.skies.len()),
                            ..reach_pass_light(terms, sun)
                        });
                        InstanceLighting::Probe(lights.len() as u32 - 1)
                    }
                    (ReachPartLighting::PerVertex { .. }, _) => InstanceLighting::PerVertex { bsp: bsp_index, offset: 0 },
                    (ReachPartLighting::PerPixel, _) => InstanceLighting::PerPixel { bsp: bsp_index },
                    _ => InstanceLighting::None,
                };
                // The lightmap paths take the record's own analytical light
                // (none for index 0); an omni uber light binds its position
                // and draws with `is_uber_light_directional` 0.
                if matches!(instance.lighting, InstanceLighting::PerVertex { .. } | InstanceLighting::PerPixel { .. }) {
                    let entry = *analytical_entries.entry(analytical).or_insert_with(|| {
                        let light = match analytical {
                            0 => Some((None, true)),
                            index => assembly.analytical_light(index).map(|a| (Some((a.vector, a.colour)), a.directional)),
                        };
                        light.map(|(light, directional)| {
                            lights.push(ReachObjectLighting {
                                gel_sky: crate::app::model_preview::next::games::reach::gel::gel_sky(analytical, assembly.skies.len()),
                                ..level_analytical_light(&lights[sky_index as usize], light, weather_sun_scale)
                            });
                            let at = lights.len() as u32 - 1;
                            if !directional {
                                omni_lights.insert(at);
                            }
                            at
                        })
                    });
                    if let Some(entry) = entry {
                        instance_lights.insert(i as u32, entry);
                    }
                }
            }
        }
    }
    timings.step("reach structure meshes and material requests");
    let bindings: Vec<BspBindings> = assembly.bsps.iter().map(|b| BspBindings { bsp: b.index, lighting: b.lighting.clone() }).collect();
    let (built, structure) = builder.finish(&mut shaders, &bindings, &structure_skies);
    // Scene materials whose passes sample a dynamic environment map.
    let mut dynamic_materials: std::collections::HashSet<u32> =
        built.iter().enumerate().filter(|(_, m)| m.game.as_ref().is_some_and(|g| g.reads_dynamic_cubemaps())).map(|(i, _)| i as u32).collect();
    let structure_materials: Vec<Arc<ReachMaterial>> = built.iter().filter_map(|m| m.game.clone()).collect();
    // FALLS-3: a part whose render method blends draws among the sorted
    // transparents, whatever its `transparent` part flag says (forge_halo's
    // falls, `forge_halo_waterfall_lower_big`, blend mode alpha blend, carry
    // no flag: no part of its BSP tag does). MCC Reach's z prepass leaves
    // such parts out by their method
    // (`c_render_method__get_is_transparent_for_rendering`, reach_tag_test
    // `0x1407F1260`, called from `0x14080BF10`), and the albedo, single- and
    // two-pass iterators assert no opaque part has one (`0x140807FA0`, …).
    // Drawn among the opaque passes instead, blended without depth, the
    // cliff drawn after them painted them out: a hard edge at a mesh seam,
    // and none at all from cluster 3.
    let blended: Vec<bool> = built.iter().map(|m| m.game.as_ref().is_some_and(|g| g.blended())).collect();
    for entry in &mut meshes {
        for part in &mut entry.desc.parts {
            if blended.get(part.material.0 as usize).copied().unwrap_or(false) {
                part.kind = PartKind::Transparent;
            }
        }
    }
    out.scene.instances = instances;
    out.scene.meshes = meshes;
    out.meshes = mesh_origins;
    out.scene.materials = ReachStructureBuilder::entries(built);
    let cubemaps = Arc::new(ReachCubemapTable {
        source: Some(tag_source.clone()),
        bsps: assembly
            .bsps
            .iter()
            .map(|b| (b.index, b.cubemap_bitmap.as_ref().map(|r| r.path.clone()), (0..b.cubemaps.clusters.len()).map(|c| b.cubemaps.cluster_image(c)).collect()))
            .collect(),
    });
    for material in &structure_materials {
        material.set_cubemaps(Some(Arc::clone(&cubemaps)));
    }
    timings.step("reach structure materials (resolved, translated)");

    // 2. Objects, 3. the sky.
    let mut layers: Vec<&'static str> = Vec::new();
    let mut object_materials: Vec<Arc<ReachMaterial>> = Vec::new();
    // Every scenario sky's instances, and the camera-attached ones' follow.
    let skies: Vec<(u16, std::ops::Range<u32>)>;
    let sky_follow: crate::app::model_preview::next::games::reach::materials::SkyFollow;
    let placed;
    let level_shields;
    {
        let mut builder = ReachObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct);
        let first_mesh = out.scene.meshes.len() as u32;
        {
            let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> { builder.build_posed(s, m, r, pose) };
            placed = halo3_place_object_meshes(&mut out.scene, &objects, &mut build);
        }
        // The placed cloth, stepped on the level's clock (`effects::cloth`):
        // Reach's records, the node indices 48 bytes in.
        out.cloth = crate::app::model_preview::next::effects::cloth::LevelCloth::of_placed(
            &tag_source,
            crate::core::game::GameId::HaloReach,
            &placed.cloth,
            &out.scene,
            u64::from(crate::app::model_preview::next::games::reach::materials::REACH_SKINNED_STRIDE),
            48,
            |spare, _| Box::new(move |vertices, _| crate::app::model_preview::next::games::reach::object_frame::reach_skinned_vertices(vertices, spare)),
            &mut notes,
        );
        name_layer(out, layers.len() as u16, placed.instances.clone(), first_mesh);
        layers.push("reach objects");
        let first_instance = out.scene.instances.len() as u32;
        let first_mesh = out.scene.meshes.len() as u32;
        let sky_lights: Vec<u32> = (0..level.scenario.skies.len())
            .map(|k| {
                if k == 0 {
                    return sky_index;
                }
                lights.push(sky_light_at(assembly, k));
                lights.len() as u32 - 1
            })
            .collect();
        let added = add_skies(level, &mut provider, &mut out.scene, &mut builder, &sky_lights, &mut notes);
        skies = added.ranges;
        sky_follow = added.follow;
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach sky");
        // The objects' started effects' shield parts (REACH-SHIELDCAMO), in
        // the transparents stage.
        let first_mesh = out.scene.meshes.len() as u32;
        level_shields = crate::app::model_preview::next::games::reach::level_shield::place_level_shields(
            &mut out.scene,
            &objects,
            &mut builder,
            &tag_source,
            crate::app::model_preview::next::games::reach::level_frame::TRANSPARENT,
        );
        name_layer(out, layers.len() as u16, level_shields.instances.clone(), first_mesh);
        layers.push("reach object shields");
        notes.extend(level_shields.notes.iter().map(|note| format!("effect shields: {note}")));
        let table: Arc<[ReachObjectLighting]> = Arc::from(lights.as_slice());
        builder.finish(&table, Some(&cubemaps));
        object_materials.extend(builder.materials());
        if device_animations.iter().any(Option::is_some) {
            for material in &object_materials {
                material.set_device_animations(Arc::clone(&device_animations));
            }
        }
        // Each object's function values, a turning gear's on the clock (as
        // Halo 3's level objects: `Halo3LevelObjectState`).
        let level_objects = crate::app::model_preview::next::games::halo3::materials::Halo3LevelObjectState::of_animated(&objects, &device_animations);
        for material in &object_materials {
            material.set_level_objects(Arc::clone(&level_objects));
        }
        dynamic_materials.extend(builder.material_ids().into_iter().filter(|(_, m)| m.reads_dynamic_cubemaps()).map(|(id, _)| id.0));
        notes.extend(builder.notes.iter().cloned());
        let instance_lights = Arc::new(crate::app::model_preview::next::games::reach::materials::InstanceLights {
            by_instance: std::mem::take(&mut instance_lights),
            omni: std::mem::take(&mut omni_lights),
            unique_ids: std::mem::take(&mut unique_ids),
        });
        for material in &structure_materials {
            material.set_lights(Arc::clone(&table));
            material.set_instance_lights(Arc::clone(&instance_lights));
        }
        // The skies' cloud gels, for every draw a sky light lights.
        {
            use blam_sim::tag_files::TagProvider;
            let mut warnings = Vec::new();
            match provider.read_tag("scenario", &level.scenario.path) {
                Ok(tag) => {
                    let gel = crate::app::model_preview::next::games::reach::gel::reach_gel_load(&tag_source, &tag, &mut warnings);
                    notes.push(format!("gel: {gel:?}"));
                    for material in structure_materials.iter().chain(&object_materials) {
                        material.set_gel(Arc::clone(&gel));
                    }
                }
                Err(error) => warnings.push(format!("scenario: {error:?}")),
            }
            notes.extend(warnings.iter().map(|w| format!("gel: {w}")));
        }
    }
    timings.step("reach objects and sky (meshed, shaded)");

    // The exposure: the camera effects at the starting camera's cluster.
    let camera = starting_camera(&out.scene);
    let cluster = cluster_at(level, [camera.position.x, camera.position.y, camera.position.z]).map(|(bsp, cluster)| ClusterReference { bsp, cluster });
    let camera_fx = reach_camera_fx(assembly, cluster);
    let stops = camera_fx.stops();
    for material in structure_materials.iter().chain(&object_materials) {
        material.set_exposure_stops(stops);
    }
    level_shields.stops.store(stops.to_bits(), Ordering::Relaxed);
    {
        // What the started effects' camo parts leave (REACH-SHIELDCAMO):
        // reported; the level frame draws no active camo pass.
        let camo = crate::app::model_preview::next::games::reach::level_shield::level_camo(&objects, &tag_source);
        if !camo.by_object.is_empty() {
            notes.push(format!("effect camo: {} objects take active camo at rest, not drawn (the level frame has no active camo pass): {:?}", camo.by_object.len(), camo.by_object));
        }
    }
    // 4. The screen fog (stage 12): the fog table, then the strip.
    let mut stages = vec![(ReachSlot::Albedo, albedo_decals_stage(LEVEL_TAGS))];
    let mut layer_shaders: Vec<ShaderStage> = level_shields.shaders.clone();
    let cluster_atmosphere = cluster.and_then(|c| assembly.cluster_atmosphere(c));
    let eye = blam_tags::math::RealPoint3d { x: camera.position.x, y: camera.position.y, z: camera.position.z };
    let with_lights = assembly.atmosphere.sample(cluster_atmosphere, eye).is_some_and(|(_, _, constants)| constants.fog_type == 2);
    let mut screen_fog = None;
    match ReachScreenFog::new(&mut shaders, assembly.atmosphere.clone(), cluster_atmosphere, stops, with_lights) {
        Ok(fog) => {
            let fog = Arc::new(fog);
            screen_fog = Some(Arc::clone(&fog));
            let material = MaterialId(out.scene.materials.len() as u32);
            out.scene.materials.push(MaterialEntry { passes: fog });
            let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
            out.scene.meshes.push(MeshEntry { desc: screen_quad_mesh(material) });
            out.scene.instances.push(Instance {
                mesh: MeshId(first_mesh),
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: SCREEN_FOG_TAGS,
                pick: PickId::new(SCREEN_FOG_PICK_KIND, 0),
            });
            name_layer(out, layers.len() as u16, first_instance..first_instance + 1, first_mesh);
            layers.push("reach screen fog");
            stages.push((ReachSlot::Fog, fog_table_stage()));
            stages.push((ReachSlot::Fog, screen_fog_stage()));
        }
        Err(why) => notes.push(format!("screen fog: {why}")),
    }
    timings.step("reach screen fog");

    // 4b. Planar fog (stage 12, explicit 142): the zone set's designs' fogs,
    // their stages made per view.
    let planar_fogs = {
        let mut warnings = Vec::new();
        let fogs = reach_planar_fogs_load(&mut provider, level, &mut warnings);
        notes.extend(warnings.into_iter().map(|w| format!("planar fog: {w}")));
        let count = fogs.len();
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let built = if count == 0 { None } else { Some(ReachPlanarFogs::build(&mut out.scene, &mut shaders, &tag_source, fogs, stops)) };
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach planar fog");
        match built {
            Some(Ok(fogs)) => {
                notes.push(format!("planar fog: {count} fogs listed"));
                for stage in &fogs.stages {
                    if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                        layer_shaders.push(stage.clone());
                    }
                }
                Some(Arc::new(fogs))
            }
            Some(Err(why)) => {
                notes.push(format!("planar fog: {why}"));
                None
            }
            None => None,
        }
    };
    timings.step("reach planar fog");

    // 4c. Patchy fog (explicit 56): the atmosphere globals' noise, the view
    // atmosphere's sheets, made per view.
    let patchy = {
        use crate::app::model_preview::next::games::reach::patchy::{ReachPatchyFog, patchy_globals_load};
        let mut warnings = Vec::new();
        let globals = patchy_globals_load(&mut provider, assembly.atmosphere.globals.as_ref(), &mut warnings);
        notes.extend(warnings.into_iter().map(|w| format!("patchy fog: {w}")));
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let built = globals
            .ok_or_else(|| "the scenario names no atmosphere globals".to_owned())
            .and_then(|globals| ReachPatchyFog::build(&mut out.scene, &tag_source, globals, assembly.atmosphere.clone(), cluster_atmosphere, stops, patchy_targets()));
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach patchy fog");
        match built {
            Ok(fog) => {
                notes.push(format!("patchy fog: drawn where the view's atmosphere has it ({:?})", fog.state.globals));
                Some(Arc::new(fog))
            }
            Err(why) => {
                notes.push(format!("patchy fog: {why}"));
                None
            }
        }
    };
    timings.step("reach patchy fog");

    // 5a. Decorators (stage 4): R-E's blocks with the sets' own shaders.
    let decorator_stops;
    let decorator_view;
    let decorator_wind;
    {
        let sun = assembly.skies.first().and_then(|s| s.sun).unwrap_or(([0.0, 0.0, 1.0], [0.0; 3]));
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        // The level's winds by Reach's rule (`games::reach::decorators` docs).
        let wind = {
            use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
            use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, WindRule};
            let sampler = crate::app::model_preview::next::gpu::SamplerState { filter: crate::app::model_preview::next::gpu::Filter::Bilinear, ..crate::app::model_preview::next::gpu::SamplerState::wrap() };
            let mut texture = |path: &str| Some(BitmapSource { source: tag_source.clone(), path: path.to_owned(), image: 0, kind: crate::core::shader_interface::TextureKind::D2 }.texture(sampler));
            Arc::new(H4DecoratorWind::read_gen3(&mut provider, &level.scenario.path, WindRule::Reach, &mut texture))
        };
        decorator_wind = Some(Arc::clone(&wind));
        // `T`: the level throttle's own `decorator fade dist scale` (one kit
        // level sets 7, one 0.95) after MCC's video setting.
        let throttle = {
            use crate::app::model_preview::next::games::reach::decorators::{MCC_VIDEO_SETTING, TAG_DECORATOR_THROTTLE, mcc_decorator_throttle};
            let reader = crate::app::model_preview::load::TagReader::new(&tag_source);
            let tag = crate::app::model_preview::next::effects::systems::level_throttle_real(&reader, &level.scenario.path, "decorator fade dist scale");
            mcc_decorator_throttle(tag.unwrap_or(TAG_DECORATOR_THROTTLE), MCC_VIDEO_SETTING)
        };
        let built = reach_decorators_layer(&mut out.scene, &assembly.decorators, &mut provider, &tag_source, &mut shaders, sun, stops, &wind, throttle);
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach decorators");
        stages.push((ReachSlot::SinglePass, decorator_stage()));
        notes.extend(built.notes.iter().map(|n| format!("decorators: {n}")));
        notes.push(format!("decorators: {} blocks, {} instances, {} MiB expanded", built.blocks, built.instances, built.bytes >> 20));
        decorator_stops = Some(Arc::clone(&built.stops));
        decorator_view = Some(Arc::clone(&built.view));
        for stage in built.stages {
            if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                layer_shaders.push(stage);
            }
        }
    }
    timings.step("reach decorators");

    // 5b. Instance imposters (stage 4, after the decorators): W8. Beside
    // them the instance groups' MOPPs, which order the static lighting's
    // instanced geometry as the game collects it (IGORDER).
    let (imposters, instance_order) = {
        use blam_sim::structures::structure_instance_imposters_reach::instance_imposters_load;
        use crate::app::model_preview::next::games::reach::imposters::{apply_instance_fades, reach_imposters_layer};
        let found = instance_imposters_load(&mut provider, level);
        // MCC's instance LOD: the level throttle's `structure instance lod
        // modifier` after the video setting (`mcc_instance_lod_modifier`).
        let lod = {
            use crate::app::model_preview::next::games::reach::imposters::{REACH_TAG_INSTANCE_LOD_MODIFIER, mcc_instance_lod_modifier};
            let reader = crate::app::model_preview::load::TagReader::new(&tag_source);
            let tag = crate::app::model_preview::next::effects::systems::level_throttle_real(&reader, &level.scenario.path, "structure instance lod modifier");
            mcc_instance_lod_modifier(blam_sim::structures::structure_instance_imposters_reach::ImposterRules::Reach, tag.unwrap_or(REACH_TAG_INSTANCE_LOD_MODIFIER))
        };
        let faded = apply_instance_fades(&mut out.scene, &out.origins, level, &found, lod);
        let instance_order = {
            use blam_sim::tag_files::tag_fields::elements;
            use blam_sim::tag_files::tag_fields::has_flag;
            use crate::app::model_preview::next::games::reach::instance_order::ReachInstanceOrder;
            let reader = crate::app::model_preview::load::TagReader::new(&tag_source);
            // Sapien `0x140A564E0`: the throttle's flag masks decorator-type groups.
            let disable_decorator_type = crate::app::model_preview::next::effects::systems::level_throttles_tag(&reader, &level.scenario.path)
                .is_some_and(|tag| elements(tag.root(), "Performance Throttles").into_iter().next().is_some_and(|first| has_flag(first, "flags", "disable decorator type instances")));
            ReachInstanceOrder::load(&mut provider, level, &out.origins, &found, lod, disable_decorator_type)
        };
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let (mut imposters, built) = reach_imposters_layer(&mut out.scene, &found, &tag_source, &mut shaders, stops);
        // Each imposter fades by its instance's own rule (the stipple's two
        // halves read one alpha).
        imposters.selection.lod = Some(lod);
        let linked = imposters.selection.link_instances(&out.scene, &out.origins);
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach instance imposters");
        notes.extend(built.notes.iter().cloned());
        notes.push(format!("imposters: {:?}; {faded} instance fades from the build; {linked} imposters linked to their instances", built.placed));
        for stage in built.stages {
            if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                layer_shaders.push(stage);
            }
        }
        ((built.placed.imposters > 0).then(|| Arc::new(imposters)), Some(instance_order))
    };
    timings.step("reach instance imposters");

    // The decal and water layers' state: empty but for the view's camera
    // effects (their `g_exposure`), set per view.
    let layer_state = Arc::new(Halo3LevelState::default());
    // Reach's exposure (`2^S / 8`) for every layer reading this state's
    // `g_exposure`: runtime decals, water and the underwater fog.
    layer_state.set_reach_exposure();
    layer_state.set_camera_fx(camera_fx);
    // 5. Runtime decals and water through B-8's layers (Halo 3's builders:
    // R-E's decals are Halo 3's projector's meshes; Reach's water parts are
    // the BSP's `water` surfaces), their materials translated from Reach's
    // methods by the Halo 3 layer materials (which read the kit's own
    // dialect), the level state empty (no Halo 3 probes or fog: decals and
    // water read their method's own values and the view's).
    let water_ripples = {
        let targets = reach_layer_targets();
        let mut materials = Halo3LayerMaterials::new(&tag_source, &source.definitions_root, Arc::clone(&layer_state));
        let mut systems = runtime_decal_inputs_load(&mut provider, level);
        reach_decal_specular_writes(&mut systems);
        let decals = halo3_decals_layer(&assembly.decals, &systems, &mut materials, &targets);
        merge_layer(out, decals, "reach runtime decals", &mut layers, &mut stages, &mut layer_shaders, &mut notes);
        // Reach's water (R-W, `reach::water`): MCC's switches (tessellation
        // and interaction on: M `0x140812670`), the design's water volumes,
        // the level view's camera through the layer state.
        let mut water = WaterSetup {
            switches: WaterSwitches::default(),
            // REACH-FX-AUDIT: Reach's water is the structure designs'
            // (`reach::ripples`), with their own fog and murkiness (Halo 3's
            // reader finds none in a Reach scenario).
            volumes: crate::app::model_preview::next::games::reach::ripples::reach_water_volumes_load(&mut provider, level),
            state: Some(Arc::clone(&layer_state)),
            ..WaterSetup::default()
        };
        // REACH-RIPPLE: the started attachments' `rwrd` parts over the
        // structure designs' water (`reach::ripples`, Reach's own volumes)
        // feed the ripple ring; its two surfaces follow the patchy fog's.
        let ripples = {
            use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
            use crate::app::model_preview::next::games::reach::ripples::reach_ripples_load;
            let volumes = water.volumes.clone();
            notes.extend(volumes.warnings.iter().map(|w| format!("ripples: {w}")));
            if volumes.instances.is_empty() {
                None
            } else {
                let mut loader = EffectSceneryLoader::new(&tag_source, source.game);
                let ripples = reach_ripples_load(&mut loader, level, &mut provider, &volumes, &mut notes);
                notes.extend(loader.notes.iter().map(|n| format!("ripples: {n}")));
                ripples
            }
        };
        let (height, slope) = ripple_targets();
        if let Some(ripples) = &ripples {
            ripples.wire(&mut water, &mut provider, &tag_source, height, slope);
            notes.push(format!("ripples: {} parts over the water", ripples.sources.len()));
        }
        let frame = Arc::new(WaterFrame::new(water));
        let ripple_passes = ripples.as_ref().map(|_| {
            crate::app::model_preview::next::games::reach::ripples::ReachRipplePasses::build(&mut shaders, &frame, height, frame.setup.ripple_pattern.as_ref())
        });
        let water_setup = ReachWaterSetup { source: tag_source.clone(), frame, cubemaps: Some(Arc::clone(&cubemaps)), sky_light: Some(sky_index), ripples: ripple_passes, depth_copy: crate::app::model_preview::next::games::reach::water::reach_water_depth_copy() };
        // The underwater fog (explicit 58's `shadow_apply`, `render_water`'s
        // `render_underwater_fog`), drawn while the camera is in a volume.
        let fog = shaders.explicit(ReachExplicit::WaterRipple("shadow_apply"), &[]).and_then(|pass| {
            let stage = |id| shaders.stage(id).map(|s| (Arc::clone(&s.source), s.stage == crate::core::hlsl::emit::Stage::Pixel));
            reach_underwater_fog(&pass, stage, Some(Arc::clone(&layer_state)), &targets)
        });
        let fog = match fog {
            Ok(fog) => Some(fog),
            Err(error) => {
                notes.push(format!("water: no underwater fog: {}", error.lines().next().unwrap_or("")));
                None
            }
        };
        let (layer, water_stats) = reach_water_layer_with(level, assembly, &mut provider, &mut materials, &targets, &water_setup, fog);
        notes.push(format!("water: {water_stats:?}"));
        merge_layer(out, layer, "reach water", &mut layers, &mut stages, &mut layer_shaders, &mut notes);
        notes.extend(materials.failures.iter().map(|f| format!("layers: {f}")));
        for stage in std::mem::take(&mut materials.stages) {
            if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                layer_shaders.push(stage);
            }
        }
        ripples.map(Arc::new)
    };
    timings.step("reach runtime decals and water");

    // Rain (stage 14): FX-R's drops for the rain the starting camera sees.
    let rain_instances = {
        use blam_sim::effects::rain_reach::{rain_occluders_load, reach_weather_load};
        use crate::app::model_preview::next::effects::layer::particle_stage;
        use crate::app::model_preview::next::effects::rain_reach::ReachRainLayer;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        let mut warnings = Vec::new();
        let weather = reach_weather_load(&mut provider, level, &mut warnings);
        let occluders: Arc<[blam_sim::effects::rain_reach::RainOccluder]> = Arc::from(rain_occluders_load(&mut provider, level, &mut warnings));
        let reader = crate::app::model_preview::load::TagReader::new(&tag_source);
        let view = camera.view([1280, 720]);
        let params = weather.sample(view.position);
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let rain = ReachRainLayer::build(&reader, params, weather.noise.as_ref().map(|n| n.path.as_str()), occluders, &view, stops, &mut out.scene);
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach rain");
        if !rain.instances().is_empty() {
            stages.push((ReachSlot::Particles, particle_stage(TargetRef::Hdr, TargetRef::Depth)));
        }
        notes.extend(warnings.into_iter().map(|w| format!("rain: {w}")));
        notes.extend(rain.notes.iter().cloned());
        (rain.instances(), rain.feed.clone())
    };
    let (rain_instances, rain_feed) = rain_instances;
    timings.step("reach rain");

    // Effect scenery (W11): every created object's attached effects that
    // start at rest, run to the still, each part in its object's cluster;
    // drawn by the sorted transparents (stage 13).
    let collision_heap;
    let mut effect_instances: Vec<u32> = Vec::new();
    let (effect_scenery, effect_feeds, effect_parts, effect_cheap, screen_effects) = {
        use crate::app::model_preview::next::effects::layer::EffectsLayer;
        use crate::app::model_preview::next::effects::scenery::{EffectSceneryLoader, object_cluster, place_in_cluster};
        use blam_sim::game::game_time::STILL_TIME;
        use crate::app::model_preview::next::effects::systems::default_probe_lighting;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        // REACH-FX-AUDIT: one collision heap for the view, its sets run
        // together (`particles::collision_heap`).
        let heap = Arc::new(blam_sim::effects::particles::collision_heap::CollisionHeap::default());
        let object_colliders: Arc<dyn blam_sim::physics::collisions::ObjectColliders> =
            Arc::new(crate::app::model_preview::next::effects::object_collision::ObjectCollision::build(level, &tag_source, source.game));
        let mut loader = EffectSceneryLoader::new(&tag_source, source.game).with_collision_heap(Arc::clone(&heap)).with_object_collision(object_colliders);
        let mut sets = loader.sets(level, STILL_TIME, None);
        notes.extend(loader.notes.iter().map(|n| format!("effect scenery: {n}")));
        let clusters: Vec<Option<(u8, u16)>> = sets.iter().map(|set| object_cluster(level, set.object)).collect();
        for set in &mut sets {
            // REACH-FX-AUDIT: the effect's lightprobe is its object's sample.
            set.lighting = crate::app::model_preview::next::games::reach::level_effects::effect_probe_lighting(&objects, assembly, level, set.object).unwrap_or_else(default_probe_lighting);
            set.stops = stops;
        }
        // H4-MANCANNON: every set pulses under the level's throttle.
        let throttle = crate::app::model_preview::next::effects::systems::level_particle_throttle(&crate::app::model_preview::load::TagReader::new(&tag_source), &level.scenario.path, source.game);
        for set in &mut sets {
            set.set_throttle(throttle);
        }
        // The sets came back unrun: run them together, under the throttle.
        {
            let view = camera.view([1280, 720]);
            let mut together: Vec<&mut crate::app::model_preview::next::effects::systems::ParticleSet> = sets.iter_mut().collect();
            crate::app::model_preview::next::effects::systems::advance_sets_lockstep(&mut together, &heap, STILL_TIME, &view, None);
        }
        collision_heap = Some(heap);
        let view = camera.view([1280, 720]);
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        // Reach's fogging particles read the level's fog table (stage 12's).
        use crate::app::model_preview::next::games::reach::level_frame::FOG_TABLE_TARGET;
        let layer = EffectsLayer::attach_with(sets, &mut out.scene, &view, (Some(TargetRef::Depth), None, Some(FOG_TABLE_TARGET)));
        for (set, cluster) in clusters.iter().enumerate() {
            place_in_cluster(&mut out.scene, layer.instances_of(set), *cluster);
            effect_instances.extend_from_slice(layer.instances_of(set));
        }
        // RH-FX: the same started attachments' light volumes and beams
        // (`event_generate_part`'s `ltvl` and `beam` parts), each in its
        // object's cluster, lit as the sets are.
        let effect_parts = {
            use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
            use crate::app::model_preview::next::games::reach::level_effects::ReachLevelParts;
            let notes_read = loader.notes.len();
            let mut parts = loader.effect_parts(level, STILL_TIME);
            for (_, part) in &mut parts {
                if let LevelPart::Beam(beam) = part {
                    beam.lighting = default_probe_lighting();
                }
            }
            notes.extend(loader.notes.iter().skip(notes_read).map(|n| format!("effect scenery: {n}")));
            ReachLevelParts::attach(parts, &mut out.scene, stops, FOG_TABLE_TARGET).map(|parts| {
                for (&instance, &object) in parts.instances.iter().zip(&parts.objects) {
                    place_in_cluster(&mut out.scene, &[instance], object_cluster(level, Some(object as u32)));
                    effect_instances.push(instance);
                }
                notes.extend(parts.notes.iter().map(|n| format!("effect scenery: {n}")));
                Arc::new(parts)
            })
        };
        // RH-FX: the started effects' cheap particles (their `cpem` parts),
        // which the global cheap particle system draws in stage 14 after the
        // sorted transparents (`games::reach::level_cheap`).
        let effect_cheap = {
            use crate::app::model_preview::next::games::reach::level_cheap::ReachLevelCheap;
            // REACH-FX-AUDIT: each emitter's intensity from its object's lightprobe.
            let intensity_of = |index: usize| {
                let created = objects.objects.get(index)?.created;
                crate::app::model_preview::next::games::reach::level_effects::effect_probe(&objects, assembly, level, created).map(|probe| probe.intensity())
            };
            ReachLevelCheap::attach(&objects, &tag_source, &mut out.scene, stops, STILL_TIME, &intensity_of).map(|cheap| {
                for (&instance, &cluster) in cheap.instances.iter().zip(&cheap.clusters) {
                    place_in_cluster(&mut out.scene, &[instance], cluster);
                }
                notes.extend(cheap.notes.iter().map(|n| format!("effect scenery: {n}")));
                // Before the rain's stage and the distortions' apply, as
                // `c_player_view::render` draws them (`level_cheap::cheap_stage`).
                let at = stages.iter().position(|(slot, _)| *slot == ReachSlot::Particles).unwrap_or(stages.len());
                stages.insert(at, (ReachSlot::Particles, crate::app::model_preview::next::games::reach::level_cheap::cheap_stage()));
                Arc::new(cheap)
            })
        };
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach effect scenery");
        // The effects draw in the sorted transparents (stage 13,
        // `TRANSPARENTS_SELECT`); stage 14's particle stage is the rain's and
        // the cheap particles'.
        {
            use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
            use crate::app::model_preview::next::effects::sorted::{SortedEntry, sort_effects};
            use crate::app::model_preview::next::games::reach::level_frame::TRANSPARENT;
            let cheap: Vec<u32> = effect_cheap.as_ref().map(|cheap| cheap.instances.clone()).unwrap_or_default();
            sort_effects(&mut out.scene, first_instance, SortedEntry { sorted: TRANSPARENT, own: PARTICLE_ENTRY }, 1, |index, tags| tags.intersects(DrawableTags::PARTICLES) && !cheap.contains(&index));
        }
        // Distortion (W3): accumulated with the transparents (the opaque
        // depth is final), applied after the particles and before the flares
        // (`apply_distortions`), only when a system distorts.
        if layer.counts.distortions > 0 {
            use crate::app::model_preview::next::effects::distortion::{DistortionResolution, DistortionTargets, apply_stages, distortion_shaders, distortion_stage};
            use crate::app::model_preview::next::games::reach::level_frame::SCENE_COPY_TARGET;
            stages.push((ReachSlot::Transparents, distortion_stage(DISTORTION_TARGET)));
            let targets = DistortionTargets { color: TargetRef::Hdr, copy: SCENE_COPY_TARGET, distortion: DISTORTION_TARGET };
            stages.extend(apply_stages(&targets, DistortionResolution::Full).into_iter().map(|stage| (ReachSlot::Particles, stage)));
            for shader in distortion_shaders() {
                if !layer_shaders.iter().any(|known| known.id() == shader.id()) {
                    layer_shaders.push(shader);
                }
            }
        }
        notes.extend(layer.notes.iter().map(|n| format!("effect scenery: {n}")));
        notes.push(format!("effect scenery: {:?}", layer.counts));
        // RH-FX: the started attachments' area screen effects and the
        // scenario's global one (`games::reach::level_screen`).
        let screen_effects = {
            use crate::app::model_preview::next::games::halo3::level_screen::Halo3LevelScreen;
            use crate::app::model_preview::next::games::reach::level_screen::ReachLevelScreen;
            Halo3LevelScreen::read(loader.screen_effects(level, STILL_TIME), &tag_source, &level.scenario.path).map(|screen| {
                let screen = ReachLevelScreen::new(screen, STILL_TIME);
                notes.push(format!("effect scenery: {} area screen effects", screen.len()));
                Arc::new(screen)
            })
        };
        (layer.counts, layer.feeds, effect_parts, effect_cheap, screen_effects)
    };
    timings.step("reach effect scenery");

    // 6. Lighting: flares (which read the objects), lights, then shadows
    // (which take them).
    let frame_count = frame_targets().len() as u32;
    let (flare_sources, riding) = reach_flare_sources(level, &objects, assembly, &mut provider);
    notes.extend(flare_sources.warnings.iter().map(|w| format!("flares: {w}")));
    let (flare_base, flare_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
    let (flares, flare_layer) = ReachFlares::new(flare_sources, riding, &tag_source, frame_count, flare_base);
    merge_halo3_layer(out, flare_layer, flare_mesh, "reach lens flares", &mut layers);
    notes.push(format!("flares: {} sources, {} quads", flares.flares.sources.len(), flares.quads()));
    timings.step("reach lens flares");
    let settings = ReachShadowSettings::read(level, &mut provider, &mut notes);
    let (mut screen, counts) = reach_screen_lights(assembly);
    // The objects' attached lights that shine at rest
    // (`games::reach::attached_lights`), drawn as the `stli` ones are.
    let (attached, attached_counts, effect_inline) = crate::app::model_preview::next::games::reach::attached_lights::reach_attached_lights(&objects, &tag_source, Some(level));
    notes.push(format!("attached lights: {}", attached_counts.summary()));
    screen.extend(attached);
    let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
    let light_targets = LightTargets { depth: TargetRef::Depth, albedo: ALBEDO_TARGET, normal: NORMAL_TARGET };
    let screen_lights = ReachLights::build(&mut out.scene, screen, counts, light_targets, stops_exposure(stops)[0], settings.max_screen_lights);
    name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
    layers.push("reach screen lights");
    // Inlined lights into every material's `simple_lights`; re-render lights
    // redraw with each material's `dynamic_light` pass into stage 10.
    // REACH-FX-AUDIT: with the started effects' inline lights.
    let mut inline_lights = reach_simple_lights(assembly, MaxLightKind::Inlined);
    inline_lights.extend(effect_inline);
    let inline = Arc::new(ReachInlineLights::new(inline_lights, settings.max_gpu_lights));
    let rerender = Arc::new(ReachRerenderLights::new(rerender_lights, settings.max_cpu_lights, settings.disable_dynamic_light_shadows));
    for material in structure_materials.iter().chain(&object_materials) {
        material.set_simple_lights(Some(Arc::clone(&inline)), Some(Arc::clone(&rerender)), Some(rerender_map_target()));
    }
    let with_dynamic = structure_materials.iter().filter(|m| m.has_dynamic_light()).count();
    notes.push(format!(
        "stli lights: {counts:?}; screen-space drawn (cap {}); {} inlined (cap {}); {} re-render (cap {}, {with_dynamic} materials draw them)",
        settings.max_screen_lights,
        inline.lights.len(),
        inline.cap,
        rerender.lights.len(),
        rerender.cap
    ));
    timings.step("reach stli lights");
    let shadow_objects = reach_shadow_objects(&objects, assembly, &mut provider, &mut notes);
    let kept_objects = Arc::new(objects.clone());
    let shadow_targets = ShadowTargets { depth: TargetRef::Depth, normal: NORMAL_TARGET, mask: SHADOW_MASK_TARGET, map: shadow_map_target() };
    let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
    // The SSAO (stage 7, W6) where the scenario's `global ssao` asks for the
    // ported type; its passes join the shadows' layer.
    let ssao = match ReachSsao::build(&mut out.scene, &settings, ssao_targets()) {
        Ok(ssao) => Some(ssao),
        Err(why) => {
            notes.push(format!("ssao: {why}"));
            None
        }
    };
    let shadows = ReachShadows::build(&mut out.scene, objects, Some(Arc::clone(&device_animations)), shadow_objects, settings, shadow_targets).with_ssao(ssao).with_single_pass_apply();
    layer_shaders.push(single_pass_mask_apply_shader());
    name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
    layers.push("reach shadows");
    notes.push(format!("shadows: {:?}, settings {settings:?}", shadows.stats));
    for material in structure_materials.iter().chain(&object_materials) {
        material.set_shadow_mask(Some(SHADOW_MASK_TARGET));
    }
    timings.step("reach shadows");
    let lighting = Some(Arc::new(ReachLighting { shadows, lights: screen_lights, flares, inline, rerender }));
    notes.extend(structure.failures.iter().map(|f| format!("structure: {f}")));
    timings.step("reach camera fx");
    if !sky_follow.is_empty() {
        let follow = Arc::new(sky_follow);
        for material in &object_materials {
            material.set_sky_follow(Arc::clone(&follow));
        }
    }
    let materials: Vec<Arc<ReachMaterial>> = structure_materials.iter().chain(&object_materials).cloned().collect();
    let cubemap_instances: Vec<u32> = out
        .scene
        .instances
        .iter()
        .enumerate()
        .filter(|(_, i)| cubemaps.choice(i.cluster, i.cubemap).is_some())
        .filter(|(_, i)| out.scene.meshes[i.mesh.0 as usize].desc.parts.iter().any(|p| dynamic_materials.contains(&p.material.0)))
        .map(|(index, _)| index as u32)
        .collect();
    // Only instances whose parts all have a built single-pass twin may draw
    // single-pass (the materials are made by now).
    let instance_order = instance_order.map(|mut order| {
        let (kept, left) = order.keep_single_pass_capable(&out.scene);
        notes.push(format!("single pass: {kept} instances may draw single-pass far away, {left} stay two-pass (a part without a built single-pass twin)"));
        Arc::new(order)
    });
    ReachPart {
        objects: kept_objects,
        materials,
        cubemap_instances,
        cubemaps: Some(cubemaps),
        stages,
        shaders: layer_shaders,
        composite: reach_bloomed_composite_stage(&ReachCompositeSettings::default()),
        structure,
        placed,
        camera_fx,
        lights: lights.len(),
        layers,
        notes,
        timings: timings.done(),
        lighting,
        view: Mutex::new(None),
        rain: rain_instances,
        view_table: ReachViewTable::build(assembly, cluster),
        frame_cluster: Mutex::new(None),
        frame_visible: Mutex::new(None),
        frame_clusters: Mutex::new(None),
        skies,
        applied_stops: Mutex::new(Some(stops)),
        exposure: Mutex::new(None),
        screen_fog,
        planar_fogs,
        effect_scenery,
        effect_feeds,
        collision_heap,
        effect_parts,
        effect_cheap,
        effect_instances,
        fog_hidden: Default::default(),
        screen_effects,
        imposters,
        instance_order,
        patchy,
        flocks,
        decorator_stops,
        decorator_view,
        decorator_wind,
        rain_feed,
        shield_stops: Some(Arc::clone(&level_shields.stops)),
        layer_state: Some(layer_state),
        ripples: water_ripples,
    }
}

/// Append Halo 3's `layer` (the rig's) to `out`, its ids moved past the
/// scene's (as `Halo3Scene::add_layer`), named `name`; its meshes start at
/// `first_mesh`.
fn merge_halo3_layer(out: &mut LevelScene, layer: Halo3Layer, first_mesh: u32, name: &'static str, layers: &mut Vec<&'static str>) {
    let (instance_base, material_base) = (out.scene.instances.len() as u32, out.scene.materials.len() as u32);
    for mut mesh in layer.meshes {
        for part in &mut mesh.desc.parts {
            part.material = MaterialId(part.material.0 + material_base);
        }
        out.scene.bounds = out.scene.bounds.union(mesh.desc.bounds);
        out.scene.meshes.push(mesh);
    }
    out.scene.materials.extend(layer.materials);
    for mut instance in layer.instances {
        instance.mesh.0 += first_mesh;
        out.scene.instances.push(instance);
    }
    name_layer(out, layers.len() as u16, instance_base..out.scene.instances.len() as u32, first_mesh);
    layers.push(name);
}

/// Name the instances `instances` and the meshes from `first_mesh` on as
/// layer `layer`'s, so the origins cover the scene (picking names layer
/// drawables by them).
fn name_layer(out: &mut LevelScene, layer: u16, instances: std::ops::Range<u32>, first_mesh: u32) {
    for i in instances {
        if out.origins.len() == i as usize {
            let pick = out.scene.instances[i as usize].pick;
            out.origins.push(InstanceOrigin::Layer { layer, pick });
        }
    }
    for (local, m) in (first_mesh..out.scene.meshes.len() as u32).enumerate() {
        if out.meshes.len() == m as usize {
            out.meshes.push(MeshOrigin { bsp: 0, mesh: u16::try_from(local).unwrap_or(u16::MAX), layer: Some(layer) });
        }
    }
}

/// What [`add_skies`] placed.
struct AddedSkies {
    /// Each sky's instances, by scenario sky index.
    ranges: Vec<(u16, std::ops::Range<u32>)>,
    /// The camera-attached skies' instances (`SkyFollow`).
    follow: crate::app::model_preview::next::games::reach::materials::SkyFollow,
}

/// Every scenario sky made an object at the origin (`create_sky_objects`),
/// its default variant's regions, lit by its own sky light (`lights`, the
/// table's index per sky), tagged `SKY`. A view keeps only its `skies[0]`
/// ([`ReachPart::keep_visible_sky`]). A sky whose model sets `If sky
/// attaches to camera` follows the camera by its `Sky parallax percent`
/// ([`crate::app::model_preview::next::games::reach::materials::SkyFollow`]).
fn add_skies(level: &Level, provider: &mut blam_sim::tag_files::BackendTags, scene: &mut Scene, meshes: &mut ReachObjectMeshes<'_>, lights: &[u32], notes: &mut Vec<String>) -> AddedSkies {
    let mut out = AddedSkies { ranges: Vec::new(), follow: Default::default() };
    if level.scenario.skies.is_empty() {
        notes.push("sky: the scenario has none".to_owned());
    }
    for (k, sky) in level.scenario.skies.iter().enumerate() {
        let (Ok(sky_index), Some(&light)) = (u16::try_from(k), lights.get(k)) else { break };
        let Some(reference) = sky.sky.as_ref() else {
            notes.push(format!("sky {k}: no reference"));
            continue;
        };
        let mut warnings = Vec::new();
        let found = halo3_object_definition(provider, reference, &mut warnings);
        notes.extend(warnings.into_iter().map(|w| format!("sky {k}: {w}")));
        let Some((definition, Some(model))) = found else {
            notes.push(format!("sky {k}: {} has no model", reference.path));
            continue;
        };
        let variant = definition.variant("");
        let regions = model.region_mask(variant);
        let first = scene.instances.len() as u32;
        for (part, (mesh, node)) in meshes.build(scene, &model, &regions).into_iter().enumerate() {
            let transform = crate::app::model_preview::next::games::halo3::objects::compose(&IDENTITY_TRANSFORM, &node);
            scene.instances.push(Instance {
                mesh,
                transform,
                lighting: InstanceLighting::Probe(light),
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: DrawableTags::SKY,
                pick: PickId::new(SKY_PICK_KIND, (k as u32) << 16 | part as u32),
            });
        }
        let range = first..scene.instances.len() as u32;
        if let Some(parallax) = sky_camera_parallax(provider, &reference.path) {
            // The root node's place in the sky object at the origin.
            let root = model.nodes.first().map_or([0.0; 3], |node| node.bind_translation);
            out.follow.extend(range.clone().map(|i| (i, (root, parallax))));
            notes.push(format!("sky {k}: follows the camera, parallax {parallax}"));
        }
        out.ranges.push((sky_index, range));
    }
    out
}

/// A sky's `Sky parallax percent` where its model sets `If sky attaches to
/// camera` (by name, from the model tag's own layout), else `None`.
/// `get_object_values` (the 360's 0x830701b8) sets the render value flag
/// `adjust_sky_object_position` reads from that model flag and stores the
/// parallax × 255 beside it.
pub(crate) fn sky_camera_parallax(provider: &mut blam_sim::tag_files::BackendTags, scenery: &str) -> Option<f32> {
    use blam_sim::tag_files::TagProvider;
    let tag = provider.read_tag("scenery", scenery).ok()?;
    let model = tag.root().field("object").and_then(|f| f.as_struct())?.read_tag_ref_path("model")?;
    let model = provider.read_tag("model", &model).ok()?;
    let root = model.root();
    let attached = root.read_flag_names("flags")?.iter().any(|(_, name)| name.starts_with("If sky attaches to camera"));
    attached.then(|| root.read_real("Sky parallax percent").unwrap_or(0.0))
}

/// Reach's frame targets as B-8's layer stages use them: albedo and normal
/// (frame 0, 1), the accumulation, the depth, the scene copy (frame 3).
pub fn reach_layer_targets() -> LayerTargets {
    use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO_TARGET, NORMAL_TARGET, SCENE_COPY_TARGET};
    use crate::app::model_preview::next::stages::desc::TargetRef;
    LayerTargets { albedo: vec![ALBEDO_TARGET, NORMAL_TARGET], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: SCENE_COPY_TARGET }
}

/// B-8's slot in Reach's table: decorators draw with the single-pass stage
/// (digest section 2, stage 4), decals after albedo (5) and static lighting
/// (9), water at stage 11, the transparents' sort at 13.
pub fn reach_slot(slot: FrameSlot) -> ReachSlot {
    match slot {
        FrameSlot::AlbedoFirst => ReachSlot::SinglePass,
        FrameSlot::AlbedoDecals => ReachSlot::Albedo,
        FrameSlot::StaticLightingDecals => ReachSlot::StaticLighting,
        FrameSlot::Water => ReachSlot::Water,
        FrameSlot::Transparents => ReachSlot::Transparents,
    }
}

/// Append B-8's `layer` to `out` (its mesh and material ids moved past the
/// scene's, as `Halo3Scene::add_layer` moves them), named `name`, its stages
/// at Reach's slots.
#[allow(clippy::too_many_arguments)]
fn merge_layer(
    out: &mut LevelScene,
    layer: Layer,
    name: &'static str,
    layers: &mut Vec<&'static str>,
    stages: &mut Vec<(ReachSlot, StageDesc)>,
    shaders: &mut Vec<ShaderStage>,
    notes: &mut Vec<String>,
) {
    let (mesh_base, instance_base, material_base) = (out.scene.meshes.len() as u32, out.scene.instances.len() as u32, out.scene.materials.len() as u32);
    notes.extend(layer.notes.iter().map(|n| format!("{name}: {n}")));
    for mut mesh in layer.scene.meshes {
        for part in &mut mesh.desc.parts {
            part.material = MaterialId(part.material.0 + material_base);
        }
        out.scene.bounds = out.scene.bounds.union(mesh.desc.bounds);
        out.scene.meshes.push(mesh);
    }
    out.scene.materials.extend(layer.scene.materials);
    for mut instance in layer.scene.instances {
        instance.mesh.0 += mesh_base;
        out.scene.instances.push(instance);
    }
    stages.extend(layer.stages.into_iter().map(|s| (reach_slot(s.slot), s.stage)));
    shaders.extend(layer.shaders);
    let instances = instance_base..out.scene.instances.len() as u32;
    name_layer(out, layers.len() as u16, instances, mesh_base);
    layers.push(name);
}

/// Reach's rule for which pre-lighting decals write the albedo target's
/// alpha (the specular mask), applied to `systems` before Halo 3's decal
/// layer reads `specular_modulate`. Halo 3 writes it for every decal whose
/// `specular` option is `modulate` (Ares `effects/decals.cpp`
/// `c_decal::render`). Reach's decal postprocess (M `0x1407F3870`) keeps
/// `real_alpha_to_pixel32(clamp(specular_multiplier, 0, 1))` (1 for
/// `leave`), and `c_decal::render_core` (M `0x1404C2660`) writes only the
/// colour when that is `0xFF000000`, else all four channels with the
/// alpha to the constant: a `modulate` decal whose multiplier is 1
/// leaves the specular mask alone. Without the rule such a decal
/// (m10's `scorch_1`: multiply, `modulate`, its multiplier a constant
/// 1) set the mask across its whole quad, a darker rectangle where the
///    lit pass reads it.
pub fn reach_decal_specular_writes(systems: &mut RuntimeDecalInputs) {
    for system in systems.systems.values_mut() {
        for decal in &mut system.decals {
            // `(int)(m · 255) << 24` against `0xFF000000`: the byte, truncated.
            let byte = (decal.specular_multiplier.clamp(0.0, 1.0) * 255.0) as u32;
            decal.specular_modulate &= byte != 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly;
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::View;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::scene::VisibleSet;
    use crate::app::model_preview::next::stages::{FrameStats, run_frame};
    use crate::app::model_preview::next::games::reach::level_frame::reach_level_frame;
    use crate::app::model_preview::next::games::reach::object_frame::reach_composite_stage;

    const SIZE: [u32; 2] = [640, 360];

    /// The frame's table with the albedo decals after albedo, the composite
    /// registered with the frame; the control: a frame without the part's
    /// stages has no decal stage.
    #[test]
    fn the_reach_frame_carries_its_decal_stage_and_composite() {
        let part = ReachPart {
            objects: Arc::default(),
            materials: Vec::new(),
            cubemap_instances: Vec::new(),
            cubemaps: None,
            shaders: Vec::new(),
            stages: vec![(ReachSlot::Albedo, albedo_decals_stage(LEVEL_TAGS))],
            composite: reach_composite_stage(&ReachCompositeSettings::default()),
            structure: StructureBuildStats::default(),
            placed: PlacedObjects::default(),
            camera_fx: CameraFxValues::default(),
            lights: 0,
            layers: Vec::new(),
            notes: Vec::new(),
            timings: Vec::new(),
            lighting: None,
            view: Mutex::new(None),
            rain: Vec::new(),
            view_table: ReachViewTable::default(),
            frame_cluster: Mutex::new(None),
            frame_visible: Mutex::new(None),
            frame_clusters: Mutex::new(None),
            skies: Vec::new(),
            applied_stops: Mutex::new(None),
            exposure: Mutex::new(None),
            screen_fog: None,
            planar_fogs: None,
            effect_scenery: Default::default(),
            effect_feeds: Vec::new(),
            collision_heap: None,
            effect_parts: None,
            effect_cheap: None,
            effect_instances: Vec::new(),
            fog_hidden: Default::default(),
            screen_effects: None,
            imposters: None,
            instance_order: None,
            patchy: None,
            flocks: None,
            decorator_stops: None,
            decorator_view: None,
            decorator_wind: None,
            rain_feed: None,
            shield_stops: None,
            layer_state: None,
            ripples: None,
        };
        let frame = part.frame();
        let names: Vec<_> = frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name);
        assert!(at("albedo").unwrap() < at("albedo decals").unwrap() && at("albedo decals").unwrap() < at("static lighting").unwrap());
        assert!(frame.shaders.iter().any(|s| s.id() == part.composite.id()), "the composite is registered");
        assert!(frame.stages.iter().any(|s| s.name == "reach bloom curve"), "the level frame blooms");
        let bare = reach_level_frame(part.composite.id(), Vec::new());
        assert!(bare.stages.iter().all(|s| s.name != "albedo decals"));
    }

    /// A palette entry's forced exposure wins over the tags; Reach applies
    /// its bloom override (Halo 3's rule would not for Reach's game id);
    /// with no entry the default tag's exposure stands.
    #[test]
    fn camera_fx_take_the_palette_entry_by_reachs_rule() {
        use blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry;
        let entry = CameraFxPaletteEntry {
            name: None,
            settings: None,
            force_exposure: true,
            force_auto_exposure: false,
            override_exposure_bounds: false,
            override_inherent_bloom: true,
            override_bloom_intensity: false,
            forced_exposure: 2.5,
            exposure_bounds: (-6.0, 6.0),
            inherent_bloom: 0.7,
            bloom_intensity: 0.9,
        };
        assert!(reach_bloom_override_applies(&entry));
        assert!(!entry.bloom_override_applies(GameId::HaloReach), "Halo 3's rule says no for Reach: the control");
        let palette = PaletteOverride {
            force_exposure: entry.force_exposure,
            override_exposure_bounds: true,
            override_inherent_bloom: reach_bloom_override_applies(&entry),
            forced_exposure: entry.forced_exposure,
            exposure_min: -6.0,
            exposure_max: 6.0,
            inherent_bloom: entry.inherent_bloom,
            bloom_intensity: entry.bloom_intensity,
            ..PaletteOverride::default()
        };
        let values = camera_fx_values(None, None, None, Some(&palette));
        assert_eq!((values.stops(), values.bloom_inherent), (2.5, 0.7));
        assert_ne!(camera_fx_values(None, None, None, None).stops(), 2.5);
    }

    /// `frame` drawn until its pipelines are built, then once more: the
    /// picture returned follows a settled round of the same frame, so a
    /// frame target one frame leaves for the next (the executor keeps them
    /// between frames) cannot carry the previous, different frame's picture
    /// into a comparison.
    fn draw(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = None;
        let mut settled_rounds = 0;
        for _ in 0..40 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                settled_rounds += 1;
                if settled_rounds == 2 {
                    break;
                }
                continue;
            }
            caches.pipelines.wait_idle();
        }
        // A picture taken before its pipelines arrived is not the frame:
        // say so rather than compare it (a control once read 14 px under
        // the full suite's load and none alone).
        assert!(settled_rounds > 0, "the frame never settled in 40 rounds: {} pipelines pending", caches.pipelines.pending());
        last.expect("at least one round")
    }

    /// The Reach part's frame for `visible` from the view `visible_level`
    /// last set: the stipple's instance passes draw the culled set they
    /// are made with (`insert_stipple_stages`), so a picture of another
    /// set or view needs its own frame, as the app makes one a frame.
    fn refreshed_frame(scene: &LevelScene, visible: &VisibleSet) -> FrameDesc {
        let part = scene.reach.as_ref().expect("a Reach part");
        part.set_frame_visible(visible);
        part.frame()
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x[..3] != y[..3]).count()
    }

    /// For each group of instances, a camera framing them alone
    /// (`aim_at_bounds`): prints how many are in the culled set and how many
    /// pixels leaving them out changes; returns how many groups changed
    /// their own view (structure may hide some). Each picture's frame is
    /// made for its own view and culled set, as the app makes it after
    /// `visible_level`: Reach's stipple stages carry both
    /// ([`refreshed_frame`]).
    fn own_views_change(level: &Level, scene: &LevelScene, gpu: &Gpu, caches: &mut ResourceCaches, groups: &[Vec<u32>], what: &str) -> usize {
        let mut shown = 0;
        for own in groups {
            let bounds = group_bounds(scene, own);
            let mut cameras = vec![super::super::scene_build::aim_at_bounds(&bounds)];
            // A flat drawable (a decal on a wall) seen from the framing
            // camera's side may be the wall's back: look along its normal too,
            // from both sides.
            if let Some(normal) = own.first().and_then(|&i| first_normal(scene, i)) {
                cameras.extend([1.0f32, -1.0].map(|side| facing_camera(&bounds, normal.map(|c| c * side))));
                // Indoors (a fountain under a ceiling, sword_slayer's water)
                // the camera three radii out may stand past a wall or roof:
                // the same view from just outside the bounds.
                cameras.extend([1.0f32, -1.0].map(|side| facing_camera_at(&bounds, normal.map(|c| c * side), 1.2)));
            }
            // A decorator level shows only inside its own distances
            // (`render_decorators`' LOD rule, `reach::decorators`): from inside
            // the block's sphere every set draws its first level whole, so
            // frame it from there too (half the bounds' radius back).
            let decorator = own.first().and_then(|&i| scene.scene.instances.get(i as usize)).is_some_and(|i| i.tags.intersects(DrawableTags::DECORATOR));
            if decorator {
                let mut near = super::super::scene_build::aim_at_bounds(&bounds);
                let c = bounds.center();
                let (sy, cy) = near.yaw.sin_cos();
                let (sp, cp) = near.pitch.sin_cos();
                let back = 0.5 * bounds.radius();
                near.position = super::super::scene_build::point3d([c[0] - cy * cp * back, c[1] - sy * cp * back, c[2] - sp * back]);
                cameras.push(near);
            }
            let mut best = (0, 0);
            for near in &cameras {
                let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let culled = super::super::debug_frame::visible_level(level, scene, near, SIZE, true, &mut state).visible;
                let in_set = culled.instances.iter().filter(|(i, _)| own.contains(i)).count();
                let near_view = near.view(SIZE);
                let (with, _) = draw(gpu, caches, &refreshed_frame(scene, &culled), &scene.scene, &culled, &near_view);
                let rest = VisibleSet { instances: culled.instances.iter().copied().filter(|(i, _)| !own.contains(i)).collect(), objects: culled.objects.clone() };
                let (without_it, _) = draw(gpu, caches, &refreshed_frame(scene, &rest), &scene.scene, &rest, &near_view);
                let changed = differing(&with, &without_it);
                if changed >= best.1 {
                    best = (in_set, changed);
                }
                if changed > 0 {
                    break;
                }
            }
            println!("  {what} {:?}: {} instances, {} in the culled set, {} px differ without it ({} cameras)", own.first(), own.len(), best.0, best.1, cameras.len());
            if best.1 > 0 {
                shown += 1;
            }
        }
        shown
    }

    /// Per part of instance `i` and per frame entry it answers (single pass,
    /// albedo, static lighting, transparent), the texture keys its pass binds
    /// for a draw from `view` (`entry: tag#image`).
    fn bound_keys(scene: &LevelScene, i: u32, view: &View) -> Vec<Vec<String>> {
        use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO, SINGLE_PASS, STATIC_LIGHTING, TRANSPARENT};
        use crate::app::model_preview::next::scene::{DrawContext, VertexKind};
        let instance = &scene.scene.instances[i as usize];
        let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
        desc.parts
            .iter()
            .enumerate()
            .map(|(k, part)| {
                let passes = &scene.scene.materials[part.material.0 as usize].passes;
                let mut keys = Vec::new();
                for (label, entry) in [("single pass", SINGLE_PASS), ("albedo", ALBEDO), ("static", STATIC_LIGHTING), ("transparent", TRANSPARENT)] {
                    let Some(pass) = passes.pass(entry, VertexKind::World) else { continue };
                    let draw = DrawContext { stage: label, view, scene: &scene.scene, instance: i, instances: &[i], mesh: instance.mesh, part: k as u32, pass: &pass };
                    keys.extend(passes.draw_textures(entry, &draw).iter().map(|t| format!("{label}: {}#{}", t.key.tag, t.key.image)));
                }
                keys
            })
            .collect()
    }

    /// The world bounds of the instances `own`.
    fn group_bounds(scene: &LevelScene, own: &[u32]) -> Aabb {
        own.iter()
            .map(|&i| {
                let instance = &scene.scene.instances[i as usize];
                scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform)
            })
            .fold(Aabb::EMPTY, Aabb::union)
    }

    /// The unit normal of instance `i`'s first triangle, world space.
    fn first_normal(scene: &LevelScene, i: u32) -> Option<[f32; 3]> {
        let instance = scene.scene.instances.get(i as usize)?;
        let desc = &scene.scene.meshes.get(instance.mesh.0 as usize)?.desc;
        let part = desc.parts.first()?;
        let at = |k: u32| -> Option<[f32; 3]> {
            let index = *desc.indices.get((part.index_start + k) as usize)? as usize;
            let p = crate::app::model_preview::next::games::reach::water::reach_water_vertex_position(desc, index)
                .unwrap_or_else(|| super::super::scene_build::mesh_vertex_position(desc, index));
            Some(blam_sim::math::bounds::transform_point(&instance.transform, p))
        };
        let (a, b, c) = (at(0)?, at(1)?, at(2)?);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (length > 1e-12).then(|| n.map(|c| c / length))
    }

    /// A camera on `normal`'s side of `bounds`, looking back at its centre.
    fn facing_camera(bounds: &Aabb, normal: [f32; 3]) -> crate::app::model_preview::next::camera::FreeCamera {
        facing_camera_at(bounds, normal, 3.0)
    }

    /// [`facing_camera`] at `radii` times the bounds' radius (at least 1).
    fn facing_camera_at(bounds: &Aabb, normal: [f32; 3], radii: f32) -> crate::app::model_preview::next::camera::FreeCamera {
        let mut camera = super::super::scene_build::aim_at_bounds(bounds);
        let centre = bounds.center();
        let distance = (bounds.radius() * radii).max(1.0);
        let at = [centre[0] + normal[0] * distance, centre[1] + normal[1] * distance, centre[2] + normal[2] * distance];
        camera.position = super::super::scene_build::point3d(at);
        camera.yaw = (-normal[1]).atan2(-normal[0]);
        camera.pitch = (-normal[2]).clamp(-1.0, 1.0).asin();
        camera
    }

    /// Up to `count` instances tagged `tags`, each alone.
    /// Drawables also tagged sky (the underwater fog's quad, tagged water and
    /// sky so every visible set holds it) are left out unless `tags` names sky.
    fn tagged(scene: &LevelScene, tags: DrawableTags, count: usize) -> Vec<Vec<u32>> {
        let sky = tags.intersects(DrawableTags::SKY);
        scene
            .scene
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tags.intersects(tags) && (sky || !i.tags.intersects(DrawableTags::SKY)))
            .take(count)
            .map(|(i, _)| vec![i as u32])
            .collect()
    }

    /// One level loaded, assembled and composed from the kit, drawn from its
    /// starting camera with every cluster through Reach's frame. Prints the
    /// structure's lighting paths, materials built and refused, objects
    /// placed, the light table, the camera fx and the frame's stats.
    /// Fails on: no structure material built, a failed pipeline or frame
    /// error, a picture of few colours, and each control agreeing: the frame
    /// with the structure left out of the culled set, and (where objects
    /// were placed) with the objects left out, must differ.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn reach_level_gate(scenario: &str, expect_per_vertex: bool, expect_fog: bool, expect_cubemaps: bool, expect_decals: bool, expect_water: bool, expect_effects: bool) {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let source = LevelSource { tags_root: tags, game: GameId::HaloReach, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let assembly = reach_level_assembly(&level, &mut provider);
        let scene = build_reach_level_scene(&level, &source, &assembly);
        let part = scene.reach.as_ref().expect("a Reach part");
        let mut paths = [0usize; 4];
        for instance in &scene.scene.instances {
            match instance.lighting {
                InstanceLighting::PerVertex { .. } => paths[0] += 1,
                InstanceLighting::Probe(_) => paths[1] += 1,
                InstanceLighting::PerPixel { .. } => paths[2] += 1,
                _ => paths[3] += 1,
            }
        }
        println!(
            "{scenario}: {} instances [pv, probe, pp, none] {paths:?}, {} meshes, {} materials ({} structure: {} built), {} objects placed ({} builds, {} empty), {} lights, stops {}, layers {:?}",
            scene.scene.instances.len(),
            scene.scene.meshes.len(),
            scene.scene.materials.len(),
            part.structure.materials,
            part.structure.built,
            part.placed.instances.len(),
            part.placed.builds,
            part.placed.empty,
            part.lights,
            part.camera_fx.stops(),
            part.layers
        );
        for note in part.notes.iter().take(30) {
            println!("  note: {note}");
        }
        for (step, time) in &part.timings {
            println!("  step {step}: {time:.2?}");
        }
        assert!(part.structure.built > 0, "{scenario}: no structure material built");
        assert_eq!(scene.origins.len(), scene.scene.instances.len(), "every instance is named");
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len(), "every mesh is named");
        if expect_per_vertex {
            assert!(paths[0] > 0, "{scenario}: no per-vertex draw although the assembly has per-vertex instances");
        }
        let Ok(gpu) = Gpu::windowless() else {
            eprintln!("{scenario}: skip the frame: no wgpu adapter");
            return;
        };
        let camera = starting_camera(&scene.scene);
        let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = super::super::debug_frame::visible_level(&level, &scene, &camera, SIZE, true, &mut state).visible;
        let view = camera.view(SIZE);
        let frame = part.frame();
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let (picture, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
        let colours = picture.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len();
        println!(
            "  frame: {} visible, {} draws, {} triangles, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, {colours} colours, errors {:?}",
            visible.instances.len(),
            stats.draws,
            stats.triangles,
            stats.draws_waiting,
            stats.pipelines_failed,
            stats.parts_without_pass,
            stats.layout_mismatches,
            stats.missing_textures,
            stats.errors.iter().take(8).collect::<Vec<_>>()
        );
        assert!(stats.draws > 0, "{scenario}: the frame drew nothing");
        assert_eq!(stats.pipelines_failed, 0, "{scenario}: pipelines failed: {:?}", stats.errors);
        assert!(stats.errors.is_empty(), "{scenario}: {:?}", stats.errors);
        assert!(colours > 64, "{scenario}: {colours} colours: the level did not draw");
        let without = |tags: DrawableTags| VisibleSet {
            instances: visible.instances.iter().copied().filter(|(i, _)| !scene.scene.instances[*i as usize].tags.intersects(tags)).collect(),
            objects: visible.objects.clone(),
        };
        let bare_set = without(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE));
        let (bare, _) = draw(&gpu, &mut caches, &refreshed_frame(&scene, &bare_set), &scene.scene, &bare_set, &view);
        part.set_frame_visible(&visible);
        let structure = differing(&picture, &bare);
        println!("  control: {structure} px differ with the structure left out");
        assert!(structure > (SIZE[0] * SIZE[1] / 100) as usize, "{scenario}: the structure's control agrees: {structure} px");
        if !part.placed.instances.is_empty() {
            // From the level's framing camera the objects are under the 30
            // pixels Halo 3's object fade keeps (`FadeRange::halo3_object`),
            // so each object is tested from a camera framing it alone
            // (`aim_at_bounds`, as P2-F's 040_voi gate looks beside one):
            // its instances must be in the culled set and leaving them out
            // must change the picture. Structure may hide some; one must show.
            let mut picks: Vec<PickId> = Vec::new();
            for i in part.placed.instances.clone() {
                let pick = scene.scene.instances[i as usize].pick;
                if !picks.contains(&pick) {
                    picks.push(pick);
                }
            }
            let groups: Vec<Vec<u32>> = picks.iter().take(8).map(|pick| part.placed.instances.clone().filter(|&i| scene.scene.instances[i as usize].pick == *pick).collect()).collect();
            let shown = own_views_change(&level, &scene, &gpu, &mut caches, &groups, "object");
            println!("  control: {shown} of {} objects tested change the picture", picks.len().min(8));
            assert!(shown > 0, "{scenario}: the objects' control agrees: no object changed its own view");
        }
        // Cubemaps by checksum: draws on a placed cubemap, and (where the
        // level places any) the picture with every material on the default
        // cube must differ.
        let placed_cubes = scene.scene.instances.iter().filter(|i| part.cubemaps.as_ref().is_some_and(|t| t.choice(i.cluster, i.cubemap).is_some())).count();
        println!("  cubemaps: {placed_cubes} instances bind a placed cubemap");
        if expect_cubemaps {
            assert!(placed_cubes > 0, "{scenario}: no instance binds a placed cubemap");
            // Only a pass that samples a dynamic environment map reads them:
            // each such instance framed alone, with and without the level's
            // cubemaps.
            println!("  cubemaps: {} instances on a placed cubemap whose shader reads one", part.cubemap_instances.len());
            assert!(!part.cubemap_instances.is_empty(), "{scenario}: no drawn instance's shader reads a dynamic environment map on a placed cubemap");
            let mut shown = 0;
            for &i in part.cubemap_instances.iter().take(6) {
                let near = super::super::scene_build::aim_at_bounds(&group_bounds(&scene, &[i]));
                let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let culled = super::super::debug_frame::visible_level(&level, &scene, &near, SIZE, true, &mut state).visible;
                let near_view = near.view(SIZE);
                let near_frame = refreshed_frame(&scene, &culled);
                let (placed, _) = draw(&gpu, &mut caches, &near_frame, &scene.scene, &culled, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(None);
                }
                let (default_cubes, _) = draw(&gpu, &mut caches, &near_frame, &scene.scene, &culled, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(part.cubemaps.clone());
                }
                let cubes = differing(&placed, &default_cubes);
                // What the instance's lit passes bind, with the level's cubes
                // and with none: a key that does not change means the slot
                // binds the same either way.
                let with_cubes = bound_keys(&scene, i, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(None);
                }
                let without_cubes = bound_keys(&scene, i, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(part.cubemaps.clone());
                }
                let changed_slots: Vec<String> = with_cubes.iter().zip(&without_cubes).flat_map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x != y).map(|(x, y)| format!("{x} → {y}"))).collect();
                println!(
                    "  cubemap instance {i}: in the culled set {}, cluster {:?}, cubemap {:?}; {cubes} px differ on the default cube; slots changed {changed_slots:?}; cube keys {:?}",
                    culled.instances.iter().any(|(k, _)| *k == i),
                    scene.scene.instances[i as usize].cluster,
                    scene.scene.instances[i as usize].cubemap,
                    with_cubes.iter().flatten().filter(|k| k.contains("ube") || k.contains("cubemap")).collect::<Vec<_>>()
                );
                if cubes > 0 {
                    shown += 1;
                }
            }
            assert!(shown > 0, "{scenario}: the cubemaps' control agrees");
        }
        // Runtime decals and water: each tested from a camera framing it.
        for (what, tags, expected) in [("decal", DrawableTags::DECAL.union(DrawableTags::DECAL_LIT).union(DrawableTags::DECAL_BUMP), expect_decals), ("water", DrawableTags::WATER, expect_water), ("decorator block", DrawableTags::DECORATOR, assembly.decorators.bsps.iter().any(|b| b.placed > 0))] {
            let groups = tagged(&scene, tags, 6);
            println!("  {what}s: {} instances in the scene", scene.scene.instances.iter().filter(|i| i.tags.intersects(tags)).count());
            if groups.is_empty() {
                assert!(!expected, "{scenario}: no {what} composed: {:?}", part.notes.iter().filter(|n| n.contains("layers") || n.contains("decals")).take(5).collect::<Vec<_>>());
                continue;
            }
            if what == "water" {
                for note in part.notes.iter().filter(|n| n.starts_with("water")) {
                    println!("  note: {note}");
                }
                for group in &groups {
                    let bounds = group_bounds(&scene, group);
                    println!("  water {:?}: bounds {:?}..{:?}, first normal {:?}", group.first(), bounds.min, bounds.max, group.first().and_then(|&i| first_normal(&scene, i)));
                }
            }
            let shown = own_views_change(&level, &scene, &gpu, &mut caches, &groups, what);
            println!("  control: {shown} of {} {what}s change their own view", groups.len());
            assert!(shown > 0, "{scenario}: the {what}s' control agrees: none changed its own view");
        }
        // Bloom (stage 17): the frame with the view's bloom against the same
        // frame with a bloom of intensity 0 must differ.
        let (dark, _) = draw(&gpu, &mut caches, &with_bloom(&frame, &ReachBloomSettings { intensity: 0.0, ..ReachBloomSettings::from_camera_fx(&part.view_camera_fx()) }), &scene.scene, &visible, &view);
        let bloomed = differing(&picture, &dark);
        println!("  control: {bloomed} px differ with a bloom of intensity 0 (camera fx {:?})", part.view_camera_fx());
        assert!(bloomed > 0, "{scenario}: the bloom's control agrees: the bloom changed nothing");
        // Effect scenery (W11): each set's parts framed alone must change
        // their own view.
        println!("  effect scenery: {:?}", part.effect_scenery);
        let effect_groups: Vec<Vec<u32>> = scene
            .scene
            .instances
            .iter()
            .enumerate()
            .filter(|(i, inst)| inst.tags.intersects(DrawableTags::PARTICLES) && !part.rain.iter().any(|(r, _)| *r == *i as u32))
            .take(6)
            .map(|(i, _)| vec![i as u32])
            .collect();
        if expect_effects {
            assert!(part.effect_scenery.drawn > 0 && !effect_groups.is_empty(), "{scenario}: no effect scenery composed");
            let shown = own_views_change(&level, &scene, &gpu, &mut caches, &effect_groups, "effect part");
            println!("  control: {shown} of {} effect parts change their own view", effect_groups.len());
            assert!(shown > 0, "{scenario}: the effect scenery's control agrees: no part changed its own view");
        }
        let fogged = part.layers.contains(&"reach screen fog");
        if fogged {
            let (clear, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &without(DrawableTags::SCREEN), &view);
            let fog = differing(&picture, &clear);
            println!("  control: {fog} px differ with the screen fog left out");
            if expect_fog {
                assert!(fog > 0, "{scenario}: the screen fog's control agrees: the fog changed nothing");
            }
        } else {
            assert!(!expect_fog, "{scenario}: the screen fog was not composed: {:?}", part.notes.iter().find(|n| n.starts_with("screen fog")));
        }
        if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
            let name = scenario.rsplit('\\').next().unwrap_or("reach");
            let path = std::path::Path::new(&dir).join(format!("level_reach_{name}.png"));
            if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture) {
                let _ = image.save(&path);
            }
        }
    }

    /// `scenario` loaded, assembled and composed, or `None` (printed) where
    /// the kit or a GPU is missing.
    fn load_reach(scenario: &str) -> Option<(Level, LevelScene, Gpu)> {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return None;
        }
        let source = LevelSource { tags_root: tags, game: GameId::HaloReach, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let assembly = reach_level_assembly(&level, &mut provider);
        let scene = build_reach_level_scene(&level, &source, &assembly);
        for note in scene.reach.as_ref().map(|p| p.notes.as_slice()).unwrap_or_default().iter().filter(|n| n.starts_with("shadows") || n.starts_with("stli") || n.starts_with("flares")) {
            println!("  note: {note}");
        }
        let Ok(gpu) = Gpu::windowless() else {
            eprintln!("{scenario}: skip the frame: no wgpu adapter");
            return None;
        };
        Some((level, scene, gpu))
    }

    /// With the Reach kit: m52's far city towers (sbsp instances bsp 0 #2219
    /// and bsp 6 #454, transition 411) at the regression camera.
    /// - At (-250.4, 107.3, 189.9), yaw 0, pitch −0.3, zone set 0, no leaf
    ///   holds the camera (a seam slab of m52_000; MCC reach_tag_test's leaf
    ///   test `0x14008B660` finds none either), so the walk starts from the
    ///   view's stored cluster (`starting_cluster`: the last one, else the
    ///   first active BSP's cluster 0) and reaches what that cluster sees.
    ///   Every imposter drawn comes through a reached cluster (the game's
    ///   rule, `imposter_reached`), and MCC's scale leaves no imposter more
    ///   opaque than the old scale did. The control: the old rule (scale 1,
    ///   no gate) drew imposters there (the 00:14 shot's far city).
    /// - At z 160 (m52_000's air, a cluster) the towers draw, as instances
    ///   or imposters as the game's scale picks.
    ///   SKY-SELECT: every scenario sky is made an object, and a view keeps
    ///   only the attached sky of the first walked cluster that has one
    ///   (`calculate_sky_object_cluster_visibility`,
    ///   `sky_object_try_and_add_to_collection`). 45_aftship's clusters attach
    ///   only sky 5 (the preview drew sky 0 there before): a walk reaching a
    ///   cluster with no sky, then one attaching 5, keeps sky 5's instances,
    ///   all of them, and no other sky's. Control: a walk through clusters
    ///   attaching none keeps no sky.
    #[test]
    fn a_view_keeps_the_sky_its_first_walked_cluster_attaches() {
        use crate::app::model_preview::next::scene::VisibleSet;
        let Some((level, scene, _gpu)) = load_reach("levels\\multi\\45_aftship\\45_aftship") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        println!("45_aftship skies: {:?}", part.skies);
        let five = part.skies.iter().find(|(s, _)| *s == 5).map(|(_, r)| r.clone()).expect("sky 5 is made an object");
        assert!(!five.is_empty());
        let in_sky = |i: u32| part.skies.iter().any(|(_, r)| r.contains(&i));
        let (mut attaching, mut none) = (Vec::new(), Vec::new());
        for b in &level.portals.bsps {
            for (c, cluster) in b.clusters.iter().enumerate() {
                let at = ClusterReference { bsp: b.index, cluster: c as u16 };
                match cluster.attached_sky {
                    Some(5) => attaching.push(at),
                    None => none.push(at),
                    Some(other) => panic!("45_aftship attaches only sky 5, cluster {at:?} attaches {other}"),
                }
            }
        }
        assert!(!attaching.is_empty() && !none.is_empty(), "{attaching:?} {none:?}");
        let all = VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut walked = all.clone();
        part.keep_visible_sky(&level, &mut walked, &[none[0], attaching[0]]);
        let kept: Vec<u32> = walked.instances.iter().map(|(i, _)| *i).filter(|&i| in_sky(i)).collect();
        assert_eq!(kept.len(), five.len(), "all of sky 5 and nothing else: {kept:?}");
        assert!(kept.iter().all(|i| five.contains(i)));
        let mut control = all;
        part.keep_visible_sky(&level, &mut control, &none);
        assert!(control.instances.iter().all(|(i, _)| !in_sky(*i)), "control: no attached sky, no sky");
    }

    /// SKY-FOLLOW: a sky follows the camera where its model sets `If sky
    /// attaches to camera`, by name from the model's own layout (MCC's
    /// layout has it at bit 5, the 360's at bit 6): m45's corvette sky at
    /// its `Sky parallax percent` 0.6; control: forge_halo's sky does not.
    /// The move is `(camera − root) × (1 − parallax)`: 0 rides the camera,
    /// 1 stays put.
    #[test]
    fn a_camera_attached_sky_follows_by_its_parallax() {
        use crate::app::model_preview::next::games::reach::materials::sky_follow_transform;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let corvette = "levels\\solo\\m45\\sky_corvette\\sky_corvette";
        if !tags.join(format!("{}.scenery", corvette.replace('\\', "/"))).exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &tags);
            return;
        }
        let mut provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &crate::core::bundled::locate_definitions_root());
        let parallax = sky_camera_parallax(&mut provider, corvette).expect("the corvette sky attaches to the camera");
        assert!((parallax - 0.6).abs() < 1e-6, "{parallax}");
        assert_eq!(sky_camera_parallax(&mut provider, "levels\\multi\\forge_halo\\sky_halo\\sky_halo"), None, "control: forge_halo's sky");
        let start = blam_sim::math::bounds::translation([1.0, 2.0, 3.0]);
        let (root, camera) = ([1.0, 2.0, 3.0], [11.0, 2.0, -7.0]);
        assert_eq!(&sky_follow_transform(start, root, 0.0, camera)[9..], &[11.0, 2.0, -7.0]);
        assert_eq!(&sky_follow_transform(start, root, 1.0, camera)[9..], &[1.0, 2.0, 3.0]);
        let part = sky_follow_transform(start, root, 0.6, camera);
        assert!((part[9] - 5.0).abs() < 1e-5 && (part[11] + 1.0).abs() < 1e-5, "{:?}", &part[9..]);
    }

    #[test]
    fn m52_towers_follow_the_games_walk_and_scale() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::visible_level;
        use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
        use crate::app::model_preview::next::games::reach::imposters::imposter_reached;
        use blam_sim::physics::collisions::LeafLocator;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        const SIZE: [u32; 2] = [1280, 720];
        let Some((level, scene, _gpu)) = load_reach("levels\\solo\\m52\\m52") else { return };
        let imposters = scene.reach.as_ref().and_then(|p| p.imposters.clone()).expect("m52 composes imposters");
        let towers = [(0u8, 2219u16), (6, 454)];
        let tower_scene: Vec<u32> = scene
            .origins
            .iter()
            .enumerate()
            .filter_map(|(i, o)| match *o {
                InstanceOrigin::Instance { bsp, index } if towers.contains(&(bsp, index)) => Some(i as u32),
                _ => None,
            })
            .collect();
        assert!(!tower_scene.is_empty(), "the tower instances are placed");
        let tower_entries: Vec<_> = imposters.selection.entries.iter().filter(|e| towers.contains(&(e.bsp, e.imposter.instance))).collect();
        assert!(!tower_entries.is_empty(), "the towers have imposters");
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SIZE);
        let camera = |z: f32| FreeCamera { position: blam_tags::math::RealPoint3d { x: -250.4, y: 107.3, z }, yaw: 0.0, pitch: -0.3, fov_y, speed: 1.0 };
        // Lost: no leaf; the walk runs from the stored cluster.
        let lost = camera(189.9);
        let view = lost.view(SIZE);
        assert!(level.collision.cluster_at(level.active, lost.position).is_none(), "no leaf holds the camera");
        let mut state = CameraClusterState::default();
        let walked = visible_level(&level, &scene, &lost, SIZE, false, &mut state);
        let reached: Vec<(u8, u16)> = walked.clusters.iter().map(|c| (c.bsp, c.cluster)).collect();
        println!("m52 lost camera: start {:?}, {} clusters reached, {} instances", walked.start, reached.len(), walked.visible.instances.len());
        let drawn = imposters.selection.drawn_in(&view, Some(&reached));
        for (s, _, _) in &drawn {
            let entry = imposters.selection.entries.iter().find(|e| e.scene == *s).expect("a drawn imposter is placed");
            assert!(imposter_reached(Some(&reached), entry.cluster), "imposter {s} drawn from an unreached cluster {:?}", entry.cluster);
        }
        // The control: the old rule (instances and groups at scale 1, no
        // cluster gate) drew imposters here, the 00:14 shot's far city.
        let mut old = imposters.selection.clone();
        old.lod = None;
        for entry in &mut old.entries {
            if let Some((fade, _)) = entry.instance.as_mut()
                && let Some(crate::app::model_preview::next::scene::instance::DistanceFade::Transition { lod, .. }) = fade.distance.as_mut()
            {
                *lod = None;
            }
        }
        let old_drawn = old.drawn_in(&view, None);
        let alpha_of = |set: &[(u32, f32, u8)], s: u32| set.iter().find(|d| d.0 == s).map_or(0.0, |d| d.1);
        let unscaled = imposters.selection.drawn_in(&view, None);
        println!("  imposters: old rule {}, MCC scale ungated {}, MCC scale through the walk {}", old_drawn.len(), unscaled.len(), drawn.len());
        assert!(!old_drawn.is_empty(), "control: the old rule drew imposters here");
        // MCC's scale keeps more of each instance whole: no imposter is
        // more opaque than under the old scale.
        assert!(old_drawn.iter().chain(unscaled.iter()).all(|&(s, _, _)| alpha_of(&unscaled, s) <= alpha_of(&old_drawn, s) + 1e-4));
        // In m52_000's air the towers draw.
        let inside = camera(160.0);
        let mut state = CameraClusterState::default();
        let walked = visible_level(&level, &scene, &inside, SIZE, false, &mut state);
        let reached: Vec<(u8, u16)> = walked.clusters.iter().map(|c| (c.bsp, c.cluster)).collect();
        // The tower ahead from here, picked at the frame's centre and seen in
        // the shot (h4lod/m52z160.png): bsp 0 #2418 and its copy bsp 6 #674.
        let ahead = [(0u8, 2418u16), (6, 674)];
        let ahead_scene: Vec<u32> = scene
            .origins
            .iter()
            .enumerate()
            .filter_map(|(i, o)| match *o {
                InstanceOrigin::Instance { bsp, index } if ahead.contains(&(bsp, index)) => Some(i as u32),
                _ => None,
            })
            .collect();
        let as_instances = walked.visible.instances.iter().filter(|(i, _)| ahead_scene.contains(i)).count();
        let as_imposters = imposters
            .selection
            .drawn_in(&inside.view(SIZE), Some(&reached))
            .iter()
            .filter(|(s, _, _)| imposters.selection.entries.iter().any(|e| e.scene == *s && ahead.contains(&(e.bsp, e.imposter.instance))))
            .count();
        println!("m52 at z 160: {} clusters; towers as instances {as_instances}, as imposters {as_imposters}", reached.len());
        assert!(level.collision.cluster_at(level.active, inside.position).is_some(), "z 160 is in a leaf");
        assert!(as_instances + as_imposters > 0, "the towers draw");
    }

    /// A camera at `at` looking along `direction`.
    fn looking(at: [f32; 3], direction: [f32; 3]) -> crate::app::model_preview::next::camera::FreeCamera {
        let mut camera = super::super::scene_build::aim_at_bounds(&Aabb::from_points([at]));
        let l = (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt().max(1e-6);
        let d = direction.map(|c| c / l);
        camera.position = super::super::scene_build::point3d(at);
        camera.yaw = d[1].atan2(d[0]);
        camera.pitch = d[2].clamp(-1.0, 1.0).asin();
        camera
    }

    /// The frame from `camera` (its per-view stages made for it), and its
    /// culled set and view.
    fn framed(level: &Level, scene: &LevelScene, camera: &crate::app::model_preview::next::camera::FreeCamera) -> (FrameDesc, VisibleSet, View) {
        let part = scene.reach.as_ref().expect("a Reach part");
        let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = super::super::debug_frame::visible_level(level, scene, camera, SIZE, true, &mut state).visible;
        let view = camera.view(SIZE);
        part.set_frame_view(view);
        (part.frame(), visible, view)
    }

    /// How many stages named in `names` the frame holds and how many
    /// instances their own visible sets name (the lead's per-gate report).
    fn stage_report(frame: &FrameDesc, names: &[&str]) -> (usize, usize) {
        let stages: Vec<&StageDesc> = frame.stages.iter().filter(|s| names.contains(&s.name)).collect();
        let instances = stages.iter().filter_map(|s| s.view.as_ref()).filter_map(|v| v.visible.as_ref()).map(|v| v.instances.len()).sum();
        (stages.len(), instances)
    }

    /// `frame` with a clear of `target` to `color` right after the stage
    /// named `after` (a probe: what the readers of `target` make of it).
    fn with_clear_after(frame: &FrameDesc, after: &str, target: crate::app::model_preview::next::stages::TargetRef, color: [f64; 4]) -> FrameDesc {
        use crate::app::model_preview::next::stages::{ClearValues, StageKind, TargetSet};
        let mut out = frame.clone();
        let at = out.stages.iter().position(|s| s.name == after).map_or(out.stages.len(), |i| i + 1);
        out.stages.insert(
            at,
            StageDesc {
                name: "probe clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![target], depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some(color), depth: None, stencil: None }),
                ..StageDesc::default()
            },
        );
        out
    }

    /// Halo 3's shadow camera for `b` at `side` (the generate stage's view).
    fn shadow_view_of(b: &crate::app::model_preview::next::games::halo3::shadows::ShadowBox, side: u32) -> View {
        crate::app::model_preview::next::games::halo3::shadows::shadow_view(b, side)
    }

    /// The shadow mask (frame target 2) after `frame` drew: texels under 1
    /// in R or A, and the darkest R.
    fn mask_texels(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc) -> (usize, u8) {
        use crate::app::model_preview::next::gpu::readback::read_back;
        let ordinals = frame.target_ordinals(SIZE);
        let t = &frame.targets[2];
        let mask = caches.meshes.frame.target_nth(gpu, t.format, t.size_at(SIZE), ordinals[2]);
        let bytes = read_back(gpu, &mask.texture, wgpu::TextureAspect::All, 0, 0);
        let count = bytes.as_chunks::<4>().0.iter().filter(|p| p[0] < 255 || p[3] < 255).count();
        (count, bytes.as_chunks::<4>().0.iter().map(|p| p[0]).min().unwrap_or(255))
    }

    /// The shadow mask's texels at 0 in both R and A after `frame` drew:
    /// where a [`ShadowProbe`](crate::app::model_preview::next::games::reach::shadows::ShadowProbe)
    /// wrote (a shadow's darkest is R 0.7 under the default transform, so
    /// the shadow itself never reads 0 in R; the SSAO's min leaves R over 0
    /// at its sharpest).
    fn mask_zero_texels(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc) -> usize {
        use crate::app::model_preview::next::gpu::readback::read_back;
        let ordinals = frame.target_ordinals(SIZE);
        let t = &frame.targets[2];
        let mask = caches.meshes.frame.target_nth(gpu, t.format, t.size_at(SIZE), ordinals[2]);
        let bytes = read_back(gpu, &mask.texture, wgpu::TextureAspect::All, 0, 0);
        bytes.as_chunks::<4>().0.iter().filter(|p| p[0] == 0 && p[3] == 0).count()
    }

    /// Each per-view stage named in `names` with its visible set emptied.
    fn emptied(frame: &FrameDesc, names: &[&str]) -> FrameDesc {
        let mut out = frame.clone();
        for stage in out.stages.iter_mut().filter(|s| names.contains(&s.name)) {
            if let Some(own) = stage.view.clone() {
                stage.view = Some(Arc::new(crate::app::model_preview::next::stages::StageView { view: own.view, visible: Some(VisibleSet::default()), viewport: own.viewport }));
            }
        }
        out
    }

    /// R-L's shadow gate (20_sword_slayer: 5 casting roots): per casting root
    /// until one shows, a camera that sees a receiver inside its shadow box;
    /// the frame with the shadow stages must differ from the frame without them, and the control (the generate stages drawing
    /// nothing, so the map is empty and every receiver lit) must not.
    /// Needs the static passes to read the mask (the lead's materials lines).
    #[test]
    fn sword_slayer_object_shadows_darken_the_mask() {
        use crate::app::model_preview::next::games::reach::shadows::ShadowProbe;
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\20_sword_slayer\\20_sword_slayer") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        let lighting = part.lighting.as_ref().expect("the lighting is composed");
        let shadows = &lighting.shadows;
        println!("sword_slayer shadows: {:?}, settings {:?}", shadows.stats, shadows.settings);
        assert!(shadows.stats.casting_objects > 0, "sword_slayer places no casting root (bipeds, vehicles, `always`)");
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        // Every casting root with a box, until one darkens its own view: the
        // last run's first four (two wall-mounted security cameras, a
        // shotgun, a fourth) had no receiver inside their boxes (the
        // Distance probe's nearest receiver lay outside each box; the
        // InBox probe wrote no 0 texel), so taking the first six could
        // leave out the casters whose shadows land on something.
        let casters: Vec<u32> = (0..shadows.objects.objects.len() as u32).filter(|&i| shadows.caster_box(i).is_some()).collect();
        println!("  {} casting roots with a box", casters.len());
        let mut shown = 0;
        for object in casters {
            if shown > 0 {
                break;
            }
            let b = shadows.caster_box(object).expect("a box");
            let corners: Vec<[f32; 3]> = (0..8).map(|k| b.world([if k & 1 == 0 { -1.0 } else { 1.0 }, if k & 2 == 0 { -1.0 } else { 1.0 }, if k & 4 == 0 { -1.0 } else { 1.0 }])).collect();
            // The framing camera stands ~2.6 box radii out, past the shadow
            // fade (18 wu for the last run's casters): the same direction from
            // 0.4 of the fade distance off the object, where the alpha is whole.
            let camera = super::super::scene_build::aim_at_bounds(&Aabb::from_points(corners));
            let centre = shadows.objects.objects[object as usize].sphere.center;
            let fade = shadows.shadow[object as usize].fade_distance;
            let (sy, cy) = camera.yaw.sin_cos();
            let (sp, cp) = camera.pitch.sin_cos();
            // ... and near enough that the object is over the 36 px the object
            // fade keeps whole (a 0.3 wu prop at 7 wu is 28 px, and drops out of
            // the caster list as it drops out of the picture).
            let radius = shadows.shadow[object as usize].radius;
            let back = (0.4 * fade).min(radius.max(0.1) * 12.0);
            // The last run's framing camera saw no receiver inside any box
            // (probe InBox 0 px under 7178 covered px: a wall or the floor in
            // front of the box filled the prism). The box's own reach is the
            // game's (`object_shadow_visible`, X 0x827347F0: cutoff 3Rp +
            // max(|f.x|, |f.y|), as Halo 3's), so the camera moves: the framing
            // direction, then from above, then four 45° downward views; the
            // first that sees a receiver inside the box is used.
            // Along the box's own forward first (from behind the caster, as
            // the light sees it: whatever lies inside the box is in view
            // unless the small caster itself covers it).
            let s = std::f32::consts::FRAC_1_SQRT_2;
            let mut directions = vec![b.forward, [cy * cp, sy * cp, sp], [0.0, 0.0, -1.0]];
            directions.extend((0..4).map(|k| {
                let a = k as f32 * std::f32::consts::FRAC_PI_2;
                [a.cos() * s, a.sin() * s, -s]
            }));
            let mut chosen: Option<(FrameDesc, VisibleSet, View)> = None;
            for (k, d) in directions.iter().enumerate() {
                let at: [f32; 3] = std::array::from_fn(|i| centre[i] - d[i] * back);
                let toward: [f32; 3] = std::array::from_fn(|i| b.center[i] - at[i]);
                let candidate = framed(&level, &scene, &looking(at, toward));
                shadows.set_probe(ShadowProbe::InBox);
                let _ = draw(&gpu, &mut caches, &candidate.0, &scene.scene, &candidate.1, &candidate.2);
                shadows.set_probe(ShadowProbe::Off);
                // The probe writes 0 (R and A) on a receiver inside the box;
                // the SSAO's darkening of the same mask (texels under 1
                // elsewhere) is not a receiver inside the box. The last run
                // counted every texel under 1, so the SSAO alone picked
                // camera 0 for every caster.
                let inside = mask_zero_texels(&gpu, &mut caches, &candidate.0);
                println!("    camera {k} along {d:?}: {inside} receiver px inside the box");
                if inside > 0 || chosen.is_none() {
                    chosen = Some(candidate);
                }
                if inside > 0 {
                    break;
                }
            }
            let (frame, visible, view) = chosen.expect("a camera");
            let drawn = shadows.casters(&view);
            let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            // Read back what the frame left in the shadow map and the mask
            // (the executor's own targets, by ordinal): the map's depths over
            // the last caster's viewport, the caster's centre in the map's
            // depth, and the mask's darkest red and alpha.
            {
                use crate::app::model_preview::next::gpu::readback::read_back;
                let ordinals = frame.target_ordinals(SIZE);
                let mut texture_of = |index: usize| {
                    let t = &frame.targets[index];
                    caches.meshes.frame.target_nth(&gpu, t.format, t.size_at(SIZE), ordinals[index])
                };
                let map_index = match shadow_map_target() {
                    crate::app::model_preview::next::stages::TargetRef::Frame(i) => i as usize,
                    _ => unreachable!("the map is a frame target"),
                };
                let map = texture_of(map_index);
                let mask = texture_of(2);
                let map_bytes = read_back(&gpu, &map.texture, wgpu::TextureAspect::DepthOnly, 0, 0);
                let mask_bytes = read_back(&gpu, &mask.texture, wgpu::TextureAspect::All, 0, 0);
                let width = map.texture.width() as usize;
                if let Some(last) = drawn.casters.last() {
                    let side = last.side as usize;
                    let depths: Vec<f32> = (0..side).flat_map(|y| (0..side).map(move |x| (y, x))).filter_map(|(y, x)| map_bytes.get((y * width + x) * 4..(y * width + x) * 4 + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                    let written = depths.iter().filter(|d| **d > 0.0).count();
                    let (lo, hi) = depths.iter().filter(|d| **d > 0.0).fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(*d), hi.max(*d)));
                    let caster_box = shadows.caster_box(last.object).expect("a box");
                    let c = shadow_view_of(&caster_box, last.side).clip(shadows.objects.objects[last.object as usize].sphere.center);
                    println!(
                        "    map: side {side}, {written} of {} texels written, depth {lo}..{hi}; caster centre at map depth {}; box forward {:?} extents {:?}",
                        depths.len(),
                        c[2] / c[3],
                        caster_box.forward,
                        caster_box.extents
                    );
                }
                let shaded = mask_bytes.as_chunks::<4>().0.iter().filter(|p| p[0] < 255 || p[3] < 255).count();
                let darkest = mask_bytes.as_chunks::<4>().0.iter().fold((255u8, 255u8), |(r, a), p| (r.min(p[0]), a.min(p[3])));
                println!("    mask: {shaded} texels under 1, darkest r {} a {}", darkest.0, darkest.1);
                // What the picture holds where the mask is shaded: a pixel
                // black or saturated cannot darken (R-W's diagnostic).
                let under: Vec<[u8; 4]> = mask_bytes.as_chunks::<4>().0.iter().zip(with.as_chunks::<4>().0).filter(|(m, _)| m[0] < 255 || m[3] < 255).map(|(_, p)| *p).collect();
                let black = under.iter().filter(|p| p[..3].iter().all(|c| *c <= 2)).count();
                let white = under.iter().filter(|p| p[..3].iter().all(|c| *c >= 253)).count();
                let mean = under.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>() / (3 * under.len().max(1) as u64);
                println!("    picture under the shaded mask: {} px, {black} black, {white} saturated, mean {mean}", under.len());
            }
            // Probes of the apply (each writes 0 where its condition holds):
            // the prism's coverage, the receivers under it, those inside the
            // box, the shadow with the comparison forced to "shadowed", and
            // the comparison alone. Read in order, the first that reads 0 px
            // is where the shadow is lost.
            {
                let mut report = Vec::new();
                for probe in [ShadowProbe::Cover, ShadowProbe::Receivers, ShadowProbe::InBox, ShadowProbe::ForcedShadow, ShadowProbe::Comparison, ShadowProbe::Distance] {
                    shadows.set_probe(probe);
                    let _ = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
                    let (count, darkest) = mask_texels(&gpu, &mut caches, &frame);
                    report.push(format!("{probe:?} {count} px (darkest r {darkest})"));
                }
                shadows.set_probe(ShadowProbe::Off);
                // The reconstruction on the CPU: the caster centre's own clip
                // position back through the shader's inverse (`world_at`'s
                // math); off by more than the radius = the inverse is wrong.
                let c = view.clip(b.center);
                let ndc = [c[0] / c[3], c[1] / c[3], c[2] / c[3], 1.0];
                let inverse = crate::app::model_preview::next::games::halo3::shadows::invert4(&view.view_projection());
                let back_out = inverse.map(|m| crate::app::model_preview::next::camera::projection::mat_vec(&m, ndc)).map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
                println!("    reconstruction: box centre {:?} at clip depth {} back to {back_out:?}; Distance probe: nearest receiver = darkest r × 10/255 wu", b.center, ndc[2]);
                let o = &shadows.objects.objects[object as usize];
                println!(
                    "    apply probes: {}; caster {:?} sphere centre {:?} radius {} (shadow radius {}), box centre {:?}",
                    report.join(", "),
                    o.definition.map(|d| shadows.objects.definitions[d as usize].tag.path.as_str()),
                    o.sphere.center,
                    o.sphere.radius,
                    shadows.shadow[object as usize].radius,
                    b.center
                );
            }
            let mut bare = frame.clone();
            bare.stages.retain(|s| s.name != "reach shadow generate" && s.name != "reach shadow apply");
            let (without, bare_stats) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
            let (empty, _) = draw(&gpu, &mut caches, &emptied(&frame, &["reach shadow generate"]), &scene.scene, &visible, &view);
            let (changed, control) = (differing(&with, &without), differing(&empty, &without));
            let (present, listed) = stage_report(&frame, &["reach shadow generate", "reach shadow apply"]);
            let alphas: Vec<u8> = drawn.casters.iter().map(|c| c.alpha).collect();
            // Probes of the mask's readers: the whole mask at a full shadow under
            // the default transform (r 0.2, a 1), and at 0 (both channels).
            use crate::app::model_preview::next::games::reach::level_frame::SHADOW_MASK_TARGET;
            let (probe_default, _) = draw(&gpu, &mut caches, &with_clear_after(&bare, "shadow mask", SHADOW_MASK_TARGET, [0.2, 1.0, 1.0, 1.0]), &scene.scene, &visible, &view);
            let (probe_zero, _) = draw(&gpu, &mut caches, &with_clear_after(&bare, "shadow mask", SHADOW_MASK_TARGET, [0.0; 4]), &scene.scene, &visible, &view);
            println!("    mask probes: whole mask r 0.2 changes {} px, whole mask 0 changes {} px", differing(&probe_default, &without), differing(&probe_zero, &without));
            let masked = part.materials.iter().filter(|m| m.uniform_names().contains(&"shadow_mask_enabled")).count();
            println!("    alphas {alphas:?}; {masked} of {} materials read shadow_mask_enabled", part.materials.len());
            println!(
                "  caster {object}: {} casters in view (scale {}, fade distance {}), {present} stages naming {listed} instances, draws {} vs {} without, {} without pass, {} missing textures; {changed} px darkened; empty-map control {control} px",
                drawn.casters.len(),
                drawn.fade_scale,
                shadows.shadow[object as usize].fade_distance,
                stats.draws,
                bare_stats.draws,
                stats.parts_without_pass,
                stats.missing_textures
            );
            assert!(control <= 4, "with an empty map the mask must not change the picture ({control} px)");
            if changed > 0 {
                shown += 1;
            }
            if changed > 0
                && shown == 1
                && let Ok(dir) = std::env::var("BABOON_APP_SHOTS")
                && let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with)
            {
                let _ = image.save(std::path::Path::new(&dir).join("level_reach_sword_slayer_shadow.png"));
            }
        }
        assert!(shown > 0, "no caster's shadow changed its own view");
    }

    /// R-L's light gate (20_sword_slayer, 106 screen-space `stli` lights):
    /// for up to 16 lights spread over the list, cameras in and beside its
    /// beam; the frame with stage 10 must differ from the frame without
    /// it, and the control (the same stage at fade 0) must not.
    #[test]
    fn sword_slayer_stli_lights_light_the_level() {
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\20_sword_slayer\\20_sword_slayer") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        let lights = &part.lighting.as_ref().expect("the lighting is composed").lights;
        println!("sword_slayer stli: {:?}, {} drawable, cap {}", lights.counts, lights.lights.len(), lights.max);
        assert!(!lights.lights.is_empty(), "sword_slayer's screen-space lights were not made");
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let mut shown = 0;
        // Lights on a wall or ceiling: a camera behind one sits inside the
        // surface it hangs on (the last run's 0 px). Per light, cameras just
        // inside its beam looking along it, and beside the lit spot (half its
        // far end along the beam) from either side across it.
        for light in lights.lights.iter().step_by((lights.lights.len() / 16).max(1)).take(16) {
            let end = light.attenuation[0].max(0.5);
            let target: [f32; 3] = std::array::from_fn(|i| light.position[i] + light.forward[i] * end * 0.5);
            let inside: [f32; 3] = std::array::from_fn(|i| light.position[i] + light.forward[i] * 0.05);
            let mut cameras = vec![looking(inside, light.forward)];
            for side in [1.0f32, -1.0] {
                let at: [f32; 3] = std::array::from_fn(|i| target[i] + light.up[i] * end * side + light.forward[i] * -0.25 * end);
                cameras.push(looking(at, std::array::from_fn(|i| target[i] - at[i])));
            }
            let mut best = (0, 0);
            for camera in &cameras {
                let (frame, visible, view) = framed(&level, &scene, camera);
                assert!(frame.stages.iter().any(|s| s.name == "reach screen lights"), "a light this near is in range");
                let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
                assert!(stats.errors.is_empty(), "{:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| s.name != "reach screen lights");
                let (without, bare_stats) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
                let (present, listed) = stage_report(&frame, &["reach screen lights"]);
                println!("    camera: {present} light stages naming {listed} quads, draws {} vs {} without, {} without pass, {} missing textures", stats.draws, bare_stats.draws, stats.parts_without_pass, stats.missing_textures);
                let mut dark = frame.clone();
                for stage in dark.stages.iter_mut().filter(|s| s.name == "reach screen lights") {
                    if let Some(own) = stage.view.clone() {
                        let instances = own.visible.as_ref().map_or(Vec::new(), |v| v.instances.iter().map(|&(i, _)| (i, 0.0)).collect());
                        stage.view = Some(Arc::new(crate::app::model_preview::next::stages::StageView { view: own.view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: own.viewport }));
                    }
                }
                let (faded, _) = draw(&gpu, &mut caches, &dark, &scene.scene, &visible, &view);
                let (changed, control) = (differing(&with, &without), differing(&faded, &without));
                assert!(control <= 4, "a light at fade 0 must add nothing ({control} px)");
                if changed >= best.0 {
                    best = (changed, control);
                }
                if changed > 0 {
                    break;
                }
            }
            println!("  light {}/{} (end {end}, frustum {:?}): {} px lit; fade-0 control {} px", light.bsp, light.instance, light.frustum, best.0, best.1);
            if best.0 > 0 {
                shown += 1;
            }
        }
        assert!(shown > 0, "no stli light changed its own view");
    }

    /// R-L's flare gate (35_island: 48 of its one BSP's 76 `stli` instances
    /// name a lens flare; m35's first zone set loads none): for up
    /// to 8 light flares, a camera four units along the light's forward
    /// looking back at it; the frame with stage 16 must differ from the frame
    /// without it, and the control (the flare stages drawing nothing) must
    /// not.
    #[test]
    fn island_stli_flares_draw() {
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\35_island\\35_island") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        let flares = &part.lighting.as_ref().expect("the lighting is composed").flares;
        let from_lights = flares.riding.iter().filter(|r| r.is_some()).count();
        println!("35_island flares: {} sources ({from_lights} on stli lights), {} tags, {} quads", flares.flares.sources.len(), flares.flares.tags.len(), flares.quads());
        assert!(from_lights > 0, "35_island's stli lights carry no flare");
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let names = ["halo3 flare resolve", "halo3 flare draw"];
        let mut shown = 0;
        for (k, source) in flares.flares.sources.iter().enumerate().filter(|(k, _)| flares.riding.get(*k).is_some_and(Option::is_some)).take(8) {
            if let Some(Some(light)) = flares.riding.get(k) {
                println!("  flare {k}: light colour {:?}, flare scale {}", light.colour, light.scale);
            }
            // An omni light's forward is only its instance's −up and may face
            // the wall it hangs on: cameras four units out along it and along
            // the world axes, looking back, until one sees the flare change.
            let f = source.forward;
            let directions = [f, f.map(|c| -c), [0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
            for direction in directions {
            let at: [f32; 3] = std::array::from_fn(|i| source.position[i] + direction[i] * 4.0);
            let camera = looking(at, direction.map(|c| -c));
            let (frame, visible, view) = framed(&level, &scene, &camera);
            let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            let mut bare = frame.clone();
            bare.stages.retain(|s| !names.contains(&s.name));
            let (without, bare_stats) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
            let (empty, _) = draw(&gpu, &mut caches, &emptied(&frame, &names), &scene.scene, &visible, &view);
            let (changed, control) = (differing(&with, &without), differing(&empty, &without));
            let (present, listed) = stage_report(&frame, &names);
            let mut open = frame.clone();
            for stage in open.stages.iter_mut().filter(|s| s.name == "halo3 flare resolve") {
                stage.kind = crate::app::model_preview::next::stages::StageKind::Clear;
                stage.clear = Some(crate::app::model_preview::next::stages::ClearValues { color: Some([1.0; 4]), depth: None, stencil: None });
            }
            let (unoccluded, _) = draw(&gpu, &mut caches, &open, &scene.scene, &visible, &view);
            println!("    occlusion probe (every flare seen whole): {} px", differing(&unoccluded, &without));
            // The resolve against an empty depth (cleared to far right before
            // it): every on-screen patch passes. Px here and none in the real
            // frame means the scene's depth hides the patch; none here either
            // means the resolve itself misreads.
            let resolve_at = frame.stages.iter().position(|s| s.name == "halo3 flare resolve");
            if let Some(at) = resolve_at {
                let mut cleared = frame.clone();
                cleared.stages.insert(
                    at,
                    StageDesc {
                        name: "probe depth clear",
                        kind: crate::app::model_preview::next::stages::StageKind::Clear,
                        targets: crate::app::model_preview::next::stages::TargetSet { color: Vec::new(), depth: Some(crate::app::model_preview::next::stages::TargetRef::Depth), inputs: Vec::new() },
                        clear: Some(crate::app::model_preview::next::stages::ClearValues { color: None, depth: Some(crate::app::model_preview::next::gpu::DEPTH_CLEAR), stencil: None }),
                        ..StageDesc::default()
                    },
                );
                let (far, _) = draw(&gpu, &mut caches, &cleared, &scene.scene, &visible, &view);
                let tag = &flares.flares.tags[source.tag as usize];
                let to_flare = (0..3).map(|c| (source.position[c] - view.position[c]).powi(2)).sum::<f32>().sqrt();
                println!("    empty-depth probe: {} px; radius {:?}, inner share {}, offset {:?}, {to_flare} wu away", differing(&far, &without), tag.radius, tag.inner_share, tag.offset_direction);
            }
            println!("    {present} flare stages naming {listed} quads, draws {} vs {} without, {} without pass, {} missing textures", stats.draws, bare_stats.draws, stats.parts_without_pass, stats.missing_textures);
            println!("  flare {k} ({}) from {direction:?}: {changed} px; empty control {control} px", flares.flares.tags[source.tag as usize].path);
            assert!(control <= 4, "flare stages drawing nothing must change nothing ({control} px)");
            if changed > 0 {
                shown += 1;
                break;
            }
            }
        }
        assert!(shown > 0, "no stli flare changed its own view");
    }

    /// `frame` with its bloom chain replaced by `settings`' (same stages,
    /// other constants).
    fn with_bloom(frame: &FrameDesc, settings: &ReachBloomSettings) -> FrameDesc {
        use crate::app::model_preview::next::games::reach::level_frame::is_bloom_stage;
        let chain = reach_bloom_chain(settings);
        let mut out = frame.clone();
        let at = out.stages.iter().position(|s| is_bloom_stage(s.name)).expect("the frame blooms");
        out.stages.retain(|s| !is_bloom_stage(s.name));
        for (k, stage) in chain.stages.into_iter().enumerate() {
            out.stages.insert(at + k, stage);
        }
        out.shaders.extend(chain.shaders);
        out
    }

    /// Per view: a cluster on palette entry 1 takes its camera effects, one
    /// with no entry and a view in no cluster take theirs; the part hands
    /// the view's exposure on once (the applied stops follow the cluster).
    /// The control: the starting cluster's values when the level view names
    /// none.
    #[test]
    fn camera_fx_follow_the_view_cluster() {
        let at = |stops: f32| CameraFxValues { exposure: crate::app::model_preview::next::games::halo3::camera_fx::Exposure { stops, ..CameraFxValues::default().exposure }, ..CameraFxValues::default() };
        let mut table = ReachViewTable { start: Some(ClusterReference { bsp: 0, cluster: 0 }), outside: at(-1.0), ..ReachViewTable::default() };
        table.by_palette = vec![(None, at(0.5)), (Some(1), at(2.0))];
        table.clusters.insert((0, 0), (None, Some(3)));
        table.clusters.insert((0, 1), (Some(1), None));
        assert_eq!(table.camera_fx(Some(ClusterReference { bsp: 0, cluster: 1 })).stops(), 2.0);
        assert_eq!(table.camera_fx(Some(ClusterReference { bsp: 0, cluster: 0 })).stops(), 0.5);
        assert_eq!(table.camera_fx(None).stops(), -1.0);
        assert_eq!(table.atmosphere(Some(ClusterReference { bsp: 0, cluster: 0 })), Some(3));
        let part = ReachPart {
            objects: Arc::default(),
            materials: Vec::new(),
            cubemap_instances: Vec::new(),
            cubemaps: None,
            shaders: Vec::new(),
            stages: Vec::new(),
            composite: reach_bloomed_composite_stage(&ReachCompositeSettings::default()),
            structure: StructureBuildStats::default(),
            placed: PlacedObjects::default(),
            camera_fx: CameraFxValues::default(),
            lights: 0,
            layers: Vec::new(),
            notes: Vec::new(),
            timings: Vec::new(),
            lighting: None,
            view: Mutex::new(None),
            rain: Vec::new(),
            view_table: table,
            frame_cluster: Mutex::new(None),
            frame_visible: Mutex::new(None),
            frame_clusters: Mutex::new(None),
            skies: Vec::new(),
            applied_stops: Mutex::new(None),
            exposure: Mutex::new(None),
            screen_fog: None,
            planar_fogs: None,
            effect_scenery: Default::default(),
            effect_feeds: Vec::new(),
            collision_heap: None,
            effect_parts: None,
            effect_cheap: None,
            effect_instances: Vec::new(),
            fog_hidden: Default::default(),
            screen_effects: None,
            imposters: None,
            instance_order: None,
            patchy: None,
            flocks: None,
            decorator_stops: Some(Arc::new(AtomicU32::new(0.0f32.to_bits()))),
            decorator_view: None,
            decorator_wind: None,
            rain_feed: None,
            shield_stops: None,
            layer_state: Some(Arc::new(Halo3LevelState::default())),
            ripples: None,
        };
        assert_eq!(part.view_camera_fx().stops(), 0.5, "control: the starting cluster's");
        let decorator_stops = || f32::from_bits(part.decorator_stops.as_ref().unwrap().load(Ordering::Relaxed));
        let layer_stops = || part.layer_state.as_ref().unwrap().view().camera_fx.stops();
        assert_eq!((decorator_stops(), layer_stops()), (0.5, 0.5), "the decorators and the decal/water layers take the view's exposure");
        part.set_frame_cluster(Some(ClusterReference { bsp: 0, cluster: 1 }));
        assert_eq!(part.view_camera_fx().stops(), 2.0);
        assert_eq!(*part.applied_stops.lock().unwrap(), Some(2.0));
        assert_eq!((decorator_stops(), layer_stops()), (2.0, 2.0), "and follow the view's cluster");
        let curve = |frame: &FrameDesc| frame.stages.iter().find(|s| s.name == "reach bloom curve").map(|s| format!("{:?}", s.kind));
        let bright = curve(&part.frame());
        part.set_frame_cluster(None);
        assert_eq!(curve(&part.frame()), bright, "the default palette entries share their bloom");
    }

    /// The planar fog gate (`cex_beaver_creek`: its one zone set loads its
    /// design's two fogs). Per fog, a camera above its surface looking down
    /// at its middle: the frame with the planar fog stage must differ from
    /// the frame without it, and the control (the stage's own instance list
    /// emptied) must not; a camera inside the fog draws it full screen, and
    /// when no camera above showed the fog, cameras inside it looking down
    /// are measured the same way (beaver creek's fogs lie under floors).
    #[test]
    fn beaver_creek_planar_fog_changes_the_picture() {
        let Some((level, scene, gpu)) = load_reach("levels\\dlc\\cex_beaver_creek\\cex_beaver_creek") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        println!("beaver creek: {:?}", part.notes.iter().filter(|n| n.starts_with("planar fog")).collect::<Vec<_>>());
        let fogs = part.planar_fogs.as_ref().expect("beaver creek lists planar fogs");
        assert!(!fogs.fogs.is_empty());
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let names = ["reach planar fog", "reach planar fog full screen"];
        let mut shown = 0;
        for fog in &fogs.fogs {
            let centre: [f32; 3] = std::array::from_fn(|i| fog.vertices.iter().map(|v| v[i]).sum::<f32>() / fog.vertices.len() as f32);
            let n = fog.normal;
            let mut best = 0;
            // One camera: the frame with the fog stages against the frame
            // without them, the control with their instance lists emptied.
            let mut measure = |at: [f32; 3], direction: [f32; 3], what: &str| -> usize {
                let (frame, visible, view) = framed(&level, &scene, &looking(at, direction));
                let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
                assert!(stats.errors.is_empty(), "{:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| !names.contains(&s.name));
                let (without, _) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
                let (empty, _) = draw(&gpu, &mut caches, &emptied(&frame, &names), &scene.scene, &visible, &view);
                let (changed, control) = (differing(&with, &without), differing(&empty, &without));
                let (stages, _) = stage_report(&frame, &names);
                println!("  fog {:?} {what}: {changed} px fogged; empty control {control} px; {stages} fog stages; {} without pass", fog.name, stats.parts_without_pass);
                assert!(control <= 4, "a planar fog stage drawing nothing must change nothing ({control} px)");
                changed
            };
            for height in [6.0f32, 15.0, 30.0] {
                let at: [f32; 3] = std::array::from_fn(|i| centre[i] + n[i] * height + if i == 0 { height } else { 0.0 });
                best = best.max(measure(at, std::array::from_fn(|i| centre[i] - at[i]), &format!("from {height} wu above")));
                if best > 0 {
                    break;
                }
            }
            // Inside the fog, under its surface: its quad full screen
            // (`check_object_against_visible_fogs`). Beaver creek's two fogs
            // fill pits under the bases' floors (the floor at z -0.2 covers
            // each fog's surface at -0.354; the pit's bottom is at -4.64), so
            // no camera above the surface sees them: these cameras look down
            // into the pit from just under the surface.
            let inside: [f32; 3] = std::array::from_fn(|i| centre[i] - n[i] * 0.5);
            if fog.contains(inside, 0.1) {
                let (frame, ..) = framed(&level, &scene, &looking(inside, [1.0, 0.0, 0.0]));
                assert!(frame.stages.iter().any(|s| s.name == "reach planar fog full screen"), "a camera in the fog draws it full screen");
                if best == 0 {
                    for (k, direction) in [[0.3f32, 0.0, -1.0], [-0.3, 0.2, -1.0], [1.0, 0.0, -0.3]].into_iter().enumerate() {
                        best = best.max(measure(inside, direction, &format!("inside, looking down ({k})")));
                        if best > 0 {
                            break;
                        }
                    }
                }
            }
            if best > 0 {
                shown += 1;
            }
        }
        assert!(shown > 0, "no planar fog changed its own view");
    }

    /// The frame's targets sit where the stages point: after Reach's own,
    /// the rig's three, the shadow map, the SSAO's three, the re-render
    /// lights' map, then the patchy surfaces. The control: the re-render
    /// map is not where the SSAO's depth is.
    #[test]
    fn the_lighting_targets_follow_their_refs() {
        use crate::app::model_preview::next::games::reach::patchy::patchy_target_descs;
        let mut targets = frame_targets();
        targets.extend(lighting_targets());
        targets.extend(patchy_target_descs());
        let name = |r: TargetRef| match r {
            TargetRef::Frame(i) => targets.get(i as usize).map(|t| t.name),
            _ => None,
        };
        assert_eq!(name(shadow_map_target()), Some(ShadowTargets::map_desc().name));
        let ssao = ssao_targets();
        let descs = SsaoTargets::descs();
        assert_eq!([name(ssao.low), name(ssao.mask0), name(ssao.mask1)], [Some(descs[0].name), Some(descs[1].name), Some(descs[2].name)]);
        assert_eq!(name(rerender_map_target()), Some(ReachRerenderLights::map_desc().name));
        assert_ne!(rerender_map_target(), ssao.low, "control");
        let patchy = patchy_targets();
        assert_eq!(patchy.buffers.map(name), [Some(patchy_target_descs()[0].name), Some(patchy_target_descs()[1].name)]);
        assert_eq!(targets.len() as u32, match patchy.buffers[1] { TargetRef::Frame(i) => i + 1, _ => 0 });
    }

    /// W6's SSAO and stage 8 on sword_slayer (`global ssao` → a type-2
    /// definition; five casting roots). The SSAO stages leave texels under
    /// 1 in the mask's red and change the picture; the control, their own
    /// visible sets emptied, equals the frame without them. Stage 8 (the
    /// mask onto the single-pass output) changes the picture from the start
    /// or a decorator block's camera; its control, the mask cleared white
    /// right before it, changes nothing.
    #[test]
    fn sword_slayer_ssao_and_stage_eight_change_the_picture() {
        use crate::app::model_preview::next::games::reach::level_frame::SHADOW_MASK_TARGET;
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\20_sword_slayer\\20_sword_slayer") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        println!("sword_slayer: {:?}", part.notes.iter().filter(|n| n.starts_with("ssao") || n.starts_with("shadows") || n.starts_with("stli")).collect::<Vec<_>>());
        let shadows = &part.lighting.as_ref().expect("the lighting is composed").shadows;
        assert!(shadows.ssao.is_some(), "sword_slayer's global ssao builds the ported type");
        assert!(shadows.single_pass_apply);
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let names = ["reach ssao downsample", "reach ssao mask generate", "reach ssao mask max", "reach ssao stamp", "reach ssao hdao"];
        let (frame, visible, view) = framed(&level, &scene, &starting_camera(&scene.scene));
        let (present, _) = stage_report(&frame, &names);
        assert_eq!(present, 5, "the five SSAO stages are in the frame");
        // The SSAO alone into the mask: no caster stages.
        let mut only_ssao = frame;
        only_ssao.stages.retain(|s| s.name != "reach shadow generate" && s.name != "reach shadow apply");
        let (with, stats) = draw(&gpu, &mut caches, &only_ssao, &scene.scene, &visible, &view);
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        let (darkened, darkest) = mask_texels(&gpu, &mut caches, &only_ssao);
        let mut bare = only_ssao.clone();
        bare.stages.retain(|s| !names.contains(&s.name));
        let (without, _) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
        let (bare_mask, _) = mask_texels(&gpu, &mut caches, &bare);
        let (empty, _) = draw(&gpu, &mut caches, &emptied(&only_ssao, &names), &scene.scene, &visible, &view);
        let (changed, control) = (differing(&with, &without), differing(&empty, &without));
        println!("  ssao: {darkened} mask texels under 1 (darkest r {darkest}; {bare_mask} without it); {changed} px changed; emptied control {control} px");
        assert!(darkened > 0, "the SSAO wrote nothing into the mask");
        assert!(changed > (SIZE[0] * SIZE[1] / 200) as usize, "the SSAO's picture control agrees: {changed} px");
        assert!(control <= 4, "SSAO stages drawing nothing must change nothing ({control} px)");
        // Stage 8: from the start, then from decorator blocks' cameras.
        let mut cameras = vec![starting_camera(&scene.scene)];
        cameras.extend(tagged(&scene, DrawableTags::DECORATOR, 4).iter().map(|own| super::super::scene_build::aim_at_bounds(&group_bounds(&scene, own))));
        let mut shown = 0;
        for camera in &cameras {
            let (frame, visible, view) = framed(&level, &scene, camera);
            if !frame.stages.iter().any(|s| s.name == "reach mask onto single pass") {
                println!("  stage 8: not in this view's frame (nothing wrote the mask)");
                continue;
            }
            let (with, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
            let mut bare = frame.clone();
            bare.stages.retain(|s| s.name != "reach mask onto single pass");
            let (without, _) = draw(&gpu, &mut caches, &bare, &scene.scene, &visible, &view);
            // The control: a white mask right before stage 8 (inserted after
            // the last stage-7 stage) multiplies by 1.
            let before = frame.stages.iter().position(|s| s.name == "reach mask onto single pass").expect("present");
            let last_mask = frame.stages[before - 1].name;
            let white = with_clear_after(&frame, last_mask, SHADOW_MASK_TARGET, [1.0; 4]);
            let mut white_bare = white.clone();
            white_bare.stages.retain(|s| s.name != "reach mask onto single pass");
            let (white_with, _) = draw(&gpu, &mut caches, &white, &scene.scene, &visible, &view);
            let (white_without, _) = draw(&gpu, &mut caches, &white_bare, &scene.scene, &visible, &view);
            let (changed, control) = (differing(&with, &without), differing(&white_with, &white_without));
            println!("  stage 8 from {:?}: {changed} px; white-mask control {control} px", camera.position);
            assert!(control <= 4, "stage 8 over a white mask must change nothing ({control} px)");
            if changed > 0 {
                shown += 1;
                break;
            }
        }
        assert!(shown > 0, "stage 8 changed no view's single-pass output");
    }

    /// The patchy fog (explicit 56) on a level whose one atmosphere setting
    /// has it (`cex_beaver_creek`: density 0.5; else `35_island`): from the
    /// start camera, and lower cameras where the eye's height attenuation
    /// stops it, the frame with the fog (its prepass stage, and its apply in
    /// the sorted transparents from the frame's visible set) must differ
    /// from the frame without it; the control (the prepass kept, the fog
    /// out of the visible set) must not.
    #[test]
    fn patchy_fog_changes_the_picture() {
        let mut shown = 0;
        let mut tried = 0;
        for scenario in ["levels\\dlc\\cex_beaver_creek\\cex_beaver_creek", "levels\\multi\\35_island\\35_island"] {
            let Some((level, scene, gpu)) = load_reach(scenario) else { continue };
            tried += 1;
            let part = scene.reach.as_ref().expect("a Reach part");
            println!("{scenario}: {:?}", part.notes.iter().filter(|n| n.starts_with("patchy")).collect::<Vec<_>>());
            let patchy = part.patchy.as_ref().expect("the level's atmosphere has patchy fog and its globals a fog bitmap");
            let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
            let names = ["reach patchy fog prepass"];
            let start = starting_camera(&scene.scene);
            let mut cameras = vec![start];
            for drop in [10.0f32, 30.0, 60.0] {
                let mut lower = start;
                lower.position.z -= drop;
                cameras.push(lower);
            }
            // The starting camera frames the whole structure, far above the
            // fog's heights (35_island: 2373 wu, the attenuation stops it
            // past ~226). Cameras over the structure at the fog's own
            // heights: its full height (+ the reference plane) and above,
            // looking across the level toward its centre.
            let fog = patchy.state.patchy_at([start.position.x, start.position.y, start.position.z]);
            let full = fog.full_intensity_height + fog.reference_plane_height;
            let structure = scene
                .scene
                .instances
                .iter()
                .filter(|i| i.tags.intersects(DrawableTags::STRUCTURE) && !i.tags.intersects(DrawableTags::SKY))
                .map(|i| scene.scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform))
                .fold(Aabb::EMPTY, Aabb::union);
            if !structure.is_empty() {
                let centre = structure.center();
                let half: [f32; 2] = std::array::from_fn(|k| (structure.max[k] - structure.min[k]) * 0.25);
                for (dx, dy) in [(0.0f32, 0.0f32), (-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    for above in [2.0f32, 10.0, 30.0] {
                        let at = [centre[0] + dx * half[0], centre[1] + dy * half[1], full + above];
                        let toward = if dx == 0.0 && dy == 0.0 { [1.0, 0.0, -0.2] } else { [centre[0] - at[0], centre[1] - at[1], -0.2 * half[0].max(half[1])] };
                        cameras.push(looking(at, toward));
                    }
                }
            }
            println!("  fog full height {full}; {} cameras", cameras.len());
            for camera in &cameras {
                let (frame, visible, view) = framed(&level, &scene, camera);
                println!("  camera {:?}: patchy at the eye {:?}", camera.position, patchy.state.patchy_at(view.position));
                if !frame.stages.iter().any(|s| s.name == "reach patchy fog prepass") {
                    println!("    no patchy stage from here (attenuated or no patchy atmosphere)");
                    continue;
                }
                let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
                assert!(stats.errors.is_empty(), "{:?}", stats.errors);
                assert!(visible.instances.iter().any(|&(i, _)| i == patchy.instance), "the fog is in the frame's visible set");
                let mut unfogged = visible.clone();
                unfogged.instances.retain(|&(i, _)| i != patchy.instance);
                let mut bare = frame.clone();
                bare.stages.retain(|s| !names.contains(&s.name));
                let (without, _) = draw(&gpu, &mut caches, &bare, &scene.scene, &unfogged, &view);
                let (empty, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &unfogged, &view);
                let (changed, control) = (differing(&with, &without), differing(&empty, &without));
                println!("    {changed} px fogged; emptied control {control} px");
                assert!(control <= 4, "a patchy apply drawing nothing must change nothing ({control} px)");
                // A few hundred pixels: a lone pixel (the start camera's, far
                // above the fog's heights) is not the fog shown.
                if changed >= 200 {
                    shown += 1;
                    if let Ok(dir) = std::env::var("BABOON_APP_SHOTS")
                        && let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with)
                    {
                        let _ = image.save(std::path::Path::new(&dir).join("level_reach_patchy_fog.png"));
                    }
                    break;
                }
            }
            if shown > 0 {
                break;
            }
        }
        if tried > 0 {
            assert!(shown > 0, "no patchy fog changed the picture");
        }
    }

    /// Reach flocks (W4's placement): 52_ivory_tower places its flocks as
    /// creatures, as many boids as the engine's rules give (computed here
    /// from the tag), each with a model; from cameras at boids the picture
    /// with them differs from the picture without them; the control (the
    /// same frame drawn twice) does not.
    #[test]
    fn ivory_tower_flocks_are_placed_and_drawn() {
        use crate::app::model_preview::next::effects::flocks::flock_instances_read;
        use blam_sim::tag_files::TagProvider;
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\52_ivory_tower\\52_ivory_tower") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        let flocks = part.flocks.as_ref().expect("composing reads the flocks");
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let mut provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &crate::core::bundled::locate_definitions_root());
        let tag = provider.read_tag("scenario", &level.scenario.path).expect("the scenario reads");
        let instances = flock_instances_read(&tag.root());
        let expected: usize = instances
            .iter()
            .filter(|f| f.has_definition && f.creature.is_some() && !f.not_initially_created && !f.sources.is_empty() && f.bsp.is_some_and(|b| level.active.contains(b)))
            .map(|f| usize::try_from(f.boid_count.1).unwrap_or(0))
            .sum();
        println!("52_ivory_tower flocks: {} read, placement {flocks:?}, expected {expected} boids", instances.len());
        assert!(expected > 0, "52_ivory_tower places flocks");
        assert_eq!(flocks.objects as usize, expected);
        assert_eq!(flocks.drawn, flocks.objects, "every boid creature has a model");
        let boids: Vec<PickId> = (flocks.first_object..flocks.first_object + flocks.objects).map(PickId::object).collect();
        let groups: Vec<Vec<u32>> = boids
            .iter()
            .step_by(4)
            .take(5)
            .map(|pick| (0..scene.scene.instances.len() as u32).filter(|&i| scene.scene.instances[i as usize].pick == *pick).collect::<Vec<u32>>())
            .filter(|g| !g.is_empty())
            .collect();
        assert!(!groups.is_empty(), "the boids' meshes are in the scene");
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let (frame, visible, view) = framed(&level, &scene, &starting_camera(&scene.scene));
        let (a, a_stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
        let (b, b_stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
        let twice = differing(&a, &b);
        println!(
            "  the same frame twice: {twice} px differ (draws {} / {}, waiting {} / {}, pending {} / {}, missing textures {} / {})",
            a_stats.draws, b_stats.draws, a_stats.draws_waiting, b_stats.draws_waiting, a_stats.pipelines_pending, b_stats.pipelines_pending, a_stats.missing_textures, b_stats.missing_textures
        );
        assert!(twice <= 4, "control: the same frame twice ({twice} px)");
        let shown = own_views_change(&level, &scene, &gpu, &mut caches, &groups, "boid");
        assert!(shown > 0, "no boid changed its own view");
    }

    #[test]
    fn forge_halo_composes_through_reachs_frame() {
        reach_level_gate("levels\\multi\\forge_halo\\forge_halo", true, true, false, false, true, true);
    }

    /// R-W's water gate: forge_halo's water parts draw through Reach's own
    /// water passes (the entry answered, its block holding Reach's
    /// `k_ps_texcoord_to_world_matrix`; the control: Halo 3's
    /// `static_per_vertex` entry is not answered), and from a camera framing
    /// a part: leaving the part out must change the picture (the must-fail
    /// control: water that draws nothing agrees), and the frame without its
    /// scene copy must too (the water refracts the copy; forge_halo's
    /// methods are `refraction dynamic`).
    #[test]
    fn forge_halo_water_draws_its_own_passes_over_the_scene_copy() {
        use crate::app::model_preview::next::games::reach::water::REACH_WATER_ENTRY;
        use crate::app::model_preview::next::scene::VertexKind;
        let Some((level, scene, gpu)) = load_reach("levels\\multi\\forge_halo\\forge_halo") else { return };
        let part = scene.reach.as_ref().expect("a Reach part");
        for note in part.notes.iter().filter(|n| n.starts_with("water") || n.starts_with("reach water") || n.starts_with("layers")) {
            println!("  note: {note}");
        }
        // The water parts: the underwater fog's quad (tagged water and sky,
        // its pass answering only under water) is not one.
        let waters: Vec<u32> = scene
            .scene
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tags.intersects(DrawableTags::WATER) && !i.tags.intersects(DrawableTags::SKY))
            .map(|(i, _)| i as u32)
            .collect();
        let fog_quads = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::WATER) && i.tags.intersects(DrawableTags::SKY)).count();
        println!("forge_halo: {} water instances, {fog_quads} underwater fog quads", waters.len());
        assert!(!waters.is_empty(), "forge_halo's water did not compose");
        for &i in &waters {
            let instance = &scene.scene.instances[i as usize];
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            let passes = &scene.scene.materials[desc.parts[0].material.0 as usize].passes;
            let pass = passes.pass(REACH_WATER_ENTRY, VertexKind::World).expect("a Reach water pass");
            let members: Vec<&str> = pass.interface.as_ref().and_then(|i| i.block.as_ref()).map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
            assert!(members.contains(&"k_ps_texcoord_to_world_matrix"), "instance {i}: not Reach's water block: {members:?}");
            assert!(passes.pass(crate::app::model_preview::next::games::halo3::water::WATER_ENTRY, VertexKind::World).is_none(), "the control: Halo 3's entry");
        }
        let frame = part.frame();
        // Without the copy: the copy target cleared to a colour no scene
        // shows. Only leaving the copy out is no control: frame targets
        // live on between frames, so the target would still hold the last
        // frame's copy (the same view's lit scene) and agree by construction.
        let without_copy = {
            use crate::app::model_preview::next::games::reach::level_frame::SCENE_COPY_TARGET;
            use crate::app::model_preview::next::stages::desc::{ClearValues, StageKind, TargetSet};
            let mut stages = frame.stages.clone();
            let at = stages.iter().position(|s| s.name == "reach water scene copy").expect("one scene copy stage");
            stages[at] = StageDesc {
                name: "reach water scene copy cleared",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![SCENE_COPY_TARGET], depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([8.0, 0.0, 8.0, 1.0]), depth: None, stencil: None }),
                ..StageDesc::default()
            };
            FrameDesc { stages, ..frame.clone() }
        };
        assert_eq!(without_copy.stages.iter().filter(|s| s.name == "reach water scene copy").count(), 0, "one scene copy stage");
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let (mut shown, mut refracted) = (0usize, 0usize);
        for &i in waters.iter().take(6) {
            let camera = super::super::scene_build::aim_at_bounds(&group_bounds(&scene, &[i]));
            let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let culled = super::super::debug_frame::visible_level(&level, &scene, &camera, SIZE, true, &mut state).visible;
            let in_set = culled.instances.iter().any(|(k, _)| *k == i);
            let view = camera.view(SIZE);
            let (with, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &culled, &view);
            assert_eq!(stats.pipelines_failed, 0, "water pipelines failed: {:?}", stats.errors);
            let rest = VisibleSet { instances: culled.instances.iter().copied().filter(|(k, _)| *k != i).collect(), objects: culled.objects.clone() };
            let (bare, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &rest, &view);
            let (uncopied, _) = draw(&gpu, &mut caches, &without_copy, &scene.scene, &culled, &view);
            let (water, copy) = (differing(&with, &bare), differing(&with, &uncopied));
            println!("  water {i}: in the culled set {in_set}, {} draws, {} without pass; {water} px without it, {copy} px without the scene copy, errors {:?}", stats.draws, stats.parts_without_pass, stats.errors.iter().take(3).collect::<Vec<_>>());
            shown = shown.max(water);
            refracted = refracted.max(copy);
        }
        assert!(shown > 0, "no water part changed its own view: the control agrees");
        assert!(refracted > 0, "the water refracts nothing: without the scene copy the picture is the same");
    }

    #[test]
    fn m35_composes_through_reachs_frame() {
        reach_level_gate("levels\\solo\\m35\\m35", true, false, true, true, false, false);
    }

    #[test]
    fn sword_slayer_composes_through_reachs_frame() {
        reach_level_gate("levels\\multi\\20_sword_slayer\\20_sword_slayer", false, false, false, false, false, false);
    }
    /// Reach's specular rule (`reach_decal_specular_writes`): a `modulate`
    /// decal whose multiplier is 1 writes colour alone, one below 1 (and
    /// one truncating below 255) still writes the mask, a `leave` decal
    /// never. Control: Halo 3's rule, the option alone, has all three
    /// `modulate` decals write it.
    #[test]
    fn a_reach_decal_with_multiplier_one_leaves_the_specular_mask() {
        use blam_sim::structures::structure_runtime_decals::{DecalDefinition, DecalSystemDefinition};
        let decal = |modulate: bool, multiplier: f32| DecalDefinition { specular_modulate: modulate, specular_multiplier: multiplier, ..DecalDefinition::default() };
        let system = DecalSystemDefinition { decals: vec![decal(true, 1.0), decal(true, 0.5), decal(true, 0.999), decal(false, 0.5)], ..DecalSystemDefinition::default() };
        let mut systems = RuntimeDecalInputs::default();
        systems.systems.insert("scorch".to_owned(), system);
        let halo3: Vec<bool> = systems.systems["scorch"].decals.iter().map(|d| d.specular_modulate).collect();
        assert_eq!(halo3, [true, true, true, false], "control: the option alone");
        reach_decal_specular_writes(&mut systems);
        let reach: Vec<bool> = systems.systems["scorch"].decals.iter().map(|d| d.specular_modulate).collect();
        assert_eq!(reach, [false, true, true, false]);
    }

    /// CAVE-SUN: a structure draw reads its BSP's sky, MCC Reach's
    /// `(u8)(default sky | 0xFFBEEF00) % sky count` (Sapien
    /// `render_cluster_mesh_part` 0x140B65910, `0x140B7BD50`): ff45_corvette's
    /// BSPs name no default sky (−1), so they read sky 255 % 8 = 7
    /// (`sky_corvette_nosun`), not sky 0, which the structure read before.
    /// The controls: m50's BSPs name their sky (0, 1 for BSP 12) and read it; forge_halo's one
    /// sky is sky 0 whatever the BSP.
    #[test]
    fn reach_structure_reads_its_bsps_default_sky() {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let definitions = crate::core::bundled::locate_definitions_root();
        let load = |scenario: &str| -> Option<Level> {
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
                return None;
            }
            let mut provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &definitions);
            Some(level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}")))
        };
        let Some(corvette) = load("levels\\firefight\\ff45_corvette\\ff45_corvette") else { return };
        assert_eq!(corvette.scenario.skies.len(), 8);
        assert!(!corvette.bsps.is_empty(), "ff45_corvette loads a BSP");
        for bsp in &corvette.bsps {
            let reference = &corvette.scenario.bsps[usize::from(bsp.index)];
            assert_eq!(reference.default_sky, None, "ff45_corvette's BSP {} names no sky", bsp.index);
            assert_eq!(structure_sky_index(&corvette, bsp.index), Some(7), "BSP {}: 255 % 8", bsp.index);
        }
        let seventh = corvette.scenario.skies[7].sky.as_ref().map(|r| r.path.to_ascii_lowercase()).unwrap_or_default();
        assert!(seventh.ends_with("sky_corvette_nosun"), "{seventh}");
        let Some(m50) = load("levels\\solo\\m50\\m50") else { return };
        assert!(m50.scenario.skies.len() > 1 && !m50.bsps.is_empty());
        for bsp in &m50.bsps {
            // m50 names each BSP's sky (0, and 1 for BSP 12): it reads that sky.
            let named = m50.scenario.bsps[usize::from(bsp.index)].default_sky.expect("m50 names a sky");
            assert_eq!(structure_sky_index(&m50, bsp.index), Some(usize::from(named)), "control: m50 BSP {} names sky {named}", bsp.index);
        }
        let Some(forge) = load("levels\\multi\\forge_halo\\forge_halo") else { return };
        for bsp in &forge.bsps {
            assert_eq!(structure_sky_index(&forge, bsp.index), Some(0), "control: forge_halo's one sky");
        }
    }

    /// REACH-LM: the light a forge_halo structure draw reads is the sky
    /// render model's sun as it is, times the weather (MCC Reach
    /// `set_lightmap_analytical_light_by_id` on the sky's id), and the
    /// structure's bindings name it. The control: the sky's object light
    /// (`sky_light`, the object rule's blend toward the vMF lobes) is
    /// another colour, the blue sun the structure read before.
    #[test]
    fn forge_halo_structure_reads_the_skys_raw_sun() {
        let scenario = "levels\\multi\\forge_halo\\forge_halo";
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let assembly = reach_level_assembly(&level, &mut provider);
        let (direction, colour) = assembly.skies.first().and_then(|s| s.sun).expect("forge_halo's sky has a sun");
        let weather = 0.5;
        let object = sky_light(&assembly);
        let structure = structure_sky_light(&assembly, 0, &object, weather);
        println!("sun {direction:?} {colour:?}; structure {:?} {:?}; object {:?} {:?}", structure.direction, structure.intensity, object.direction, object.intensity);
        assert_eq!(structure.direction, direction, "the sun's own direction");
        assert_eq!(structure.intensity, colour.map(|c| c * weather), "the sun's colour times the weather");
        assert_eq!(structure.dual_vmf, object.dual_vmf, "the sky's vMF kept");
        let unscaled = structure_sky_light(&assembly, 0, &object, 1.0);
        assert!(
            (0..3).any(|c| (object.intensity[c] - unscaled.intensity[c]).abs() > 1e-3),
            "control: the object rule blends the sun ({:?} against {:?})",
            object.intensity,
            unscaled.intensity
        );
    }
}
