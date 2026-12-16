//! A Halo CE level composed for the level view, on the load's worker, from
//! the level and CE-E's assembly (`halo1_level_assembly`), as
//! `halo3_compose` composes Halo 3's. Owned by LV-C.
//!
//! The scene, in `render_window`'s order (MCC `0x827110`, 1-ce §1.2;
//! `games::halo_ce::structure::ce_level_frame`):
//!
//! - the sky the camera's cluster sees (pass 1), drawn by the view's own
//!   stage at the camera, scaled 1/1024, depth test off
//!   (`games::halo_ce::level_objects`);
//! - placed objects (pass 3), each model meshed once, lit by the engine's
//!   `render_lighting` for the object, their transparent parts in the
//!   shared sort;
//! - the structure: lightmaps (5), the diffuse multiply (10), the
//!   submitted transparents (14) and the fog pass (15), its transparent
//!   materials sorted from their stored `centroid`s and in their shader's
//!   slot (`draw before water`, water, the rest: 18, 21);
//! - the runtime decals by layer (9, 11, 19; `games::halo_ce::decals`);
//! - cleared to the view's atmospheric fog colour, which the level view's
//!   camera sets each frame ([`CePart::update`]), as it sets the fog every
//!   fogged pass reads.
//!
//! - detail objects (20) in the camera's cell window
//!   (`games::halo_ce::detail_objects`), FX's Halo CE weather layer for the
//!   camera's palette entry (queued with the sorted transparents, 21), and
//!   the objects' per-object fog constants under the "ComplexFog" technique
//!   (3-ce §A.2.5).
//!
//! - the reflection lightmap mask, the cube-map reflections and, with a
//!   mirror in view, the mirror reflections (13) and type-2 glass's mirror
//!   sampling;
//! - the fog screen (22, `games::halo_ce::fog_screen`) when the camera's
//!   eye is inside a planar fog with screen layers, and the lens flares
//!   (23, `games::halo_ce::flares`) of the visible sky's lights and the
//!   structure's markers, both last and both only in the main view (the
//!   game draws neither into the mirror target).
//!
//! - object shadows (7, `games::halo_ce::shadows`): per caster seen this
//!   frame, its 128² map from a mirror of its object, the blur, then the
//!   structure triangles in its box darkened; and the dynamic lights'
//!   diffuse pass (8, `games::halo_ce::dynamic_lights`): the structure
//!   triangles in each object-attached dynamic light's sphere, added; both
//!   between the lightmaps (5) and the decal layers 2–3 (9), in the main
//!   view and the mirror's (W10b); the dynamic lights' specular pass (12,
//!   `games::halo_ce::specular_lights`): the same lights' specular
//!   environments in their sphere at twice the radius, after decal layers
//!   primary and secondary, before the reflection mask (G-CE). Objects run
//!   their functions on the scene clock, draw their `modifier shader` over every part and take the two
//!   dynamic lights that reach them (`games::halo_ce::level_objects`).
//!
//! The colour-correction blit (`_rasterizer_windows_end` MCC `0x83F9B0`,
//! 1-ce §7) is the identity unless `scenario.flags` sets `color correction`,
//! which no kit scenario does: it is left out, and a level that sets it is
//! noted. A mirror in view renders the frame again from the mirrored camera
//! into the mirror target, sampled by `dynamic mirror` environments' pass
//! 13. The sun glow follows the flares (`rasterizer_lens_flares_draw` →
//! `sub_850360`, `games::halo_ce::sun_glow`: per `sun` flare drawn, its
//! mask against the depth, the copies into the 64² targets 6 and 7, four
//! blurs and sixteen quads added), and an animated sky's overlays run on
//! the scene clock (`games::halo_ce::sky_animation`) (G-CE2). Not composed
//! yet: attachments other than lights (effects and particle systems come
//! through W11's effect scenery).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::Halo1LevelAssembly;
use blam_sim::scenario::scenario_zone_state::Level;

use blam_render::render::render_structure::InstanceOrigin;
use blam_render::render::render_structure::LevelScene;
use blam_render::render::render_structure::MeshOrigin;
use blam_render::render::render_structure::Timings;
use blam_render::render::render_structure::build_level_scene;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::LevelSource;
use crate::app::model_preview::next::games::halo_ce::decals::{PlacedDecals, ce_place_decals};
use crate::app::model_preview::next::games::halo_ce::level_objects::{CeLevelObjects, CeObjectBuilder, ce_place_level_objects};
use crate::app::model_preview::next::games::halo_ce::level_view::CeLevelView;
use crate::app::model_preview::next::games::halo_ce::structure::{CeLevelPart, CeStructureBuilder, ce_bsp_structure, ce_level_frame, ce_sky_stage};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::render_methods::render_method_submit::skinned_layout;
use crate::app::model_preview::next::games::halo_ce::materials::{DECAL, OPAQUE, TRANSPARENT};
use crate::app::model_preview::next::games::halo_ce::structure::{DIFFUSE, IMMEDIATE, LIGHTMAP, MIRROR_GLASS, TRANSPARENT_WATER, structure_layout};
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render::render_debug_structure::material_colour;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::FrameDesc;
use blam_render::render::render_plain::PlainMaterial;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::StageDesc;
use blam_sim::render::render_view::{Mat4, look_along};
use blam_sim::math::bounds::normalize;
use crate::app::model_preview::next::games::halo_ce::structure::{CeStructureMaterial, MIRROR_COLOR, MIRROR_DEPTH, ce_mirror_glass_stage, ce_mirror_reflection_stage, mirror_targets};
use blam_sim::scenario::scenario_level_assembly_halo1::halo1_render_camera_mirror;
use blam_render::effects::effects::particle_stage;
use blam_render::effects::weather_particle_systems_halo1::CeWeatherLayer;
use crate::app::model_preview::next::games::halo_ce::detail_objects::{CeDetailObjects, ce_detail_stage, ce_place_detail_objects};
use crate::app::model_preview::next::games::halo_ce::level_view::CeViewValues;
use crate::app::model_preview::next::games::halo_ce::flares::{CeFlares, ce_flare_stage, ce_place_flares};
use crate::app::model_preview::next::games::halo_ce::fog_screen::{PlacedFogScreen, ce_fog_screen_stage, ce_place_fog_screen};
use crate::app::model_preview::next::games::halo_ce::dynamic_lights::{CeLightReceivers, LIGHT_DIFFUSE, LIGHT_RECEIVER, ce_place_light_receivers};
use crate::app::model_preview::next::games::halo_ce::shadows::{CeShadows, casts_in, ce_place_shadows, ce_shadow_stages};
use crate::app::model_preview::next::games::halo_ce::specular_lights::{CeSpecularReceivers, LIGHT_SPECULAR, ce_place_specular_receivers};
use crate::app::model_preview::next::games::halo_ce::sun_glow::{CeSunGlow, ce_place_sun_glow, ce_sun_glow_stages};
use blam_render::render::render_visibility::VisibleSet;
use crate::app::model_preview::load::TagReader;
use blam_sim::structures::structure_bsp_constants::ClusterReference;

/// The pick kind of a decal batch's instances.
pub const DECAL_PICK_KIND: u8 = 8;

/// Layer names, by `InstanceOrigin::Layer::layer`.
pub const CE_LAYERS: [&str; 10] =
    ["objects and skies", "decals", "weather", "detail objects", "fog screen", "lens flares", "effect scenery", "object shadows", "dynamic lights", "specular lights"];

/// What the Halo CE frame adds to a level's scene.
pub struct CePart {
    /// The per-view state every fogged material and the frame read.
    pub view: Arc<CeLevelView>,
    /// Built environments (each with lightmap, diffuse and fog passes).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub environments: usize,
    /// Transparent structure pass materials.
    #[allow(dead_code)]
    pub transparent_passes: usize,
    /// Structure instances (`0..structure_instances` of the scene).
    #[allow(dead_code)]
    pub structure_instances: u32,
    pub objects: CeLevelObjects,
    #[allow(dead_code)]
    pub decals: PlacedDecals,
    pub details: CeDetailObjects,
    /// One weather layer per (BSP slot, weather palette entry) with a
    /// system, each with its own population (FX's `CeWeatherLayer`).
    pub weather: Vec<CeWeatherLayer>,
    /// Effect scenery's particle parts (W11), drawn by their own stage.
    pub effect_scenery: Vec<(u32, f32)>,
    /// Their sets, run on the level clock (`debug_frame::advance_level`).
    pub effect_scenery_feed: Option<Arc<blam_render::effects::effect_scenery_halo1::CeSceneryFeed>>,
    /// The fog screen's material and quad (pass 22); `None` without a kit.
    pub fog_screen: Option<PlacedFogScreen>,
    /// The sky lights' and structure markers' lens flares (pass 23).
    pub flares: CeFlares,
    /// The `sun` flares' glows, drawn after the flares (`sub_850360`).
    pub sun_glow: CeSunGlow,
    /// The object shadows' casters (pass 7).
    pub shadows: CeShadows,
    /// The dynamic lights' structure receivers (pass 8).
    pub(in crate::app::model_preview) lights: CeLightReceivers,
    /// The dynamic lights' specular receivers (pass 12).
    pub(in crate::app::model_preview) specular: CeSpecularReceivers,
    /// The scene's instance count (a mirror view draws every one).
    pub instance_count: u32,
    /// The opaque environments as built (the mirror gate's probes read
    /// their passes).
    #[allow(dead_code)]
    pub structure_materials: Vec<Arc<CeStructureMaterial>>,
    /// What was left out, and why.
    #[allow(dead_code)]
    pub notes: Vec<String>,
    /// Wall time per step.
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

impl CePart {
    /// The level frame of the last view: cleared to its atmospheric fog
    /// colour, with the sky stage when the camera's cluster sees a sky that
    /// built.
    pub fn frame(&self) -> FrameDesc {
        let mut frame = ce_level_frame(self.view.clear_color());
        let Some(values) = self.view.values() else { return frame };
        if let Some(sky) = self.view.visible_sky()
            && let Some((_, instances)) = self.objects.skies.iter().find(|(index, _)| *index == sky)
        {
            frame.stages.insert(1, ce_sky_stage(values.view, instances));
        }
        // Detail objects (pass 20): after decal layer water, before the
        // other transparents; the cells around the camera.
        let cells = self.details.visible(values.view.position);
        if !cells.is_empty() {
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            frame.stages.insert(at, ce_detail_stage(values.view, cells));
        }
        // Weather: the game queues its sprites (`build_sprite`) into the
        // sorted transparents (pass 21, 3-ce §D.1), where, around the
        // camera, they sort among the nearest; FX's particle stage draws
        // them as a stage of their own, right after the sorted
        // transparents.
        if let Some(layer) = self.weather_for(&values) {
            let mut stage = particle_stage(TargetRef::Ldr, TargetRef::Depth);
            stage.name = "weather";
            stage.view = Some(Arc::new(StageView { view: values.view, visible: Some(VisibleSet { instances: layer.instances(), objects: Vec::new() }), viewport: None }));
            let at = frame.stages.iter().position(|s| s.name == "transparents").map_or(frame.stages.len(), |t| t + 1);
            frame.stages.insert(at, stage);
        }
        // Effect scenery (W11): its sprites sort among the transparents (pass
        // 21), drawn as a stage of their own right after them, as the
        // weather is; its own visible set (the weather's parts carry the
        // particle tag too).
        if !self.effect_scenery.is_empty() {
            let mut stage = particle_stage(TargetRef::Ldr, TargetRef::Depth);
            stage.name = "effect scenery";
            stage.view = Some(Arc::new(StageView { view: values.view, visible: Some(VisibleSet { instances: self.effect_scenery.clone(), objects: Vec::new() }), viewport: None }));
            let at = frame.stages.iter().position(|s| s.name == "transparents").map_or(frame.stages.len(), |t| t + 1);
            frame.stages.insert(at, stage);
        }
        // Object shadows (7) and the dynamic lights' diffuse pass (8), after
        // the structure's lightmaps: per caster seen this frame its map, the
        // blur and its receivers; then every light's receivers, added.
        let mut lit = Vec::new();
        if let Some(blur) = &self.shadows.blur {
            let rendered = self.view.rendered_objects();
            for caster in self.shadows.casters.iter().filter(|caster| casts_in(caster, &values.view, rendered.as_deref())) {
                lit.extend(ce_shadow_stages(caster, &values.view, blur));
            }
            if !lit.is_empty() {
                frame.shaders.push(blur.clone());
            }
        }
        if !self.lights.instances.is_empty() {
            lit.push(ce_light_stage(values.view, &self.lights.instances));
        }
        if !lit.is_empty() {
            let at = frame.stages.iter().position(|s| s.name == "structure lightmaps").map_or(frame.stages.len(), |t| t + 1);
            for (k, stage) in lit.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        // The dynamic lights' specular pass (12): after the diffuse texture
        // (10) and decal layers primary and secondary (11), whose alpha it
        // blends by, before the reflections (13) and their mask.
        if !self.specular.instances.is_empty() {
            let at = frame.stages.iter().position(|s| s.name == "reflection mask").unwrap_or(frame.stages.len());
            frame.stages.insert(at, ce_specular_stage(values.view, &self.specular.instances));
        }
        // A mirror in view (`render_player_frame` MCC `0x826C30`, 3-ce
        // §D.5): the whole frame first from the mirrored camera into the
        // mirror target pair (no weather, no frame copy, no mirror pass of
        // its own), then the reflection pass in the main view after decal
        // layers primary and secondary.
        if let Some(plane) = visible_mirror(&self.view.assembly, &values.view) {
            let mirrored = mirror_view(&values.view, plane);
            let all = VisibleSet { instances: (0..self.instance_count).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
            let mirror_stages: Vec<StageDesc> = frame
                .stages
                .iter()
                .filter(|stage| !matches!(stage.kind, StageKind::Copy { .. }) && stage.name != "weather")
                .map(|stage| {
                    let mut copy = stage.clone();
                    copy.name = "mirror view";
                    // A stage drawing only into targets of its own (the
                    // shadow map and its blur) keeps its view and targets:
                    // the mirrored camera's receivers read that map.
                    let main_view = copy.targets.color.contains(&TargetRef::Ldr) || copy.targets.depth == Some(TargetRef::Depth);
                    if !main_view {
                        return copy;
                    }
                    copy.targets.color = copy.targets.color.iter().map(|&t| if t == TargetRef::Ldr { MIRROR_COLOR } else { t }).collect();
                    if copy.targets.depth == Some(TargetRef::Depth) {
                        copy.targets.depth = Some(MIRROR_DEPTH);
                    }
                    let visible = stage.view.as_ref().and_then(|v| v.visible.clone()).unwrap_or_else(|| all.clone());
                    copy.view = Some(Arc::new(StageView { view: mirrored, visible: Some(visible), viewport: None }));
                    copy
                })
                .collect();
            frame.targets.extend(mirror_targets());
            // Pass 13: the mirror reflection before the cube-map one.
            let at = frame.stages.iter().position(|s| s.name == "reflections").unwrap_or(frame.stages.len());
            frame.stages.insert(at, ce_mirror_reflection_stage());
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            frame.stages.insert(at, ce_mirror_glass_stage());
            let main = std::mem::take(&mut frame.stages);
            frame.stages = mirror_stages.into_iter().chain(main).collect();
        }
        // The fog screen (22) and the lens flares (23), last, in the main
        // view only (`render_target == 1`).
        if let Some(fog_screen) = &self.fog_screen
            && fog_screen.material.active(&values.view)
        {
            frame.stages.push(ce_fog_screen_stage(values.view, fog_screen.instance));
        }
        let flares = self.flares.visible(&values.view, self.view.visible_sky());
        if !flares.is_empty() {
            // The sun glows, last (`rasterizer_lens_flares_draw` draws them
            // after every flare), one chain a sun drawn.
            let suns = self.sun_glow.visible(&values.view, &flares);
            frame.stages.push(ce_flare_stage(values.view, flares));
            for sun in &suns {
                frame.stages.extend(ce_sun_glow_stages(sun, &values.view));
            }
        }
        frame
    }

    /// The weather layer of the camera's cluster and place: the palette
    /// entry its fog region or cluster names (`weather_palette_for_view`).
    fn weather_for(&self, values: &CeViewValues) -> Option<&CeWeatherLayer> {
        let cluster = values.cluster?;
        let (palette, _under_water) = self.view.assembly.weather_palette_for_view(cluster, values.view.position);
        let slot = self.view.assembly.bsps.iter().position(|bsp| bsp.index == cluster.bsp)?;
        let wanted = (slot, palette?);
        self.weather.iter().find(|layer| layer.palette == Some(wanted))
    }

    /// The camera of this frame (the level view calls it each frame).
    pub fn update(&self, level: &Level, view: &View) {
        self.view.update(level, view);
    }
}

/// The dynamic lights' diffuse stage (pass 8): every light's receivers from
/// `view`, each through its (light, environment) material, added.
pub fn ce_light_stage(view: View, instances: &[u32]) -> StageDesc {
    use blam_render::render::render_stages::DrawOrder;
    use blam_render::render::render_stages::PassFilter;
    use blam_render::render::render_stages::Select;
    use blam_render::render::render_stages::TargetSet;
    StageDesc {
        name: "dynamic lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: LIGHT_RECEIVER, pass: PassFilter::All },
        entry: LIGHT_DIFFUSE,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: instances.iter().map(|&i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// The dynamic lights' specular stage (pass 12): every light's specular
/// receivers from `view`, each through its (light, environment) material.
pub fn ce_specular_stage(view: View, instances: &[u32]) -> StageDesc {
    use blam_render::render::render_stages::DrawOrder;
    use blam_render::render::render_stages::PassFilter;
    use blam_render::render::render_stages::Select;
    use blam_render::render::render_stages::TargetSet;
    StageDesc {
        name: "specular lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: LIGHT_RECEIVER, pass: PassFilter::All },
        entry: LIGHT_SPECULAR,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: instances.iter().map(|&i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// The game entries a CE level's materials answer, in the order a
/// material's vertex layout is looked up by.
const GAME_ENTRIES: [EntryName; 8] = [LIGHTMAP, DIFFUSE, OPAQUE, DECAL, TRANSPARENT, IMMEDIATE, TRANSPARENT_WATER, MIRROR_GLASS];

/// The layout of the meshes `material` draws, from its first game entry,
/// when that layout feeds the plain stage (position, normal and uv at
/// locations 0, 1 and 2).
fn game_layout(material: &dyn MaterialPasses) -> Option<VertexLayoutId> {
    let layout = GAME_ENTRIES.iter().find_map(|&entry| material.pass(entry, VertexKind::World))?.layout;
    [structure_layout().id(), skinned_layout().id()].contains(&layout).then_some(layout)
}

/// A CE material that also answers the debug colourings' plain entries
/// (as Reach's `StructureMaterial` and Halo 3's level materials do), drawn
/// on its own meshes' vertices.
struct CeDebugEntries {
    inner: Arc<dyn MaterialPasses>,
    plain: PlainMaterial,
    layout: VertexLayoutId,
}

fn is_plain(entry: EntryName) -> bool {
    entry.0.starts_with("plain_")
}

impl MaterialPasses for CeDebugEntries {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        if is_plain(entry) {
            return self.plain.pass(entry, vertex).map(|pass| PassRef { layout: self.layout, ..pass });
        }
        self.inner.pass(entry, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if is_plain(entry) { self.plain.textures(entry) } else { self.inner.textures(entry) }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if is_plain(entry) { self.plain.uniforms(entry) } else { self.inner.uniforms(entry) }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        is_plain(entry) || self.inner.merges_instances(entry)
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if is_plain(entry) { None } else { self.inner.draw_block(entry, draw) }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id).or_else(|| self.plain.stage(id))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if is_plain(entry) { self.plain.textures(entry) } else { self.inner.draw_textures(entry, draw) }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if is_plain(entry) { self.plain.uniforms(entry) } else { self.inner.draw_uniforms(entry, draw) }
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if is_plain(entry) { Vec::new() } else { self.inner.draw_storage(entry, draw) }
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if is_plain(entry) { None } else { self.inner.blend_constant(entry) }
    }

    fn pose(&self, scene: &blam_render::render::render_scene::Scene, instance: u32) -> Option<Arc<Vec<[f32; 4]>>> {
        self.inner.pose(scene, instance)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// The mirror `view` sees (`structure_visibility_find_mirror` MCC
/// `0x896110`): the last mirror whose polygon is not wholly outside one of
/// the view's frustum planes. The game walks the camera cluster's PVS; this
/// takes every cluster of the active BSPs (a mirror behind a wall still
/// renders its view, which only costs time: the reflection pass draws only
/// where a mirror surface is drawn).
pub fn visible_mirror(assembly: &Halo1LevelAssembly, view: &View) -> Option<[f32; 4]> {
    let frustum = view.frustum();
    let mut found = None;
    for cluster in assembly.bsps.iter().flat_map(|bsp| bsp.clusters.iter()) {
        for mirror in &cluster.mirrors {
            if mirror.vertices.is_empty() {
                continue;
            }
            let outside = frustum.iter().any(|p| mirror.vertices.iter().all(|v| p[0] * v[0] + p[1] * v[1] + p[2] * v[2] - p[3] > 0.0));
            if !outside {
                found = Some(mirror.plane);
            }
        }
    }
    found
}

/// The mirrored camera of `view` in `plane` (`render_camera_mirror` MCC
/// `0x829370`, CE-E's `halo1_render_camera_mirror`: up negated, so the
/// image is stored upside down and the reflection pass's screen lookup
/// undoes it), clipped at the mirror's plane by an oblique near plane, as
/// `render_camera_build_frustum` (MCC `0x827C90`) does with `z_near` 0.
pub fn mirror_view(view: &View, plane: [f32; 4]) -> View {
    let m = view.view;
    let up = [m[0][1], m[1][1], m[2][1]];
    let mirror = halo1_render_camera_mirror(view.position, view.forward, up, plane);
    // Keep the side the real camera is on.
    let n = [plane[0], plane[1], plane[2]];
    let side = if n[0] * view.position[0] + n[1] * view.position[1] + n[2] * view.position[2] - plane[3] >= 0.0 { 1.0 } else { -1.0 };
    let keep = plane.map(|c| c * side);
    let looked = look_along(mirror.position, mirror.forward, mirror.up);
    View { position: mirror.position, view: looked, projection: oblique(&view.projection, &looked, keep), size: view.size, forward: normalize(mirror.forward), depth: view.depth }
}

/// `projection` with its depth row replaced so that, under reversed depth
/// (clip `0 ≤ z ≤ w`), a point behind `plane` (`n·p − d < 0`, world space)
/// is nearer than near (`z > w`) and clipped: `z' = w − (n·p − d)`, the
/// plane carried into `view`'s space. In front of it depth falls from 1 at
/// the plane toward `1 − n·forward` far away (|n| = 1), monotonic along
/// every ray.
pub fn oblique(projection: &Mat4, view: &Mat4, plane: [f32; 4]) -> Mat4 {
    let n = [plane[0], plane[1], plane[2]];
    let turned: [f32; 3] = std::array::from_fn(|r| view[0][r] * n[0] + view[1][r] * n[1] + view[2][r] * n[2]);
    let t = [view[3][0], view[3][1], view[3][2]];
    let c = [turned[0], turned[1], turned[2], -(turned[0] * t[0] + turned[1] * t[1] + turned[2] * t[2]) - plane[3]];
    let mut out = *projection;
    for (column, value) in c.iter().enumerate() {
        out[column][2] = projection[column][3] - value;
    }
    out
}

/// One weather layer per (BSP slot, palette entry) that some cluster's
/// centre names and that has a system, built at that centre (the
/// population fills a box around the camera and is drawn around each
/// view's eye; its height fade takes the building centre's height).
fn build_weather(assembly: &Halo1LevelAssembly, reader: &TagReader, part: &mut CeLevelPart, structure_instances: u32, notes: &mut Vec<String>, fog: &Arc<CeLevelView>) -> Vec<CeWeatherLayer> {
    let mut tried: std::collections::HashSet<(usize, u16)> = std::collections::HashSet::new();
    let mut places: Vec<(ClusterReference, [f32; 3])> = Vec::new();
    for index in 0..structure_instances as usize {
        let (bsp, cluster) = part.clusters[index];
        let instance = &part.scene.instances[index];
        let center = part.scene.meshes[instance.mesh.0 as usize].desc.bounds.center();
        let reference = ClusterReference { bsp, cluster };
        let Some(slot) = assembly.bsps.iter().position(|b| b.index == bsp) else { continue };
        let (Some(palette), _) = assembly.weather_palette_for_view(reference, center) else { continue };
        let has_system = assembly.bsps[slot].weather_systems.get(usize::from(palette)).copied().flatten().is_some();
        if has_system && tried.insert((slot, palette)) {
            places.push((reference, center));
        }
    }
    let mut layers = Vec::new();
    for (reference, center) in places {
        let layer = CeWeatherLayer::build(reader, assembly, reference, center, WEATHER_SEED, &mut part.scene, Some(Arc::clone(fog)));
        if layer.palette.is_some() && layer.feed.is_some() {
            layers.push(layer);
        } else {
            notes.extend(layer.notes.iter().cloned());
        }
    }
    layers
}

/// The seed of the weather's still population (one deterministic moment).
pub const WEATHER_SEED: u32 = 1;

/// `level`'s scene with Halo CE's game frame, from CE-E's `assembly` and
/// the kit at `source` (module doc). Without a kit root (a packed map) the
/// structure cannot translate its shaders: the scene is then empty and
/// says why.
pub fn build_halo1_level_scene(level: &Level, source: &LevelSource, assembly: Halo1LevelAssembly) -> LevelScene {
    build_halo1_level_scene_with(level, source, assembly, CeComposeOptions::default())
}

/// The level's one warning for its materials drawn plainly (each has its
/// note): how many, and why the first was.
pub fn plain_warning(notes: &[String]) -> Option<String> {
    let mut plain = notes.iter().filter_map(|note| note.strip_suffix(crate::app::model_preview::next::games::halo_ce::plain_fallback::DRAWN_PLAINLY));
    let first = plain.next()?;
    Some(format!(
        "{} Halo CE materials are drawn plainly, without Game Shaders: their passes could not be made (the first, {first}). \
         Game Shaders read the kit's shaders\\fx from the editing kit's root folder.",
        plain.count() + 1
    ))
}

/// The game state a CE level is composed in beyond what the scenario places.
#[derive(Debug, Clone, Copy, Default)]
pub struct CeComposeOptions {
    /// Units' integrated lights switched on (`CeObjectBuilder::integrated_lights_on`);
    /// off, as a level starts, by default.
    pub integrated_lights_on: bool,
}

/// [`build_halo1_level_scene`] in the state `options` names.
pub fn build_halo1_level_scene_with(level: &Level, source: &LevelSource, assembly: Halo1LevelAssembly, options: CeComposeOptions) -> LevelScene {
    let mut timings = Timings::start();
    let assembly = Arc::new(assembly);
    let view = Arc::new(CeLevelView::new(Arc::clone(&assembly)));
    let tag_source = source.tag_source();
    let mut notes: Vec<String> = assembly.warnings.clone();
    let mut part = CeLevelPart::new();
    let mut objects = CeLevelObjects::default();
    let mut decals = PlacedDecals::default();
    let mut details = CeDetailObjects::default();
    let mut weather: Vec<CeWeatherLayer> = Vec::new();
    let mut weather_instances = 0u32..0;
    let mut fog_screen = None;
    let mut effect_scenery: Vec<(u32, f32)> = Vec::new();
    let mut effect_scenery_feed = None;
    let mut effect_instances = 0u32..0;
    let mut fog_screen_instances = 0u32..0;
    let mut flares = CeFlares::default();
    let mut sun_glow = CeSunGlow::default();
    let mut shadows = CeShadows::default();
    let mut lights = CeLightReceivers::default();
    let mut specular = CeSpecularReceivers::default();
    let mut specular_instances = 0u32..0;
    let mut shadow_instances = 0u32..0;
    let mut light_instances = 0u32..0;
    let mut structure_instances = 0;
    match CeStructureBuilder::with_reader(source.reader()) {
        None => notes.push("the structure's passes read the kit's shader source, and this source has no kit".to_owned()),
        Some(builder) => {
            let mut builder = builder.with_fog(Arc::clone(&view));
            for bsp in &level.bsps {
                let materials = assembly.bsp(bsp.index).map(|b| b.materials.as_slice());
                ce_bsp_structure(&mut builder, bsp.index, &bsp.structure, &bsp.geometry, bsp.lightmap.as_ref(), materials, &mut part);
            }
            structure_instances = part.scene.instances.len() as u32;
            timings.step("ce structure (lightmap, diffuse, fog, transparents)");
            let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
            let mut object_builder = CeObjectBuilder::in_kit(&tag_source, source.kit_root.clone());
            object_builder.fog = Some(Arc::clone(&view));
            object_builder.integrated_lights_on = options.integrated_lights_on;
            objects = ce_place_level_objects(level, &assembly, &mut object_builder, &mut provider, &mut part.scene);
            timings.step("ce objects and skies");
            // Effect scenery's sets run to the still first (CE-FX-AUDIT): the
            // lights their effects hold join the dynamic lights, and the
            // decals they made (`decal` parts) join the structure's.
            let mut loader = blam_render::effects::effect_scenery::EffectSceneryLoader::new(&tag_source, source.game).with_kit_root(source.kit_root.clone());
            let sets = loader.ce_sets(level, blam_sim::game::game_time::STILL_TIME, Some(&assembly));
            let effect_light_slots;
            // The clusters the effects' decals land in (copies run on).
            let mut decal_cells = blam_render::effects::effect_scenery_halo1::ce_probe_decal_cells(&sets);
            {
                let reader = source.reader();
                let mut looks = crate::app::model_preview::next::games::halo_ce::dynamic_lights::CeLightLooks::default();
                let effect_lights = blam_render::effects::effect_scenery_halo1::ce_effect_lights(&sets, &reader, &mut looks);
                notes.push(format!("effect lights: {} places on the level clock", effect_lights.lights.len()));
                objects.lights.extend(effect_lights.lights.into_iter().map(Arc::new));
                effect_light_slots = effect_lights.slots;
            }
            timings.step("ce effect scenery sets");
            // Object shadows' mirrors and receivers, then the dynamic lights'
            // receivers (W10b).
            let first_shadow = part.scene.instances.len() as u32;
            shadows = ce_place_shadows(&mut builder, &mut part.scene, structure_instances, std::mem::take(&mut objects.casters));
            shadow_instances = first_shadow..part.scene.instances.len() as u32;
            let first_light = part.scene.instances.len() as u32;
            lights = ce_place_light_receivers(&mut builder, &mut part.scene, &part.structure_ids, &part.structure, structure_instances, &objects.lights);
            light_instances = first_light..part.scene.instances.len() as u32;
            let first_specular = part.scene.instances.len() as u32;
            specular = ce_place_specular_receivers(&mut builder, &mut part.scene, &part.structure_ids, &part.structure, structure_instances, &objects.lights);
            specular_instances = first_specular..part.scene.instances.len() as u32;
            timings.step("ce object shadows and dynamic lights");
            // The effects' own decals stand on the level clock (the effect
            // scenery's live decals, placed with it below).
            decals = ce_place_decals(&mut builder, &assembly.decals.meshes, &mut part.scene, |i| PickId::new(DECAL_PICK_KIND, i));
            timings.step("ce decals");
            details = ce_place_detail_objects(&mut builder, &assembly, &mut part.scene);
            timings.step("ce detail objects");
            let first_weather = part.scene.instances.len() as u32;
            let reader = source.reader();
            weather = build_weather(&assembly, &reader, &mut part, structure_instances, &mut notes, &view);
            weather_instances = first_weather..part.scene.instances.len() as u32;
            timings.step("ce weather");
            // Effect scenery (W11): every created object's attached effects
            // and particle systems that start at rest, run to the still by
            // the GL preview's CE simulations, then on the level clock
            // (`effect_scenery_feed`, `debug_frame::advance_level`).
            let first_effects = part.scene.instances.len() as u32;
            notes.extend(loader.notes.iter().map(|n| format!("effect scenery: {n}")));
            let start = blam_render::render::render_structure::starting_camera(&part.scene).view([1280, 720]);
            let layer = blam_render::effects::effect_scenery_halo1::CeSceneryLayer::attach(sets, &mut part.scene, &start, Some(Arc::clone(&view)));
            notes.extend(layer.notes.iter().map(|n| format!("effect scenery: {n}")));
            notes.push(format!("effect scenery: {:?}", layer.counts));
            effect_scenery = layer.instances();
            if let Some(feed) = &layer.feed {
                feed.set_light_slots(effect_light_slots);
                // Their decals, made as they run: a storage-fed batch per key.
                if let (Some(inputs), Some(cache)) = (&loader.decal_inputs, &loader.decal_cache) {
                    use crate::app::model_preview::next::games::halo_ce::live_decals::{CeLiveDecals, ce_place_live_decals, live_decal_keys};
                    let live = Arc::new(CeLiveDecals::new(live_decal_keys(inputs), std::mem::take(&mut decal_cells), Arc::clone(cache)));
                    let bounds = part.scene.bounds;
                    let placed = ce_place_live_decals(&mut builder, &live, &mut part.scene, bounds, |_| PickId::NONE);
                    feed.set_decals(Arc::clone(&live));
                    let (standing, gone, unkeyed) = live.counts();
                    notes.push(format!("effect decals: {} batches on the level clock; at the still {standing} standing, {gone} gone, {unkeyed} with no batch", placed.len()));
                    notes.extend(inputs.warnings.iter().map(|w| format!("effect decals: {w}")));
                }
            }
            effect_scenery_feed.clone_from(&layer.feed);
            effect_instances = first_effects..part.scene.instances.len() as u32;
            timings.step("ce effect scenery");
            let placed = ce_place_fog_screen(&reader, Arc::clone(&view), &mut part.scene, &mut notes);
            fog_screen_instances = placed.instance..placed.instance + 1;
            fog_screen = Some(placed);
            flares = ce_place_flares(&reader, &assembly, std::mem::take(&mut objects.light_flares), &mut part.scene);
            if let Some(table) = &flares.table {
                sun_glow = ce_place_sun_glow(&reader, table, &mut part.scene);
            }
            timings.step("ce fog screen, lens flares and sun glow");
            notes.append(&mut builder.notes);
        }
    }
    notes.extend(objects.notes.iter().cloned());
    notes.extend(decals.notes.iter().cloned());
    notes.extend(details.notes.iter().cloned());
    notes.extend(weather.iter().flat_map(|layer| layer.notes.iter().cloned()));
    notes.extend(flares.notes.iter().cloned());
    notes.extend(sun_glow.notes.iter().cloned());
    notes.push(format!("sun glow: {} sun flares", sun_glow.table.as_ref().map_or(0, |t| t.entries.len())));
    notes.extend(objects.sky_animations.iter().map(|(sky, animation)| format!("sky {sky}: {} animation overlays run on the scene clock", animation.tracks())));
    notes.extend(shadows.notes.iter().cloned());
    notes.extend(lights.notes.iter().cloned());
    notes.extend(specular.notes.iter().cloned());
    notes.push(format!(
        "specular lights: {} of {} lights reach a specular environment ({} spot), {} triangles",
        specular.per_light.iter().filter(|instances| !instances.is_empty()).count(),
        specular.per_light.len(),
        specular.spots,
        specular.triangles.iter().sum::<usize>()
    ));
    notes.push(format!(
        "objects: {} with functions, {} under a modifier shader, {} dynamic lights ({} reach structure, {} triangles), {} shadow casters (object, triangles: {:?})",
        objects.values.iter().filter(|v| v.object_functions.is_some()).count(),
        objects.modified,
        objects.lights.len(),
        lights.per_light.iter().filter(|instances| !instances.is_empty()).count(),
        lights.triangles.iter().sum::<usize>(),
        shadows.casters.len(),
        shadows.casters.iter().take(8).map(|c| (c.object, c.triangles)).collect::<Vec<_>>()
    ));
    if assembly.color_correction {
        notes.push("scenario flag `color correction (ntsc->srgb)` is set: the colour-correction blit is not composed".to_owned());
    }

    // Where each mesh and instance came from: structure first (cluster
    // meshes), then the layers ([`CE_LAYERS`]) by their instance ranges;
    // a layer mesh is named by the layer of the instances that place it.
    let layer_of = |index: u32| -> u16 {
        if decals.instances.contains(&index) {
            1
        } else if weather_instances.contains(&index) {
            2
        } else if details.instances.contains(&index) {
            3
        } else if fog_screen_instances.contains(&index) {
            4
        } else if flares.instances.contains(&index) || sun_glow.instances.contains(&index) {
            5
        } else if effect_instances.contains(&index) {
            6
        } else if shadow_instances.contains(&index) {
            7
        } else if light_instances.contains(&index) {
            8
        } else if specular_instances.contains(&index) {
            9
        } else {
            0
        }
    };
    let structure_meshes = part.meshes.len();
    let mut mesh_layer: HashMap<u32, u16> = HashMap::new();
    for (index, instance) in part.scene.instances.iter().enumerate().skip(structure_instances as usize) {
        mesh_layer.entry(instance.mesh.0).or_insert_with(|| layer_of(index as u32));
    }
    let mut layer_counts = [0u16; CE_LAYERS.len()];
    let mut meshes: Vec<MeshOrigin> = part.meshes.iter().map(|&(bsp, mesh)| MeshOrigin { bsp, mesh, layer: None }).collect();
    for index in structure_meshes..part.scene.meshes.len() {
        let layer = mesh_layer.get(&(index as u32)).copied().unwrap_or(0);
        meshes.push(MeshOrigin { bsp: 0, mesh: layer_counts[usize::from(layer)], layer: Some(layer) });
        layer_counts[usize::from(layer)] += 1;
    }
    let mut origins = Vec::with_capacity(part.scene.instances.len());
    for (index, instance) in part.scene.instances.iter().enumerate() {
        let index = index as u32;
        origins.push(if index < structure_instances {
            let (bsp, cluster) = part.clusters[index as usize];
            InstanceOrigin::Cluster { bsp, cluster }
        } else {
            InstanceOrigin::Layer { layer: layer_of(index), pick: instance.pick }
        });
    }
    let environments = part.structure.len();
    let transparent_passes = part.transparent.len();
    // The debug colourings on the game's own vertices: every material whose
    // mesh feeds the plain stage's locations (structure and object records:
    // position 0, normal 1, base uv 2) answers the plain entries too, with
    // its index's flat colour. Decal batches (no normal) answer none.
    // The sky's materials stay out: placed per view, its mesh at the
    // identity would fill the debug picture.
    let sky_materials: std::collections::HashSet<u32> = objects
        .skies
        .iter()
        .flat_map(|(_, instances)| instances.iter())
        .filter_map(|&i| part.scene.instances.get(i as usize))
        .flat_map(|instance| part.scene.meshes[instance.mesh.0 as usize].desc.parts.iter().map(|p| p.material.0))
        .collect();
    for (index, entry) in part.scene.materials.iter_mut().enumerate() {
        if sky_materials.contains(&(index as u32)) {
            continue;
        }
        if let Some(layout) = game_layout(entry.passes.as_ref()) {
            let plain = PlainMaterial::new(material_colour(index as u32));
            entry.passes = Arc::new(CeDebugEntries { inner: Arc::clone(&entry.passes), plain, layout });
        }
    }
    timings.step("ce scene origins");
    let ce = CePart {
        view,
        environments,
        transparent_passes,
        structure_instances,
        objects,
        decals,
        details,
        weather,
        effect_scenery,
        effect_scenery_feed,
        fog_screen,
        flares,
        sun_glow,
        shadows,
        lights,
        specular,
        instance_count: part.scene.instances.len() as u32,
        structure_materials: part.structure.clone(),
        notes,
        timings: timings.done(),
    };
    let buckets = shared_surface_buckets(&part.scene, structure_instances, &part.also_listed);
    // `build_level_scene`'s cluster counts stay; its plain scene is
    // replaced (Halo CE has no instanced geometry: its buckets list the
    // structure's shared surfaces).
    let mut out = build_level_scene(level);
    out.scene = part.scene;
    out.meshes = meshes;
    out.origins = origins;
    out.material_base = level.bsps.iter().map(|bsp| (bsp.index, 0)).collect();
    out.bucket_instances = buckets;
    out.ce = Some(ce);
    out
}

/// The walk's per-cluster lists for the structure's shared surfaces: each
/// instance of `also_listed` (a structure instance holding surfaces several
/// clusters name) under each of its other clusters, and with it every later
/// instance drawn from its vertex bytes (its light and shadow receivers,
/// `receivers::place`), so a visible cluster that names the surfaces draws
/// them, and the cull's mark draws them once.
fn shared_surface_buckets(scene: &Scene, structure_instances: u32, also_listed: &[(u32, Vec<(u8, u16)>)]) -> HashMap<(u8, u16), Vec<u32>> {
    let bytes = |instance: u32| scene.instances.get(instance as usize).map(|i| Arc::as_ptr(&scene.meshes[i.mesh.0 as usize].desc.vertices) as *const u8);
    let by_bytes: HashMap<*const u8, &[(u8, u16)]> = also_listed.iter().filter_map(|(i, others)| Some((bytes(*i)?, others.as_slice()))).collect();
    let mut out: HashMap<(u8, u16), Vec<u32>> = HashMap::new();
    let mut list = |instance: u32, others: &[(u8, u16)]| {
        for &cluster in others {
            out.entry(cluster).or_default().push(instance);
        }
    };
    for (instance, others) in also_listed {
        list(*instance, others);
    }
    for instance in structure_instances..scene.instances.len() as u32 {
        if let Some(others) = bytes(instance).and_then(|b| by_bytes.get(&b)) {
            list(instance, others);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::math::bounds::cross;
    use blam_sim::math::bounds::dot;
    use blam_sim::math::bounds::normalize;
    use blam_sim::math::bounds::sub;
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_visibility::VisibleSet;

    /// The mirrored view keeps what lies on the real camera's side of the
    /// mirror and clips what lies behind it (between the mirrored camera
    /// and the plane); the plain projection, the control, keeps both.
    #[test]
    fn the_mirror_view_clips_at_the_mirror() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 0.0, y: -6.0, z: 5.0 }, yaw: std::f32::consts::FRAC_PI_2, pitch: -0.6, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([200, 200]);
        let floor = [0.0, 0.0, 1.0, 0.0];
        let mirrored = mirror_view(&view, floor);
        assert!((mirrored.position[2] + 5.0).abs() < 1e-4, "reflected below the floor: {:?}", mirrored.position);
        let kept = |v: &View, p: [f32; 3]| {
            let c = v.clip(p);
            c[3] > 0.0 && c[2] >= 0.0 && c[2] <= c[3]
        };
        // Above the floor, in front of the mirrored camera.
        let above = [0.0, 0.0, 1.0];
        assert!(kept(&mirrored, above), "{:?}", mirrored.clip(above));
        // Below the floor, between the mirrored camera and the plane.
        let below = [0.0, -2.0, -1.0];
        assert!(!kept(&mirrored, below), "behind the mirror is clipped: {:?}", mirrored.clip(below));
        let plain = View { projection: view.projection, ..mirrored };
        assert!(kept(&plain, below), "without the oblique plane it would draw: {:?}", plain.clip(below));
    }

    /// The kit's levels the gates load: (scenario, name).
    const LEVELS: [(&str, &str); 5] = [
        ("levels\\a10\\a10", "a10"),
        ("levels\\a30\\a30", "a30"),
        ("levels\\b30\\b30", "b30"),
        ("levels\\b40\\b40", "b40"),
        ("levels\\test\\bloodgulch\\bloodgulch", "bloodgulch"),
    ];

    const SIZE: [u32; 2] = [640, 480];

    /// `scenario` loaded from the CE kit (Sapien's first selection),
    /// assembled and composed; `None` when the kit is missing.
    fn compose(scenario: &str) -> Option<(Level, LevelScene)> {
        compose_with(scenario, CeComposeOptions::default())
    }

    /// [`compose`] in the state `options` names.
    fn compose_with(scenario: &str, options: CeComposeOptions) -> Option<(Level, LevelScene)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return None;
        }
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("the level loads");
        let assembly = halo1_level_assembly(&level, &provider);
        let scene = build_halo1_level_scene_with(&level, &source, assembly, options);
        Some((level, scene))
    }

    /// Halo CE's effect scenery runs on the level clock as the other games'
    /// sets do (`advance_level`): from a camera at one of a10's steam jets
    /// placed at load, the sprites at the clock's start differ from those a
    /// running step later. Control: a paused tick (Animate off) holds the
    /// time and the sprites.
    #[test]
    fn ce_effect_scenery_runs_on_the_level_clock() {
        use blam_render::effects::particle_emitter_material::CornerFeed as _;
        use blam_render::render::render::LevelClock;
        use blam_render::render::render::advance_level;
        let Some((level, scene)) = compose(LEVELS[0].0) else { return };
        let feed = scene.ce.as_ref().and_then(|ce| ce.effect_scenery_feed.clone()).expect("a10 has effect scenery");
        let steam = level
            .objects
            .iter()
            .filter_map(|o| level.scenario.placements.get(o.placement as usize))
            .find(|p| !p.flags.not_automatically && p.definition.as_ref().is_some_and(|d| d.path.eq_ignore_ascii_case("scenery\\emitters\\steam jets\\steam jets")))
            .expect("a10 places steam jets at load");
        let target = [steam.position.x, steam.position.y, steam.position.z];
        let camera = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.2, ..camera_at(target, [0.0, 0.0, 1.0], 4.0) };
        let view = camera.view(SIZE);
        let corners = || -> Vec<Vec<u8>> { (0..feed.part_count()).map(|part| feed.corners(part, &view).bytes.to_vec()).collect() };
        let mut clock = LevelClock::default();
        let start = clock.tick(0.0, true);
        advance_level(&scene, &camera, SIZE, start);
        let first = corners();
        assert!(first.iter().any(|part| !part.is_empty()), "the steam draws at the clock's start");
        // Control: Animate off steps nothing.
        let held = clock.tick(0.5, false);
        assert_eq!(held.time, start.time, "paused: the time holds");
        advance_level(&scene, &camera, SIZE, held);
        assert_eq!(corners(), first, "paused: the same sprites");
        let running = clock.tick(0.7, true);
        assert!(running.time > start.time, "{running:?}");
        advance_level(&scene, &camera, SIZE, running);
        let later = corners();
        assert!(later.iter().any(|part| !part.is_empty()), "the steam still draws");
        assert_ne!(later, first, "running: the steam moves on");
    }

    /// A camera `back` units from `target` along `from` (a unit direction
    /// toward the camera), looking at it.
    fn camera_at(target: [f32; 3], from: [f32; 3], back: f32) -> blam_sim::camera::flying_camera::FlyingCamera {
        let position = [0, 1, 2].map(|k| target[k] + from[k] * back);
        let to = [0, 1, 2].map(|k| target[k] - position[k]);
        let flat = (to[0] * to[0] + to[1] * to[1]).sqrt();
        blam_sim::camera::flying_camera::FlyingCamera {
            position: blam_tags::math::RealPoint3d { x: position[0], y: position[1], z: position[2] },
            yaw: to[1].atan2(to[0]),
            pitch: to[2].atan2(flat.max(1e-6)),
            fov_y: 0.0,
            speed: 1.0,
        }
    }

    /// Which way the structure's triangles wind toward their front: +1 when
    /// `(b − a) × (c − a)` points along the stored vertex normal (the
    /// 76-byte structure records, normal at byte 12), −1 when against.
    fn structure_winding(scene: &LevelScene, structure_instances: u32) -> f32 {
        let float = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let mut sum = 0.0f32;
        for instance in scene.scene.instances.iter().take(structure_instances as usize) {
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            if desc.layout.stride != crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_STRIDE {
                continue;
            }
            let stride = desc.layout.stride as usize;
            let read = |vertex: u32, offset: usize| [0, 1, 2].map(|k| float(&desc.vertices, vertex as usize * stride + offset + 4 * k));
            for tri in desc.indices.as_chunks::<3>().0.iter().take(256) {
                let (a, b, c) = (read(tri[0], 0), read(tri[1], 0), read(tri[2], 0));
                sum += dot(cross(sub(b, a), sub(c, a)), read(tri[0], 12));
            }
        }
        if sum >= 0.0 { 1.0 } else { -1.0 }
    }

    /// The scene's instances of `tags` whose cluster is set.
    fn tagged(scene: &LevelScene, tags: DrawableTags) -> Vec<u32> {
        (0..scene.scene.instances.len() as u32)
            .filter(|&i| {
                let instance = &scene.scene.instances[i as usize];
                instance.tags.intersects(tags) && instance.cluster.is_some()
            })
            .collect()
    }

    /// The scene's origins and mesh origins cover it, and the layers name
    /// what they hold; the frame of a part that has seen no view clears to
    /// black and has no sky stage.
    #[test]
    fn the_scene_names_every_instance_and_mesh() {
        let Some((_, scene)) = compose(LEVELS[0].0) else { return };
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        let ce = scene.ce.as_ref().expect("a CE part");
        let structure = scene.origins.iter().filter(|o| matches!(o, InstanceOrigin::Cluster { .. })).count();
        assert_eq!(structure as u32, ce.structure_instances);
        let frame = ce.frame();
        assert_eq!(frame.stages[0].clear.and_then(|c| c.color), Some([0.0, 0.0, 0.0, 1.0]));
        assert!(!frame.stages.iter().any(|s| s.name == "sky"), "no view yet, no sky");
        for (i, instance) in scene.scene.instances.iter().enumerate() {
            if instance.tags.intersects(DrawableTags::OBJECT) {
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: 0, .. }));
            }
            if instance.tags.intersects(DrawableTags::DECAL) {
                // The scenario's decals are the decals layer; the effect
                // scenery's live decal batches (`ce_place_live_decals`)
                // belong to the effect scenery that makes them.
                let layer = if ce.decals.instances.contains(&(i as u32)) { 1 } else { 6 };
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: l, .. } if l == layer), "decal instance {i}: {:?}", scene.origins[i]);
            }
            if instance.tags.intersects(DrawableTags::SHADOW_CASTER.union(DrawableTags::SHADOW_VOLUME)) {
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: 7, .. }), "object shadows");
            }
            if instance.tags.intersects(DrawableTags::LIGHT_VOLUME) {
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: 8 | 9, .. }), "dynamic lights and their specular pass");
            }
        }
    }

    /// a30's zigzag streak: a surface two clusters' subclusters name drew
    /// once per cluster, its multiplying passes darkening it. The game sets
    /// one bit per visible surface and draws each once
    /// (`structure_render_preprocess`, 5-ce §A.3). Every opaque structure
    /// triangle (by its corners) is in one structure instance only, the
    /// user's streak triangle included; a shared run is reached from its
    /// other cluster alone (the walk's bucket list), drawn once with both,
    /// and not from a cluster that does not name it (the control).
    #[test]
    fn ce_shared_surfaces_draw_once_from_either_cluster() {
        use blam_render::render::render_visibility::RegionCluster;
        use blam_render::render::render_visibility::VisibilityRegionView;
        use blam_render::render::render_visibility::cull;
        let Some((_, scene)) = compose(LEVELS[1].0) else { return };
        let ce = scene.ce.as_ref().expect("a CE part");
        let mut seen: HashMap<[u32; 9], u32> = HashMap::new();
        for (index, instance) in scene.scene.instances.iter().enumerate().take(ce.structure_instances as usize) {
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            if desc.layout.stride != crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_STRIDE {
                continue;
            }
            for part in &desc.parts {
                let range = part.index_start as usize..(part.index_start + part.index_count) as usize;
                for tri in desc.indices[range].as_chunks::<3>().0 {
                    let mut key = [0u32; 9];
                    for (k, &v) in tri.iter().enumerate() {
                        let at = v as usize * desc.layout.stride as usize;
                        for axis in 0..3 {
                            let b = &desc.vertices[at + 4 * axis..at + 4 * axis + 4];
                            key[3 * k + axis] = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        }
                    }
                    if let Some(first) = seen.insert(key, index as u32) {
                        panic!("a triangle in structure instances {first} and {index}: {:?}", key.map(f32::from_bits));
                    }
                }
            }
        }
        let streak = [[26.319784f32, -76.92497, 57.915302], [27.857294, -80.79911, 57.863632], [24.536728, -78.51611, 57.873028]];
        let near = |key: &[u32; 9], corner: [f32; 3]| (0..3).any(|k| (0..3).all(|a| (f32::from_bits(key[3 * k + a]) - corner[a]).abs() < 1e-3));
        let streak_instance = seen.iter().find(|(key, _)| streak.iter().all(|&c| near(key, c))).map(|(_, &i)| i).expect("the streak triangle is drawn");
        let shared: Vec<(&(u8, u16), &Vec<u32>)> = scene.bucket_instances.iter().collect();
        assert!(shared.iter().any(|(_, list)| list.contains(&streak_instance)), "the streak triangle is in a shared run");
        // The streak's run: its own cluster and one that lists it.
        let owner = scene.scene.instances[streak_instance as usize].cluster.expect("a structure instance has a cluster");
        let other = *shared.iter().find(|(_, list)| list.contains(&streak_instance)).expect("listed").0;
        let unrelated = (0..scene.cluster_counts.iter().map(|&(_, n)| n).max().unwrap_or(0))
            .map(|c| (owner.0, c))
            .find(|&c| c != owner && scene.bucket_instances.get(&c).is_none_or(|l| !l.contains(&streak_instance)))
            .expect("a cluster that does not name the streak");
        // As `debug_frame::region_view` builds the walk's clusters.
        let region = |clusters: &[(u8, u16)]| VisibilityRegionView {
            clusters: clusters
                .iter()
                .map(|&key| RegionCluster { cluster: key, instances: scene.bucket_instances.get(&key).cloned().unwrap_or_default(), ..RegionCluster::default() })
                .collect(),
        };
        let view = camera_at(streak[0], [0.0, 0.0, 1.0], 10.0).view(SIZE);
        let draws = |clusters: &[(u8, u16)]| cull(&scene.scene, &view, Some(&region(clusters))).instances.iter().filter(|(i, _)| *i == streak_instance).count();
        assert_eq!(draws(&[other]), 1, "its other cluster alone draws it");
        assert_eq!(draws(&[owner]), 1, "its own cluster draws it");
        assert_eq!(draws(&[owner, other]), 1, "both draw it once");
        assert_eq!(draws(&[unrelated]), 0, "the control: cluster {unrelated:?} does not name it");
    }

    /// The mirror gate (CE kit and a GPU) on `digsite\levels\spasm\spasm`,
    /// whose floor is a `dynamic mirror` environment: from above its mirror,
    /// looking down at it, the frame renders the mirror view and the
    /// reflection pass; the frame without them (the control) must differ.
    #[test]
    fn spasm_mirror_reflects_the_level() {
        use crate::app::model_preview::next::games::halo_ce::structure::MIRROR;
        mirror_gate("digsite\\levels\\spasm\\spasm", "spasm", "mirror reflections", MIRROR);
    }

    /// The same on b30, whose first BSP's mirrors are type-2 glass floors
    /// (`glass floor mirror`, 3-ce §D.5.5): the glass draws only with the
    /// mirror view, its reflection sampling it.
    #[test]
    fn b30_glass_mirror_reflects_the_level() {
        mirror_gate("levels\\b30\\b30", "b30", "mirror glass", MIRROR_GLASS);
    }

    /// The centroid of the largest structure triangle lying on `plane` whose
    /// material answers `entry`, read from the 76-byte structure records
    /// (world positions): a point on the mirror's own surface. `None` when
    /// none is found (type-2 glass is drawn from other records).
    fn mirror_surface_point(scene: &LevelScene, structure_instances: u32, entry: EntryName, plane: [f32; 4]) -> Option<[f32; 3]> {
        use crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_STRIDE;
        let float = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let n = [plane[0], plane[1], plane[2]];
        let mut best: Option<(f32, [f32; 3])> = None;
        for instance in scene.scene.instances.iter().take(structure_instances as usize) {
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            if desc.layout.stride != STRUCTURE_STRIDE {
                continue;
            }
            let stride = desc.layout.stride as usize;
            let read = |vertex: u32| [0, 1, 2].map(|k| float(&desc.vertices, vertex as usize * stride + 4 * k));
            for part in &desc.parts {
                let answers = scene.scene.materials.get(part.material.0 as usize).is_some_and(|m| m.passes.pass(entry, VertexKind::World).is_some());
                let range = part.index_start as usize..(part.index_start + part.index_count) as usize;
                let Some(indices) = desc.indices.get(range).filter(|_| answers) else { continue };
                for tri in indices.as_chunks::<3>().0 {
                    let (a, b, c) = (read(tri[0]), read(tri[1]), read(tri[2]));
                    if [a, b, c].iter().any(|&p| (dot(n, p) - plane[3]).abs() > 0.01) {
                        continue;
                    }
                    let crossed = cross(sub(b, a), sub(c, a));
                    let area = dot(crossed, crossed).sqrt();
                    if best.is_none_or(|(most, _)| area > most) {
                        best = Some((area, [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0)));
                    }
                }
            }
        }
        best.map(|(_, point)| point)
    }

    fn mirror_gate(scenario: &str, name: &'static str, stage: &str, entry: EntryName) {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::run_frame;
        let Some((level, scene)) = compose(scenario) else { return };
        let Some(gpu) = device::gpu_for(name) else { return };
        let ce = scene.ce.as_ref().expect("a CE part");
        let mirror = ce.view.assembly.bsps.iter().flat_map(|b| b.clusters.iter()).flat_map(|c| c.mirrors.iter()).find(|m| !m.vertices.is_empty());
        let Some(mirror) = mirror else { panic!("{name} has a mirror (3-ce §D.5.5)") };
        let count = mirror.vertices.len() as f32;
        let center = mirror.vertices.iter().fold([0.0f32; 3], |sum, v| [0, 1, 2].map(|k| sum[k] + v[k] / count));
        let n = [mirror.plane[0], mirror.plane[1], mirror.plane[2]];
        // Close over the mirror and looking down onto it: from 6 units off
        // (the first gate) the camera stood beyond the room's walls, and the
        // mirror, though in the frustum, was hidden.
        let reach = mirror.vertices.iter().map(|v| ((v[0] - center[0]).powi(2) + (v[1] - center[1]).powi(2) + (v[2] - center[2]).powi(2)).sqrt()).fold(0.0f32, f32::max);
        // Aimed at the mirror's own surface, not the polygon's centre: the
        // polygon is the outline, and spasm's `floor mirrored` is a ring
        // round a pit, so its centre lies over the pit (round 10's camera
        // saw only the pit, and the reflection pass, depth EQUAL, had no
        // mirror pixel to draw on).
        let surface = mirror_surface_point(&scene, ce.structure_instances, entry, mirror.plane);
        let target = surface.unwrap_or(center);
        let camera = camera_at(target, normalize([n[0] + 0.35 * n[2].abs(), n[1] + 0.2 * n[2].abs(), n[2]]), (reach * 1.2).clamp(1.5, 3.0));
        {
            use crate::app::model_preview::next::games::halo_ce::structure::MIRROR;
            let answering = |entry| scene.scene.materials.iter().filter(|m| m.passes.pass(entry, VertexKind::World).is_some()).count();
            eprintln!(
                "NOTE {name}: {} materials draw the mirror pass, {} the mirror glass; aimed at {target:?} (on a mirror surface: {}, polygon centre {center:?}); camera {:?}",
                answering(MIRROR),
                answering(MIRROR_GLASS),
                surface.is_some(),
                camera.position
            );
        }
        let view = camera.view(SIZE);
        ce.update(&level, &view);
        let frame = ce.frame();
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        eprintln!("NOTE {name}: mirror plane {:?}, stages {names:?}", mirror.plane);
        assert!(names.contains(&"mirror view") && names.contains(&stage), "a mirror in view renders its view and {stage}");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let targets = SceneTargets::new(gpu, SIZE);
        let all = VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut draw = |frame: &FrameDesc| {
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &scene.scene, &all, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let (with, stats) = draw(&frame);
        eprintln!(
            "NOTE {name}: {} draws ({} instances, {} triangles), {} waiting, {} pipelines pending, {} failed, {} without pass, {} layout mismatches, {} missing textures, {} frame textures, errors {:?}",
            stats.draws,
            stats.instances,
            stats.triangles,
            stats.draws_waiting,
            stats.pipelines_pending,
            stats.pipelines_failed,
            stats.parts_without_pass,
            stats.layout_mismatches,
            stats.missing_textures,
            stats.frame_textures,
            stats.errors
        );
        assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{:?}", stats.errors);
        let mut plain = frame.clone();
        plain.stages.retain(|s| s.name != "mirror view" && s.name != "mirror reflections" && s.name != "mirror glass");
        // The level's own targets stay (the shadow stages draw into 1 and
        // 2); the mirror's pair after them goes.
        plain.targets.truncate(crate::app::model_preview::next::games::halo_ce::structure::ce_frame_targets().len());
        let (without, _) = draw(&plain);
        let differ = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
        let changed = differ(&with, &without);
        eprintln!("NOTE {name}: the mirror changes {changed} pixels");
        if changed <= 200 {
            // Which of the reflection pass's inputs is empty: the mirror
            // target itself (copied over the frame), the depth EQUAL test,
            // the destination-alpha factor, or the sampled colour.
            use crate::app::model_preview::next::games::halo_ce::structure::mirror_pass_state;
            use blam_render::rasterizer::BlendKey;
            use blam_render::rasterizer::CompareKey;
            use blam_render::rasterizer::PassState;
            let mut shown = frame.clone();
            shown.stages.push(StageDesc {
                name: "mirror probe",
                kind: StageKind::Copy { from: MIRROR_COLOR.index(), to: TargetRef::Ldr.index() },
                ..StageDesc::default()
            });
            let (mirror_image, _) = draw(&shown);
            // The reflection stage's own share of the frame's counts: the
            // frame without that one stage, against the whole frame.
            let mut without_stage = frame.clone();
            without_stage.stages.retain(|s| s.name != stage);
            let (_, less) = draw(&without_stage);
            eprintln!(
                "NOTE {name}: probe: {stage} prepares {} draws ({} instances, {} triangles), {} waiting, {} frame textures",
                stats.draws.saturating_sub(less.draws),
                stats.instances.saturating_sub(less.instances),
                stats.triangles.saturating_sub(less.triangles),
                stats.draws_waiting.saturating_sub(less.draws_waiting),
                stats.frame_textures.saturating_sub(less.frame_textures)
            );
            let pixels = (mirror_image.len() / 4).max(1) as f64;
            let mean: Vec<f64> = (0..3).map(|k| mirror_image.as_chunks::<4>().0.iter().map(|p| f64::from(p[k])).sum::<f64>() / pixels).collect();
            let first = mirror_image.get(..4).map(<[u8]>::to_vec).unwrap_or_default();
            let unlike_corner = mirror_image.as_chunks::<4>().0.iter().filter(|p| p[..3].iter().zip(&first).any(|(a, b)| a.abs_diff(*b) > 2)).count();
            eprintln!("NOTE {name}: probe: the mirror target's mean rgb {mean:?}, {unlike_corner} pixels unlike its corner {first:?}");
            let one = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let always = CompareKey::new(wgpu::CompareFunction::Always);
            let keep_red = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Constant, operation: wgpu::BlendOperation::Add };
            let probes = [
                ("depth ALWAYS", PassState { depth_compare: always, ..mirror_pass_state() }),
                ("blend ONE, ONE", PassState { blend: [BlendKey::new(Some(wgpu::BlendState { color: one, alpha: one })); 4], ..mirror_pass_state() }),
                ("no blend, depth ALWAYS", PassState { blend: [BlendKey::new(None); 4], depth_compare: always, ..mirror_pass_state() }),
                // The shading taken out: the frame under the draw times the
                // blend constant (red), so only whether fragments land shows.
                ("dst × red, depth ALWAYS", PassState { blend: [BlendKey::new(Some(wgpu::BlendState { color: keep_red, alpha: keep_red })); 4], depth_compare: always, ..mirror_pass_state() }),
            ];
            // The draw itself: its triangles through the frame's matrix as
            // the pass computes them (then the y turn), and the uniform rows
            // its block carries beside the lightmap pass's of the same part.
            {
                use crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_STRIDE;
                use blam_render::render_methods::render_method_submit::DrawContext;
                let float = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                let found = scene.scene.instances.iter().enumerate().take(ce.structure_instances as usize).find_map(|(i, instance)| {
                    let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
                    desc.parts.iter().position(|part| scene.scene.materials.get(part.material.0 as usize).is_some_and(|m| m.passes.pass(entry, VertexKind::World).is_some())).map(|p| (i as u32, instance.mesh, p as u32))
                });
                if let Some((instance, mesh, part_index)) = found {
                    let desc = &scene.scene.meshes[mesh.0 as usize].desc;
                    let part = &desc.parts[part_index as usize];
                    let stride = desc.layout.stride as usize;
                    let (mut inside, mut behind, mut front, mut back) = (0, 0, 0, 0);
                    let range = part.index_start as usize..(part.index_start + part.index_count) as usize;
                    for (t, tri) in desc.indices.get(range).unwrap_or_default().as_chunks::<3>().0.iter().enumerate() {
                        let clips: Vec<[f32; 4]> = tri.iter().map(|&v| view.clip([0, 1, 2].map(|k| float(&desc.vertices, v as usize * stride + 4 * k)))).collect();
                        let ndc: Vec<[f32; 3]> = clips.iter().map(|c| [c[0] / c[3], -c[1] / c[3], c[2] / c[3]]).collect();
                        if clips.iter().any(|c| c[3] <= 0.0) {
                            behind += 1;
                        }
                        if ndc.iter().any(|n| n[0].abs() <= 1.0 && n[1].abs() <= 1.0 && (0.0..=1.0).contains(&n[2])) {
                            inside += 1;
                        }
                        // Signed area in framebuffer axes (x right, y down).
                        let area = (ndc[1][0] - ndc[0][0]) * (-(ndc[2][1] - ndc[0][1])) - (-(ndc[1][1] - ndc[0][1])) * (ndc[2][0] - ndc[0][0]);
                        if area > 0.0 { front += 1 } else { back += 1 }
                        if t < 3 {
                            eprintln!("NOTE {name}: probe: triangle {t} clip {clips:?} ndc (turned) {ndc:?}");
                        }
                    }
                    eprintln!(
                        "NOTE {name}: probe: instance {instance} mesh {} part {part_index} (stride {stride}, structure records {}): {inside} triangles reach the viewport, {behind} have a vertex behind the eye, signed area + {front} / − {back}",
                        mesh.0,
                        desc.layout.stride == STRUCTURE_STRIDE
                    );
                    // The calibration: the same signed area over every other
                    // structure triangle in view (what the lightmap pass draws).
                    let (mut others_plus, mut others_minus) = (0u32, 0u32);
                    for other in scene.scene.instances.iter().take(ce.structure_instances as usize) {
                        let od = &scene.scene.meshes[other.mesh.0 as usize].desc;
                        if od.layout.stride != STRUCTURE_STRIDE {
                            continue;
                        }
                        let os = od.layout.stride as usize;
                        for tri in od.indices.as_chunks::<3>().0 {
                            let n: Vec<[f32; 3]> = tri
                                .iter()
                                .map(|&v| {
                                    let c = view.clip([0, 1, 2].map(|k| float(&od.vertices, v as usize * os + 4 * k)));
                                    [c[0] / c[3], -c[1] / c[3], c[3]]
                                })
                                .collect();
                            if n.iter().any(|v| v[2] <= 0.0) || !n.iter().any(|v| v[0].abs() <= 1.0 && v[1].abs() <= 1.0) {
                                continue;
                            }
                            let area = (n[1][0] - n[0][0]) * (-(n[2][1] - n[0][1])) - (-(n[1][1] - n[0][1])) * (n[2][0] - n[0][0]);
                            if area > 0.0 { others_plus += 1 } else { others_minus += 1 }
                        }
                    }
                    eprintln!("NOTE {name}: probe: every structure triangle in view, same measure: + {others_plus} / − {others_minus}");
                    // Every part of the instance: handedness against the stored
                    // vertex normal (byte 12) and the screen sign of its
                    // triangles in view, beside the mirror's part.
                    for (index, other) in desc.parts.iter().enumerate() {
                        let range = other.index_start as usize..(other.index_start + other.index_count) as usize;
                        let (mut right, mut left, mut plus, mut minus) = (0u32, 0u32, 0u32, 0u32);
                        for tri in desc.indices.get(range).unwrap_or_default().as_chunks::<3>().0 {
                            let p: Vec<[f32; 3]> = tri.iter().map(|&v| [0, 1, 2].map(|k| float(&desc.vertices, v as usize * stride + 4 * k))).collect();
                            let normal = [0, 1, 2].map(|k| float(&desc.vertices, tri[0] as usize * stride + 12 + 4 * k));
                            if dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), normal) > 0.0 { right += 1 } else { left += 1 }
                            let n: Vec<[f32; 3]> = p.iter().map(|&q| { let c = view.clip(q); [c[0] / c[3], -c[1] / c[3], c[3]] }).collect();
                            if n.iter().any(|v| v[2] <= 0.0) || !n.iter().any(|v| v[0].abs() <= 1.0 && v[1].abs() <= 1.0) {
                                continue;
                            }
                            let area = (n[1][0] - n[0][0]) * (-(n[2][1] - n[0][1])) - (-(n[1][1] - n[0][1])) * (n[2][0] - n[0][0]);
                            if area > 0.0 { plus += 1 } else { minus += 1 }
                        }
                        eprintln!(
                            "NOTE {name}: probe: part {index} (material {}, {:?}, {} triangles): right-hand along the normal {right} / left {left}; in view + {plus} / − {minus}{}",
                            other.material.0,
                            other.kind,
                            other.index_count / 3,
                            if index as u32 == part_index { "  <- the mirror's part" } else { "" }
                        );
                    }
                    // The mirror's part alone: the instance's mesh cut to that one
                    // part in a scene of its own (fresh caches), then drawn through
                    // the lightmap pass and through the mirror pass as a last
                    // stage, dst × red, depth ALWAYS, its cull and no cull.
                    {
                        use blam_render::render::render_scene::Scene;
                        use blam_render::render_methods::render_method_submit::MaterialEntry;
                        let only = part.clone();
                        let mut cut = Scene {
                            meshes: scene.scene.meshes.clone(),
                            instances: scene.scene.instances.clone(),
                            objects: scene.scene.objects.clone(),
                            materials: scene.scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(),
                            constants: scene.scene.constants.clone(),
                            bounds: scene.scene.bounds,
                            moving: Default::default(),
                        };
                        cut.meshes[mesh.0 as usize].desc.parts = vec![only];
                        let mut cut_caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                        let mut shoot = |frame: &FrameDesc| {
                            let mut last = None;
                            for _ in 0..8 {
                                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &cut, &all, &mut cut_caches, &view, encoder, &targets));
                                let settled = shot.stats.draws_waiting == 0 && cut_caches.pipelines.pending() == 0;
                                last = Some((shot.ldr, shot.stats));
                                if settled {
                                    break;
                                }
                                cut_caches.pipelines.wait_idle();
                            }
                            last.expect("a round")
                        };
                        let (base, base_stats) = shoot(&frame);
                        for (label, probe_entry) in [("lightmap", LIGHTMAP), ("mirror", entry)] {
                            for (cull_label, cull) in [("its cull", None), ("no cull", Some(blam_render::rasterizer::CullKey::NONE))] {
                                let mut alone = frame.clone();
                                let mut state = PassState {
                                    blend: [BlendKey::new(Some(wgpu::BlendState { color: keep_red, alpha: keep_red })); 4],
                                    depth_compare: always,
                                    depth_write: false,
                                    ..mirror_pass_state()
                                };
                                if let Some(cull) = cull {
                                    state.cull = cull;
                                }
                                alone.stages.push(StageDesc {
                                    name: "part probe",
                                    kind: StageKind::Draw,
                                    targets: blam_render::render::render_stages::TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                                    select: blam_render::render::render_stages::Select { tags: DrawableTags::STRUCTURE, pass: blam_render::render::render_stages::PassFilter::All },
                                    entry: probe_entry,
                                    state_override: Some(state),
                                    blend_constant: Some([1.0, 0.0, 0.0, 1.0]),
                                    view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() }), viewport: None })),
                                    ..StageDesc::default()
                                });
                                let (seen, seen_stats) = shoot(&alone);
                                eprintln!(
                                    "NOTE {name}: probe: part {part_index} alone through the {label} pass ({cull_label}): {} more draws, {} more triangles, changes {} pixels",
                                    seen_stats.draws.saturating_sub(base_stats.draws),
                                    seen_stats.triangles.saturating_sub(base_stats.triangles),
                                    differ(&seen, &base)
                                );
                            }
                        }
                    }
                    // The same instance through each of its passes alone, as a
                    // stage of its own after the frame: the frame under it times
                    // red, depth ALWAYS, no stencil, cull as each pass (and once
                    // with no cull). Which entries' draws land at all.
                    for (label, probe_entry) in [("lightmap", LIGHTMAP), ("diffuse", DIFFUSE), ("mirror", entry)] {
                        for (cull_label, cull) in [("its cull", None), ("no cull", Some(blam_render::rasterizer::CullKey::NONE))] {
                            let mut alone = frame.clone();
                            let mut state = PassState {
                                blend: [BlendKey::new(Some(wgpu::BlendState { color: keep_red, alpha: keep_red })); 4],
                                depth_compare: always,
                                depth_write: false,
                                ..mirror_pass_state()
                            };
                            if let Some(cull) = cull {
                                state.cull = cull;
                            }
                            alone.stages.push(StageDesc {
                                name: "instance probe",
                                kind: StageKind::Draw,
                                targets: blam_render::render::render_stages::TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                                select: blam_render::render::render_stages::Select { tags: DrawableTags::STRUCTURE, pass: blam_render::render::render_stages::PassFilter::All },
                                entry: probe_entry,
                                state_override: Some(state),
                                blend_constant: Some([1.0, 0.0, 0.0, 1.0]),
                                view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() }), viewport: None })),
                                ..StageDesc::default()
                            });
                            let (seen, alone_stats) = draw(&alone);
                            eprintln!(
                                "NOTE {name}: probe: instance {instance} through the {label} pass alone ({cull_label}): {} more draws, {} more triangles, changes {} pixels against the whole frame",
                                alone_stats.draws.saturating_sub(stats.draws),
                                alone_stats.triangles.saturating_sub(stats.triangles),
                                differ(&seen, &with)
                            );
                        }
                    }
                    let pass_ref = scene.scene.materials[part.material.0 as usize].passes.pass(entry, VertexKind::World);
                    if let Some(pass_ref) = pass_ref {
                        let instances = [instance];
                        let draw_context = DrawContext { stage: "mirror probe", view: &view, scene: &scene.scene, instance, instances: &instances, mesh, part: part_index, pass: &pass_ref };
                        for material in &ce.structure_materials {
                            let Some(mirror) = material.pass_probe(entry, &draw_context) else { continue };
                            for (label, probe) in [("mirror", Some(mirror)), ("lightmap", material.pass_probe(LIGHTMAP, &draw_context))] {
                                let Some((block, bytes, [vertex, pixel])) = probe else { continue };
                                let members: Vec<String> = block.members.iter().map(|m| format!("{} @{} ×{} /{}", m.name, m.offset, m.count, m.stride)).collect();
                                eprintln!("NOTE {name}: probe: {label} pass ({}): block {} bytes, written {} bytes, members {members:?}", material.shader, block.size, bytes.len());
                                if let Some(c) = block.members.iter().find(|m| m.name == "c") {
                                    for row in [0u32, 1, 2, 3, 4, 5, 10, 11, 12] {
                                        let at = (c.offset + row * c.stride) as usize;
                                        let values: Vec<f32> = (0..4).map(|k| float(&bytes, at + 4 * k)).collect();
                                        eprintln!("NOTE {name}: probe: {label} c{row} = {values:?}");
                                    }
                                }
                                let wanted = ["gl_Position", "invariant", "r0", "tc3", "T3", "layout(location"];
                                for line in vertex.lines().filter(|l| wanted.iter().any(|w| l.contains(w))) {
                                    eprintln!("NOTE {name}: probe: {label} vertex | {line}");
                                }
                                eprintln!("NOTE {name}: probe: {label} pixel GLSL:\n{pixel}");
                            }
                        }
                    }
                }
            }
            // What is drawn over the reflection afterwards: the same frames
            // without the fog stage (the fog pass blends ONE, INVSRCALPHA on
            // the same pixels, depth EQUAL; at F = 1 it replaces them), and
            // the view's fog constants.
            {
                let mut fogless = frame.clone();
                fogless.stages.retain(|s| s.name != "fog");
                let mut fogless_plain = plain.clone();
                fogless_plain.stages.retain(|s| s.name != "fog");
                let (a, _) = draw(&fogless);
                let (b, _) = draw(&fogless_plain);
                let fog = ce.view.fog(&view);
                eprintln!(
                    "NOTE {name}: probe: without the fog stage the mirror changes {} pixels; fog {:?}, vertex {:?}, pass {:?}",
                    differ(&a, &b),
                    fog,
                    fog.vertex_constants(),
                    fog.structure_fog_pass_constants()
                );
            }
            // What the reflection lands on: the frame without the mirror
            // stages (a near-black floor hides a zero or NaN output).
            let count = (without.len() / 4).max(1) as f64;
            let floor_mean: Vec<f64> = (0..3).map(|k| without.as_chunks::<4>().0.iter().map(|p| f64::from(p[k])).sum::<f64>() / count).collect();
            let dark = without.as_chunks::<4>().0.iter().filter(|p| p[..3].iter().all(|&c| c <= 3)).count();
            eprintln!("NOTE {name}: probe: the frame without the mirror: mean rgb {floor_mean:?}, {dark} pixels at or below 3");
            for (label, state) in probes {
                let mut probe = frame.clone();
                for s in probe.stages.iter_mut().filter(|s| s.name == stage) {
                    s.state_override = Some(state.clone());
                    s.blend_constant = Some([1.0, 0.0, 0.0, 1.0]);
                }
                let (seen, _) = draw(&probe);
                eprintln!("NOTE {name}: probe: {stage} with {label} changes {} pixels", differ(&seen, &without));
            }
        }
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                let _ = picture.save(dir.join(format!("level_ce_{name}_mirror.png")));
            }
        }
        assert!(changed > 200, "the mirror changed only {changed} pixels");
    }

    /// Transparent structure culls as the game does on the BSP's own index
    /// order (CE kit and a GPU): on the first kit level with a culled
    /// transparent structure pass, its largest triangle wound as the tag
    /// winds (clockwise from the front, left-hand along the stored normal),
    /// seen from its front, alone in a scene of its own over a white clear,
    /// drawn as dst × red with depth ALWAYS: with the pass's own cull it
    /// covers pixels; with the unturned Direct3D rule (the control, what the
    /// object path gave before) it covers none.
    #[test]
    fn ce_transparent_structure_draws_its_front() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::games::halo_ce::structure::turned_cull;
        use blam_render::rasterizer::BlendKey;
        use blam_render::rasterizer::CompareKey;
        use blam_render::rasterizer::CullKey;
        use blam_render::rasterizer::PassState;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::render_scene::Scene;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render::render_mesh::MeshPart;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::PassFilter;
        use blam_render::render::render_stages::Select;
        use blam_render::render::render_stages::TargetSet;
        use blam_render::render::run_frame;
        let float = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let entries = [TRANSPARENT, IMMEDIATE, TRANSPARENT_WATER, MIRROR_GLASS];
        for (scenario, name) in LEVELS {
            let Some((_, scene)) = compose(scenario) else { return };
            let Some(gpu) = device::gpu_for(name) else { return };
            let ce = scene.ce.as_ref().expect("a CE part");
            // (area, instance, mesh, part, triangle, entry, cull)
            // (area, instance, mesh part, pass, triangle, entry, cull)
            type Candidate = (f32, u32, usize, usize, [u32; 3], EntryName, CullKey);
            let mut best: Option<Candidate> = None;
            let (mut tag_wound, mut other_wound) = (0u32, 0u32);
            for (i, instance) in scene.scene.instances.iter().enumerate().take(ce.structure_instances as usize) {
                let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
                if desc.layout.stride != 88 {
                    continue;
                }
                for (p, part) in desc.parts.iter().enumerate() {
                    let material = &scene.scene.materials[part.material.0 as usize].passes;
                    let Some((entry, pass)) = entries.iter().find_map(|&e| material.pass(e, VertexKind::World).map(|pass| (e, pass))) else { continue };
                    if pass.state.cull == CullKey::NONE {
                        continue;
                    }
                    let range = part.index_start as usize..(part.index_start + part.index_count) as usize;
                    for tri in desc.indices.get(range).unwrap_or_default().as_chunks::<3>().0 {
                        let at = |v: u32, offset: usize| [0, 1, 2].map(|k| float(&desc.vertices, v as usize * 88 + offset + 4 * k));
                        let (a, b, c) = (at(tri[0], 0), at(tri[1], 0), at(tri[2], 0));
                        let crossed = cross(sub(b, a), sub(c, a));
                        if dot(crossed, at(tri[0], 12)) >= 0.0 {
                            other_wound += 1;
                            continue;
                        }
                        tag_wound += 1;
                        let area = dot(crossed, crossed).sqrt();
                        if best.is_none_or(|found| area > found.0) {
                            best = Some((area, i as u32, instance.mesh.0 as usize, p, [tri[0], tri[1], tri[2]], entry, pass.state.cull));
                        }
                    }
                }
            }
            eprintln!("NOTE {name}: transparent structure triangles in culled passes: {tag_wound} wound as the tag (left-hand along the normal), {other_wound} not");
            let Some((_, instance, mesh, part_index, tri, entry, cull)) = best else { continue };
            let desc = &scene.scene.meshes[mesh].desc;
            let at = |v: u32, offset: usize| [0, 1, 2].map(|k| float(&desc.vertices, v as usize * 88 + offset + 4 * k));
            let corners = tri.map(|v| at(v, 0));
            let centre = [0, 1, 2].map(|k| (corners[0][k] + corners[1][k] + corners[2][k]) / 3.0);
            let n = normalize(at(tri[0], 12));
            let reach = corners.iter().map(|p| dot(sub(*p, centre), sub(*p, centre)).sqrt()).fold(0.0f32, f32::max);
            let from = normalize([n[0] + 0.35 * n[2].abs(), n[1] + 0.2 * n[2].abs(), n[2]]);
            let camera = camera_at(centre, from, (reach * 2.0).clamp(0.5, 6.0));
            let view = camera.view(SIZE);
            // The scene cut to that one triangle.
            let mut cut = Scene {
                meshes: scene.scene.meshes.clone(),
                instances: scene.scene.instances.clone(),
                objects: scene.scene.objects.clone(),
                materials: scene.scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(),
                constants: scene.scene.constants.clone(),
                bounds: scene.scene.bounds,
                moving: Default::default(),
            };
            let part = MeshPart { index_start: 0, index_count: 3, ..desc.parts[part_index].clone() };
            cut.meshes[mesh].desc.indices = Arc::from(tri.to_vec());
            cut.meshes[mesh].desc.parts = vec![part];
            let pass_state = scene.scene.materials[desc.parts[part_index].material.0 as usize].passes.pass(entry, VertexKind::World).expect("found above").state;
            let red = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Constant, operation: wgpu::BlendOperation::Add };
            let frame_with = |cull: Option<CullKey>| {
                let targets = TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
                let mut stages = vec![StageDesc {
                    name: "clear",
                    kind: StageKind::Clear,
                    targets: targets.clone(),
                    clear: Some(ClearValues { color: Some([1.0, 1.0, 1.0, 1.0]), depth: Some(blam_render::rasterizer::DEPTH_CLEAR), stencil: Some(0) }),
                    ..StageDesc::default()
                }];
                if let Some(cull) = cull {
                    stages.push(StageDesc {
                        name: "triangle",
                        kind: StageKind::Draw,
                        targets,
                        select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                        entry,
                        state_override: Some(PassState {
                            blend: [BlendKey::new(Some(wgpu::BlendState { color: red, alpha: red })); 4],
                            depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
                            depth_write: false,
                            write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
                            cull,
                            ..pass_state.clone()
                        }),
                        blend_constant: Some([1.0, 0.0, 0.0, 1.0]),
                        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() }), viewport: None })),
                        ..StageDesc::default()
                    });
                }
                // The level frame's own targets (water samples the frame
                // copy, type-2 glass the mirror), here never drawn to.
                let mut frame_targets = crate::app::model_preview::next::games::halo_ce::structure::ce_frame_targets();
                frame_targets.extend(mirror_targets());
                FrameDesc { targets: frame_targets, stages, shaders: Vec::new() }
            };
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let all = VisibleSet { instances: (0..cut.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
            let mut shoot = |frame: &FrameDesc| {
                let mut last = None;
                for _ in 0..8 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &cut, &all, &mut caches, &view, encoder, &targets));
                    let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                    last = Some((shot.ldr, shot.stats));
                    if settled {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                last.expect("a round")
            };
            let (white, _) = shoot(&frame_with(None));
            let covered = |picture: &[u8]| picture.as_chunks::<4>().0.iter().zip(white.as_chunks::<4>().0).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
            let (own, own_stats) = shoot(&frame_with(Some(cull)));
            let (old, _) = shoot(&frame_with(Some(turned_cull(cull))));
            let (own_px, old_px) = (covered(&own), covered(&old));
            eprintln!(
                "NOTE {name}: transparent structure triangle (instance {instance}, part {part_index}, entry {:?}, cull {cull:?}): {} draws, its cull covers {own_px} px, the unturned rule {old_px} px",
                entry.0, own_stats.draws
            );
            assert!(own_stats.pipelines_failed == 0 && own_stats.errors.is_empty(), "{:?}", own_stats.errors);
            assert_eq!(cull, turned_cull(CullKey::BACK), "the object path's BACK, turned for the BSP's order");
            assert!(own_px > 50, "{name}: the triangle's front draws with the pass's cull ({own_px} px)");
            assert_eq!(old_px, 0, "{name}: the unturned rule culls the triangle's front");
            return;
        }
        eprintln!("NOTE no kit level had a culled transparent structure pass; nothing checked");
    }

    /// The gates (CE kit and a GPU), on a10, a30, b30, b40 and bloodgulch:
    /// each level composes structure, objects and decals and draws its
    /// frame with no failed pipeline and no validation error; from a camera
    /// beside an object, the frame without the objects must differ (the
    /// control that would pass were objects not drawn); from above a decal,
    /// the frame without decals must differ on some level; the fog stage
    /// must change pixels on some level; the sky stage must change pixels
    /// on some level whose camera cluster sees a sky. Each level's counts,
    /// notes and timings are printed. `BABOON_APP_SHOTS` saves the frames.
    #[test]
    fn ce_levels_compose_and_draw() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::FrameStats;
        use blam_render::render::run_frame;
        let Some(gpu) = device::gpu_for("ce_levels_compose_and_draw") else { return };
        let mut failures = Vec::new();
        let (mut fog_changed, mut sky_changed, mut decal_changed, mut levels) = (false, false, false, 0);
        let (mut object_fog_changed, mut weather_changed, mut detail_changed, mut reflections_changed) = (false, false, false, false);
        let (mut weather_layers, mut detail_placed) = (0usize, 0usize);
        for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let objects = tagged(&scene, DrawableTags::OBJECT);
            let decal_instances = tagged(&scene, DrawableTags::DECAL).len();
            eprintln!(
                "NOTE {name}: {} instances ({} structure), {} environments, {} transparent passes, {} objects placed ({} models, {} materials), {} skies, {} decals in {} batches; {:?}",
                scene.scene.instances.len(),
                ce.structure_instances,
                ce.environments,
                ce.transparent_passes,
                ce.objects.placed,
                ce.objects.models,
                ce.objects.materials.len(),
                ce.objects.skies.len(),
                ce.decals.decals,
                ce.decals.materials.len(),
                ce.timings
            );
            for note in ce.notes.iter().take(12) {
                eprintln!("NOTE {name}:   {note}");
            }
            if ce.structure_instances == 0 || ce.environments == 0 {
                failures.push(format!("{name}: no structure composed"));
                continue;
            }
            if ce.decals.decals > 0 && decal_instances == 0 {
                failures.push(format!("{name}: {} decals placed in no cluster", ce.decals.decals));
            }
            if objects.is_empty() {
                failures.push(format!("{name}: no object placed in a cluster"));
                continue;
            }
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let mut draw = |frame: &FrameDesc, visible: &VisibleSet, view: &View| -> (Vec<u8>, FrameStats) {
                let mut last = None;
                for _ in 0..8 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &scene.scene, visible, &mut caches, view, encoder, &targets));
                    let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                    last = Some((shot.ldr, shot.stats));
                    if settled {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                last.expect("a round")
            };
            let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
            let check = |stats: &FrameStats, what: &str, failures: &mut Vec<String>| {
                eprintln!(
                    "NOTE {name} {what}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                    stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
                );
                if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() || stats.layout_mismatches > 0 {
                    failures.push(format!("{name} {what}: {} draws, {} failed pipelines, {} layout mismatches, {:?}", stats.draws, stats.pipelines_failed, stats.layout_mismatches, stats.errors));
                }
            };

            // Beside the first placed object, a little above.
            let object = &scene.scene.instances[objects[0] as usize];
            let bounds = scene.scene.meshes[object.mesh.0 as usize].desc.bounds.transformed(&object.transform);
            let radius = bounds.radius().max(0.5);
            let camera = camera_at(bounds.center(), [-0.7, -0.5, 0.5], radius * 3.0 + 1.0);
            let view = camera.view(SIZE);
            ce.update(&level, &view);
            let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = super::super::debug_frame::visible_level(&level, &scene, &camera, SIZE, false, &mut state).visible;
            let visible = if visible.instances.is_empty() {
                // Outside every leaf: every instance (the frustum culls nothing here).
                VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
            } else {
                visible
            };
            let frame = ce.frame();
            let stages: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
            eprintln!("NOTE {name}: camera cluster {:?}, sky {:?}, stages {stages:?}", ce.view.cluster(), ce.view.visible_sky());
            let (full, stats) = draw(&frame, &visible, &view);
            check(&stats, "object view", &mut failures);
            if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], full.clone()) {
                    let _ = picture.save(dir.join(format!("level_ce_{name}.png")));
                }
            }
            let without_objects = VisibleSet {
                instances: visible.instances.iter().copied().filter(|&(i, _)| !scene.scene.instances[i as usize].tags.intersects(DrawableTags::OBJECT)).collect(),
                objects: Vec::new(),
            };
            let (control, _) = draw(&frame, &without_objects, &view);
            let objects_changed = differing(&full, &control);
            eprintln!("NOTE {name}: the objects change {objects_changed} pixels");
            if objects_changed < 50 {
                failures.push(format!("{name}: the frame without objects differs in only {objects_changed} pixels: objects were not drawn"));
            }
            let mut no_fog = frame.clone();
            no_fog.stages.retain(|s| s.name != "fog");
            let (unfogged, _) = draw(&no_fog, &visible, &view);
            let fogged = differing(&full, &unfogged);
            eprintln!("NOTE {name}: the fog pass changes {fogged} pixels");
            fog_changed |= fogged > 100;
            // Object fog: the same frame with the objects' fog constants left
            // at the no-fog values must differ where the view has fog.
            ce.view.set_object_fog(false);
            let (unfogged_objects, _) = draw(&frame, &visible, &view);
            ce.view.set_object_fog(true);
            let object_fog = differing(&full, &unfogged_objects);
            eprintln!("NOTE {name}: the objects' fog changes {object_fog} pixels");
            object_fog_changed |= object_fog > 50;
            // Cube-map reflections: the frame without them must differ on
            // some level.
            let mut dull = frame.clone();
            dull.stages.retain(|s| s.name != "reflections");
            let (unreflected, _) = draw(&dull, &visible, &view);
            let reflections = differing(&full, &unreflected);
            eprintln!("NOTE {name}: the cube-map reflections change {reflections} pixels");
            reflections_changed |= reflections > 50;
            if frame.stages.iter().any(|s| s.name == "sky") {
                let mut no_sky = frame.clone();
                no_sky.stages.retain(|s| s.name != "sky");
                let (skyless, _) = draw(&no_sky, &visible, &view);
                let sky = differing(&full, &skyless);
                eprintln!("NOTE {name}: the sky changes {sky} pixels");
                sky_changed |= sky > 100;
            }

            // In front of the largest decal, along its face's front side:
            // a batch's bounds span its cluster, so aiming at them (as this
            // gate first did) put the camera tens of units off, outside the
            // structure, where every decal is sub-pixel or hidden. The front
            // side is the side the structure's own winding calls front
            // (`structure_winding`, both culled CCW by the game). The objects
            // stay out of both frames so none stands in the way.
            let assembly = &ce.view.assembly;
            let chosen = assembly
                .decals
                .meshes
                .iter()
                .filter(|m| m.indices.len() >= 3 && !m.vertices.is_empty())
                .max_by(|a, b| a.radius.total_cmp(&b.radius));
            if let Some(mesh) = chosen {
                let count = mesh.vertices.len() as f32;
                let center = mesh.vertices.iter().fold([0.0f32; 3], |sum, v| [0, 1, 2].map(|k| sum[k] + v.position[k] / count));
                let corner = |k: usize| mesh.vertices[mesh.indices[k] as usize].position;
                let winding = structure_winding(&scene, ce.structure_instances);
                let face = normalize(cross(sub(corner(1), corner(0)), sub(corner(2), corner(0)))).map(|c| c * winding);
                // The side the decal was projected from: its runtime decal's
                // ray runs along `direction` into the surface.
                let back = assembly.decals.runtime.get(mesh.runtime_decal as usize).map(|rd| normalize(rd.direction).map(|c| -c));
                let toward = back.map_or(0.0, |b| dot(face, b));
                eprintln!(
                    "NOTE {name}: decal {} (layer {}, blend {}, radius {}), structure-front · toward-camera {toward:.3} (negative: wound against the structure)",
                    mesh.definition.path, mesh.layer, mesh.blend_function, mesh.radius
                );
                let side = back.unwrap_or(face);
                let camera = camera_at(center, side, mesh.radius.max(0.1) * 2.5 + 0.3);
                let view = camera.view(SIZE);
                ce.update(&level, &view);
                let frame = ce.frame();
                let keep = |tags: DrawableTags| !tags.intersects(DrawableTags::OBJECT);
                let with_decals = VisibleSet {
                    instances: (0..scene.scene.instances.len() as u32).filter(|&i| keep(scene.scene.instances[i as usize].tags)).map(|i| (i, 1.0)).collect(),
                    objects: Vec::new(),
                };
                let (with, stats) = draw(&frame, &with_decals, &view);
                check(&stats, "decal view", &mut failures);
                let without = VisibleSet {
                    instances: with_decals.instances.iter().copied().filter(|&(i, _)| !scene.scene.instances[i as usize].tags.intersects(DrawableTags::DECAL)).collect(),
                    objects: Vec::new(),
                };
                let (bare, _) = draw(&frame, &without, &view);
                let changed = differing(&with, &bare);
                eprintln!("NOTE {name}: the decals change {changed} pixels");
                decal_changed |= changed > 20;
            } else if !ce.decals.instances.is_empty() {
                failures.push(format!("{name}: decal batches but no decal mesh"));
            }

            // Weather: from the centre of the first cluster whose palette
            // entry built a layer; the frame without the weather stage must
            // differ.
            weather_layers += ce.weather.len();
            let all = VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
            for index in 0..ce.structure_instances as usize {
                let instance = &scene.scene.instances[index];
                let center = scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center();
                let camera = camera_at(center, [-0.6, -0.6, 0.53], 4.0);
                let view = camera.view(SIZE);
                ce.update(&level, &view);
                let frame = ce.frame();
                if !frame.stages.iter().any(|s| s.name == "weather") {
                    continue;
                }
                let (with, stats) = draw(&frame, &all, &view);
                check(&stats, "weather view", &mut failures);
                let mut dry = frame.clone();
                dry.stages.retain(|s| s.name != "weather");
                let (without, _) = draw(&dry, &all, &view);
                let changed = differing(&with, &without);
                eprintln!("NOTE {name}: the weather changes {changed} pixels (cluster {:?})", ce.view.cluster());
                weather_changed |= changed > 20;
                break;
            }

            // Detail objects: from inside the first cell, a little above it,
            // looking along the ground; the frame without them must differ.
            detail_placed += ce.details.placed;
            // The densest cell, at its instances' mean, from 2.5 units: from a
            // cell corner 5 units off (the first gate) the sprites, a few
            // pixels each, changed 26.
            let mut by_cell: HashMap<[i16; 3], (usize, [f32; 3])> = HashMap::new();
            for instance in ce.view.assembly.bsps.iter().flat_map(|b| b.detail_objects.instances.iter()) {
                let entry = by_cell.entry(instance.cell).or_insert((0, [0.0; 3]));
                entry.0 += 1;
                for k in 0..3 {
                    entry.1[k] += instance.position[k];
                }
            }
            let densest = by_cell.iter().max_by_key(|(_, (count, _))| *count).map(|(cell, (count, sum))| (*cell, sum.map(|v| v / *count as f32)));
            if let Some((cell, mean)) = densest {
                let camera = camera_at(mean, [-0.7, -0.3, 0.65], 2.5);
                let view = camera.view(SIZE);
                ce.update(&level, &view);
                let frame = ce.frame();
                if frame.stages.iter().any(|s| s.name == "detail objects") {
                    let (with, stats) = draw(&frame, &all, &view);
                    check(&stats, "detail view", &mut failures);
                    let mut bare = frame.clone();
                    bare.stages.retain(|s| s.name != "detail objects");
                    let (without, _) = draw(&bare, &all, &view);
                    let changed = differing(&with, &without);
                    eprintln!("NOTE {name}: {} detail objects; from cell {cell:?} they change {changed} pixels", ce.details.placed);
                    detail_changed |= changed > 50;
                } else {
                    failures.push(format!("{name}: a camera in detail cell {cell:?} drew no detail objects"));
                }
            }
        }
        if levels == 0 {
            eprintln!("ce_levels_compose_and_draw: kit skipped (no Halo CE kit)");
            return;
        }
        if !fog_changed {
            failures.push("the fog pass changed no level's pixels".to_owned());
        }
        if !sky_changed {
            failures.push("no level drew a sky that changed its pixels".to_owned());
        }
        if !decal_changed {
            failures.push("no level's decals changed its pixels".to_owned());
        }
        if !reflections_changed {
            failures.push("the cube-map reflections changed no level's pixels".to_owned());
        }
        if !object_fog_changed {
            failures.push("the objects' fog changed no level's pixels".to_owned());
        }
        if weather_layers == 0 || !weather_changed {
            failures.push(format!("{weather_layers} weather layers built, and none changed a level's pixels"));
        }
        if detail_placed == 0 || !detail_changed {
            failures.push(format!("{detail_placed} detail objects placed, and none changed a level's pixels"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// One settled frame of `scene` from `view`, every instance visible.
    fn settled_frame(
        gpu: &blam_render::rasterizer::Gpu,
        caches: &mut blam_render::cache::ResourceCaches,
        targets: &blam_render::rasterizer::SceneTargets,
        scene: &LevelScene,
        frame: &FrameDesc,
        view: &View,
    ) -> (Vec<u8>, blam_render::render::FrameStats) {
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::run_frame;
        let all = VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, targets, |encoder| run_frame(gpu, frame, &scene.scene, &all, caches, view, encoder, targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("a round")
    }

    fn differing_pixels(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count()
    }

    /// The fog screen gate (CE kit and a GPU): on the first kit level with
    /// a cluster whose planar fog has screen layers, a camera inside that
    /// fog (below the plane by half its opaque depth, or anywhere in a fog
    /// region) gets the fog screen stage, and the frame without it differs;
    /// the control, the same cluster's camera far above a fog plane (eye
    /// density 0), gets no stage. Prints each level's fog screens.
    #[test]
    fn ce_fog_screen_draws_inside_the_fog() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_sim::render::render_fog_halo1::PlanarFogSource;
        let Some(gpu) = device::gpu_for("ce_fog_screen_draws_inside_the_fog") else { return };
        let mut levels = 0;
        for (scenario, name) in LEVELS {
            let Some((_, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let assembly = Arc::clone(&ce.view.assembly);
            let screens = assembly.fogs.iter().filter(|fog| fog.screen.layer_count > 0).map(|fog| fog.tag.path.as_str()).collect::<Vec<_>>();
            eprintln!("NOTE {name}: fog tags with screen layers: {screens:?}");
            // The first structure instance whose cluster's planar fog has a
            // screen with layers.
            let found = (0..ce.structure_instances as usize).find_map(|index| {
                let InstanceOrigin::Cluster { bsp, cluster } = scene.origins[index] else { return None };
                let reference = ClusterReference { bsp, cluster };
                let (source, fog) = assembly.planar_fog(reference)?;
                (fog.screen.layer_count > 0 && fog.screen.map.is_some()).then_some((index, reference, source, fog.opaque_depth, fog.tag.path.clone()))
            });
            let Some((index, reference, source, depth, path)) = found else { continue };
            let instance = &scene.scene.instances[index];
            let centre = scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center();
            let (inside, above) = match source {
                PlanarFogSource::Plane { plane, .. } => {
                    let n = [plane.i, plane.j, plane.k];
                    let h = dot(n, centre) - plane.d;
                    let to = |height: f32| [0, 1, 2].map(|k| centre[k] - n[k] * (h - height));
                    (to(-0.5 * depth), Some(to(500.0)))
                }
                PlanarFogSource::Region { .. } => (centre, None),
            };
            let look = |eye: [f32; 3]| {
                let camera = camera_at([eye[0] + 4.0, eye[1] + 1.0, eye[2] - 0.5], [-0.97, -0.24, 0.12], 4.0);
                camera.view(SIZE)
            };
            let view = look(inside);
            ce.view.set(Some(reference), &view);
            let frame = ce.frame();
            let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
            eprintln!("NOTE {name}: fog {path} ({source:?}) in cluster {reference:?}; eye {:?}; stages {names:?}", view.position);
            assert!(names.contains(&"fog screen"), "{name}: a camera inside {path} draws its fog screen");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
            assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{:?}", stats.errors);
            let mut clear = frame.clone();
            clear.stages.retain(|s| s.name != "fog screen");
            let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &clear, &view);
            let changed = differing_pixels(&with, &without);
            eprintln!("NOTE {name}: the fog screen changes {changed} pixels");
            if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = picture.save(dir.join(format!("level_ce_{name}_fog_screen.png")));
                }
            }
            assert!(changed > 100, "{name}: the fog screen changed only {changed} pixels");
            if let Some(above) = above {
                let high = look(above);
                ce.view.set(Some(reference), &high);
                let frame = ce.frame();
                assert!(!frame.stages.iter().any(|s| s.name == "fog screen"), "{name}: far above the fog plane the eye density is 0: no fog screen");
            }
            return;
        }
        if levels > 0 {
            panic!("no kit level had a cluster in a fog with screen layers (3-ce §A.1.1 lists b30, a30, b40)");
        }
        eprintln!("ce_fog_screen_draws_inside_the_fog: kit skipped");
    }

    /// The lens flare gate (CE kit and a GPU): on each kit level with flare
    /// sources, a camera in front of a structure marker looking at it (or,
    /// for a sky light, inside a cluster that sees its sky, looking along
    /// the light), the flare stage changes the frame; the control, the same
    /// camera turned away (the flare behind the eye), changes nothing.
    #[test]
    fn ce_lens_flares_draw() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::games::halo_ce::flares::{FlarePlace, FlareSource};
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        let Some(gpu) = device::gpu_for("ce_lens_flares_draw") else { return };
        let (mut levels, mut sources, mut drawn) = (0, 0usize, false);
        for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let Some(table) = ce.flares.table.as_ref() else {
                eprintln!("NOTE {name}: no lens flare sources");
                continue;
            };
            sources += table.sources.len();
            eprintln!("NOTE {name}: {} flare sources of {} tags; notes {:?}", table.sources.len(), table.tags.len(), ce.flares.notes.iter().take(4).collect::<Vec<_>>());
            // A camera for a source: 3 units in front of a marker looking
            // back at it, or a sky light's direction from inside a cluster
            // that sees its sky.
            let pick = |source: &FlareSource| -> Option<(ClusterReference, [f32; 3], [f32; 3])> {
                match source.place {
                    FlarePlace::Marker { position, forward } => {
                        let eye = [0, 1, 2].map(|k| position[k] + forward[k] * 3.0);
                        let cluster = blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye)?;
                        Some((cluster, eye, forward.map(|c| -c)))
                    }
                    // Object lights have their own gate
                    // (`ce_object_light_flares_draw_and_walls_hide_them`).
                    FlarePlace::Light { .. } => None,
                    FlarePlace::Sky { direction } => {
                        let sky = source.sky?;
                        let index = (0..ce.structure_instances as usize).find(|&i| {
                            let InstanceOrigin::Cluster { bsp, cluster } = scene.origins[i] else { return false };
                            ce.view.assembly.bsp(bsp).and_then(|b| b.clusters.get(usize::from(cluster))).is_some_and(|c| c.sky == Some(sky))
                        })?;
                        let InstanceOrigin::Cluster { bsp, cluster } = scene.origins[index] else { return None };
                        let instance = &scene.scene.instances[index];
                        let bounds = scene.scene.meshes[instance.mesh.0 as usize].desc.bounds;
                        let centre = bounds.center();
                        Some((ClusterReference { bsp, cluster }, [centre[0], centre[1], bounds.max[2] + 2.0], direction))
                    }
                }
            };
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            // Sky lights first, then up to 8 markers.
            let mut order: Vec<&FlareSource> = table.sources.iter().filter(|s| matches!(s.place, FlarePlace::Sky { .. })).collect();
            order.extend(table.sources.iter().filter(|s| matches!(s.place, FlarePlace::Marker { .. })).take(8));
            for source in order {
                let Some((cluster, eye, toward)) = pick(source) else { continue };
                let flat = (toward[0] * toward[0] + toward[1] * toward[1]).sqrt();
                let camera = blam_sim::camera::flying_camera::FlyingCamera {
                    position: blam_tags::math::RealPoint3d { x: eye[0], y: eye[1], z: eye[2] },
                    yaw: toward[1].atan2(toward[0]),
                    pitch: toward[2].atan2(flat.max(1e-6)),
                    fov_y: 0.0,
                    speed: 1.0,
                };
                let view = camera.view(SIZE);
                ce.view.set(Some(cluster), &view);
                let frame = ce.frame();
                if !frame.stages.iter().any(|s| s.name == "lens flares") {
                    continue;
                }
                let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| s.name != "lens flares");
                let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                let changed = differing_pixels(&with, &without);
                eprintln!("NOTE {name}: flare {} ({:?}) from {eye:?}: {changed} pixels", table.tags[source.tag].path, source.place);
                if changed <= 20 {
                    continue;
                }
                // The control: turned round, the flare is behind the eye.
                let away = blam_sim::camera::flying_camera::FlyingCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -camera.pitch, ..camera };
                let away_view = away.view(SIZE);
                ce.view.set(Some(cluster), &away_view);
                let frame = ce.frame();
                let mut only_this = frame;
                for stage in &mut only_this.stages {
                    if stage.name == "lens flares"
                        && let Some(view) = stage.view.as_mut()
                    {
                        let index = table.sources.iter().position(|s| std::ptr::eq(s, source)).expect("a table source") as u32;
                        *view = Arc::new(StageView { view: away_view, visible: Some(VisibleSet { instances: vec![(table.first_instance + index, 1.0)], objects: Vec::new() }), viewport: None });
                    }
                }
                let (turned, _) = settled_frame(gpu, &mut caches, &targets, &scene, &only_this, &away_view);
                let mut bare = only_this.clone();
                bare.stages.retain(|s| s.name != "lens flares");
                let (turned_bare, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &away_view);
                let behind = differing_pixels(&turned, &turned_bare);
                eprintln!("NOTE {name}: turned away, the same flare changes {behind} pixels");
                assert_eq!(behind, 0, "{name}: a flare behind the eye draws nothing");
                if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                    let dir = std::path::PathBuf::from(dir);
                    let _ = std::fs::create_dir_all(&dir);
                    if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                        let _ = picture.save(dir.join(format!("level_ce_{name}_flare.png")));
                    }
                }
                drawn = true;
                break;
            }
        }
        if levels == 0 {
            eprintln!("ce_lens_flares_draw: kit skipped");
            return;
        }
        assert!(sources > 0, "no kit level submitted a lens flare (bloodgulch's sky has a sun light)");
        assert!(drawn, "{sources} flare sources, and none changed a level's pixels");
    }

    /// The object light flare gate (G-CE3; CE kit and a GPU). Every kit
    /// level's object lights with a lens flare are counted (sources, and
    /// those lit at rest: `lights_preprocess_scene` submits nothing for a
    /// black light). For a lit one, a camera inside the level with a clear
    /// line to it, looking at it, draws its flare alone (> 20 pixels change
    /// against the frame without it); the must-fail control, the same light
    /// seen from an eye inside the level whose line to it a structure wall
    /// crosses (a front-facing, visible collision surface well before the
    /// light), draws nothing (≤ 2 pixels): its occlusion square is hidden.
    #[test]
    fn ce_object_light_flares_draw_and_walls_hide_them() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::games::halo_ce::flares::FlarePlace;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_sim::physics::collision_bsp::CollisionTestFlags;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster;
        use blam_tags::math::{RealPoint3d, RealVector3d};
        let Some(gpu) = device::gpu_for("ce_object_light_flares_draw_and_walls_hide_them") else { return };
        let (mut levels, mut sources, mut lit, mut drawn, mut walled) = (0, 0usize, 0usize, 0usize, 0usize);
        let mut a10_lit = None;
        for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let Some(table) = ce.flares.table.as_ref() else {
                eprintln!("NOTE {name}: no lens flare sources");
                continue;
            };
            let lights: Vec<usize> = (0..table.sources.len()).filter(|&i| matches!(table.sources[i].place, FlarePlace::Light { .. })).collect();
            let lit_here: Vec<usize> = lights.iter().copied().filter(|&i| table.source_at(i, 0.0).is_some_and(|s| s.color[3] > 0.0)).collect();
            sources += lights.len();
            lit += lit_here.len();
            if name == "a10" {
                a10_lit = Some(lit_here.len());
            }
            eprintln!(
                "NOTE {name}: {} object light flares, {} lit at rest ({:?})",
                lights.len(),
                lit_here.len(),
                lit_here.iter().take(6).map(|&i| &table.tags[table.sources[i].tag].path).collect::<Vec<_>>()
            );
            let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
            // The first structure hit on the line from `eye` to `p`, as a
            // fraction of it.
            let hit = |eye: [f32; 3], p: [f32; 3]| {
                level
                    .collision
                    .test_vector(level.active, RealPoint3d { x: eye[0], y: eye[1], z: eye[2] }, RealVector3d { i: p[0] - eye[0], j: p[1] - eye[1], k: p[2] - eye[2] }, flags)
                    .map(|h| h.t)
            };
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            // The pixels source `index` alone changes from `eye` looking at
            // it; `None` with no cluster there or no flare stage.
            let mut changed_from = |index: usize, eye: [f32; 3], p: [f32; 3]| -> Option<usize> {
                let cluster = halo1_camera_cluster(&level, eye)?;
                let toward = normalize(sub(p, eye));
                let flat = (toward[0] * toward[0] + toward[1] * toward[1]).sqrt();
                let camera = blam_sim::camera::flying_camera::FlyingCamera {
                    position: RealPoint3d { x: eye[0], y: eye[1], z: eye[2] },
                    yaw: toward[1].atan2(toward[0]),
                    pitch: toward[2].atan2(flat.max(1e-6)),
                    fov_y: 0.0,
                    speed: 1.0,
                };
                let view = camera.view(SIZE);
                ce.view.set(Some(cluster), &view);
                let mut frame = ce.frame();
                let stage = frame.stages.iter_mut().find(|s| s.name == "lens flares")?;
                *stage.view.as_mut()? = Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(table.first_instance + index as u32, 1.0)], objects: Vec::new() }), viewport: None });
                let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| s.name != "lens flares");
                let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                Some(differing_pixels(&with, &without))
            };
            let mut directions: Vec<[f32; 3]> = Vec::new();
            for x in -1i32..=1 {
                for y in -1i32..=1 {
                    for z in -1i32..=1 {
                        if (x, y, z) != (0, 0, 0) {
                            directions.push(normalize([x as f32, y as f32, z as f32]));
                        }
                    }
                }
            }
            for &index in lit_here.iter().take(8) {
                let source = table.source_at(index, 0.0).expect("a source");
                let FlarePlace::Light { position: p, forward, .. } = source.place else { continue };
                let radius = table.tags[source.tag].occlusion_radius;
                // In view: along the light's forward first, then round it,
                // a clear line to it.
                let mut eyes: Vec<[f32; 3]> = [1.5f32, 3.0, 6.0].iter().map(|&d| [0, 1, 2].map(|k| p[k] + forward[k] * d)).collect();
                eyes.extend(directions.iter().flat_map(|d| [3.0f32, 6.0].map(|r| [0, 1, 2].map(|k| p[k] + d[k] * r))));
                let mut seen = false;
                for eye in eyes {
                    if hit(eye, p).is_some() {
                        continue;
                    }
                    let Some(changed) = changed_from(index, eye, p) else { continue };
                    eprintln!("NOTE {name}: light flare {} at {p:?} from {eye:?}: {changed} pixels", table.tags[source.tag].path);
                    if changed > 20 {
                        seen = true;
                        drawn += 1;
                        break;
                    }
                }
                if !seen {
                    continue;
                }
                // The control: an eye in the level behind a wall.
                let mut walls = directions.iter().flat_map(|d| [4.0f32, 8.0, 16.0, 32.0].map(|r| [0, 1, 2].map(|k| p[k] + d[k] * r)));
                let behind = walls.find_map(|eye| {
                    let length = dot(sub(p, eye), sub(p, eye)).sqrt();
                    let t = hit(eye, p)?;
                    (t * length < length - radius - 1.0).then_some(eye)
                });
                let Some(eye) = behind else {
                    eprintln!("NOTE {name}: no eye behind a wall from this light");
                    continue;
                };
                let Some(changed) = changed_from(index, eye, p) else { continue };
                eprintln!("NOTE {name}: the same flare from {eye:?}, behind a wall: {changed} pixels");
                assert!(changed <= 2, "{name}: a wall between the eye and the light hides its flare ({changed} pixels)");
                walled += 1;
                break;
            }
        }
        if levels == 0 {
            eprintln!("ce_object_light_flares_draw_and_walls_hide_them: kit skipped");
            return;
        }
        eprintln!("object light flares: {sources} sources, {lit} lit at rest, {drawn} drawn in view, {walled} hidden behind a wall");
        if let Some(a10) = a10_lit {
            assert!(a10 > 0, "a10 places `scenery\\light lens flare` scenery: its light flares are lit at rest");
        }
        assert!(drawn > 0, "{lit} lit object light flares, and none drew in view");
        assert!(walled > 0, "no lit object light flare was tested behind a wall");
    }

    /// The sun glow gate (CE kit and a GPU): on each kit level with a sky
    /// light whose flare draws a sun glow (bloodgulch's `clear afternoon\sun`,
    /// occlusion radius 50), a camera inside a cluster that sees the sky,
    /// looking along the light, gets the glow's chain after the lens
    /// flares, and the frame without it is darker (more than 20 pixels
    /// differ, the summed colour rises: the quads add). Controls that must
    /// agree where the glow differs: the chain with its mask's draw left out
    /// (nothing passes the depth, as behind a wall) changes nothing; the
    /// camera turned away draws no chain.
    #[test]
    fn ce_sun_glow_follows_the_flares() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::games::halo_ce::flares::FlarePlace;
        use crate::app::model_preview::next::games::halo_ce::sun_glow::{SUN_GLOW_STAGE_NAMES, draws_sun_glow};
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        let Some(gpu) = device::gpu_for("ce_sun_glow_follows_the_flares") else { return };
        let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
        let is_glow = |name: &str| SUN_GLOW_STAGE_NAMES.contains(&name);
        let (mut levels, mut suns, mut drawn) = (0, 0usize, false);
        'levels: for (scenario, name) in LEVELS {
            let Some((_, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let Some(table) = ce.flares.table.as_ref() else { continue };
            let placed = ce.sun_glow.table.as_ref().map_or(0, |t| t.entries.len());
            let expected = table.sources.iter().filter(|s| draws_sun_glow(&table.tags[s.tag])).count();
            assert_eq!(placed, expected, "{name}: every sun flare source gets a glow");
            suns += placed;
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            for source in table.sources.iter().filter(|s| draws_sun_glow(&table.tags[s.tag])) {
                let (FlarePlace::Sky { direction }, Some(sky)) = (source.place, source.sky) else { continue };
                // Every cluster that sees the sky, up to 8: a camera above
                // its mesh, looking along the light.
                let clusters: Vec<usize> = (0..ce.structure_instances as usize)
                    .filter(|&i| {
                        let InstanceOrigin::Cluster { bsp, cluster } = scene.origins[i] else { return false };
                        ce.view.assembly.bsp(bsp).and_then(|b| b.clusters.get(usize::from(cluster))).is_some_and(|c| c.sky == Some(sky))
                    })
                    .take(8)
                    .collect();
                for index in clusters {
                    let InstanceOrigin::Cluster { bsp, cluster } = scene.origins[index] else { continue };
                    let bounds = scene.scene.meshes[scene.scene.instances[index].mesh.0 as usize].desc.bounds;
                    let centre = bounds.center();
                    let eye = [centre[0], centre[1], bounds.max[2] + 2.0];
                    let flat = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt();
                    let camera = blam_sim::camera::flying_camera::FlyingCamera {
                        position: blam_tags::math::RealPoint3d { x: eye[0], y: eye[1], z: eye[2] },
                        yaw: direction[1].atan2(direction[0]),
                        pitch: direction[2].atan2(flat.max(1e-6)),
                        fov_y: 0.0,
                        speed: 1.0,
                    };
                    let view = camera.view(SIZE);
                    let reference = ClusterReference { bsp, cluster };
                    ce.view.set(Some(reference), &view);
                    let frame = ce.frame();
                    let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
                    let Some(first) = names.iter().position(|n| is_glow(n)) else { continue };
                    let flare = names.iter().position(|n| *n == "lens flares").expect("the glow follows the flare stage");
                    assert!(flare < first && names[first..].iter().all(|n| is_glow(n)), "{name}: the glow is last, after the flares: {names:?}");
                    let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                    assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                    let mut bare = frame.clone();
                    bare.stages.retain(|s| !is_glow(s.name));
                    let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                    let changed = differing_pixels(&with, &without);
                    eprintln!("NOTE {name}: sun glow of {} from {eye:?}: {changed} pixels, sum {} → {}", table.tags[source.tag].path, sum(&without), sum(&with));
                    if changed <= 20 {
                        continue;
                    }
                    assert!(sum(&with) > sum(&without), "{name}: the glow adds");
                    // The control: the mask's draw left out, the mask stays
                    // clear and the chain adds nothing.
                    let mut unmasked = frame.clone();
                    for stage in &mut unmasked.stages {
                        if stage.name == SUN_GLOW_STAGE_NAMES[0]
                            && let Some(own) = stage.view.as_mut()
                        {
                            *own = Arc::new(StageView { view: own.view, visible: Some(VisibleSet::default()), viewport: None });
                        }
                    }
                    let (hidden, _) = settled_frame(gpu, &mut caches, &targets, &scene, &unmasked, &view);
                    let control = differing_pixels(&hidden, &without);
                    eprintln!("NOTE {name}: with no mask the glow changes {control} pixels");
                    assert_eq!(control, 0, "{name}: a sun nothing shows draws no glow");
                    // Turned away, no chain.
                    let away = blam_sim::camera::flying_camera::FlyingCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -camera.pitch, ..camera };
                    ce.view.set(Some(reference), &away.view(SIZE));
                    assert!(!ce.frame().stages.iter().any(|s| is_glow(s.name)), "{name}: a sun behind the eye draws no glow");
                    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                        let dir = std::path::PathBuf::from(dir);
                        let _ = std::fs::create_dir_all(&dir);
                        if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                            let _ = picture.save(dir.join(format!("level_ce_{name}_sun_glow.png")));
                        }
                    }
                    drawn = true;
                    break 'levels;
                }
            }
        }
        if levels == 0 {
            eprintln!("ce_sun_glow_follows_the_flares: kit skipped");
            return;
        }
        assert!(suns > 0, "no kit level has a sun flare (bloodgulch's sky light has `clear afternoon\\sun`)");
        assert!(drawn, "{suns} sun flare sources, and no camera saw a glow");
    }

    /// W10b's object gate (CE kit, no GPU), over the kit levels: an object's
    /// function inputs are its type's resting ones, except a device's
    /// `power` and `position` as the scenario places it (the must-disagree
    /// case: some `initially off` device with a `power` input reads 0 where
    /// the resting value is 1); every dynamic light sits near its object
    /// (within four radii and a unit of its bounding sphere); every caster
    /// in the shadow table belongs to an object that casts. Prints the
    /// counts.
    #[test]
    fn ce_objects_take_functions_lights_and_shadows() {
        use crate::app::model_preview::next::games::halo_ce::level_objects::input_names;
        let (mut levels, mut switched_off) = (0, 0usize);
        for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let source = LevelSource { tags_root: crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe), game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
            let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
            let mut with_functions = 0;
            for (index, object) in level.objects.iter().enumerate() {
                let Some(state) = ce.objects.values.get(index).and_then(|v| v.object_functions.clone()) else { continue };
                with_functions += 1;
                let placement = &level.scenario.placements[object.placement as usize];
                let rest = state.functions.inputs_for(&HashMap::new(), (0, 0));
                if !placement.kind.is_device() {
                    assert_eq!(state.inputs, rest, "{name}: object {index} is no device: its inputs rest");
                    continue;
                }
                let Some(definition) = placement.definition.as_ref() else { continue };
                let Ok(tag) = provider.read_tag(&definition.group, &definition.path) else { continue };
                let names = input_names(&tag);
                let device = placement.device.as_ref();
                for (slot, input) in names.iter().enumerate() {
                    if input.as_deref() == Some("power") && device.is_some_and(|d| d.power_group.is_none()) {
                        let off = device.is_some_and(|d| d.initially_off);
                        assert_eq!(state.inputs[slot], if off { 0.0 } else { 1.0 }, "{name}: object {index} power");
                        if off && rest[slot] != state.inputs[slot] {
                            switched_off += 1;
                        }
                    }
                }
            }
            // Each object's sphere: the definition's bounding offset and
            // radius (a Halo CE placement carries no bounds, so its own
            // sphere is a point of radius 0, against which every marker
            // light read as misplaced).
            let with_radius = ce.objects.spheres.iter().filter(|(_, r)| *r > 0.0).count();
            assert!(with_radius > 0, "{name}: no object has a bounding radius");
            for light in &ce.objects.lights {
                let (c, r) = ce.objects.spheres[light.object];
                let d = [light.position[0] - c[0], light.position[1] - c[1], light.position[2] - c[2]];
                let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                assert!(distance <= 4.0 * r + 1.0, "{name}: light of object {} is {distance} from its sphere (r {r})", light.object);
            }
            let lit = ce.objects.values.iter().filter(|v| v.points.iter().any(|row| row != &[0.0; 4])).count();
            for caster in &ce.shadows.casters {
                assert!(ce.view.assembly.object_lights[caster.object].casts_shadow, "{name}: caster {} does not cast", caster.object);
            }
            eprintln!(
                "NOTE {name}: {with_functions} objects with functions, {with_radius} with a bounding radius, {} modified, {} dynamic lights ({:?} triangles), {lit} objects lit by them, {} casters ({:?} triangles)",
                ce.objects.modified,
                ce.objects.lights.len(),
                ce.lights.triangles,
                ce.shadows.casters.len(),
                ce.shadows.casters.iter().map(|c| c.triangles).collect::<Vec<_>>()
            );
        }
        if levels == 0 {
            eprintln!("ce_objects_take_functions_lights_and_shadows: kit skipped");
            return;
        }
        assert!(switched_off > 0, "no initially-off device read power 0: the device inputs never disagree with the resting ones");
    }

    /// The object shadow gate (CE kit and a GPU): on the first kit level
    /// with a caster that darkens its ground, a camera above it looking down
    /// its shadow vector gets the caster's three stages, and the frame
    /// without them is lighter (more than 30 pixels differ, the summed
    /// colour falls); the control, the same frame with the map's mirror left
    /// out (the map stays clear), changes nothing.
    #[test]
    fn ce_object_shadows_darken_the_structure() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        let Some(gpu) = device::gpu_for("ce_object_shadows_darken_the_structure") else { return };
        let shadow_stages = ["shadow map", "shadow blur", "shadows"];
        let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
        let (mut levels, mut casters, mut drawn) = (0, 0usize, false);
        'levels: for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            casters += ce.shadows.casters.len();
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            for caster in ce.shadows.casters.iter().take(8) {
                let m = caster.material.matrix;
                let target = [0, 1, 2].map(|k| m.position[k] + m.up[k] * m.radius);
                let camera = camera_at(target, m.up.map(|c| -c), (4.0 * m.radius).max(1.5));
                let view = camera.view(SIZE);
                let eye = [camera.position.x, camera.position.y, camera.position.z];
                let cluster = blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye);
                ce.view.set(cluster, &view);
                let frame = ce.frame();
                if !frame.stages.iter().any(|s| s.name == "shadows") {
                    eprintln!("NOTE {name}: caster {} casts nothing from above ({} px)", caster.object, crate::app::model_preview::next::games::halo_ce::shadows::caster_pixels(&m, &view));
                    continue;
                }
                let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| !shadow_stages.contains(&s.name));
                let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                let changed = differing_pixels(&with, &without);
                eprintln!("NOTE {name}: caster {} ({} receiver triangles): {changed} pixels, sum {} → {}", caster.object, caster.triangles, sum(&without), sum(&with));
                if changed <= 30 {
                    continue;
                }
                assert!(sum(&with) < sum(&without), "{name}: a shadow darkens");
                // The control: the map's mirror left out, the map stays 0.
                let mut empty = frame.clone();
                for stage in &mut empty.stages {
                    if stage.name == "shadow map"
                        && let Some(own) = stage.view.as_mut()
                    {
                        *own = Arc::new(StageView { view: own.view, visible: Some(VisibleSet::default()), viewport: None });
                    }
                }
                let (unmapped, _) = settled_frame(gpu, &mut caches, &targets, &scene, &empty, &view);
                let control = differing_pixels(&unmapped, &without);
                eprintln!("NOTE {name}: with an empty map: {control} pixels");
                assert_eq!(control, 0, "{name}: an empty shadow map darkens nothing");
                if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                    let dir = std::path::PathBuf::from(dir);
                    let _ = std::fs::create_dir_all(&dir);
                    if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                        let _ = picture.save(dir.join(format!("level_ce_{name}_shadow.png")));
                    }
                }
                drawn = true;
                break 'levels;
            }
        }
        if levels == 0 {
            eprintln!("ce_object_shadows_darken_the_structure: kit skipped");
            return;
        }
        assert!(casters > 0, "no kit level has a shadow caster (bloodgulch's vehicles cast)");
        assert!(drawn, "{casters} casters, and none darkened a level's pixels");
    }

    /// F16 issue 19 (CE kit, no GPU): a caster the view does not render cast
    /// a huge soft shadow (a10b's corridor at (−36.59, −12.40, 0.90)). The
    /// game shadows only the objects `render_objects` found through the
    /// visible clusters (`CeLevelView::set_rendered_objects`). From the
    /// corridor no caster casts. Over a10's own casters, from a camera
    /// beside a caster aimed at another's sphere, some caster in the
    /// frustum that the walk does not render casts nothing (the control: the
    /// old frustum rule casts it). A caster in plain view keeps its shadow:
    /// bloodgulch's warthog by the red base, seen from (22, −95, 4).
    #[test]
    fn a10_casts_no_shadow_of_an_object_it_does_not_render() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo_ce::shadows::casts_in;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        /// From `camera`: the casters that cast by the walk, and by the frustum alone.
        fn casting(level: &Level, scene: &LevelScene, camera: &FlyingCamera) -> (Vec<usize>, Vec<usize>) {
            let ce = scene.ce.as_ref().expect("a CE part");
            let mut state = CameraClusterState::default();
            super::super::debug_frame::visible_level(level, scene, camera, SIZE, false, &mut state);
            let view = camera.view(SIZE);
            let rendered = ce.view.rendered_objects().expect("the walk sets the rendered objects");
            let by_walk = ce.shadows.casters.iter().filter(|c| casts_in(c, &view, Some(&rendered))).map(|c| c.object).collect();
            let by_frustum = ce.shadows.casters.iter().filter(|c| casts_in(c, &view, None)).map(|c| c.object).collect();
            (by_walk, by_frustum)
        }
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(crate::core::game::GameId::HaloCe), None, SIZE);
        let at = |x: f32, y: f32, z: f32, yaw: f32, pitch: f32| FlyingCamera { position: blam_tags::math::RealPoint3d { x, y, z }, yaw, pitch, fov_y, speed: 1.0 };
        let Some((level, scene)) = compose("levels\\a10\\a10") else { return };
        let ce = scene.ce.as_ref().expect("a CE part");
        let (by_walk, _) = casting(&level, &scene, &at(-36.59, -12.40, 0.90, 4.71, -0.3));
        assert!(by_walk.is_empty(), "the corridor renders no caster, yet {by_walk:?} cast");
        let casters: Vec<([f32; 3], f32, usize)> =
            ce.shadows.casters.iter().take(16).map(|c| (c.material.matrix.position, c.material.matrix.radius, c.object)).collect();
        assert!(casters.len() > 1, "a10 has {} casters", casters.len());
        let dropped = casters.iter().find_map(|&(from, from_radius, _)| {
            casters.iter().find_map(|&(to, _, object)| {
                let d = [0, 1, 2].map(|k| from[k] - to[k]);
                let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if length < 1e-3 {
                    return None;
                }
                // Just outside the first caster's sphere, looking at the other's.
                let camera = FlyingCamera { fov_y, ..camera_at(to, d.map(|c| c / length), (length - from_radius - 0.5).max(1.0)) };
                let (by_walk, by_frustum) = casting(&level, &scene, &camera);
                (by_frustum.contains(&object) && !by_walk.contains(&object)).then_some((object, camera.position))
            })
        });
        eprintln!("NOTE a10: dropped {dropped:?}");
        assert!(dropped.is_some(), "control: no caster in a camera's frustum went unrendered, so the rule was never exercised");
        // A caster in plain view keeps its shadow.
        let Some((level, scene)) = compose("levels\\test\\bloodgulch\\bloodgulch") else { return };
        let (by_walk, _) = casting(&level, &scene, &at(22.0, -95.0, 4.0, 0.9, -0.45));
        let warthog = by_walk.iter().any(|&object| {
            let placement = level.objects.get(object).and_then(|o| level.scenario.placements.get(o.placement as usize));
            placement.and_then(|p| p.definition.as_ref()).is_some_and(|d| d.path.contains("warthog"))
        });
        assert!(warthog, "bloodgulch's warthog in plain view keeps its shadow (casters by the walk: {by_walk:?})");
    }

    /// The dynamic light gate (CE kit and a GPU): on the first kit level
    /// with a dynamic light that reaches structure, a camera on the light's
    /// side of one of its receivers, looking at it (objects left out of
    /// both frames), gets the light stage, and the frame without it is
    /// darker (more than 20 pixels differ, the summed colour rises); the
    /// control, the stage cut to that receiver and the camera turned away,
    /// changes nothing.
    #[test]
    fn ce_dynamic_lights_add_to_the_structure() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        let Some(gpu) = device::gpu_for("ce_dynamic_lights_add_to_the_structure") else { return };
        let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
        let (mut levels, mut lights, mut drawn) = (0, 0usize, false);
        'levels: for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            lights += ce.objects.lights.len();
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let mut tried = 0;
            for (light, receivers) in ce.objects.lights.iter().zip(&ce.lights.per_light) {
                let Some(&receiver) = receivers.first() else { continue };
                if tried >= 8 {
                    break;
                }
                tried += 1;
                let bounds = scene.scene.meshes[scene.scene.instances[receiver as usize].mesh.0 as usize].desc.bounds;
                let centre = bounds.center();
                let toward = sub(light.position, centre);
                let distance = dot(toward, toward).sqrt();
                let from = if distance > 1e-3 { normalize(toward) } else { [0.0, 0.0, 1.0] };
                let camera = camera_at(centre, from, distance.max(1.5));
                let view = camera.view(SIZE);
                let eye = [camera.position.x, camera.position.y, camera.position.z];
                ce.view.set(blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye), &view);
                let mut frame = ce.frame();
                frame.stages.retain(|s| s.name != "objects" && s.name != "object decals");
                let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                let mut bare = frame.clone();
                bare.stages.retain(|s| s.name != "dynamic lights");
                let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                let changed = differing_pixels(&with, &without);
                eprintln!("NOTE {name}: light {} of object {} (radius {}, colour {:?}): {changed} pixels", light.definition.tag.path, light.object, light.radius(0.0), light.color(0.0));
                if changed <= 20 {
                    continue;
                }
                assert!(sum(&with) > sum(&without), "{name}: a light adds");
                // The control: only this receiver, the camera turned away.
                let away = blam_sim::camera::flying_camera::FlyingCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -camera.pitch, ..camera };
                let away_view = away.view(SIZE);
                ce.view.set(blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye), &away_view);
                let mut turned = ce.frame();
                turned.stages.retain(|s| s.name != "objects" && s.name != "object decals");
                for stage in &mut turned.stages {
                    if stage.name == "dynamic lights" {
                        *stage = ce_light_stage(away_view, &[receiver]);
                    }
                }
                let (lit, _) = settled_frame(gpu, &mut caches, &targets, &scene, &turned, &away_view);
                let mut turned_bare = turned.clone();
                turned_bare.stages.retain(|s| s.name != "dynamic lights");
                let (unlit, _) = settled_frame(gpu, &mut caches, &targets, &scene, &turned_bare, &away_view);
                let behind = differing_pixels(&lit, &unlit);
                eprintln!("NOTE {name}: turned away, the receiver changes {behind} pixels");
                assert_eq!(behind, 0, "{name}: a receiver behind the eye draws nothing");
                if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                    let dir = std::path::PathBuf::from(dir);
                    let _ = std::fs::create_dir_all(&dir);
                    if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                        let _ = picture.save(dir.join(format!("level_ce_{name}_light.png")));
                    }
                }
                drawn = true;
                break 'levels;
            }
        }
        if levels == 0 {
            eprintln!("ce_dynamic_lights_add_to_the_structure: kit skipped");
            return;
        }
        if lights == 0 {
            eprintln!("NOTE ce_dynamic_lights_add_to_the_structure: no kit level has a dynamic light on a placed object");
            return;
        }
        assert!(drawn, "{lights} dynamic lights, and none lit a level's pixels");
    }

    /// The specular light gate (CE kit and a GPU), the levels composed with
    /// units' integrated lights on: at rest every kit light reaching a
    /// specular environment (the cyborgs' flashlights, the warthogs'
    /// headlights) is black (its `primary scale` function reads the
    /// `integrated light` inputs, 0 as a level starts), and the game's pass
    /// skips a light of no brightness (`0x84D510`). On the first kit level
    /// with a lit dynamic light that reaches a specular environment, a camera
    /// on the light's side of one of its specular receivers, looking at it
    /// (eye and light on one side, where the highlight peaks; objects left
    /// out), gets the specular stage before the reflection mask, and the
    /// frame without it is darker (more than 8 pixels differ, the summed
    /// colour rises); the control, the stage cut to that receiver and the
    /// camera turned away, changes nothing.
    #[test]
    fn ce_specular_lights_highlight_the_structure() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        let Some(gpu) = device::gpu_for("ce_specular_lights_highlight_the_structure") else { return };
        let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
        let (mut levels, mut reaching, mut drawn) = (0, 0usize, false);
        let on = CeComposeOptions { integrated_lights_on: true };
        'levels: for (scenario, name) in LEVELS {
            // The must-disagree case for the lights' state: at rest the same
            // level's lights that reach specular environments are all black.
            if let Some((_, rest)) = compose(scenario) {
                let ce = rest.ce.as_ref().expect("a CE part");
                let lit = ce.objects.lights.iter().zip(&ce.specular.per_light).filter(|(light, r)| !r.is_empty() && light.color(0.0) != [0.0; 3]).count();
                eprintln!("NOTE {name}: at rest, {lit} lit lights reach a specular environment");
            }
            let Some((level, scene)) = compose_with(scenario, on) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            reaching += ce.objects.lights.iter().zip(&ce.specular.per_light).filter(|(light, r)| !r.is_empty() && light.color(0.0) != [0.0; 3] && light.radius(0.0) > 0.0).count();
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let mut tried = 0;
            for (light, receivers) in ce.objects.lights.iter().zip(&ce.specular.per_light) {
                if tried >= 8 {
                    break;
                }
                // A black light draws nothing (`0x84D510`).
                if light.color(0.0) == [0.0; 3] || light.radius(0.0) <= 0.0 {
                    continue;
                }
                for &receiver in receivers.iter().take(2) {
                    tried += 1;
                    let bounds = scene.scene.meshes[scene.scene.instances[receiver as usize].mesh.0 as usize].desc.bounds;
                    let centre = bounds.center();
                    let toward = sub(light.position, centre);
                    let distance = dot(toward, toward).sqrt();
                    let from = if distance > 1e-3 { normalize(toward) } else { [0.0, 0.0, 1.0] };
                    let camera = camera_at(centre, from, distance.max(1.5));
                    let view = camera.view(SIZE);
                    let eye = [camera.position.x, camera.position.y, camera.position.z];
                    ce.view.set(blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye), &view);
                    let mut frame = ce.frame();
                    frame.stages.retain(|s| s.name != "objects" && s.name != "object decals");
                    let at = frame.stages.iter().position(|s| s.name == "specular lights").expect("the specular stage");
                    let mask = frame.stages.iter().position(|s| s.name == "reflection mask").expect("the reflection mask stage");
                    assert!(at < mask, "{name}: pass 12 before pass 13");
                    let (with, stats) = settled_frame(gpu, &mut caches, &targets, &scene, &frame, &view);
                    assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{name}: {:?}", stats.errors);
                    let mut bare = frame.clone();
                    bare.stages.retain(|s| s.name != "specular lights");
                    let (without, _) = settled_frame(gpu, &mut caches, &targets, &scene, &bare, &view);
                    let changed = differing_pixels(&with, &without);
                    eprintln!("NOTE {name}: specular of {} on object {} (radius {}, colour {:?}): {changed} pixels", light.definition.tag.path, light.object, light.radius(0.0), light.color(0.0));
                    if changed <= 8 {
                        continue;
                    }
                    assert!(sum(&with) > sum(&without), "{name}: a highlight adds");
                    // The control: only this receiver, the camera turned away.
                    let away = blam_sim::camera::flying_camera::FlyingCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -camera.pitch, ..camera };
                    let away_view = away.view(SIZE);
                    ce.view.set(blam_sim::scenario::scenario_level_assembly_halo1::halo1_camera_cluster(&level, eye), &away_view);
                    let mut turned = ce.frame();
                    turned.stages.retain(|s| s.name != "objects" && s.name != "object decals");
                    for stage in &mut turned.stages {
                        if stage.name == "specular lights" {
                            *stage = ce_specular_stage(away_view, &[receiver]);
                        }
                    }
                    let (lit, _) = settled_frame(gpu, &mut caches, &targets, &scene, &turned, &away_view);
                    let mut turned_bare = turned.clone();
                    turned_bare.stages.retain(|s| s.name != "specular lights");
                    let (unlit, _) = settled_frame(gpu, &mut caches, &targets, &scene, &turned_bare, &away_view);
                    let behind = differing_pixels(&lit, &unlit);
                    eprintln!("NOTE {name}: turned away, the specular receiver changes {behind} pixels");
                    assert_eq!(behind, 0, "{name}: a receiver behind the eye draws nothing");
                    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                        let dir = std::path::PathBuf::from(dir);
                        let _ = std::fs::create_dir_all(&dir);
                        if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                            let _ = picture.save(dir.join(format!("level_ce_{name}_specular.png")));
                        }
                    }
                    drawn = true;
                    break 'levels;
                }
            }
        }
        if levels == 0 {
            eprintln!("ce_specular_lights_highlight_the_structure: kit skipped");
            return;
        }
        // The kit's specular-reaching lights are units' integrated lights:
        // switched on, some must be lit (else the inputs are not the ones
        // their functions read).
        assert!(reaching > 0, "with integrated lights on, no kit light reaching a specular environment is lit");
        assert!(drawn, "{reaching} lit lights reach specular environments, and none highlighted a level's pixels");
    }

    /// Issue 18: a kit whose tags folder is not its root's own `tags` (the
    /// reporter's `haloce_mcc\test\tags`) finds its shader source in the
    /// root the kit names, and every environment translates. Control: the
    /// same tags with no root named look beside the tags folder, find no
    /// `shaders\fx`, and translate nothing (what drew the level blank),
    /// and then the structure and the sky still draw, plainly, with one
    /// warning saying so.
    #[cfg(unix)]
    #[test]
    fn ce_level_reads_its_shaders_from_the_named_kit_root() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::games::halo_ce::structure::LIGHTMAP;
        use blam_render::render_methods::render_method_submit::VertexKind;
        let scenario = LEVELS[4].0;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        let root = tags.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        let fx = root.join("shaders").join("fx");
        if !file.exists() || !fx.is_dir() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", if file.exists() { &fx } else { &file });
            return;
        }
        // The tags, moved under a folder with no shader source beside them.
        let elsewhere = std::env::temp_dir().join(format!("baboon-ce-kit-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&elsewhere);
        std::fs::create_dir_all(&elsewhere).expect("a scratch folder");
        let moved = elsewhere.join("tags");
        std::os::unix::fs::symlink(&tags, &moved).expect("the tags linked");
        let build = |kit_root: Option<std::path::PathBuf>| {
            let source = LevelSource { tags_root: moved.clone(), game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root };
            let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("the level loads");
            let assembly = halo1_level_assembly(&level, &provider);
            build_halo1_level_scene_with(&level, &source, assembly, CeComposeOptions::default())
        };
        let named = build(Some(root));
        let unnamed = build(None);
        let _ = std::fs::remove_dir_all(&elsewhere);
        let (named_ce, unnamed_ce) = (named.ce.as_ref().expect("a CE part"), unnamed.ce.as_ref().expect("a CE part"));
        assert!(named_ce.environments > 0 && named_ce.structure_instances > 0, "the named root's shader source translates the environments");
        assert_eq!(plain_warning(&named_ce.notes), None, "with the named root nothing is drawn plainly");
        // Control: no root named, nothing translates ...
        assert_eq!(unnamed_ce.environments, 0, "beside the moved tags there is no shader source");
        let warning = plain_warning(&unnamed_ce.notes).expect("a warning that materials are drawn plainly");
        // ... and the level is drawn plainly, not left blank.
        assert_eq!(unnamed_ce.structure_instances, named_ce.structure_instances, "every structure instance drawn plainly: {warning}");
        let skies = |ce: &CePart| ce.objects.skies.iter().map(|(_, instances)| instances.len()).sum::<usize>();
        assert!(skies(unnamed_ce) > 0 && skies(unnamed_ce) == skies(named_ce), "the sky drawn plainly");
        // Every structure part answers its stage: an opaque one the lightmap
        // stage, a transparent one its shader's slot.
        use blam_render::render::render_mesh::PartKind;
        let scene = &unnamed.scene;
        let slots = [IMMEDIATE, TRANSPARENT_WATER, TRANSPARENT, MIRROR_GLASS];
        for instance in scene.instances.iter().take(unnamed_ce.structure_instances as usize) {
            for part in &scene.meshes[instance.mesh.0 as usize].desc.parts {
                let passes = &scene.materials[part.material.0 as usize].passes;
                let answers = |entry| passes.pass(entry, VertexKind::World).is_some();
                let drawn = if part.kind == PartKind::Opaque { answers(LIGHTMAP) } else { slots.into_iter().any(answers) };
                assert!(drawn, "a plain structure part ({:?}) answers no stage", part.kind);
            }
        }
    }
}
