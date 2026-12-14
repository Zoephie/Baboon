//! A Halo 4 level dressed for its game frame, on the load's worker (H4-B).
//!
//! After `scene_build::build_level_scene` (every active BSP's meshes, its
//! clusters and its instances, the prefab merge already in the structure):
//!
//! 1. **Lightmaps.** Per BSP, H4-A's `halo4_bsp_lighting` (the `Lbsp` the
//!    loader kept as valid, or none): the compress, scale and sun constants,
//!    each instance's entry (`update_cluster_instance_stream_and_determine_
//!    lighting_attributes`, M 0x14088ECB0), and the six per-pixel and two
//!    per-vertex textures (`MaterialSubmitSetLightmapBSP`: 1-h4 §3.3), bound
//!    by the shader's names; `ps_lightmap_sharpen_falloff` is
//!    `rasterizer_globals.material textures[0]`.
//! 2. **Materials.** Each BSP material (a `material` tag) resolved as the GL
//!    preview resolves it (`resolve_h4_material`: the bake, the maps, the
//!    per-draw functions), then one [`H4Material`] per (material, lit
//!    technique, vertex type): `albedo` and the part's lit entry for opaque
//!    materials, the single-pass twin for blended ones (`world` for cluster
//!    parts, `rigid` for instances: 1-h4 §3.6). A cluster part takes
//!    per-pixel or per-vertex by its `per vertex lightmap part` flag
//!    (`render_cluster_mesh_part`, M 0x14088C6F0); an instance takes its
//!    record's entry. `vertex_color_lighting` (entry 17), which no kit shader
//!    compiles, takes the chosen deviation: `static_probe` under the default
//!    lighting (4-h4-digest.md section 4).
//! 3. **Meshes.** Every mesh re-laid as Halo 4's level vertex
//!    (`h4_level_layout`); a cluster's mesh takes its parts' materials; an
//!    instance whose entry reads the lightmap's UVs gets its own copy of its
//!    mesh with its `per_instance_lightmap_texcoords` in `TEXCOORD1` (the
//!    executor binds no second stream yet), the others share one copy per
//!    (mesh, entry).
//! 4. **The frame.** `h4_level_frame` with Halo 4's composite on the screen
//!    quad (the preview's camera fx: `H4_PREVIEW_STOPS`, the filmic curve,
//!    `globals\defaults\default`'s grading).
//!
//! 5. **Decorators** (H4-C, `games::halo4::decorators`): H4-A's rebuilt
//!    blocks drawn in stage 5 into the albedo under stencil mode 9, moved into
//!    the light by stage 12 (explicit 144, stencil mode 25). The set
//!    definitions are read again over the scenario tree
//!    (`halo4_decorator_inputs_load`), as the assembly's are.
//! 6. **Light cones** (H4-C, `games::halo4::light_cones`): each
//!    `structure_meta` cone a quad with its `licn` material among the
//!    transparents.
//!
//! 7. **Camera fx** (W1): the exposure from the level's `camera_fx_settings`
//!    (`c_camera_fx_values::update`, M `0x140875C40`: cluster palette entry →
//!    scenario `camera effects` → globals default, each parameter skipped
//!    while it says `use default`, then the palette entry's overrides, its
//!    bloom bit 3 by `halo4_bloom_override_applies`), held per view: the lead's
//!    `set_frame_cluster` sets the shared [`H4Exposure`] every level pass reads
//!    (structure, objects and sky, fog, Dynamic lights). A still view holds
//!    the target clamped into `[min, max]` (Halo 3's rule: no metering). The
//!    composite's filmic curve and colour grading are chosen the same way at
//!    load, from the scenario's and the default's (no camera yet): a camera
//!    that moves into a cluster with its own keeps the load's curve and
//!    lookup `[deviation, named]`.
//! 8. **Analytic `stli` lights** (W1): each instance record's `analytical
//!    light index` resolved (`GetAnalyticLightData`, M `0x1408C2550`, through
//!    H4-A's `analytic_light_info`) and written as `ps_analytic_light_*`
//!    (`SetAnalyticLightConstants`, M `0x14088AD70`).
//! 9. **Lens flares** (W1, `games::halo4::flares`): the `structure_meta`
//!    flags' and the attachments', through Reach's use of Halo 3's flare layer.
//!
//! 10. **Particles** (W2, `games::halo4::effects`) at `H4Slot::Transparents`.
//! 11. **Bloom** (W1b, `games::halo4::bloom`): `postprocess_player_view`'s
//!     chain (M `0x1408C0540`) on surfaces a fraction of the frame, after the
//!     flares; the composite adds its result. Its settings are each camera
//!     fx bloom struct chosen over the sources, the palette's bit 3 replacing
//!     inherent bloom and intensity ([`halo4_bloom_settings`]); one chain per
//!     distinct bloom, the view's picked by its camera cluster.
//! 12. **Instance imposters** (W8's `games::halo4::imposters`, W1c's
//!     compose): the BSP connect's build, drawn per view in stage 5 after
//!     the decorators, moved into the light by stage 12's composite (built
//!     here when the decorators did not).
//! 13. **Forward spots** (W1c, `games::halo4::forward_lights`): the Dynamic
//!     spots `RenderSpotlight` (X `0x83ADEC20`) does not draw screen-space,
//!     each re-drawing what it reaches with the materials' own
//!     `midnight_spotlight`, per view after the screen-space lights.
//! 14. **Water** (W1c, `games::halo4::water`): the still surface of 1-h4
//!     §8.3, entry 2 over each part's untessellated triangles, stage 14.
//! 15. **Decals** (W1c, `games::halo4::decals`): the scenario's, projected
//!     at load (`DecalManager::CreateFromScenario` X `0x830BBED0` →
//!     `BuildDecalGeometry` X `0x830BA518`), drawn by `RenderDecals` (M
//!     `0x14025EC50`) in the albedo stage or after the lighting.
//! 16. **Patchy fog and light shafts** (W1c, `games::halo4::patchy_fog`,
//!     `games::halo4::light_shafts`): explicit 56's sheets into two ¼
//!     buffers and their apply at the head of the transparents
//!     (`c_patchy_fog::render_patchy_fog` M `0x14090D980`); explicit 209's
//!     shafts (`RenderLightShaftBuffer` M `0x1408BD370`) added by the
//!     bloom's small add.
//! 17. **Object shadows** (W1c, `games::halo4::shadows`): each seen
//!     caster's variance shadow into the mask's G and B (stage 9).
//! 18. **Volume fog** (G-H4e, `games::halo4::volume_fog`): instances whose
//!     shader has `is_volume_fog`, drawn per view into surface 57 in stage
//!     10 (`RenderFogVolumes` M `0x1408B5310`), blurred, and applied
//!     (explicit 25, MCC's intensity × 32) at the head of the transparents.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use blam_sim::scenario::scenario_lightmap_halo4::{Halo4BspEntryLighting, Halo4Entry, halo4_bsp_lighting, uvs_of};
use blam_sim::scenario::scenario_level_assembly::{CameraFxInUse, CameraFxTag};
use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4LevelAssembly, halo4_bloom_override_applies, halo4_level_assembly};
use blam_sim::structures::structure_lighting_info_halo4::analytic_light_info;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::render_model::GeometryPartType;

use super::scene_build::{InstanceOrigin, LevelScene};
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::shaders::{Gen3Blend, Gen3Material};
use crate::app::model_preview::h4::lighting::read_h4_color_grading;
use crate::app::model_preview::h4::materials::{resolve_h4_material, resolve_h4_water_material};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::resolve_caches;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_quad};
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, LevelSource};
use crate::app::model_preview::next::games::halo4::level_frame::{
    ALBEDO, BILINEAR_CLAMP, H4Bitmap, H4BspBindings, H4LevelLighting, LIGHTMAP_TEXTURE_NAMES, STATIC_LIGHTING, TRANSPARENT, cluster_entry,
    entry_technique, h4_level_frame, level_vertices, structure_technique,
};
use crate::app::model_preview::next::games::halo4::materials::{H4LevelGlobals, H4Material, h4_level_layout};
use crate::app::model_preview::next::games::halo4::decorators::{H4SinglePassComposite, composite_quad, composite_stage, decorator_stage, h4_decorators_layer};
use crate::app::model_preview::next::games::halo4::level_frame::{H4ExposedGlobals, H4Exposure, H4Slot, frame_targets};
use crate::app::model_preview::next::games::halo4::flares::{halo4_effect_flag_flares, halo4_flare_sources};
use crate::app::model_preview::next::games::halo4::forward_lights::{H4ForwardGlobals, H4ForwardLights, H4ForwardSpot, forward_gobo_textures, h4_forward_layer, h4_forward_spots};
use crate::app::model_preview::next::games::halo4::materials::SPOTLIGHT;
use crate::app::model_preview::next::games::halo4::shadows::{H4ObjectShadows, h4_object_shadows_layer};
use crate::app::model_preview::next::games::halo4::water::{H4Water, h4_water_layer, water_scene_copy_target};
use crate::app::model_preview::next::games::halo4::volume_fog::{
    H4VolumeFog, H4VolumeFogApply, H4VolumeFogFix, H4VolumeFogFixPass, H4VolumeFogGlobals, H4VolumeFogPart, VOLUME_FOG_DEPTH, VOLUME_FOG_STENCIL, depth_pass_state,
    stencil_pass_state, volume_fog_shaders, volume_fog_targets,
};
use crate::app::model_preview::next::games::halo4::bloom::{H4BloomLayer, H4BloomSettings, bloom_result, bloom_targets, is_bloom_stage, swap_bloom};
use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxLayer, CameraFxValues, PaletteOverride, camera_fx_values};
use crate::app::model_preview::next::games::halo3::level_frame::Halo3Layer;
use crate::app::model_preview::next::games::reach::flares::ReachFlares;
use crate::app::model_preview::next::games::halo4::light_cones::h4_light_cones_layer;
use crate::app::model_preview::next::games::halo4::object_frame::{H4Composite, H4CompositeSettings};
use crate::app::model_preview::next::games::halo4::fog::{FOG_PASSES, H4FogPass, fog_entries, fog_quad};
use crate::app::model_preview::next::games::halo4::level_frame::FOG_TABLE_TARGET;
use crate::app::model_preview::next::games::halo4::light_shadows::{H4LightShadow, H4LightShadows, gobo_aspect, h4_light_shadows_layer};
use crate::app::model_preview::next::games::halo4::lights::{H4Gobo, H4ScreenLight, LIGHT, dynamic_lit_light, shadowed_technique};
use crate::app::model_preview::next::games::halo4::object_imposters::{H4ObjectImposters, H4ObjectToImpose, h4_object_imposters_layer};
use crate::app::model_preview::next::games::halo4::objects::{H4ObjectLighting, H4ObjectMeshes, H4PassLight, level_object_change_colors, level_object_lights};
use crate::app::model_preview::next::games::halo4::shaders::{H4Shaders, H4Vertex};
use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, Halo3ObjectModel, compose, halo3_level_objects, halo3_object_definition, halo3_place_object_meshes};
use crate::app::model_preview::next::scene::{DrawableTags, FadeRange, Instance, PickId, RegionMask, Scene};
use crate::app::model_preview::next::gpu::SamplerState;
use crate::app::model_preview::next::scene::{EntryName, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, PartKind};
use crate::app::model_preview::next::stages::FrameDesc;
use crate::core::shader_interface::TextureKind as InterfaceTextureKind;

/// What dressing a Halo 4 level made of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo4ComposeStats {
    /// BSP materials resolved, and those that did not resolve or build.
    pub materials: usize,
    pub materials_failed: usize,
    /// Distinct (material, technique, vertex) materials built.
    pub built: usize,
    /// Parts or instances that took the `static_probe` deviation.
    pub deviations: usize,
    /// Instances given their own mesh for their lightmap UVs.
    pub uv_copies: usize,
    /// BSPs with a valid lightmap.
    pub lightmapped_bsps: usize,
    /// Dynamic `stli` lights drawn screen-space, and those left out
    /// (forward, too dark, or their pass did not build).
    pub lights: usize,
    pub lights_left_out: usize,
    /// Screen-space spots drawn with their gobo, and forward spots with one.
    pub gobos: usize,
    pub forward_gobos: usize,
    /// Screen fog passes built (of six).
    pub fog_passes: usize,
    /// Object instances placed, sky instances, object materials built and
    /// failed, and `Level::objects` H4-A sampled (not default lighting).
    pub objects: usize,
    pub sky: usize,
    pub object_materials: usize,
    pub object_materials_failed: usize,
    pub lit_objects: usize,
    /// Decorator blocks placed, the placements they hold, blocks left out
    /// (past the byte budget or a set that did not build), and whether the
    /// single-pass composite built.
    pub decorator_blocks: usize,
    pub decorator_instances: usize,
    pub decorator_blocks_left_out: usize,
    /// Placements the game does not draw ([`draws_placed_decorators`]).
    pub decorators_not_drawn: usize,
    pub single_pass_composite: bool,
    /// The throttle's `decorator fade dist scale`, ×1000.
    pub decorator_throttle_milli: i32,
    /// Light cones placed, and those left out (no tag, or the `licn` did not
    /// build).
    pub light_cones: usize,
    pub light_cones_left_out: usize,
    /// Scene instances with an analytic `stli` light.
    pub analytic_lights: usize,
    /// Lens flare sources, and the quads built for them.
    pub flare_sources: usize,
    pub flares: usize,
    /// The load's exposure (stops ×1000), from the level's camera fx.
    pub exposure_stops_milli: i32,
    /// Whether the composite's filmic curve is enabled.
    pub filmic: bool,
    /// Bloom chains built (one per distinct camera fx bloom; 0: no bloom).
    pub bloom_chains: usize,
    /// Instance imposters placed (W8's layer).
    pub imposters: usize,
    /// Forward spots drawn, and the instances they re-draw (W1c).
    pub forward_spots: usize,
    pub forward_duplicates: usize,
    /// Water parts placed (stage 14), their triangles, and parts left out
    /// (no triangles, or the material or its entry 2 did not build).
    pub water_parts: usize,
    pub water_triangles: usize,
    pub water_left_out: usize,
    /// Scenario decal meshes placed (W1c), and those whose material did not build.
    pub decals: usize,
    pub decals_left_out: usize,
    /// Whether the patchy fog's passes built (explicit 56), and the light
    /// shafts' (explicit 209, 159).
    pub patchy_fog: bool,
    pub light_shafts: bool,
    /// Object shadows (W1c): roots whose type casts a lightmap shadow,
    /// those with a drawn mesh, and the depth mirrors placed.
    pub shadow_casters: usize,
    pub shadow_casters_drawn: usize,
    pub shadow_mirrors: usize,
    /// Volume fog (G-H4e): instances with a volume-fog part, and the parts
    /// not drawn (a cluster's, or a material that did not build).
    pub volume_fog_parts: usize,
    pub volume_fog_left_out: usize,
    /// Shadowed screen-space spots drawn with their map (G-H4f).
    pub shadowed_lights: usize,
    /// Object imposters (G-H4g): objects drawn with their `impo`, and those
    /// whose `.model` names one the postprocess cleared or that did not load.
    pub object_imposters: usize,
    pub object_imposters_cleared: usize,
}

/// A Halo 4 level's game part of its [`LevelScene`].
pub struct Halo4Part {
    /// Each scenario sky's object instances, by sky index: a view draws only
    /// its camera BSP's `default sky` ([`Self::keep_visible_sky`]).
    pub skies: Vec<(u16, std::ops::Range<u32>)>,
    /// The placed objects' table (P3-F2: the seed of a single-object build,
    /// and the editor's object markers); empty without an assembly.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub objects: Arc<crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects>,
    /// The level's frame without the per-view stages (the composite's quad
    /// has its own visible set); [`Self::frame_now`] adds the lights.
    pub frame: FrameDesc,
    /// The Dynamic lights' screen quad (a scene instance), when any light
    /// built.
    pub lights_quad: Option<u32>,
    /// The screen-space spots' gobos (each with its switch).
    #[allow(dead_code)]
    pub gobos: Vec<crate::app::model_preview::next::games::halo4::lights::H4Gobo>,
    /// The last view ([`Self::set_frame_view`]): the lights' stage draws
    /// from it (their constants rebuild the world from the pixel).
    pub view: std::sync::Mutex<Option<crate::app::model_preview::next::camera::View>>,
    /// The screen fog (stage 15), when the level has an atmosphere and its
    /// passes built.
    pub fog: Option<H4FogLayer>,
    /// The camera's cluster (`VisibleLevel::start`), for the fog's
    /// atmosphere palette entry ([`Self::set_frame_cluster`]).
    pub cluster: std::sync::Mutex<Option<(u8, u16)>>,
    /// The decorators' winds and clock: the camera's BSP picks the wind.
    pub decorator_wind: Option<Arc<crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind>>,
    /// What the materials' draws read beyond themselves.
    pub lighting: Arc<H4LevelLighting>,
    /// The level's camera fx, for the exposure per view (`None` without an
    /// assembly: the preview's exposure stands).
    pub camera_fx: Option<H4CameraFx>,
    /// The lens flares and their per-view stages.
    pub flares: Option<ReachFlares>,
    /// The level's particles (W2): effect scenery and the effects at flags, drawn per view.
    pub effects: Option<crate::app::model_preview::next::games::halo4::effects::H4Effects>,
    /// The bloom (W1b): its chains, one per camera fx bloom, swapped per
    /// view by the camera cluster's palette entry.
    pub bloom: Option<H4BloomLayer>,
    /// The instance imposters (W8), drawn per view in stage 5 after the
    /// decorators; `None` when no imposter placed.
    pub imposters: Option<Arc<crate::app::model_preview::next::games::halo4::imposters::H4Imposters>>,
    /// The forward spots and their duplicates, drawn per view after the
    /// screen-space lights (stage 13).
    pub forward: Option<H4ForwardLights>,
    /// The level's water (W1c): stage 14's copy, colour and depth draws.
    #[allow(dead_code)]
    pub water: Option<H4Water>,
    /// The patchy fog (W1c): explicit 56's two passes per view.
    pub patchy_fog: Option<crate::app::model_preview::next::games::halo4::patchy_fog::H4PatchyFogLayer>,
    /// The light shafts (W1c): explicit 209/159 per view, added into the bloom's small add.
    pub light_shafts: Option<crate::app::model_preview::next::games::halo4::light_shafts::H4LightShafts>,
    /// The object shadows (W1c): per view, each seen caster's generate,
    /// variance blurs and apply into the mask (stage 9).
    pub object_shadows: Option<H4ObjectShadows>,
    /// The volume fog (G-H4e): stage 10's passes per part and the queued
    /// apply, per view.
    pub volume_fog: Option<H4VolumeFog>,
    /// The shadowed screen-space spots (G-H4f): per view each one's map, then the spot (stage 13).
    pub light_shadows: Option<H4LightShadows>,
    /// The object imposters (G-H4g): per view those past their imposter
    /// distance, in stage 5 after the instance imposters.
    pub object_imposters: Option<H4ObjectImposters>,
    /// The started effects' cheap particles (H4-FX-2, `cpem` parts), drawn
    /// right after the sorted transparents (`games::halo4::level_cheap`).
    pub effect_cheap: Option<Arc<crate::app::model_preview::next::games::reach::level_cheap::ReachLevelCheap>>,
    /// The started effects' area screen effects and the scenario's global
    /// one (H4-FX-3, `games::halo4::level_screen`): their stops add to the
    /// camera fx's per view.
    pub screen_effects: Option<crate::app::model_preview::next::games::halo4::level_screen::H4LevelScreen>,
    /// H2AMP's water volumes and underwater pass (`games::halo4::h2a_water`):
    /// with the camera in a volume, the pass replaces the transparents per
    /// view.
    pub underwater: Option<crate::app::model_preview::next::games::halo4::h2a_water::H2aUnderwater>,
    /// The exposure surface's stage per camera fx sensitivity (H4-EXPOSURE,
    /// `games::halo4::exposure`), with the bloom.
    pub exposure_stages: Option<H4ExposureStages>,
    /// An auto level's exposure meter, made by the first measurement;
    /// `None`: the view holds the starting target.
    pub exposure_meter: std::sync::Mutex<Option<crate::app::model_preview::next::games::halo4::exposure::H4ExposureMeter>>,
    #[allow(dead_code)]
    pub stats: Halo4ComposeStats,
    pub notes: Vec<String>,
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

/// The materials of one BSP material, by (lit technique, vertex type).
#[derive(Default)]
struct Built {
    resolved: Option<(Arc<Gen3Material>, String)>,
    by_entry: HashMap<(&'static str, H4Vertex), Option<MaterialId>>,
    /// Whether its `material_shader` has flag bit 4 `is_volume_fog`.
    volume_fog: bool,
}

/// The lit technique a part of `blend` draws with for lighting `entry`:
/// opaque parts their static entry; blended parts the single-pass twin of
/// its kind (pass 7's map: per-pixel → 21, per-vertex → 22, probe → 23,
/// 1-h4 §2.4).
fn lit_technique(blend: Gen3Blend, entry: Halo4Entry, has: &mut dyn FnMut(&str) -> bool) -> (&'static str, bool) {
    if blend == Gen3Blend::Opaque {
        return structure_technique(entry, has);
    }
    let twin = match entry {
        Halo4Entry::StaticPerVertex | Halo4Entry::StaticPerVertexAo => "single_pass_per_vertex",
        Halo4Entry::StaticProbe | Halo4Entry::VertexColorLighting => "single_pass_single_probe",
        _ => "single_pass_per_pixel",
    };
    if has(twin) { (twin, entry == Halo4Entry::VertexColorLighting) } else { ("single_pass_single_probe", true) }
}

/// Whether `technique` reads the lightmap's UV stream (entries 2–6, 9, 10,
/// 21, 34–36: `render_submit_vertex_streams`, M 0x1408AB4B0).
fn reads_lightmap_uvs(technique: &str) -> bool {
    technique.starts_with("static_per_pixel") || technique == "single_pass_per_pixel"
}

/// The lit clear for `level` (`level_frame::zone_set_lit_clear`, Halo 4's
/// `render_static_lighting` M 0x1408B8930 and H2AMP Sapien 0x140C71050
/// alike): its current zone set's override colour, else the game's default,
/// black on map ids 12000/12100. A single-BSP view has no zone set.
fn level_lit_clear(reader: &TagReader, level: &Level, game: crate::core::game::GameId) -> [f64; 4] {
    let zone_set = match level.selection {
        blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(z) => Some(usize::from(z)),
        _ => None,
    };
    scenario_lit_clear(reader, &level.scenario.path, zone_set, game)
}

/// [`level_lit_clear`] from the scenario tag at `path` and zone set
/// `zone_set`.
pub fn scenario_lit_clear(reader: &TagReader, path: &str, zone_set: Option<usize>, game: crate::core::game::GameId) -> [f64; 4] {
    use crate::app::model_preview::next::games::halo4::level_frame::{default_lit_clear, zone_set_lit_clear};
    let default = default_lit_clear(game);
    let Ok(tag) = reader.load(path, "scenario", *b"scnr") else { return default };
    let root = tag.root();
    let map_id = root.read_int_any("map id").unwrap_or(0) as i32;
    let zone = zone_set.and_then(|z| elements(root, "zone sets").into_iter().nth(z));
    let override_sky = zone.filter(|z| crate::app::model_preview::common::fields::has_flag(*z, "flags", "override sky clear color")).and_then(|z| {
        match z.field("sky clear color").and_then(|f| f.value()) {
            Some(blam_tags::TagFieldData::RealRgbColor(c)) => Some([c.red, c.green, c.blue]),
            _ => None,
        }
    });
    zone_set_lit_clear(default, override_sky, map_id)
}

/// Whether `game`'s level draws its placed decorators: Halo 4 does, Halo 2
/// Anniversary multiplayer does not (step 5 of [`dress_halo4`]).
pub fn draws_placed_decorators(game: crate::core::game::GameId) -> bool {
    game != crate::core::game::GameId::Halo2Amp
}

/// `level`'s scene with Halo 4's frame (module doc). The lead's
/// `LevelScene` carries it as `halo4`.
pub fn build_halo4_level_scene(level: &Level, source: &LevelSource) -> LevelScene {
    let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let started = Instant::now();
    let assembly = halo4_level_assembly(level, &mut provider);
    let assembled = started.elapsed();
    let mut out = super::scene_build::build_level_scene(level);
    let mut part = dress_halo4(level, &mut out, source, Some(&assembly));
    part.timings.insert(0, ("halo4 level assembly (engine)", assembled));
    part.notes.extend(assembly.warnings.iter().take(20).map(|w| format!("assembly: {w}")));
    out.halo4 = Some(part);
    out
}

/// Dress `scene` (built from `level` by `build_level_scene`) for Halo 4's
/// frame, reading tags from `source`; with H4-A's `assembly`, its BSP
/// lighting (the scenario entries' authored probe and sharpening read) and
/// the placed objects and sky lit by it.
pub fn dress_halo4(level: &Level, scene: &mut LevelScene, source: &LevelSource, assembly: Option<&Halo4LevelAssembly>) -> Halo4Part {
    let mut timings = Vec::new();
    let mut started = Instant::now();
    let mut step = |name: &'static str, timings: &mut Vec<(&'static str, std::time::Duration)>| {
        timings.push((name, started.elapsed()));
        started = Instant::now();
    };
    let tag_source = source.tag_source();
    let reader = TagReader::new(&tag_source);
    let mut caches = resolve_caches(&tag_source);
    let mut shaders = H4Shaders::new(&tag_source);
    let mut notes = Vec::new();
    let mut stats = Halo4ComposeStats::default();

    // 1. Lightmaps.
    let mut bsps = HashMap::new();
    for bsp in &level.bsps {
        let lighting = assembly
            .and_then(|a| a.bsps.iter().find(|b| b.index == bsp.index))
            .map(|b| b.lighting.clone())
            .unwrap_or_else(|| halo4_bsp_lighting(bsp.index, &bsp.structure, bsp.lightmap.as_ref(), &Halo4BspEntryLighting::default()));
        stats.lightmapped_bsps += usize::from(lighting.valid);
        let mut textures = HashMap::new();
        for (slot, reference) in lighting.textures.iter().enumerate() {
            let Some(&(name, bilinear)) = LIGHTMAP_TEXTURE_NAMES.get(slot) else { continue };
            if reference.path.is_empty() {
                continue;
            }
            let kind = if [0, 1, 6, 7].contains(&slot) { InterfaceTextureKind::D2Array } else { InterfaceTextureKind::D2 };
            let sampler = if bilinear { BILINEAR_CLAMP } else { SamplerState::point_clamp() };
            // Halo 4's upload: the direction array's `dxn` is BC5_SNORM (`H4Bitmap`).
            textures.insert(name, H4Bitmap(BitmapSource { source: tag_source.clone(), path: reference.path.clone(), image: 0, kind }).texture(sampler));
        }
        bsps.insert(bsp.index, H4BspBindings { lighting, textures });
    }
    let sharpen_falloff = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()
        .and_then(|globals| elements(globals.root(), "material textures").first().and_then(|first| first.read_tag_ref_path("material textures")))
        .filter(|path| !path.is_empty())
        .map(|path| BitmapSource { source: tag_source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(BILINEAR_CLAMP));
    if sharpen_falloff.is_none() {
        notes.push("rasterizer_globals names no lightmap falloff sharpening texture".to_owned());
    }
    step("halo4 lightmaps", &mut timings);

    // Each scene instance's record, by its pick (its scene index).
    let mut records = vec![None; scene.scene.instances.len()];
    for (index, origin) in scene.origins.iter().enumerate() {
        if let InstanceOrigin::Instance { bsp, index: instance } = *origin
            && let Some(record) = bsps.get(&bsp).and_then(|b: &H4BspBindings| b.lighting.instances.get(usize::from(instance)))
            && let Some(slot) = records.get_mut(index)
        {
            *slot = Some((bsp, *record));
        }
    }
    // 7. The camera fx at load (no camera: the scenario's, then the
    // default's), and each record's analytic light.
    let camera_fx = assembly.map(H4CameraFx::from_assembly);
    let exposure = Arc::new(camera_fx.as_ref().map_or_else(H4Exposure::preview, |fx| {
        let values = fx.values(None);
        H4Exposure::new(values.stops(), values.illum_scale())
    }));
    stats.exposure_stops_milli = (exposure.stops() * 1000.0).round() as i32;
    let analytic: Vec<_> = records
        .iter()
        .map(|record| {
            let (bsp, record) = record.as_ref()?;
            let info = assembly?.lighting_info.iter().find(|(b, _)| b == bsp).map(|(_, info)| info);
            let sun = bsps.get(bsp).and_then(|b: &H4BspBindings| b.lighting.sun);
            analytic_light_info(record.analytical_light_index, info, sun).filter(|light| !light.is_sun)
        })
        .collect();
    stats.analytic_lights = analytic.iter().flatten().count();
    let lighting = Arc::new(H4LevelLighting { bsps, instances: records, sharpen_falloff, analytic, exposure });
    // 12. The forward spots (W1c, `games::halo4::forward_lights`): known
    // before the materials, which then build `midnight_spotlight` too.
    let found_spots = assembly.map(|a| h4_forward_spots(a.bsps.iter().flat_map(|b| b.lights.iter()), &mut notes)).unwrap_or_default();
    // A gobo whose bitmap does not load is none (the game's −1 index).
    let (found_spots, spot_gobos) = forward_gobo_textures(&found_spots, &tag_source, |path| crate::app::export::load_referenced_tag_from_source(&tag_source, path, "bitmap", *b"bitm").is_ok());
    stats.forward_gobos = spot_gobos.iter().flatten().count();
    let spots: Arc<[H4ForwardSpot]> = Arc::from(found_spots);
    let spot_gobos: Arc<[Option<crate::app::model_preview::next::scene::material::MaterialTexture>]> = Arc::from(spot_gobos);
    // H2AMP's level draws read `ps_textureSize` (`games::halo4::h2a_water`).
    let globals: Arc<dyn H4LevelGlobals> = crate::app::model_preview::next::games::halo4::h2a_water::H2aLevelGlobals::wrap(
        source.game,
        H4ForwardGlobals::wrap_with_gobos(lighting.clone(), &spots, &spot_gobos),
    );

    // Each BSP instance's world sphere (the tag's), by scene index: the
    // volume fog's per-part constants (G-H4e, `games::halo4::volume_fog`).
    let spheres: HashMap<u32, crate::app::model_preview::next::scene::bounds::BoundingSphere> = scene
        .origins
        .iter()
        .enumerate()
        .filter_map(|(index, origin)| {
            let InstanceOrigin::Instance { bsp, index: instance } = *origin else { return None };
            let info = level.bsps.iter().find(|b| b.index == bsp)?.structure.instances.get(usize::from(instance))?;
            let c = info.world_sphere_center;
            Some((index as u32, crate::app::model_preview::next::scene::bounds::BoundingSphere { center: [c.x, c.y, c.z], radius: info.world_sphere_radius }))
        })
        .collect();
    let spheres = Arc::new(spheres);
    let fog_globals: Arc<dyn H4LevelGlobals> = Arc::new(H4VolumeFogGlobals { inner: globals.clone(), spheres: spheres.clone() });

    // 2. Materials, resolved on first use.
    let mut built: HashMap<(u8, u16), Built> = HashMap::new();
    let mut material_for = |scene: &mut LevelScene, stats: &mut Halo4ComposeStats, notes: &mut Vec<String>, bsp: u8, material: u16, entry: Halo4Entry, vertex: H4Vertex| -> Option<(MaterialId, PartKind, bool)> {
        let slot = built.entry((bsp, material)).or_insert_with(|| {
            stats.materials += 1;
            let reference = level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(material)));
            // (the resolve, whether its shader is volume fog)
            let resolved = reference.and_then(|reference| {
                let tag = reader.load(&reference.path, "material", *b"mat ").map_err(|error| notes.push(format!("{}: {error}", reference.path))).ok()?;
                let shader = blam_tags::material::Material::from_tag(&tag).shader;
                // `c_material_shader::TestShaderFlag(shader, 4)` (M
                // `render_instance_part` 0x14088D060).
                let volume_fog = !shader.is_empty()
                    && reader
                        .load(&shader, "material_shader", *b"mats")
                        .is_ok_and(|tag| blam_tags::material::MaterialShader::from_tag(&tag).flags & blam_tags::material::shader_flags::IS_VOLUME_FOG != 0);
                if volume_fog {
                    // `explicit_shaders\effects\volume_fog` compiles entries
                    // 28 and 29 alone: no object pass, so `resolve_h4_material`
                    // leaves it out ("no object pass compiled"). Baked as the
                    // water's (values and textures with no pass of its own).
                    return match resolve_h4_water_material(&reader, &tag, &mut caches, Vec::new()) {
                        Ok(gen3) => Some(((Arc::new(gen3), shader), true)),
                        Err(why) => {
                            notes.push(format!("{}: volume fog material not baked: {why}", reference.path));
                            None
                        }
                    };
                }
                let resolved = resolve_h4_material(&reader, &tag, &mut caches);
                match resolved.gen3 {
                    Some(gen3) if !shader.is_empty() => Some(((gen3, shader), false)),
                    _ => {
                        notes.push(format!("{}: {}", reference.path, resolved.error.unwrap_or_else(|| "not drawn".to_owned())));
                        None
                    }
                }
            });
            if resolved.is_none() {
                stats.materials_failed += 1;
            }
            let volume_fog = resolved.as_ref().is_some_and(|(_, fog)| *fog);
            Built { resolved: resolved.map(|(resolved, _)| resolved), by_entry: HashMap::new(), volume_fog }
        });
        let (gen3, shader) = slot.resolved.clone()?;
        if slot.volume_fog {
            // Queued by `render_instance_part` alone: an instance's part is
            // drawn by stage 10's passes 14 and 15 (entries 28 and 29), never
            // in the albedo or among the transparents; a cluster's is not
            // drawn.
            if vertex != H4Vertex::Rigid {
                stats.volume_fog_left_out += 1;
                return None;
            }
            let id = (*slot.by_entry.entry(("volume_fog", vertex)).or_insert_with(|| {
                let wanted = [(VOLUME_FOG_STENCIL, "volume_fog_stencil"), (VOLUME_FOG_DEPTH, "volume_fog_depth")];
                match H4Material::with_entries(&mut shaders, &shader, gen3.clone(), &wanted, &[vertex], DepthConvention::Direct, false) {
                    Ok(material) => {
                        let material = material.with_entry_state(VOLUME_FOG_STENCIL, &stencil_pass_state()).with_entry_state(VOLUME_FOG_DEPTH, &depth_pass_state());
                        material.set_level(fog_globals.clone());
                        stats.built += 1;
                        let id = MaterialId(scene.scene.materials.len() as u32);
                        scene.scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                        Some(id)
                    }
                    Err(why) => {
                        notes.push(format!("{shader} volume fog: {why}"));
                        None
                    }
                }
            }))?;
            return Some((id, PartKind::Transparent, false));
        }
        let (technique, deviation) = lit_technique(gen3.blend, entry, &mut |technique| shaders.has_technique(&shader, technique));
        let kind = if gen3.blend == Gen3Blend::Opaque { PartKind::Opaque } else { PartKind::Transparent };
        let id = (*slot.by_entry.entry((technique, vertex)).or_insert_with(|| {
            let mut wanted: Vec<(EntryName, &'static str)> = Vec::new();
            if kind == PartKind::Opaque {
                if shaders.has_technique(&shader, "albedo") {
                    wanted.push((ALBEDO, "albedo"));
                }
                wanted.push((STATIC_LIGHTING, technique));
                if !spots.is_empty() && shaders.has_technique(&shader, "midnight_spotlight") {
                    wanted.push((SPOTLIGHT, "midnight_spotlight"));
                }
            } else {
                wanted.push((TRANSPARENT, technique));
            }
            match H4Material::with_entries(&mut shaders, &shader, gen3.clone(), &wanted, &[vertex], DepthConvention::Direct, false) {
                Ok(material) => {
                    material.set_level(globals.clone());
                    stats.built += 1;
                    let id = MaterialId(scene.scene.materials.len() as u32);
                    scene.scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                    Some(id)
                }
                Err(why) => {
                    notes.push(format!("{shader} {technique}: {why}"));
                    None
                }
            }
        }))?;
        Some((id, kind, deviation))
    };

    // 3. Meshes: clusters' own, instances' by entry (or their own UVs).
    let level_layout = h4_level_layout();
    let mut variants: HashMap<(u32, &'static str), MeshId> = HashMap::new();
    for index in 0..scene.scene.instances.len() {
        let Some(origin) = scene.origins.get(index).copied() else { continue };
        let Some(instance_mesh) = scene.scene.instances.get(index).map(|instance| instance.mesh) else { continue };
        let Some(mesh_origin) = scene.meshes.get(instance_mesh.0 as usize).copied() else { continue };
        let Some(bsp) = level.bsps.iter().find(|b| b.index == mesh_origin.bsp) else { continue };
        let Some(level_mesh) = bsp.geometry.meshes.get(usize::from(mesh_origin.mesh)) else { continue };
        let lightmapped = lighting.bsps.get(&bsp.index).is_some_and(|b| b.lighting.valid);
        let (entry, vertex, uvs) = match origin {
            InstanceOrigin::Cluster { .. } => (None, H4Vertex::World, None),
            InstanceOrigin::Instance { index: instance_index, .. } => {
                let record = lighting.instances.get(index).copied().flatten().map(|(_, record)| record);
                let entry = record.map_or(Halo4Entry::VertexColorLighting, |r| r.entry);
                let uvs = bsp.lightmap.as_ref().and_then(|lm| uvs_of(lm, usize::from(instance_index)));
                (Some(entry), H4Vertex::Rigid, uvs)
            }
            InstanceOrigin::Layer { .. } => continue,
        };
        let mut parts = Vec::new();
        let mut instance_entry = None;
        for part in level_mesh.parts.iter().filter(|part| part.part_type != GeometryPartType::LightmapOnly) {
            let part_entry = entry.unwrap_or_else(|| cluster_entry(lightmapped, part.part_flags.per_vertex_lightmap_part));
            let Some((material, kind, deviation)) = material_for(scene, &mut stats, &mut notes, bsp.index, part.material, part_entry, vertex) else { continue };
            stats.deviations += usize::from(deviation);
            instance_entry.get_or_insert(part_entry);
            parts.push(crate::app::model_preview::next::scene::MeshPart {
                index_start: part.index_start,
                index_count: part.index_count,
                material,
                kind,
                // The record's plane, which the cluster and instance
                // transparents hand `add_element` (Sapien `0x140C31510`,
                // `0x140C322E0`).
                sort: part.sort.map(|s| crate::app::model_preview::next::scene::SortPoint {
                    position: [s.position.x, s.position.y, s.position.z],
                    farther: 0.0,
                    plane: Some(crate::app::model_preview::next::scene::SortPlane { plane: [s.plane.i, s.plane.j, s.plane.k, s.plane.d], radius: s.radius }),
                }),
            });
        }
        let own_uvs = uvs.filter(|_| instance_entry.and_then(entry_technique).is_some_and(reads_lightmap_uvs));
        let entry_key = instance_entry.and_then(entry_technique).unwrap_or("deviation");
        let cluster = matches!(origin, InstanceOrigin::Cluster { .. });
        let reuse = if own_uvs.is_some() || cluster { None } else { variants.get(&(instance_mesh.0, entry_key)).copied() };
        let mesh = match reuse {
            Some(mesh) => mesh,
            None => {
                let base = &scene.scene.meshes[instance_mesh.0 as usize].desc;
                let desc = MeshDesc {
                    layout: level_layout.clone(),
                    vertices: Arc::from(level_vertices(level_mesh, own_uvs)),
                    indices: base.indices.clone(),
                    parts,
                    streams: Vec::new(),
                    bounds: base.bounds,
                };
                stats.uv_copies += usize::from(own_uvs.is_some());
                if cluster {
                    // A cluster's mesh is its own: re-laid in place.
                    scene.scene.meshes[instance_mesh.0 as usize].desc = desc;
                    instance_mesh
                } else {
                    let id = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc });
                    scene.meshes.push(mesh_origin);
                    if own_uvs.is_none() {
                        variants.insert((instance_mesh.0, entry_key), id);
                    }
                    id
                }
            }
        };
        let lighting_kind = match (instance_entry, origin) {
            (Some(Halo4Entry::StaticPerVertex | Halo4Entry::StaticPerVertexAo), InstanceOrigin::Instance { .. }) => {
                let offset = lighting.instances.get(index).copied().flatten().map_or(0, |(_, r)| r.pervertex_offset.max(0) as u32);
                InstanceLighting::PerVertex { bsp: bsp.index, offset }
            }
            (Some(Halo4Entry::StaticProbe | Halo4Entry::VertexColorLighting) | None, _) => InstanceLighting::None,
            _ => InstanceLighting::PerPixel { bsp: bsp.index },
        };
        if let Some(placed) = scene.scene.instances.get_mut(index) {
            placed.mesh = mesh;
            placed.lighting = lighting_kind;
        }
    }
    step("halo4 materials and meshes", &mut timings);
    // The volume-fog materials, by id, with their resolves (each part's
    // overlap fix reads its material's constants).
    let fog_materials: HashMap<u32, Arc<Gen3Material>> = built
        .values()
        .filter(|b| b.volume_fog)
        .flat_map(|b| {
            let gen3 = b.resolved.as_ref().map(|(gen3, _)| gen3.clone());
            b.by_entry.values().flatten().filter_map(move |id| gen3.clone().map(|gen3| (id.0, gen3)))
        })
        .collect();

    // Objects and the sky, lit by H4-A's samples.
    let mut flares = None;
    // The objects' attached lights that shine at rest
    // (`games::halo4::attached_lights`), drawn with the Dynamic ones.
    let mut attached_lights = Vec::new();
    // A turning gear's attached lights, lit per frame (`attached_lights::H4TurningLight`).
    let mut turning_lights = Vec::new();
    // H4-FX-AUDIT: the started effects' `gldf` cheap lights, each with its
    // camera fades (`games::halo4::attached_lights::h4_effect_cheap_lights`).
    let mut effect_cheap_lights = Vec::new();
    let mut object_shadows = None;
    // Every scenario sky's instances (a view keeps its camera BSP's default
    // sky's, [`Halo4Part::keep_visible_sky`]).
    let mut skies: Vec<(u16, std::ops::Range<u32>)> = Vec::new();
    let mut object_imposters = None;
    let mut effect_cheap = None;
    let mut screen_effects = None;
    let mut kept_objects = Arc::default();
    if let Some(assembly) = assembly {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let mut objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        notes.extend(objects.warnings.iter().take(20).map(|w| format!("objects: {w}")));
        // Devices at their position (built into their meshes), and the gear
        // machines turning on the clock (`halo3::device_animation`).
        let device_animations: crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations =
            crate::app::model_preview::next::games::halo3::device_animation::halo3_device_poses(&tag_source, &mut provider, &mut objects, &mut notes).into();
        let (attached, turning, attached_counts) = crate::app::model_preview::next::games::halo4::attached_lights::h4_attached_lights(&objects, &tag_source, &device_animations);
        turning_lights = turning;
        notes.push(format!("attached lights: {}", attached_counts.summary()));
        attached_lights = attached;
        let flags = crate::app::model_preview::next::games::halo4::effects::spawned_flag_effects(&assembly.effects);
        effect_cheap_lights = crate::app::model_preview::next::games::halo4::attached_lights::h4_effect_cheap_lights(&objects, &flags, &tag_source, &source.definitions_root);
        notes.push(format!("effect cheap lights: {}", effect_cheap_lights.len()));
        // H4-FX-2: the started effects' `ligh` marker lights, drawn with the
        // attached ones (`attached_lights::h4_effect_marker_lights`).
        let marker_lights = crate::app::model_preview::next::games::halo4::attached_lights::h4_effect_marker_lights(&objects, &flags, &tag_source, &source.definitions_root);
        notes.push(format!("effect marker lights: {}", marker_lights.len()));
        attached_lights.extend(marker_lights);
        // H4-FX-3: the started effects' area screen effects (`sefc` parts)
        // and the scenario's global one (`games::halo4::level_screen`).
        screen_effects = crate::app::model_preview::next::games::halo4::level_screen::h4_level_screen(
            &objects,
            &flags,
            &tag_source,
            &source.definitions_root,
            &level.scenario.path,
            crate::app::model_preview::next::effects::systems::STILL_TIME,
        );
        notes.push(format!("area screen effects: {}", screen_effects.as_ref().map_or(0, |screen| screen.len())));
        // H4-FX-2: the started effects' cheap particles (`cpem` parts).
        {
            use crate::app::model_preview::next::games::halo4::level_cheap::{CheapExposure, h4_cheap_hosts};
            use crate::app::model_preview::next::games::reach::level_cheap::ReachLevelCheap;
            let hosts = h4_cheap_hosts(&objects, assembly, &flags, &tag_source, &source.definitions_root);
            let exposure = CheapExposure::Halo4(lighting.exposure.clone());
            // The emitters' instances join the effects layer, keeping
            // `origins` one per instance (every later `name_layer` names a
            // range only from where `origins` stands).
            let (cheap_instance, cheap_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
            effect_cheap = ReachLevelCheap::attach_hosts(&objects, hosts, &tag_source, &mut scene.scene, lighting.exposure.stops(), crate::app::model_preview::next::effects::systems::STILL_TIME, exposure).map(|cheap| {
                notes.extend(cheap.notes.iter().cloned());
                Arc::new(cheap)
            });
            name_layer(scene, EFFECTS_LAYER, cheap_instance..scene.scene.instances.len() as u32, cheap_mesh);
        }
        let mut lights = level_object_lights(&objects, &assembly.object_lights);
        let sky_light = lights.len() as u32;
        lights.push(H4PassLight::sky());
        let mut builder = H4ObjectMeshes::new(&tag_source, &mut shaders);
        builder.spotlight = !spots.is_empty();
        let layer = 1u16;
        let first_mesh = scene.scene.meshes.len() as u32;
        let first_instance = scene.scene.instances.len() as u32;
        let placed = {
            let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> { builder.build_posed(s, m, r, pose) };
            halo3_place_object_meshes(&mut scene.scene, &objects, &mut build)
        };
        // The placed cloth, stepped on the level's clock (`effects::cloth`):
        // Halo 4's records (each vertex's alpha and second UV from the
        // cloth's own preview, `h4_vertex_extra`, by the run's preview
        // indices), the node indices 64 bytes in.
        scene.cloth = crate::app::model_preview::next::effects::cloth::LevelCloth::of_placed(
            &tag_source,
            level.scenario.game,
            &placed.cloth,
            &scene.scene,
            u64::from(crate::app::model_preview::next::games::halo4::materials::H4_SKINNED_STRIDE),
            64,
            |spare, preview| {
                use crate::app::model_preview::next::games::halo4::object_frame::{H4VertexExtra, h4_skinned_vertices_with, h4_vertex_extra};
                let preview = Arc::clone(preview);
                Box::new(move |vertices, origins| h4_skinned_vertices_with(vertices, &|i| origins.get(i).map_or(H4VertexExtra::NONE, |&o| h4_vertex_extra(&preview, o as usize)), spare))
            },
            &mut notes,
        );
        stats.objects = placed.instances.len();
        let (added, follow) = add_skies(level, &mut provider, &mut scene.scene, &mut builder, sky_light, &mut notes);
        skies = added;
        stats.sky = scene.scene.instances.len() - first_instance as usize - stats.objects;
        // SHIELD-CAMO: the objects' shields at rest (a started effect's
        // `shit` part, or the object's own `render always` one), in the
        // transparents (`games::halo4::level_shield`).
        let level_shields = crate::app::model_preview::next::games::halo4::level_shield::place_h4_level_shields(
            &mut scene.scene,
            &objects,
            &mut builder,
            &tag_source,
            crate::app::model_preview::next::games::halo4::level_frame::TRANSPARENT,
        );
        notes.extend(level_shields.notes.iter().map(|note| format!("shields: {note}")));
        name_layer(scene, layer, first_instance..scene.scene.instances.len() as u32, first_mesh);
        // F15 H2A-VEH: the BSP cubes the objects' dynamic-cubemap samplers bind.
        let (dynamic_cubemaps, cube_warnings) = crate::app::model_preview::next::games::halo4::objects::H4DynamicCubemaps::load(level, source, &mut provider);
        notes.extend(cube_warnings.into_iter().map(|w| format!("dynamic cubemaps: {w}")));
        let object_lighting: Arc<dyn H4LevelGlobals> = crate::app::model_preview::next::games::halo4::h2a_water::H2aLevelGlobals::wrap(
            source.game,
            H4ForwardGlobals::wrap_with_gobos(
                Arc::new(H4ExposedGlobals { inner: Arc::new(H4ObjectLighting { lights, sharpen_falloff: lighting.sharpen_falloff.clone(), change_colors: level_object_change_colors(&objects), dynamic_cubemaps }), exposure: lighting.exposure.clone() }),
                &spots,
                &spot_gobos,
            ),
        );
        builder.finish(&object_lighting);
        if device_animations.iter().any(Option::is_some) {
            builder.set_device_animations(&device_animations);
        }
        // Each object's function values, a turning gear's on the clock (as
        // Halo 3's level objects: `Halo3LevelObjectState`).
        builder.set_level_objects(&crate::app::model_preview::next::games::halo3::materials::Halo3LevelObjectState::of_animated(&objects, &device_animations));
        if !follow.is_empty() {
            builder.set_sky_follow(&Arc::new(follow));
        }
        level_shields.set_level(&object_lighting);
        (stats.object_materials, stats.object_materials_failed) = builder.counts();
        stats.lit_objects = assembly.object_lights.iter().filter(|l| l.sample.is_some()).count();
        notes.extend(builder.notes.iter().take(20).cloned());
        step("halo4 objects and sky", &mut timings);
        // 5c. Object imposters (G-H4g, `games::halo4::object_imposters`):
        // each object whose `.model` keeps its `impo` after the postprocess,
        // drawn per view in stage 5 past its imposter render distance; every
        // object's model instances take the Halo 4 model alpha as their fade.
        {
            let mut model_instances: HashMap<PickId, Vec<u32>> = HashMap::new();
            for i in placed.instances {
                model_instances.entry(scene.scene.instances[i as usize].pick).or_default().push(i);
            }
            let to_impose: Vec<H4ObjectToImpose> = objects
                .objects
                .iter()
                .enumerate()
                .filter_map(|(k, object)| {
                    let (Some(instance), Some(model)) = (object.instance, object.model) else { return None };
                    let model = objects.models.get(model as usize)?;
                    let definition = object.definition.and_then(|d| objects.definitions.get(d as usize)).map(|d| (d.tag.group.clone(), d.tag.path.clone()));
                    let permutations = (0..model.regions.len())
                        .map(|r| match object.regions.permutations.get(r) {
                            Some(Some(index)) => Some(usize::from(*index)),
                            Some(None) => None,
                            None => Some(0),
                        })
                        .collect();
                    Some(H4ObjectToImpose {
                        object: k as u32,
                        definition,
                        render_model: model.render_model.clone(),
                        permutations,
                        change_colors: object.change_colors,
                        pick: objects.instances.get(instance as usize)?.pick,
                        light: object.light,
                    })
                })
                .collect();
            let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
            let (made, built) = h4_object_imposters_layer(
                &mut scene.scene,
                &to_impose,
                &model_instances,
                &tag_source,
                &mut shaders,
                &object_lighting,
                // The level throttle's `object fade modifier` as tag_test uses it.
                crate::app::model_preview::next::effects::systems::level_throttle_real(&reader, &level.scenario.path, "object fade modifier").unwrap_or(1.0),
                &mut notes,
            );
            name_layer(scene, OBJECT_IMPOSTER_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
            notes.push(format!("object imposters: {built:?}"));
            (stats.object_imposters, stats.object_imposters_cleared) = (built.drawn, built.cleared);
            object_imposters = (!made.entries.is_empty()).then_some(made);
            step("halo4 object imposters", &mut timings);
        }
        // 17. Object shadows (W1c, `games::halo4::shadows`): stage 9, each
        // casting root's depth mirrors and apply box.
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let (made, built) = h4_object_shadows_layer(&mut scene.scene, &objects, Some(Arc::clone(&device_animations)), &assembly.object_lights);
        name_layer(scene, SHADOW_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        notes.extend(built.notes.iter().cloned());
        (stats.shadow_casters, stats.shadow_casters_drawn, stats.shadow_mirrors) = (built.casters, built.drawn, built.mirrors);
        object_shadows = (built.drawn > 0).then_some(made);
        step("halo4 object shadows", &mut timings);

        // 9. Lens flares: the flags' and the attachments'.
        let mut sources = halo4_flare_sources(level, &objects, &assembly.lens_flares, &mut provider);
        halo4_effect_flag_flares(&mut sources, &assembly.effects, &mut provider);
        notes.extend(sources.warnings.iter().take(20).map(|w| format!("flares: {w}")));
        stats.flare_sources = sources.sources.len();
        kept_objects = Arc::new(objects.clone());
        if !sources.sources.is_empty() {
            let riding = vec![None; sources.sources.len()];
            let (base, first_mesh) = (scene.scene.instances.len() as u32, scene.scene.meshes.len() as u32);
            let (made, layer) = ReachFlares::new(sources, riding, &tag_source, frame_targets().len() as u32, base);
            merge_layer(scene, layer, first_mesh, FLARE_LAYER);
            stats.flares = made.quads();
            flares = Some(made);
        }
        // The flares' draw scales by the header's exposure: the HDR target's
        // `E/8` (module doc of `games::halo4::flares`).
        scene.scene.constants.view.exposure = lighting.exposure.dark_exposure();
        step("halo4 lens flares", &mut timings);
    }

    // 12. The forward spots' duplicates: every structure, instance and object
    // instance each spot reaches, placed again for it.
    let mut forward = None;
    if !spots.is_empty() {
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let made = h4_forward_layer(&mut scene.scene, &spots);
        name_layer(scene, FORWARD_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.forward_spots = made.reached.iter().filter(|r| !r.is_empty()).count();
        stats.forward_duplicates = made.duplicates();
        if stats.forward_spots < spots.len() {
            notes.push(format!("{} of {} forward spots reach no drawn instance", spots.len() - stats.forward_spots, spots.len()));
        }
        forward = Some(made);
        step("halo4 forward spots", &mut timings);
    }

    // Dynamic `stli` lights (stage 13): one material each on their quad,
    // those that add first.
    let mut lights_quad = None;
    let mut light_shadows = None;
    let mut gobos = Vec::new();
    if let Some(assembly) = assembly {
        let mut built: Vec<H4ScreenLight> = Vec::new();
        for light in assembly.bsps.iter().flat_map(|b| b.lights.iter()) {
            let Some(lit) = dynamic_lit_light(light) else {
                stats.lights_left_out += 1;
                continue;
            };
            // A gobo whose bitmap does not load is none (the game's −1 index).
            let gobo = H4Gobo::of(light, &tag_source, |path| crate::app::export::load_referenced_tag_from_source(&tag_source, path, "bitmap", *b"bitm").is_ok());
            // A shadowed screen-space spot reads its map (G-H4f, `games::halo4::light_shadows`).
            let shadow = if light.definition.shadows { H4LightShadow::of(light, gobo_aspect(&tag_source, light)) } else { None };
            match H4ScreenLight::new(&mut shaders, &tag_source, lit, shadowed_technique(light, gobo.is_some(), shadow.is_some())) {
                Ok(made) => {
                    stats.gobos += usize::from(gobo.is_some());
                    built.push(made.with_exposure(lighting.exposure.clone()).with_gobo(gobo).with_shadow(shadow));
                }
                Err(why) => {
                    stats.lights_left_out += 1;
                    notes.push(format!("light {}: {why}", light.instance));
                }
            }
        }
        for lit in attached_lights {
            let technique = lit.technique();
            match H4ScreenLight::new(&mut shaders, &tag_source, lit, technique) {
                Ok(made) => built.push(made.with_exposure(lighting.exposure.clone())),
                Err(why) => {
                    stats.lights_left_out += 1;
                    notes.push(format!("attached light: {why}"));
                }
            }
        }
        for turning in turning_lights {
            let technique = turning.built.technique();
            match H4ScreenLight::new(&mut shaders, &tag_source, turning.built, technique) {
                Ok(made) => built.push(made.with_exposure(lighting.exposure.clone()).with_relight(turning.relight)),
                Err(why) => {
                    stats.lights_left_out += 1;
                    notes.push(format!("turning attached light: {why}"));
                }
            }
        }
        for (lit, fades) in effect_cheap_lights {
            let technique = lit.technique();
            match H4ScreenLight::new(&mut shaders, &tag_source, lit, technique) {
                Ok(made) => built.push(made.with_exposure(lighting.exposure.clone()).with_cheap_fades(fades)),
                Err(why) => {
                    stats.lights_left_out += 1;
                    notes.push(format!("effect cheap light: {why}"));
                }
            }
        }
        built.sort_by_key(H4ScreenLight::subtracts);
        gobos.extend(built.iter().filter_map(|light| light.gobo().cloned()));
        // Shadowed spots (G-H4f): each on its own quad, drawn after its map.
        let (shadowed, built): (Vec<H4ScreenLight>, Vec<H4ScreenLight>) = built.into_iter().partition(|light| light.shadow().is_some());
        if !shadowed.is_empty() {
            let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
            let (made, report) = h4_light_shadows_layer(&mut scene.scene, shadowed);
            name_layer(scene, LIGHT_SHADOW_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
            notes.push(format!("light shadows: {report:?}"));
            stats.shadowed_lights = report.lights;
            light_shadows = Some(made);
        }
        stats.lights = built.len();
        if !built.is_empty() {
            let first = scene.scene.materials.len() as u32;
            let ids: Vec<MaterialId> = (0..built.len() as u32).map(|k| MaterialId(first + k)).collect();
            scene.scene.materials.extend(built.into_iter().map(|light| MaterialEntry { passes: Arc::new(light) }));
            let mesh = MeshId(scene.scene.meshes.len() as u32);
            scene.scene.meshes.push(MeshEntry { desc: screen_quad(&ids) });
            scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(2) });
            lights_quad = Some(scene.scene.instances.len() as u32);
            scene.scene.instances.push(screen_instance(mesh));
            scene.origins.push(InstanceOrigin::Layer { layer: 2, pick: PickId::NONE });
        }
        step("halo4 dynamic lights", &mut timings);
    }

    // 13. Water (W1c, `games::halo4::water`): stage 14, after the lights,
    // before the screen fog and the transparents.
    let water = {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let mut warnings = Vec::new();
        let found = blam_sim::geometry::water_halo4::halo4_water_load(&mut provider, level, &mut warnings);
        notes.extend(warnings.into_iter().take(20).map(|w| format!("water: {w}")));
        let path = |bsp: u8, material: u16| level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(material))).map(|m| m.path.clone());
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let globals: Arc<dyn H4LevelGlobals> = lighting.clone();
        let (made, built) = h4_water_layer(&mut scene.scene, &found, &path, &tag_source, &mut shaders, Some(&globals));
        name_layer(scene, WATER_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        notes.extend(built.notes.iter().take(20).cloned());
        (stats.water_parts, stats.water_triangles, stats.water_left_out) = (built.parts, built.triangles, built.left_out);
        step("halo4 water", &mut timings);
        (built.parts > 0).then_some(made)
    };

    // The screen fog (stage 15): explicit `screen_atmospheric_fog`, found by
    // its path among `rasterizer_globals`' explicit shaders.
    let mut fog = None;
    if let Some(assembly) = assembly {
        let index = reader.load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg").ok().and_then(|globals| {
            elements(globals.root(), "explicit shaders").iter().position(|entry| {
                entry.read_tag_ref_path("explicit pixel shader").is_some_and(|path| path.to_ascii_lowercase().ends_with("postprocess\\screen_atmospheric_fog"))
            })
        });
        match index {
            Some(index) => {
                let mut passes = Vec::new();
                for (entry, technique) in FOG_PASSES {
                    match H4FogPass::new(&mut shaders, &tag_source, index, entry, technique) {
                        Ok(pass) => passes.push(Arc::new(pass.with_exposure(lighting.exposure.clone()))),
                        Err(why) => notes.push(format!("screen fog technique {technique}: {why}")),
                    }
                }
                if !passes.is_empty() {
                    let first = scene.scene.materials.len() as u32;
                    let ids: Vec<MaterialId> = (0..passes.len() as u32).map(|k| MaterialId(first + k)).collect();
                    scene.scene.materials.extend(passes.iter().map(|pass| MaterialEntry { passes: pass.clone() }));
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: fog_quad(&ids) });
                    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(3) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    scene.origins.push(InstanceOrigin::Layer { layer: 3, pick: PickId::NONE });
                    let sun = assembly.bsps.iter().find_map(|b| b.lighting.sun);
                    stats.fog_passes = passes.len();
                    let atmosphere_index = assembly.bsps.iter().map(|b| (b.index, b.atmosphere.clone())).collect();
                    fog = Some(H4FogLayer { atmosphere: assembly.atmosphere.clone(), sun, atmosphere_index, quad, passes });
                }
            }
            None => notes.push("rasterizer_globals names no screen_atmospheric_fog".to_owned()),
        }
        step("halo4 screen fog", &mut timings);
    }

    // The atmosphere's per-view extras (patchy fog, volume fog, shafts),
    // read once for the volume fog and step 16.
    let fog_level = assembly.map(|assembly| {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let fog_level = Arc::new(blam_sim::sky_atm::patchy_fog_halo4::halo4_patchy_fog_load(&mut provider, &assembly.atmosphere));
        notes.extend(fog_level.warnings.iter().take(10).map(|w| format!("patchy fog: {w}")));
        fog_level
    });

    // 18. Volume fog (G-H4e, `games::halo4::volume_fog`): every instance
    // with a volume-fog part, its overlap fix on its own quad, and the
    // apply (explicit 25); drawn per view in stage 10 and queued among the
    // transparents.
    let mut volume_fog = None;
    if let (Some(assembly), Some(fog_level)) = (assembly, fog_level.as_ref())
        && !fog_materials.is_empty()
    {
        let fog_instances: Vec<u32> = (0..scene.scene.instances.len() as u32)
            .filter(|&index| {
                let mesh = scene.scene.instances[index as usize].mesh;
                scene.scene.meshes.get(mesh.0 as usize).is_some_and(|m| m.desc.parts.iter().any(|part| fog_materials.contains_key(&part.material.0)))
            })
            .collect();
        stats.volume_fog_parts = fog_instances.len();
        let made = H4VolumeFogFixPass::new(&mut shaders, &tag_source).and_then(|fix| Ok((Arc::new(fix), Arc::new(H4VolumeFogApply::new(&mut shaders, &tag_source)?))));
        match made {
            Ok((fix, apply)) if !fog_instances.is_empty() => {
                let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
                let add_quad = |scene: &mut LevelScene, passes: Arc<dyn crate::app::model_preview::next::scene::MaterialPasses>| -> u32 {
                    let material = MaterialId(scene.scene.materials.len() as u32);
                    scene.scene.materials.push(MaterialEntry { passes });
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: fog_quad(&[material]) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    quad
                };
                let mut parts = Vec::with_capacity(fog_instances.len());
                for index in fog_instances {
                    let placed = &scene.scene.instances[index as usize];
                    let desc = &scene.scene.meshes[placed.mesh.0 as usize].desc;
                    let bounds = desc.bounds.transformed(&placed.transform);
                    let gen3 = desc.parts.iter().find_map(|part| fog_materials.get(&part.material.0)).cloned();
                    let (Some(gen3), Some(sphere)) = (gen3, spheres.get(&index).copied()) else { continue };
                    let fix_quad = add_quad(scene, Arc::new(H4VolumeFogFix::new(&fix, gen3, sphere, lighting.exposure.clone())));
                    parts.push(H4VolumeFogPart { instance: index, sphere, bounds, fix_quad });
                }
                let apply_quad = add_quad(scene, apply.clone());
                // The apply in the sorted transparents (`QueueVolumeFog`):
                // a quad per depth mode, at the view's nearest part
                // distance, in the atmosphere globals' sort layer.
                let sorted = {
                    use crate::app::model_preview::next::effects::sorted::{SortedEntry, ViewSorted};
                    use crate::app::model_preview::next::games::halo4::level_frame::TRANSPARENT;
                    use crate::app::model_preview::next::games::halo4::volume_fog::{VOLUME_FOG_APPLY, VOLUME_FOG_APPLY_UNTESTED, VolumeFogSorted};
                    let layer = crate::app::model_preview::next::scene::material::SortLayer(match fog_level.globals.as_ref().map_or(0, |g| g.transparent_sort_layer) {
                        layer @ 1..=3 => layer as u8,
                        _ => 2,
                    });
                    let mut quad_for = |own| {
                        let mut sorted = ViewSorted::new(apply.clone(), [0.0; 3], 0.0);
                        // Queued with its plane at the nearest part's
                        // distance (Sapien `0x140C70460`'s call for
                        // `0x140C732F0`, `apply_volume_fog`).
                        sorted.plane = true;
                        sorted.layer = Some(layer);
                        sorted.entry = Some(SortedEntry { sorted: TRANSPARENT, own });
                        sorted.set_shown(false);
                        let sorted = Arc::new(sorted);
                        let quad = add_quad(scene, sorted.clone());
                        let mesh = scene.scene.instances[quad as usize].mesh.0 as usize;
                        scene.scene.meshes[mesh].desc.parts[0].kind = PartKind::Transparent;
                        scene.scene.instances[quad as usize].tags = DrawableTags::PATCHY_FOG;
                        (quad, sorted)
                    };
                    let (tested_quad, tested) = quad_for(VOLUME_FOG_APPLY);
                    let (untested_quad, untested) = quad_for(VOLUME_FOG_APPLY_UNTESTED);
                    VolumeFogSorted { tested_quad, untested_quad, tested, untested }
                };
                name_layer(scene, VOLUME_FOG_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
                let atmosphere_index = assembly.bsps.iter().map(|b| (b.index, b.atmosphere.clone())).collect();
                let suns = assembly.bsps.iter().filter_map(|b| b.lighting.sun.map(|sun| (b.index, sun))).collect();
                let mut fog = H4VolumeFog::new(parts, apply, apply_quad, fog_level.clone(), assembly.atmosphere.clone(), atmosphere_index, suns);
                fog.sorted = Some(sorted);
                volume_fog = Some(fog);
            }
            Ok(_) => {}
            Err(why) => notes.push(format!("volume fog (explicit 25): {why}")),
        }
        step("halo4 volume fog", &mut timings);
    }

    // 5. Decorators (stage 5) and the single-pass composite (stage 12).
    // H2AMP draws no placed decorators: its `render_decorators` (MCC Sapien
    // 0x140BEC5C0, halo2a_tag_test 0x1408F6A60) keeps no per-cluster loop
    // and draws only Sapien's decorator-brush overlay (explicit 240, the
    // byte only the brush's setter 0x140BEC1B0 writes), so the level view
    // draws none ([`draws_placed_decorators`]).
    let mut layers = Vec::new();
    let mut stipple_added = false;
    let mut decorator_wind_held = None;
    if let Some(assembly) = assembly
        && !draws_placed_decorators(source.game)
    {
        stats.decorators_not_drawn = assembly.decorators.bsps.iter().map(|b| b.placed).sum();
    }
    if let Some(assembly) = assembly
        && draws_placed_decorators(source.game)
        && assembly.decorators.bsps.iter().any(|b| b.placed > 0)
    {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let tree = scenario_layers(level, &mut provider, &mut notes);
        let inputs = blam_sim::decorators::decorator_bake_halo4::halo4_decorator_inputs_load(&mut provider, &tree);
        drop(tree);
        let definitions: Vec<_> = inputs.sets.iter().map(|set| (set.set.clone(), set.definition.clone())).collect();
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let sun_of = |bsp: u8| lighting.bsps.get(&bsp).and_then(|b| b.lighting.sun);
        let throttle = decorator_throttle(&reader, level);
        let wind = Arc::new(decorator_wind(&reader, &tag_source, level));
        stats.decorator_throttle_milli = (throttle * 1000.0) as i32;
        let built = h4_decorators_layer(&mut scene.scene, &assembly.decorators.bsps, &definitions, &mut provider, &tag_source, &mut shaders, &sun_of, throttle, &wind, &lighting.exposure);
        decorator_wind_held = Some(wind);
        name_layer(scene, 4, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.decorator_blocks = built.blocks;
        stats.decorator_instances = built.instances;
        stats.decorator_blocks_left_out = built.left_out;
        notes.extend(built.notes.into_iter().take(20));
        if built.blocks > 0 {
            // `rasterizer_stipple_initialize`'s pattern first (explicit 45).
            stipple_added = add_stipple(scene, &mut shaders, &tag_source, &mut layers, &mut notes);
            layers.push((H4Slot::Decorators, decorator_stage()));
            add_single_pass_composite(scene, &mut shaders, &tag_source, &mut layers, &mut stats, &mut notes);
        }
        step("halo4 decorators", &mut timings);
    }

    // 15. Decals (W1c, `games::halo4::decals`): the scenario's, projected at
    // load (`structure_runtime_decals_halo4`), drawn in the albedo stage or
    // after the lighting by their definition's flag.
    if assembly.is_some() {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let (inputs, decals) = blam_sim::structures::structure_runtime_decals_halo4::halo4_decals_load(&mut provider, level);
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let built = crate::app::model_preview::next::games::halo4::decals::h4_decals_layer(&mut scene.scene, &decals, &inputs, &tag_source, &mut shaders, &lighting.exposure);
        name_layer(scene, DECALS_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.decals = built.decals;
        stats.decals_left_out = built.left_out;
        notes.extend(decals.warnings.iter().take(10).map(|w| format!("decals: {w}")));
        notes.extend(built.notes.iter().take(20).cloned());
        notes.push(format!("decals: {:?}", decals.counts));
        layers.extend(built.stages());
        step("halo4 decals", &mut timings);
    }

    // 5b. Instance imposters (stage 5, after the decorators: W8's layer;
    // `c_imposter_renderer::render_instances`, M `0x1408A2AD0`). The build
    // runs at the BSP connect (`structure_bsp_build_instance_imposter_
    // resources`, X `0x8322D708`) for a BSP with instance groups and an
    // `instance imposters` tag; stage 12 moves what mode 9 stamped into the
    // light, so the composite is added here when the decorators did not.
    let mut imposters_held = None;
    {
        use crate::app::model_preview::next::games::halo4::imposters::h4_imposters_layer;
        use crate::app::model_preview::next::games::reach::imposters::apply_instance_fades;
        use blam_sim::structures::structure_instance_imposters_reach::instance_imposters_load;
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let found = instance_imposters_load(&mut provider, level);
        // MCC's instance LOD: the level throttle's `IO fade modifier`
        // (`mcc_instance_lod_modifier`).
        let lod = {
            use crate::app::model_preview::next::games::reach::imposters::{HALO4_TAG_IO_FADE_MODIFIER, mcc_instance_lod_modifier};
            let tag = crate::app::model_preview::next::effects::systems::level_throttle_real(&reader, &level.scenario.path, "IO fade modifier");
            mcc_instance_lod_modifier(blam_sim::structures::structure_instance_imposters_reach::ImposterRules::Halo4, tag.unwrap_or(HALO4_TAG_IO_FADE_MODIFIER))
        };
        let faded = apply_instance_fades(&mut scene.scene, &scene.origins, level, &found, lod);
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let (mut imposters, built) = h4_imposters_layer(&mut scene.scene, &found, &tag_source, &mut shaders);
        imposters.selection.lod = Some(lod);
        imposters.selection.group_unscaled_by_view = true;
        name_layer(scene, IMPOSTER_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        notes.extend(built.notes.iter().take(20).cloned());
        notes.push(format!("imposters: {:?}; {faded} instance fades from the build", built.placed));
        stats.imposters = built.placed.imposters;
        if built.placed.imposters > 0 {
            if !stats.single_pass_composite {
                add_single_pass_composite(scene, &mut shaders, &tag_source, &mut layers, &mut stats, &mut notes);
            }
            imposters_held = Some(Arc::new(imposters));
        }
        step("halo4 instance imposters", &mut timings);
    }
    if object_imposters.is_some() {
        // The object imposters stipple against the pattern (mode 20) and
        // stamp bit 7 for stage 12, as the decorators do: both are added
        // when the decorators did not add them.
        if !stipple_added {
            stipple_added = add_stipple(scene, &mut shaders, &tag_source, &mut layers, &mut notes);
        }
        if !stats.single_pass_composite {
            add_single_pass_composite(scene, &mut shaders, &tag_source, &mut layers, &mut stats, &mut notes);
        }
        if !stipple_added {
            notes.push("object imposters draw with no stipple pattern: only whole imposters pass mode 20".to_owned());
        }
    }

    // 6. Light cones, among the transparents.
    if let Some(assembly) = assembly
        && !assembly.light_cones.is_empty()
    {
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let built = h4_light_cones_layer(&mut scene.scene, &assembly.light_cones, &tag_source, &mut shaders, &lighting.exposure);
        name_layer(scene, 5, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.light_cones = built.cones;
        stats.light_cones_left_out = built.left_out;
        notes.extend(built.notes.into_iter().take(20));
        step("halo4 light cones", &mut timings);
    }

    // 10. Particles (W2): effect scenery and the flagged effects, drawn in
    // the sorted transparents (`TRANSPARENTS_SELECT`).
    let mut effects = None;
    if let Some(assembly) = assembly {
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let view = super::scene_build::starting_camera(&scene.scene).view([1280, 720]);
        let globals: Arc<dyn H4LevelGlobals> = lighting.clone();
        effects = crate::app::model_preview::next::games::halo4::effects::h4_effects_layer(level, assembly, source, &mut scene.scene, &mut shaders, &view, Some(&globals));
        name_layer(scene, EFFECTS_LAYER, first_instance..scene.scene.instances.len() as u32, first_mesh);
        {
            use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
            use crate::app::model_preview::next::effects::sorted::{SortedEntry, sort_effects};
            use crate::app::model_preview::next::games::halo4::level_frame::TRANSPARENT;
            sort_effects(&mut scene.scene, first_instance, SortedEntry { sorted: TRANSPARENT, own: PARTICLE_ENTRY }, 1, |_, tags| tags.intersects(DrawableTags::PARTICLES));
        }
        if let Some(fx) = &effects {
            notes.extend(fx.notes.iter().take(20).cloned());
            notes.push(format!("particles: {:?}", fx.counts));
        }
        step("halo4 particles", &mut timings);
    }

    // 4. The screen quad, its composite, and the frame.
    let post = camera_fx.as_ref().map_or_else(H4PostChoice::default, |fx| halo4_post_choice(&reader, &fx.paths(None)));
    let grading = post
        .grading
        .as_deref()
        .and_then(|path| crate::app::model_preview::gen3::materials::read_gen3_bitmap(&reader, path, 0, crate::core::shader_translate::SamplerKind::Volume))
        .or_else(|| read_h4_color_grading(&reader))
        .map(|(image, ..)| image);
    let size = grading.as_deref().and_then(|image| match image {
        Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
        _ => None,
    });
    let mut settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), size).for_engine(source.game);
    if camera_fx.is_some() {
        settings.filmic = crate::app::model_preview::h4::lighting::h4_filmic_params(post.filmic.unwrap_or([0.0; 7]), false);
        stats.filmic = post.filmic.is_some();
    }
    // 11. Bloom (W1b): its seven surfaces after the frame's and the
    // flares' targets; the composite adds its result.
    let bloom_base = (frame_targets().len() + if flares.is_some() { ReachFlares::targets().len() } else { 0 }) as u32;
    let bloom = camera_fx.as_ref().map(|fx| {
        // H2AMP's bloom has no resolution scale (`H4BloomSettings::for_engine`).
        let load = halo4_bloom_settings(&reader, fx, None).for_engine(source.game);
        let entries: Vec<H4BloomSettings> = (0..fx.in_use.palette.len()).map(|entry| halo4_bloom_settings(&reader, fx, Some(entry)).for_engine(source.game)).collect();
        // The curve's intensity: the load's colour grading lookup's alpha,
        // or the sample's alpha without one (`colorGradingCount` 0).
        use crate::app::model_preview::next::games::halo4::bloom::{BloomGrading, BloomIntensity};
        let intensity = match grading.as_deref() {
            Some(Image::Volume { width, height, depth, rgba }) => {
                let bytes: &[u8] = rgba;
                BloomIntensity::Graded(BloomGrading::from_rgba([*width, *height, *depth], bytes, settings.grading_scale, settings.grading_offset))
            }
            _ => BloomIntensity::Alpha,
        };
        H4BloomLayer::with_intensity(bloom_base, load, &entries, &intensity)
    });
    stats.bloom_chains = bloom.as_ref().map_or(0, |b| b.chains.len());
    // 16. Patchy fog and light shafts (W1c): explicit 56 and 209 on screen
    // quads, their surfaces after the bloom's.
    let mut patchy_fog = None;
    let mut light_shafts = None;
    let mut atmosphere_targets = Vec::new();
    let mut shaft_shaders = Vec::new();
    if let (Some(assembly), Some(fog_level)) = (assembly, fog_level) {
        use crate::app::model_preview::next::games::halo4::light_shafts::{H4LightShafts, H4ShaftPass, ShaftPassKind, shaft_targets, shafted_add_shaders};
        use crate::app::model_preview::next::games::halo4::patchy_fog::{H4PatchyFogLayer, H4PatchyPass, PATCHY_APPLY, PATCHY_PREPASS, patchy_targets};
        use crate::app::model_preview::next::stages::desc::TargetRef;
        let atmosphere_index: Vec<(u8, Vec<Option<u16>>)> = assembly.bsps.iter().map(|b| (b.index, b.atmosphere.clone())).collect();
        let suns: crate::app::model_preview::next::games::halo4::patchy_fog::BspSuns = assembly.bsps.iter().filter_map(|b| b.lighting.sun.map(|sun| (b.index, sun))).collect();
        let mut next_target = bloom_base + if bloom.is_some() { bloom_targets().len() as u32 } else { 0 };
        let add_quad = |scene: &mut LevelScene, entries: Vec<MaterialEntry>, layer: u16| -> u32 {
            let first = scene.scene.materials.len() as u32;
            let ids: Vec<MaterialId> = (0..entries.len() as u32).map(|k| MaterialId(first + k)).collect();
            scene.scene.materials.extend(entries);
            let mesh = MeshId(scene.scene.meshes.len() as u32);
            scene.scene.meshes.push(MeshEntry { desc: fog_quad(&ids) });
            scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(layer) });
            let quad = scene.scene.instances.len() as u32;
            scene.scene.instances.push(screen_instance(mesh));
            scene.origins.push(InstanceOrigin::Layer { layer, pick: PickId::NONE });
            quad
        };
        if let Some(bitmap) = fog_level.globals.as_ref().and_then(|g| g.fog_bitmap.as_ref())
            && fog_level.extras.iter().any(|e| e.patchy.sheet_density > 0.0)
        {
            let buffers = [TargetRef::Frame(next_target), TargetRef::Frame(next_target + 1)];
            let sampler = SamplerState { filter: crate::app::model_preview::next::gpu::Filter::Bilinear, ..SamplerState::wrap() };
            let noise = BitmapSource { source: tag_source.clone(), path: bitmap.path.clone(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler);
            let made = H4PatchyPass::new(&mut shaders, &tag_source, PATCHY_PREPASS, "albedo", noise.clone(), buffers)
                .and_then(|prepass| Ok((prepass, H4PatchyPass::new(&mut shaders, &tag_source, PATCHY_APPLY, "_default", noise, buffers)?)));
            match made {
                Ok((prepass, apply)) => {
                    let prepass = Arc::new(prepass.with_exposure(lighting.exposure.clone()));
                    let apply = Arc::new(apply.with_exposure(lighting.exposure.clone()));
                    let quad = add_quad(scene, vec![MaterialEntry { passes: prepass.clone() }], PATCHY_LAYER);
                    // The apply on a quad of its own in the sorted
                    // transparents, `Transparent sort distance` ahead of
                    // each view (its sort point: the instance's origin).
                    let globals = fog_level.globals.as_ref();
                    let mut sorted_apply = crate::app::model_preview::next::effects::sorted::ViewSorted::new(apply.clone(), [0.0; 3], globals.map_or(0.0, |g| g.transparent_sort_distance));
                    // Queued with its plane (Sapien `0x140C70460`'s call
                    // for `0x140C728B0`, `patchy_fog`).
                    sorted_apply.plane = true;
                    sorted_apply.layer = Some(crate::app::model_preview::next::scene::material::SortLayer(match globals.map_or(0, |g| g.transparent_sort_layer) {
                        layer @ 1..=3 => layer as u8,
                        _ => 2,
                    }));
                    sorted_apply.entry = Some(crate::app::model_preview::next::effects::sorted::SortedEntry {
                        sorted: crate::app::model_preview::next::games::halo4::level_frame::TRANSPARENT,
                        own: PATCHY_APPLY,
                    });
                    let sort = Arc::new(sorted_apply);
                    let sorted = add_quad(scene, vec![MaterialEntry { passes: sort.clone() }], PATCHY_LAYER);
                    {
                        let mesh = scene.scene.instances[sorted as usize].mesh.0 as usize;
                        scene.scene.meshes[mesh].desc.parts[0].kind = PartKind::Transparent;
                        scene.scene.instances[sorted as usize].tags = DrawableTags::PATCHY_FOG;
                    }
                    patchy_fog = Some(H4PatchyFogLayer {
                        level: fog_level.clone(),
                        atmosphere: assembly.atmosphere.clone(),
                        atmosphere_index: atmosphere_index.clone(),
                        suns: suns.clone(),
                        quad,
                        prepass,
                        apply,
                        buffers,
                        state: std::sync::Mutex::new(Default::default()),
                        sorted,
                        sort,
                        pending_dt: std::sync::Mutex::new(0.0),
                    });
                    atmosphere_targets.extend(patchy_targets());
                    next_target += 2;
                    stats.patchy_fog = true;
                }
                Err(why) => notes.push(format!("patchy fog (explicit 56): {why}")),
            }
        }
        if let Some(bloom_layer) = bloom.as_ref()
            && fog_level.extras.iter().any(|e| e.shaft.tint.iter().any(|c| *c > 0.0))
        {
            let base = next_target;
            let made: Result<Vec<Arc<H4ShaftPass>>, String> = [ShaftPassKind::Extract, ShaftPassKind::Downsample, ShaftPassKind::March]
                .into_iter()
                .map(|kind| H4ShaftPass::new(&mut shaders, &tag_source, kind, base).map(|pass| Arc::new(pass.with_exposure(lighting.exposure.clone()))))
                .collect();
            match made.map(<[Arc<H4ShaftPass>; 3]>::try_from) {
                Ok(Ok(passes)) => {
                    let quad = add_quad(scene, passes.iter().map(|p| MaterialEntry { passes: p.clone() }).collect(), SHAFT_LAYER);
                    light_shafts = Some(H4LightShafts { level: fog_level, atmosphere: assembly.atmosphere.clone(), atmosphere_index, suns, quad, passes, base });
                    atmosphere_targets.extend(shaft_targets(source.game));
                    shaft_shaders = shafted_add_shaders(bloom_layer);
                    stats.light_shafts = true;
                }
                Ok(Err(_)) => notes.push("light shafts: not three passes".to_owned()),
                Err(why) => notes.push(format!("light shafts (explicit 209/159): {why}")),
            }
        }
        step("halo4 patchy fog and light shafts", &mut timings);
    }
    let composite = Arc::new(match &bloom {
        Some(_) => H4Composite::with_bloom(&settings, grading, bloom_result(bloom_base)),
        None => H4Composite::new(&settings, grading),
    });
    let composite_id = MaterialId(scene.scene.materials.len() as u32);
    scene.scene.materials.push(MaterialEntry { passes: composite });
    let quad = MeshId(scene.scene.meshes.len() as u32);
    scene.scene.meshes.push(MeshEntry { desc: screen_quad(&[composite_id]) });
    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(0) });
    let screen = scene.scene.instances.len() as u32;
    scene.scene.instances.push(screen_instance(quad));
    scene.origins.push(InstanceOrigin::Layer { layer: 0, pick: crate::app::model_preview::next::scene::PickId::NONE });
    // The zone set's lit clear (`level_lit_clear`) and the game's shadow-mask clear.
    let mut frame = crate::app::model_preview::next::games::halo4::level_frame::with_engine_clears(
        h4_level_frame(screen, level_lit_clear(&reader, level, source.game), layers),
        source.game,
    );
    if effect_cheap.is_some() {
        // H4-FX-2: the cheap particles right after the sorted transparents
        // (`c_player_view::render`, M 0x1408B63C0: "cheap particles render"
        // follows `render_transparents`), into the light.
        let at = frame.stages.iter().position(|s| s.name == "transparents").map_or(frame.stages.len(), |i| i + 1);
        frame.stages.insert(at, crate::app::model_preview::next::games::reach::level_cheap::cheap_stage());
    }
    if flares.is_some() {
        // The flare layer's targets (Halo 3's rig: two shadow maps, unused
        // here, and the occlusion row) after the frame's own.
        frame.targets.extend(ReachFlares::targets());
    }
    if let Some(bloom) = &bloom {
        // Stage 18's bloom, after the flares (inserted per view before the
        // first bloom stage), before the composite.
        frame.targets.extend(bloom_targets());
        let at = frame.stages.iter().position(|s| s.name == "composite").unwrap_or(frame.stages.len());
        for (k, stage) in bloom.chain(None).stages.iter().enumerate() {
            frame.stages.insert(at + k, stage.clone());
        }
        frame.shaders.extend(bloom.shaders());
    }
    // The patchy buffers then the shaft surfaces, after the bloom's (the
    // bases `next_target` gave them), before the water's copy.
    frame.targets.extend(atmosphere_targets);
    frame.shaders.extend(shaft_shaders);
    if let Some(water) = &water {
        // Stage 14: the pre-water accumulation copied (`tex_ldr_buffer`),
        // the water over the read-only depth, then its depth; before the
        // transparents (the screen fog is inserted per view before them,
        // so after the water, as M 0x1408B63C0 orders them).
        let copy = frame.targets.len() as u32;
        frame.targets.push(water_scene_copy_target());
        water.set_scene_copy(copy);
        let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
        for (k, (_, stage)) in water.stages().into_iter().enumerate() {
            frame.stages.insert(at + k, stage);
        }
    }
    // H2AMP's underwater pass (`render_water` A 0x14089DFD0 → A 0x14089DD90):
    // its quad, material and copy target; per view, [`Halo4Part::frame_now`]
    // splices it in when the camera is in a water volume.
    let underwater = if source.game == crate::core::game::GameId::Halo2Amp {
        use crate::app::model_preview::next::games::halo4::h2a_water::{H2aUnderwater, H2aUnderwaterPass, read_water_volumes, underwater_copy_target, underwater_quad};
        let volumes = read_water_volumes(&reader, &level.scenario.path);
        if volumes.is_empty() {
            None
        } else {
            match H2aUnderwaterPass::new(&mut shaders, &tag_source, lighting.exposure.clone()) {
                Ok(pass) => {
                    let pass = Arc::new(pass);
                    pass.set_copy(frame.targets.len() as u32);
                    frame.targets.push(underwater_copy_target());
                    let material = MaterialId(scene.scene.materials.len() as u32);
                    scene.scene.materials.push(MaterialEntry { passes: pass.clone() });
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: underwater_quad(material) });
                    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(0) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    scene.origins.push(InstanceOrigin::Layer { layer: 0, pick: crate::app::model_preview::next::scene::PickId::NONE });
                    Some(H2aUnderwater { volumes: Arc::from(volumes), pass, quad })
                }
                Err(why) => {
                    notes.push(format!("underwater pass not built: {why}"));
                    None
                }
            }
        }
    } else {
        None
    };
    if let Some(shadows) = &object_shadows {
        // The depth map and the two variance targets, after the frame's.
        shadows.set_base(frame.targets.len() as u32);
        frame.targets.extend(H4ObjectShadows::targets());
        frame.shaders.extend(shadows.shaders());
    }
    if let Some(shadowed) = &light_shadows {
        // The light shadow map (`shadow_1`, 512²), every shadowed spot's in turn.
        shadowed.set_base(frame.targets.len() as u32);
        frame.targets.extend(H4LightShadows::targets());
    }
    if let Some(fog) = &volume_fog {
        // Surfaces 57–59, and the downsample and blur passes.
        fog.set_base(frame.targets.len() as u32);
        frame.targets.extend(volume_fog_targets());
        frame.shaders.extend(volume_fog_shaders());
    }
    // H4-EXPOSURE: the exposure surface (`downsample_generate`: 35 from the
    // mini right after the bloom's second gaussian), its 1 × 1 target last.
    let exposure_stages = match (&bloom, &camera_fx) {
        (Some(_), Some(fx)) => {
            use crate::app::model_preview::next::games::halo4::bloom::bloom_mini;
            use crate::app::model_preview::next::games::halo4::exposure::h4_exposure_stage;
            use crate::app::model_preview::next::stages::desc::TargetRef;
            let target = TargetRef::Frame(frame.targets.len() as u32);
            frame.targets.push(crate::app::model_preview::next::stages::TargetDesc {
                name: crate::app::model_preview::next::games::halo3::level_frame::EXPOSURE_TARGET_NAME,
                format: wgpu::TextureFormat::Rgba16Float,
                size: Some([1, 1]),
            });
            let mut stages = H4ExposureStages { stages: Vec::new(), by_entry: Vec::new() };
            let add = |sensitivity: f32, stages: &mut H4ExposureStages, frame: &mut FrameDesc| -> usize {
                if let Some(known) = stages.stages.iter().position(|(s, _)| *s == sensitivity) {
                    return known;
                }
                let (stage, shader) = h4_exposure_stage(sensitivity, bloom_mini(bloom_base), target);
                frame.shaders.push(shader);
                stages.stages.push((sensitivity, stage));
                stages.stages.len() - 1
            };
            add(fx.values_of(None).exposure_sensitivity, &mut stages, &mut frame);
            for entry in 0..fx.in_use.palette.len() {
                let k = add(fx.values_of(Some(entry)).exposure_sensitivity, &mut stages, &mut frame);
                stages.by_entry.push(k);
            }
            let at = frame.stages.iter().position(|s| s.name == "halo4 bloom mini").map_or(frame.stages.len(), |i| i + 1);
            frame.stages.insert(at, stages.stages[0].1.clone());
            Some(stages)
        }
        _ => None,
    };
    // The albedo draws' mode 16 reference: the structure's (M 0x14088BAD0).
    for stage in frame.stages.iter_mut().filter(|s| s.name == "albedo") {
        stage.stencil_reference = crate::app::model_preview::next::games::halo4::decorators::ALBEDO_STENCIL_REFERENCE;
    }
    step("halo4 frame", &mut timings);
    if stats.deviations > 0 {
        notes.push(format!("{} parts draw static_probe under the default lighting (vertex_color_lighting, or a technique the shader lacks)", stats.deviations));
    }
    notes.push("not composed yet: forward and directional light shadows (none in the kit), dynamic object shadows, the object model's stipple (drawn whole)".to_owned());
    Halo4Part {
        objects: kept_objects,
        frame,
        lights_quad,
        gobos,
        view: std::sync::Mutex::new(None),
        fog,
        cluster: std::sync::Mutex::new(None),
        decorator_wind: decorator_wind_held,
        lighting,
        camera_fx,
        flares,
        effects,
        bloom,
        imposters: imposters_held,
        forward,
        water,
        patchy_fog,
        light_shafts,
        object_shadows,
        volume_fog,
        light_shadows,
        object_imposters,
        effect_cheap,
        screen_effects,
        underwater,
        exposure_stages,
        exposure_meter: std::sync::Mutex::new(None),
        skies,
        stats,
        notes,
        timings,
    }
}

impl Halo4Part {
    /// Keep in `visible` only the sky Halo 4 draws from the camera's
    /// cluster `start`: `collect_objects_and_lights_from_regions` (the 360's
    /// 0x82b13b94) adds `ScenarioSkyObjectsHelper::GetSkyObjectFromBspIndex`
    /// of the collection's cluster's BSP (0x83299688): a script override
    /// (none run here), else the scenario's `structure bsps[bsp].default
    /// sky` where it names a sky, else none.
    pub fn keep_visible_sky(&self, level: &Level, visible: &mut crate::app::model_preview::next::scene::VisibleSet, start: Option<(u8, u16)>) {
        let count = level.scenario.skies.len();
        let sky = start
            .and_then(|(bsp, _)| level.scenario.bsps.get(usize::from(bsp)))
            .and_then(|bsp| bsp.default_sky)
            .filter(|&sky| usize::from(sky) < count);
        crate::app::model_preview::next::games::halo3::sky::keep_visible_sky(visible, &self.skies, sky);
    }

    /// The view the next frame draws from (the lead calls it where the
    /// level's visible set is made each frame).
    pub fn set_frame_view(&self, view: crate::app::model_preview::next::camera::View) {
        if let Ok(mut held) = self.view.lock() {
            *held = Some(view);
        }
        self.set_view_exposure();
        if let Some(wind) = &self.decorator_wind
            && let Ok(mut held) = wind.view.lock()
        {
            *held = Some(view);
        }
    }

    /// The cluster the camera stands in (BSP, cluster), `None` outside every
    /// leaf: the lead calls it beside [`Self::set_frame_view`].
    pub fn set_frame_cluster(&self, cluster: Option<(u8, u16)>) {
        if let Ok(mut held) = self.cluster.lock() {
            *held = cluster;
        }
        self.set_view_exposure();
        if let Some(wind) = &self.decorator_wind
            && let Ok(mut bsp) = wind.camera_bsp.lock()
        {
            *bsp = cluster.map(|(bsp, _)| bsp);
        }
    }

    /// The shared exposure for the held cluster's camera fx and the held
    /// view's area screen effects (`setup_camera_fx_parameters(boost −
    /// deboost)`: `level_screen::h4_view_exposure`).
    fn set_view_exposure(&self) {
        let Some(fx) = &self.camera_fx else { return };
        let cluster = self.cluster.lock().ok().and_then(|held| *held);
        let mut values = fx.values(cluster);
        // An auto level's metered exposure (H4-EXPOSURE).
        if values.exposure.auto {
            values.metered = self.exposure_meter.lock().ok().and_then(|meter| meter.as_ref().map(|m| m.exposure));
        }
        let view = self.view.lock().ok().and_then(|held| *held);
        let stops = match (&self.screen_effects, view) {
            (Some(screen), Some(view)) => screen.sample(&view).stops(),
            _ => 0.0,
        };
        let (stops, illum) = crate::app::model_preview::next::games::halo4::level_screen::h4_view_exposure(&values, stops);
        self.lighting.exposure.set(stops, illum);
    }

    /// The held cluster's exposure parameter and its movement, when it
    /// meters (auto, with an exposure surface).
    fn metered_exposure(&self) -> Option<(crate::app::model_preview::next::games::halo3::camera_fx::Exposure, crate::app::model_preview::next::games::halo4::exposure::H4ExposureRule)> {
        let fx = self.camera_fx.as_ref().filter(|_| self.exposure_stages.is_some())?;
        let cluster = self.cluster.lock().ok().and_then(|held| *held);
        let entry = fx.entry_index(cluster);
        let exposure = fx.values_of(entry).exposure;
        exposure.auto.then(|| (exposure, fx.exposure_rule(entry)))
    }

    /// A live view's exposure update, once a frame: one
    /// `calculate_new_value` per exposure surface read back since the last
    /// frame (`measured`, oldest first). Nothing for a fixed level.
    pub fn meter_exposure(&self, measured: &[f32]) {
        let Some((exposure, rule)) = self.metered_exposure() else { return };
        if let Ok(mut meter) = self.exposure_meter.lock() {
            meter.get_or_insert_with(Default::default).step(&exposure, rule, measured);
        }
        self.set_view_exposure();
    }

    /// Before the view is first shown (FIRST-FRAME): the settle's search
    /// over live read-backs instead of the game's adaptation
    /// (`H4ExposureMeter::snap`). Whether the view may show (a fixed level
    /// always may).
    pub fn snap_exposure(&self, measured: &[f32]) -> bool {
        let Some((exposure, _)) = self.metered_exposure() else { return true };
        let settled = match self.exposure_meter.lock() {
            Ok(mut meter) => {
                let meter = meter.get_or_insert_with(Default::default);
                meter.snap(&exposure, measured);
                meter.settled
            }
            Err(_) => true,
        };
        self.set_view_exposure();
        settled
    }

    /// Settle an auto level's exposure for a still view
    /// (`H4ExposureMeter::settle`): `measure(e)` draws the view with the
    /// meter at `e` and reads its exposure surface. The settled stops;
    /// `None` for a fixed level.
    #[cfg(test)]
    pub fn settle_exposure(&self, mut measure: impl FnMut(f32) -> Option<f32>) -> Option<f32> {
        use crate::app::model_preview::next::games::halo4::exposure::H4ExposureMeter;
        let (exposure, _) = self.metered_exposure()?;
        let mut meter = self.exposure_meter.lock().ok()?.take().unwrap_or_default();
        let settled = meter.settle(&exposure, |e| {
            if let Ok(mut held) = self.exposure_meter.lock() {
                *held = Some(H4ExposureMeter::at(e));
            }
            self.set_view_exposure();
            measure(e)
        });
        if let Ok(mut held) = self.exposure_meter.lock() {
            *held = Some(meter);
        }
        self.set_view_exposure();
        Some(settled)
    }

    /// Add to the frame's visible set what the sorted transparents draw
    /// beyond the walk's instances: the effects (every set: they carry no
    /// cluster) and patchy fog's apply quad.
    pub fn add_frame_drawables(&self, visible: &mut crate::app::model_preview::next::scene::VisibleSet) {
        let mut add = |instance: u32| {
            if !visible.instances.iter().any(|&(i, _)| i == instance) {
                visible.instances.push((instance, 1.0));
            }
        };
        if let Some(fx) = &self.effects {
            for (instance, _) in fx.instances() {
                add(instance);
            }
        }
        if let Some(cheap) = &self.effect_cheap {
            for &instance in &cheap.instances {
                add(instance);
            }
        }
        if let Some(patchy) = &self.patchy_fog {
            add(patchy.sorted);
        }
        if let Some(sorted) = self.volume_fog.as_ref().and_then(|fog| fog.sorted.as_ref()) {
            add(sorted.tested_quad);
            add(sorted.untested_quad);
        }
    }

    /// The frame with the per-view stages: the Dynamic lights after static
    /// lighting (stage 13), drawn from the last view over their own quad.
    pub fn frame_now(&self) -> FrameDesc {
        let view = self.view.lock().ok().and_then(|held| *held);
        let Some(view) = view else { return self.frame.clone() };
        let mut frame = self.frame.clone();
        if let Some(shadows) = &self.object_shadows {
            // Stage 9: after the mask's clear, before the fog volumes and
            // static lighting (`render_fullscreen_shadow_buffer`, M 0x1408B8210).
            let at = frame.stages.iter().position(|s| s.name == "shadow mask").map_or(frame.stages.len(), |i| i + 1);
            for (k, stage) in shadows.stages(&view).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        let cluster_now = self.cluster.lock().ok().and_then(|held| *held);
        let crate::app::model_preview::next::games::halo4::volume_fog::VolumeFogStages { volumes: fog_volumes, apply: fog_apply, .. } =
            self.volume_fog.as_ref().map(|fog| fog.stages(&view, cluster_now)).unwrap_or_default();
        if !fog_volumes.is_empty() {
            // Stage 10: after the shadow mask (and its casters), before
            // static lighting (`RenderFogVolumes`, M 0x1408B5310).
            let at = frame.stages.iter().position(|s| s.name == "static lighting").unwrap_or(frame.stages.len());
            for (k, stage) in fog_volumes.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        if let Some(imposters) = &self.imposters {
            // Stage 5, after the decorators and before the albedo (the
            // single-pass slot keeps the order given: M 0x1408B63C0).
            let at = frame.stages.iter().position(|s| s.name == "albedo").unwrap_or(frame.stages.len());
            for (k, (_, stage)) in imposters.stages(&view).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        if let Some(stage) = self.object_imposters.as_ref().and_then(|imposters| imposters.stage(&view)) {
            // Stage 5, pass 7: after the instance imposters
            // (`c_imposter_renderer::render`, M 0x1408A2900), before the albedo.
            let at = frame.stages.iter().position(|s| s.name == "instance imposters").map(|i| i + 1).or_else(|| frame.stages.iter().position(|s| s.name == "albedo")).unwrap_or(frame.stages.len());
            frame.stages.insert(at, stage);
        }
        if let Some(quad) = self.lights_quad {
            let at = frame.stages.iter().position(|s| s.name == "static lighting").map_or(frame.stages.len(), |i| i + 1);
            frame.stages.insert(at, lights_stage(quad, view));
        }
        if let Some(shadowed) = &self.light_shadows {
            // Stage 13: each shadowed spot's map just before it (`RenderSpotlight`,
            // M 0x1408DEFC0), after the lights that need none.
            let at = frame.stages.iter().position(|s| s.name == "dynamic lights").or_else(|| frame.stages.iter().position(|s| s.name == "static lighting")).map_or(frame.stages.len(), |i| i + 1);
            for (k, stage) in shadowed.stages(&view).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        if let Some(stage) = self.forward.as_ref().and_then(|forward| forward.stage(view)) {
            // `MidnightLightParfait::Render` draws each light in its list,
            // screen-space or forward, in one loop (stage 13).
            let at = frame.stages.iter().position(|s| s.name == "dynamic lights").or_else(|| frame.stages.iter().position(|s| s.name == "static lighting")).map_or(frame.stages.len(), |i| i + 1);
            frame.stages.insert(at, stage);
        }
        if let Some(fog) = &self.fog {
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            for (k, stage) in fog.stages(view, cluster).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        // The particles (W2) and patchy fog's apply draw in the sorted
        // transparents, from the frame's visible set
        // ([`Self::add_frame_drawables`]).
        if let Some(patchy) = &self.patchy_fog {
            // The sheets pass, before the sorted list (the apply's sort
            // point follows the view here).
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            for (k, stage) in patchy.stages(view, cluster).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        if let Some(apply) = fog_apply {
            // Only without the sorted quads (`VolumeFogSorted`), which
            // draw it in the sorted transparents at its nearest distance.
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            frame.stages.insert(at, apply);
        }
        if let (Some(bloom), Some(fx)) = (&self.bloom, &self.camera_fx) {
            // The camera cluster's camera fx bloom.
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            swap_bloom(&mut frame.stages, bloom.chain(fx.entry_index(cluster)));
        }
        if let (Some(exposure), Some(fx)) = (&self.exposure_stages, &self.camera_fx) {
            // The camera cluster's sensitivity.
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            let chosen = exposure.stage(fx.entry_index(cluster)).clone();
            if let Some(stage) = frame.stages.iter_mut().find(|s| s.name == crate::app::model_preview::next::games::halo4::exposure::H4_EXPOSURE_STAGE) {
                *stage = chosen;
            }
        }
        if let Some(flares) = &self.flares {
            // Stage 17, after the transparents and before the bloom and
            // composite.
            let at = frame.stages.iter().position(|s| is_bloom_stage(s.name) || s.name == "composite").unwrap_or(frame.stages.len());
            for (k, (_, stage)) in flares.stages(&view).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        // With the Fog layer hidden (Sapien's `render_atmosphere_fog 0`:
        // `sample_atmosphere`, A 0x140888EF0, then leaves the view's
        // parameters zeroed, so `RenderLightShaftBuffer`'s shaft weight
        // +364 is 0 and the small add takes no shafts), no shafts.
        if let Some(shafts) = self.light_shafts.as_ref().filter(|_| !self.lighting.exposure.fog_hidden()) {
            // RenderLightShaftBuffer after the bloom curve's input is ready,
            // before postprocess_bloom_buffer: before the first bloom stage,
            // after the flares; the small add takes the shafts.
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            let made = shafts.stages(view, cluster);
            if !made.is_empty() {
                use crate::app::model_preview::next::games::halo4::light_shafts::{bloom_settings_of, shaft_result, shafted_small_add};
                if let (Some(bloom), Some(fx)) = (&self.bloom, &self.camera_fx) {
                    shafted_small_add(&mut frame.stages, &bloom_settings_of(bloom, fx.entry_index(cluster)), shaft_result(shafts.base));
                }
                let at = frame.stages.iter().position(|s| is_bloom_stage(s.name) || s.name == "composite").unwrap_or(frame.stages.len());
                for (k, stage) in made.into_iter().enumerate() {
                    frame.stages.insert(at + k, stage);
                }
            }
        }
        if let Some(underwater) = &self.underwater {
            // Under water: `render_water`'s pass, no transparents.
            underwater.apply(&mut frame, &view);
        }
        frame
    }
}

/// The scene layers the lens flares, the particles and the instance
/// imposters are named by.
const FLARE_LAYER: u16 = 8;
const EFFECTS_LAYER: u16 = 9;
const IMPOSTER_LAYER: u16 = 10;
const FORWARD_LAYER: u16 = 11;
const WATER_LAYER: u16 = 12;
const DECALS_LAYER: u16 = 14;
const PATCHY_LAYER: u16 = 15;
const SHAFT_LAYER: u16 = 16;
const SHADOW_LAYER: u16 = 13;
const VOLUME_FOG_LAYER: u16 = 17;
const LIGHT_SHADOW_LAYER: u16 = 18;
const OBJECT_IMPOSTER_LAYER: u16 = 19;

/// Stage 12's single-pass composite (explicit 144, stencil mode 25:
/// `apply_lightmap_shadows_to_single_pass`, M `0x1408B55C0`) on its own quad,
/// at [`H4Slot::SinglePassComposite`]: what the decorators and the instance
/// imposters stamped into the albedo moved into the light.
/// `rasterizer_stipple_initialize`'s pattern (explicit 45's four passes)
/// on its own quad, at the decorators' slot; whether it built.
fn add_stipple(
    scene: &mut LevelScene,
    shaders: &mut H4Shaders,
    tag_source: &crate::core::source::TagSource,
    layers: &mut Vec<(H4Slot, crate::app::model_preview::next::stages::StageDesc)>,
    notes: &mut Vec<String>,
) -> bool {
    match crate::app::model_preview::next::games::halo4::decorators::H4StipplePass::all(shaders, tag_source) {
        Ok(passes) => {
            let first = scene.scene.materials.len() as u32;
            let ids: Vec<MaterialId> = (0..passes.len() as u32).map(|k| MaterialId(first + k)).collect();
            scene.scene.materials.extend(passes.into_iter().map(|pass| MaterialEntry { passes: Arc::new(pass) }));
            let mesh = MeshId(scene.scene.meshes.len() as u32);
            scene.scene.meshes.push(MeshEntry { desc: fog_quad(&ids) });
            scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(7) });
            let quad = scene.scene.instances.len() as u32;
            scene.scene.instances.push(screen_instance(mesh));
            scene.origins.push(InstanceOrigin::Layer { layer: 7, pick: PickId::NONE });
            layers.push((H4Slot::Decorators, crate::app::model_preview::next::games::halo4::decorators::stipple_stage(quad)));
            true
        }
        Err(why) => {
            notes.push(format!("stencil stipple (explicit 45): {why}"));
            false
        }
    }
}

fn add_single_pass_composite(
    scene: &mut LevelScene,
    shaders: &mut H4Shaders,
    tag_source: &crate::core::source::TagSource,
    layers: &mut Vec<(H4Slot, crate::app::model_preview::next::stages::StageDesc)>,
    stats: &mut Halo4ComposeStats,
    notes: &mut Vec<String>,
) {
    match H4SinglePassComposite::new(shaders, tag_source) {
        Ok(made) => {
            let material = MaterialId(scene.scene.materials.len() as u32);
            scene.scene.materials.push(MaterialEntry { passes: Arc::new(made) });
            let mesh = MeshId(scene.scene.meshes.len() as u32);
            scene.scene.meshes.push(MeshEntry { desc: composite_quad(material) });
            scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(6) });
            let quad = scene.scene.instances.len() as u32;
            scene.scene.instances.push(screen_instance(mesh));
            scene.origins.push(InstanceOrigin::Layer { layer: 6, pick: PickId::NONE });
            layers.push((H4Slot::SinglePassComposite, composite_stage(quad)));
            stats.single_pass_composite = true;
        }
        Err(why) => notes.push(format!("single-pass composite (explicit 144): {why}")),
    }
}

/// Append Halo 3's `layer` (the flare rig's) to `out`, its ids moved past the
/// scene's (as `Halo3Scene::add_layer`); its meshes start at `first_mesh`.
fn merge_layer(out: &mut LevelScene, layer: Halo3Layer, first_mesh: u32, name: u16) {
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
    name_layer(out, name, instance_base..out.scene.instances.len() as u32, first_mesh);
}

/// A Halo 4 level's camera fx: its tags and palette (H4-A's), and each
/// BSP's cluster palette indices.
#[derive(Debug, Clone, Default)]
pub struct H4CameraFx {
    pub in_use: CameraFxInUse,
    pub clusters: Vec<(u8, Vec<Option<u16>>)>,
}

impl H4CameraFx {
    pub fn from_assembly(assembly: &Halo4LevelAssembly) -> Self {
        Self { in_use: assembly.camera_fx.clone(), clusters: assembly.bsps.iter().map(|b| (b.index, b.camera_fx.clone())).collect() }
    }

    /// The camera cluster's palette entry index, if it names one.
    fn entry_index(&self, cluster: Option<(u8, u16)>) -> Option<usize> {
        let (bsp, cluster) = cluster?;
        let (_, clusters) = self.clusters.iter().find(|(b, _)| *b == bsp)?;
        clusters.get(usize::from(cluster)).copied().flatten().map(usize::from).filter(|&i| i < self.in_use.palette.len())
    }

    /// The sources highest first: the cluster palette entry's tag, the
    /// scenario's, the default's (each `None` where the level has none).
    pub fn sources(&self, cluster: Option<(u8, u16)>) -> [Option<&CameraFxTag>; 3] {
        self.sources_of(self.entry_index(cluster))
    }

    /// [`Self::sources`] for palette entry `entry` (`None`: no entry).
    pub fn sources_of(&self, entry: Option<usize>) -> [Option<&CameraFxTag>; 3] {
        let tag = |i: Option<usize>| i.and_then(|i| self.in_use.tags.get(i));
        let own = entry.and_then(|i| self.in_use.palette.get(i)).and_then(|e| e.settings);
        [tag(own), tag(self.in_use.scenario), tag(self.in_use.default)]
    }

    /// The sources' tag paths, highest first.
    pub fn paths(&self, cluster: Option<(u8, u16)>) -> Vec<String> {
        self.sources(cluster).iter().flatten().map(|t| t.tag.path.clone()).collect()
    }

    /// The exposure parameter `choose_valid_parameter` picks for palette
    /// entry `entry` (the first source not `use default`, else the last):
    /// its `maximum change` and `maximum change is relative`
    /// (`calculate_new_value` reads `+8` and flag bit 1).
    pub fn exposure_rule(&self, entry: Option<usize>) -> crate::app::model_preview::next::games::halo4::exposure::H4ExposureRule {
        use blam_sim::render::camera_fx_settings::parameter_flag;
        let mut chosen = None;
        for tag in self.sources_of(entry.filter(|&i| i < self.in_use.palette.len())).into_iter().flatten() {
            let e = &tag.settings.exposure;
            chosen = Some(crate::app::model_preview::next::games::halo4::exposure::H4ExposureRule {
                max_change: e.maximum_change,
                relative: parameter_flag(&e.flags, "maximum change is relative"),
            });
            if !parameter_flag(&e.flags, "use default (ignore these values)") {
                break;
            }
        }
        chosen.unwrap_or_default()
    }

    /// `c_camera_fx_values::update` for a view in `cluster` (module doc).
    pub fn values(&self, cluster: Option<(u8, u16)>) -> CameraFxValues {
        self.values_of(self.entry_index(cluster))
    }

    /// [`Self::values`] for palette entry `entry` (`None`: no entry).
    pub fn values_of(&self, entry: Option<usize>) -> CameraFxValues {
        let entry = entry.filter(|&i| i < self.in_use.palette.len());
        let [own, scenario, default] = self.sources_of(entry).map(|t| t.map(|t| CameraFxLayer::from_tag(&t.settings)));
        let palette = entry.map(|i| &self.in_use.palette[i]).map(|e| PaletteOverride {
            force_exposure: e.force_exposure,
            force_auto_exposure: e.force_auto_exposure,
            override_exposure_bounds: e.override_exposure_bounds,
            override_inherent_bloom: halo4_bloom_override_applies(e),
            forced_exposure: e.forced_exposure,
            exposure_min: e.exposure_bounds.0,
            exposure_max: e.exposure_bounds.1,
            inherent_bloom: e.inherent_bloom,
            bloom_intensity: e.bloom_intensity,
        });
        camera_fx_values(own.as_ref(), scenario.as_ref(), default.as_ref(), palette.as_ref())
    }
}

/// The exposure stage per distinct camera fx sensitivity: the load's
/// first, and which one each palette entry takes.
#[derive(Debug, Clone)]
pub struct H4ExposureStages {
    pub stages: Vec<(f32, crate::app::model_preview::next::stages::StageDesc)>,
    pub by_entry: Vec<usize>,
}

impl H4ExposureStages {
    /// The stage of a view whose camera cluster names palette entry `entry`.
    pub fn stage(&self, entry: Option<usize>) -> &crate::app::model_preview::next::stages::StageDesc {
        let k = entry.and_then(|e| self.by_entry.get(e).copied()).unwrap_or(0);
        &self.stages.get(k).unwrap_or(&self.stages[0]).1
    }
}

/// Halo 4's two composite parameters, chosen over the sources.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct H4PostChoice {
    /// `filmic_tone_curve`'s seven fields when its `enabled` bit is set;
    /// `None` draws the identity curve [inferred: a disabled curve applies
    /// no tone mapping].
    pub filmic: Option<[f32; 7]>,
    /// `color_grading`'s texture.
    pub grading: Option<String>,
}

/// `choose_valid_parameter` (as `CameraFxChain::choose`) for one struct of
/// tags read in order: the first whose `flags` lack `use default (ignore
/// these values)`, else the last read.
fn choose_struct<'a>(roots: &[blam_tags::TagStruct<'a>], name: &str) -> Option<(blam_tags::TagStruct<'a>, Vec<String>)> {
    let mut chosen = None;
    for root in roots {
        let Some(found) = root.descend(name) else { continue };
        let flags: Vec<String> = found.read_flag_names("flags").unwrap_or_default().into_iter().map(|(_, n)| n.to_ascii_lowercase()).collect();
        let use_default = flags.iter().any(|f| f.starts_with("use default"));
        chosen = Some((found, flags));
        if !use_default {
            break;
        }
    }
    chosen
}

/// The composite's filmic curve and grading texture over the tags at
/// `paths` (highest first).
pub fn halo4_post_choice(reader: &TagReader, paths: &[String]) -> H4PostChoice {
    let tags: Vec<_> = paths.iter().filter_map(|path| reader.load(path, "camera_fx_settings", *b"cfxs").ok()).collect();
    let roots: Vec<blam_tags::TagStruct<'_>> = tags.iter().map(|t| t.root()).collect();
    post_choice_of(&roots)
}

fn post_choice_of(roots: &[blam_tags::TagStruct<'_>]) -> H4PostChoice {
    let filmic = choose_struct(roots, "filmic_tone_curve").filter(|(_, flags)| flags.iter().any(|f| f == "enabled")).map(|(curve, _)| {
        let real = |name: &str| curve.read_real(name).unwrap_or(0.0);
        [
            real("shoulder strength"),
            real("linear strength"),
            real("linear angle"),
            real("toe strength"),
            real("toe numerator"),
            real("toe denominator"),
            real("linear white point"),
        ]
    });
    let grading = choose_struct(roots, "color_grading").and_then(|(grading, _)| grading.read_tag_ref_path("color grading texture")).filter(|p| !p.is_empty());
    H4PostChoice { filmic, grading }
}

/// The bloom of a view whose camera cluster names palette entry `entry`
/// (`None`: the load's, no camera): each of Halo 4's bloom structs chosen
/// over the sources as `c_camera_fx_values::update` chooses (the GL
/// preview's `H4BloomSettings::read` names), then the palette entry's
/// inherent bloom and intensity where its bit 3 says
/// ([`halo4_bloom_override_applies`]). A struct no tag carries falls back
/// to [`CameraFxValues`]' (tool's fill) for the inherent bloom and
/// intensity, white for the colours, and 0 for the highlight and
/// self-illumination bloom.
pub fn halo4_bloom_settings(reader: &TagReader, fx: &H4CameraFx, entry: Option<usize>) -> H4BloomSettings {
    let paths: Vec<String> = fx.sources_of(entry).iter().flatten().map(|t| t.tag.path.clone()).collect();
    let tags: Vec<_> = paths.iter().filter_map(|path| reader.load(path, "camera_fx_settings", *b"cfxs").ok()).collect();
    let roots: Vec<blam_tags::TagStruct<'_>> = tags.iter().map(|t| t.root()).collect();
    let palette = entry.and_then(|e| fx.in_use.palette.get(e));
    let values = fx.values_of(entry);
    bloom_settings_of(&roots, palette, &values)
}

fn bloom_settings_of(roots: &[blam_tags::TagStruct<'_>], palette: Option<&blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry>, values: &CameraFxValues) -> H4BloomSettings {
    let real = |holder: &str, name: &str| choose_struct(roots, holder).and_then(|(found, _)| found.read_real(name));
    let color = |holder: &str, name: &str| -> Option<[f32; 3]> {
        let (found, _) = choose_struct(roots, holder)?;
        match found.field(name).and_then(|field| field.value()) {
            Some(blam_tags::TagFieldData::RealRgbColor(c)) => Some([c.red, c.green, c.blue]),
            _ => None,
        }
    };
    let mut settings = H4BloomSettings {
        highlight: real("bloom_highlight", "highlight bloom").unwrap_or(0.0),
        inherent: real("bloom_inherent", "inherent bloom").unwrap_or(values.bloom_inherent),
        self_illum: real("bloom_self_illum", "self-illum bloom bloom").unwrap_or(0.0),
        intensity: real("bloom_intensity", "bloom intensity").unwrap_or(values.bloom_intensity),
        colors: [
            color("bloom_large_color", "large color").unwrap_or([1.0; 3]),
            color("bloom_medium_color", "medium color").unwrap_or([1.0; 3]),
            color("bloom_small_color", "small color").unwrap_or([1.0; 3]),
        ],
        resolution_scaled: true,
    };
    if let Some(entry) = palette.filter(|e| halo4_bloom_override_applies(e)) {
        settings.inherent = entry.inherent_bloom;
        settings.intensity = entry.bloom_intensity;
    }
    settings
}

/// The level's screen fog: H4-A's atmosphere, the camera BSP's sun, the
/// four passes on their quad.
pub struct H4FogLayer {
    pub atmosphere: blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere,
    pub sun: Option<([f32; 3], [f32; 3])>,
    /// Per BSP, each cluster's atmosphere palette entry (H4-A's nearest-
    /// centroid rebuild of `scenario cluster data`, 2-h4 §9).
    pub atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
    pub quad: u32,
    pub passes: Vec<Arc<H4FogPass>>,
}

impl H4FogLayer {
    /// Stage 15 for `view`: the table, then its apply, each pass given this
    /// view's constants (`Halo4Atmosphere::sample` at the eye, with the
    /// camera cluster's atmosphere index: `compute_atmosphere_values_from_
    /// camera`, X 0x82990CE8). None without fog.
    pub fn stages(&self, view: crate::app::model_preview::next::camera::View, cluster: Option<(u8, u16)>) -> Vec<crate::app::model_preview::next::stages::StageDesc> {
        use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
        let eye = blam_tags::math::RealPoint3d { x: view.position[0], y: view.position[1], z: view.position[2] };
        let (weights, blend, constants) = self.atmosphere.sample(self.palette_entry(cluster), eye, self.sun);
        let functions = self.atmosphere.function_tables(&weights, &blend);
        // The transparents' atmosphere (`render_transparents`'
        // `submit_default_atmosphere(…, 0)`): every pass shares the level's
        // exposure, the structure's and particles' globals among them.
        if let Some(pass) = self.passes.first() {
            pass.exposure().set_atmosphere(crate::app::model_preview::next::games::halo4::fog::view_atmosphere(&constants));
        }
        let Some((table, apply)) = fog_entries(&constants, functions.is_some()) else { return Vec::new() };
        for pass in &self.passes {
            pass.set_constants(constants);
            pass.set_functions(functions.clone());
        }
        let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(self.quad, 1.0)], objects: Vec::new() };
        let stage_view = Arc::new(StageView { view, visible: Some(visible), viewport: None });
        let stage = |name: &'static str, entry, target| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![target], depth: None, inputs: Vec::new() },
            select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
            entry,
            view: Some(stage_view.clone()),
            ..StageDesc::default()
        };
        vec![stage("fog table", table, FOG_TABLE_TARGET), stage("screen fog", apply, TargetRef::Hdr)]
    }

    /// The camera cluster's atmosphere palette entry; `None` outside every
    /// cluster or where the cluster names none.
    pub fn palette_entry(&self, cluster: Option<(u8, u16)>) -> Option<u16> {
        let (bsp, cluster) = cluster?;
        let (_, clusters) = self.atmosphere_index.iter().find(|(b, _)| *b == bsp)?;
        clusters.get(usize::from(cluster)).copied().flatten()
    }
}

/// Stage 13: the lights' quad, additive into the light, from `view`.
pub fn lights_stage(quad: u32, view: crate::app::model_preview::next::camera::View) -> crate::app::model_preview::next::stages::StageDesc {
    use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
    let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    StageDesc {
        name: "dynamic lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: LIGHT,
        view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    }
}

/// The current throttle's `decorator fade dist scale` (`sub_1408883E0`):
/// element 0 (one view) of the scenario's `performance throttles`, else of
/// `rasterizer_globals.default performance throttles`, else the built-in 1.0
/// (M `0x142492EB0` + 8).
fn decorator_throttle(reader: &TagReader, level: &Level) -> f32 {
    let scale = |path: &str| -> Option<f32> {
        let tag = reader.load(path, "performance_throttles", *b"perf").ok()?;
        let first = elements(tag.root(), "Performance Throttles").into_iter().next()?;
        first.read_real("decorator fade dist scale")
    };
    let scenario = reader.load(&level.scenario.path, "scenario", *b"scnr").ok().and_then(|t| t.root().read_tag_ref_path("performance throttles")).filter(|p| !p.is_empty());
    let globals = || {
        reader.load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg").ok().and_then(|t| t.root().read_tag_ref_path("default performance throttles")).filter(|p| !p.is_empty())
    };
    match scenario.or_else(globals) {
        Some(path) => scale(&path).unwrap_or(1.0),
        None => 1.0,
    }
}

/// The level's decorator winds (`get_wind_definition` M `0x1416B3960`): each
/// scenario BSP entry's `wind` (+88), the globals' `default wind settings`,
/// and their gust bitmaps (else `rasterizer_globals` default bitmap 10, as
/// `setup_wind_constants` M `0x1416B39D0` binds it).
fn decorator_wind(reader: &TagReader, source: &crate::core::source::TagSource, level: &Level) -> crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind {
    use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, H4Wind};
    let read = |path: &str| reader.load(path, "wind", *b"wind").ok().map(|t| Arc::new(H4Wind::read(&t)));
    let mut out = H4DecoratorWind::default();
    if let Ok(scenario) = reader.load(&level.scenario.path, "scenario", *b"scnr") {
        for (k, entry) in elements(scenario.root(), "structure bsps").iter().enumerate() {
            if let Some(path) = entry.read_tag_ref_path("wind").filter(|p| !p.is_empty())
                && let Some(wind) = read(&path)
            {
                out.by_bsp.push((k as u8, wind));
            }
        }
    }
    out.default = reader.load("globals\\globals", "globals", *b"matg").ok().and_then(|g| g.root().read_tag_ref_path("default wind settings")).filter(|p| !p.is_empty()).and_then(|p| read(&p));
    let fallback = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()
        .and_then(|g| elements(g.root(), "default bitmaps").get(10).and_then(|e| e.read_tag_ref_path("default bitmaps")))
        .filter(|p| !p.is_empty());
    let sampler = SamplerState { filter: crate::app::model_preview::next::gpu::Filter::Bilinear, ..SamplerState::wrap() };
    let texture = |wind: &H4Wind| {
        wind.gust_bitmap.clone().or_else(|| fallback.clone()).map(|path| BitmapSource { source: source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler))
    };
    let mut textures = Vec::new();
    for (bsp, wind) in &out.by_bsp {
        if let Some(t) = texture(wind) {
            textures.push((Some(*bsp), t));
        }
    }
    if let Some(t) = out.default.as_deref().and_then(texture) {
        textures.push((None, t));
    }
    out.textures = textures;
    out
}

/// The root scenario then each merged child, in merge order: the tree the
/// assembly reads its decorators over (`scenario_level_assembly_halo4`'s
/// own `scenario_layers`, which is private).
fn scenario_layers(level: &Level, provider: &mut dyn TagProvider, notes: &mut Vec<String>) -> Vec<std::sync::Arc<blam_tags::TagFile>> {
    let mut paths = vec![level.scenario.path.clone()];
    paths.extend(level.scenario.merges.sources.iter().filter(|s| s.group == "scenario").map(|s| s.path.clone()));
    let mut out = Vec::new();
    for path in paths {
        match provider.read_tag_shared("scenario", &path) {
            Ok(tag) => out.push(tag),
            Err(e) => notes.push(format!("decorators: scenario {path}: {e}")),
        }
    }
    out
}

/// The pick kind of the composed sky (B-8's kinds are 3–6, the rig's 10–12,
/// Reach's sky 13).
pub const H4_SKY_PICK_KIND: u8 = 14;

/// Name the instances and meshes a layer added (R-B's `name_layer`).
fn name_layer(out: &mut LevelScene, layer: u16, instances: std::ops::Range<u32>, first_mesh: u32) {
    for i in instances {
        if out.origins.len() == i as usize {
            let pick = out.scene.instances[i as usize].pick;
            out.origins.push(InstanceOrigin::Layer { layer, pick });
        }
    }
    for (local, m) in (first_mesh..out.scene.meshes.len() as u32).enumerate() {
        if out.meshes.len() == m as usize {
            out.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: u16::try_from(local).unwrap_or(u16::MAX), layer: Some(layer) });
        }
    }
}

/// Every scenario sky made an object at the origin
/// (`GetOrCreateSkyObjectFromScenarioSkyIndex`), its default variant's
/// regions, lit by `light` (the cleared sample), tagged `SKY` (2-h4 §4: the
/// ordinary object loop, no scale). A view keeps its camera BSP's `default
/// sky` ([`Halo4Part::keep_visible_sky`]). Returns each sky's instances, and
/// the camera-attached ones' follow (`If sky attaches to camera`, by its
/// `Sky parallax percent`, as Reach).
fn add_skies(
    level: &Level,
    provider: &mut super::provider::SourceProvider,
    scene: &mut Scene,
    meshes: &mut H4ObjectMeshes<'_>,
    light: u32,
    notes: &mut Vec<String>,
) -> (Vec<(u16, std::ops::Range<u32>)>, crate::app::model_preview::next::games::reach::materials::SkyFollow) {
    let mut ranges = Vec::new();
    let mut follow = crate::app::model_preview::next::games::reach::materials::SkyFollow::new();
    if level.scenario.skies.is_empty() {
        notes.push("sky: the scenario has none".to_owned());
    }
    for (k, sky) in level.scenario.skies.iter().enumerate() {
        let Ok(sky_index) = u16::try_from(k) else { break };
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
            scene.instances.push(Instance {
                mesh,
                transform: compose(&crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM, &node),
                lighting: InstanceLighting::Probe(light),
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: DrawableTags::SKY,
                pick: PickId::new(H4_SKY_PICK_KIND, (k as u32) << 16 | part as u32),
            });
        }
        let range = first..scene.instances.len() as u32;
        if let Some(parallax) = super::reach_compose::sky_camera_parallax(provider, &reference.path) {
            let root = model.nodes.first().map_or([0.0; 3], |node| node.bind_translation);
            follow.extend(range.clone().map(|i| (i, (root, parallax))));
            notes.push(format!("sky {k}: follows the camera, parallax {parallax}"));
        }
        ranges.push((sky_index, range));
    }
    (ranges, follow)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opaque parts take their static entry; blended ones the single-pass
    /// twin of its kind; a missing twin, or vertex colour lighting, the
    /// single probe and the deviation flag (the control: a twin the shader
    /// has is kept).
    #[test]
    fn blended_parts_take_the_single_pass_twin() {
        assert_eq!(lit_technique(Gen3Blend::Opaque, Halo4Entry::StaticPerPixel, &mut |_| true), ("static_per_pixel", false));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerPixelFloatingShadow, &mut |_| true), ("single_pass_per_pixel", false));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerVertex, &mut |_| true), ("single_pass_per_vertex", false));
        assert_eq!(lit_technique(Gen3Blend::Additive, Halo4Entry::VertexColorLighting, &mut |_| true), ("single_pass_single_probe", true));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerPixel, &mut |t| t != "single_pass_per_pixel"), ("single_pass_single_probe", true));
    }

    /// With the H2AMP kit: `ca_relic` loads through the level loader's Halo 4
    /// route (H2AMP is Halo 4's engine) and dresses for the Halo 4 frame with
    /// its own material shaders: its BSP lightmapped, materials built, the
    /// frame ending in the composite. Before the route it fell into the Halo 3
    /// path and drew no Game Shaders. The control, the same level with its
    /// lightmaps taken away, must disagree: no BSP lightmapped, more parts on
    /// the `static_probe` deviation.
    /// SKY-SELECT (Halo 2 Anniversary MP, the Halo 4 path): MCC
    /// halo2a_tag_test's `GetSkyObjectFromBspIndex` (`0x14046ED90`) is Halo
    /// 4's: the camera BSP's `default sky`. ca_relic has one sky, its BSP's
    /// default: the sky is made an object, and a view from the start camera
    /// (through the level view's own walk and per-view hook) draws all of it.
    /// Control: no camera cluster keeps no sky.
    #[test]
    fn h2amp_draws_its_bsps_default_sky() {
        use super::super::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::debug_frame::visible_level;
        use crate::app::model_preview::next::scene::VisibleSet;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        if crate::app::model_preview::next::harness::device::gpu_for("h2amp_draws_its_bsps_default_sky").is_none() {
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        println!("ca_relic skies: {:?}", part.skies);
        assert_eq!(part.skies.len(), 1, "its one sky is made an object");
        let (sky, range) = part.skies[0].clone();
        assert_eq!((sky, range.is_empty()), (0, false));
        let in_sky = |i: u32| range.contains(&i);
        let camera = loaded.start_camera();
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, [640, 360], false, &mut walk);
        let seen = visible.visible.instances.iter().filter(|(i, _)| in_sky(*i)).count();
        println!("ca_relic from the start camera: cluster {:?}, {seen} of {} sky instances", visible.start, range.len());
        assert!(visible.start.is_some(), "the start camera stands in a cluster");
        assert_eq!(seen, range.len(), "the view draws its BSP's default sky, all of it");
        let all = VisibleSet { instances: (0..loaded.scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut control = all;
        part.keep_visible_sky(&loaded.level, &mut control, None);
        assert!(control.instances.iter().all(|(i, _)| !in_sky(*i)), "control: no cluster, no sky");
    }

    #[test]
    fn ca_relic_draws_through_the_halo4_game_shaders() {
        use super::super::load::{LevelRequest, load_level};
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let loaded = load_level(LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: definitions_root.clone(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        assert!(loaded.scene.halo3.is_none(), "ca_relic fell into the Halo 3 path");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        println!("ca_relic: {:?}", part.stats);
        for note in part.notes.iter().take(30) {
            println!("NOTE {note}");
        }
        assert!(part.stats.lightmapped_bsps > 0, "ca_relic's Lbsp is valid");
        assert!(part.stats.built > 0, "no H2AMP material built");
        assert!(part.stats.materials_failed < part.stats.materials, "every material failed");
        assert!(part.stats.objects > 0, "no object placed");
        assert!(matches!(part.frame.stages.last().map(|s| s.entry), Some(super::super::super::games::halo4::object_frame::COMPOSITE)));
        // H2AMP's own clears (the control, Halo 4's, in `level_frame`).
        let clear = |name: &str| part.frame.stages.iter().find(|s| s.name == name).and_then(|s| s.clear.and_then(|c| c.color));
        // ca_relic's zone set overrides the sky clear colour (0.2118,
        // 0.2667, 0.2941), gamma to linear.
        let lit = clear("static lighting").expect("the lit clear");
        let want = [0.211_764_7f64.powf(2.2), 0.266_666_7f64.powf(2.2), 0.294_117_7f64.powf(2.2)];
        assert!((0..3).all(|k| (lit[k] - want[k]).abs() < 1e-4) && lit[3] == 0.0, "{lit:?}");
        assert_ne!(lit, super::super::super::games::halo4::level_frame::HALO2AMP_LIT_CLEAR, "control: not the default");
        assert_eq!(clear("shadow mask"), Some([1.0; 4]));
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo2Amp, &definitions_root);
        let mut level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("ca_relic loads");
        for bsp in &mut level.bsps {
            bsp.lightmap = None;
        }
        let source = LevelSource { tags_root: tags, game: GameId::Halo2Amp, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let unlit = dress_halo4(&level, &mut scene, &source, None);
        println!("ca_relic without lightmaps: {:?}", unlit.stats);
        assert_eq!(unlit.stats.lightmapped_bsps, 0, "control: no lightmap, no BSP lightmapped");
        assert!(unlit.stats.deviations > part.stats.deviations, "control: without a lightmap more parts take the deviation");
    }

    /// With the H2AMP kit: the engine's level meshes keep each raw vertex's
    /// second UV. ca_sanctuary_bsp01's wet rock (mesh 282, the user's
    /// flickering boulder) reads its `texcoord1`, which varies over the mesh
    /// and is not its `texcoord`. The control, a Halo 3 BSP (no `texcoord1`
    /// in its raw vertex), reads zero everywhere.
    #[test]
    fn level_meshes_keep_the_raw_second_uv() {
        use blam_sim::geometry::geometry_definitions::level_geometry_read;
        use blam_tags::game::GameId;
        let read = |game: GameId, path: &str| {
            let file = crate::core::test_kits::kit_tags(game).join(path);
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("the kit"), &file);
                return None;
            }
            let tag = blam_tags::TagFile::read(&file).expect("the BSP reads");
            Some(level_geometry_read(&tag, None, game).expect("its geometry reads"))
        };
        if let Some(geometry) = read(GameId::Halo2Amp, "levels/sway/ca_sanctuary/ca_sanctuary_bsp01.scenario_structure_bsp") {
            let rock = &geometry.meshes[282];
            let second: Vec<[f32; 2]> = rock.vertices.iter().map(|v| [v.texcoord1.x, v.texcoord1.y]).collect();
            let distinct = second.iter().filter(|uv| **uv != second[0]).count();
            let unlike_first = rock.vertices.iter().filter(|v| (v.texcoord1.x, v.texcoord1.y) != (v.texcoord.x, v.texcoord.y)).count();
            println!("ca_sanctuary_bsp01 mesh 282: {} vertices, {distinct} second UVs unlike the first, {unlike_first} unlike their texcoord; first {:?}", rock.vertices.len(), second.first());
            assert!(distinct > rock.vertices.len() / 2, "the second UV varies over the rock");
            assert!(unlike_first > rock.vertices.len() / 2, "the second UV is its own, not the texcoord");
        }
        if let Some(geometry) = read(GameId::Halo3, "levels/multi/riverworld/riverworld.scenario_structure_bsp") {
            assert!(geometry.meshes.iter().flat_map(|m| &m.vertices).all(|v| (v.texcoord1.x, v.texcoord1.y) == (0.0, 0.0)), "control: Halo 3 has no second UV");
        }
    }

    /// With the Halo 4 kit, the zone-set lit clear (`render_static_lighting`
    /// M 0x1408B8930): `z11_valhalla`'s zone set 0 overrides it with (1, 1,
    /// 0), `m95_epilogue` (map id 12100, no override) clears black, and
    /// `ca_warhouse` (no override, the control) keeps the default.
    #[test]
    fn halo4_zone_sets_pick_the_lit_clear() {
        use crate::app::model_preview::next::games::halo4::level_frame::DEFAULT_LIT_CLEAR;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo4) else {
            eprintln!("no Halo 4 kit, skipped");
            return;
        };
        let reader = TagReader::new(&source);
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\z11_valhalla\\z11_valhalla", Some(0), GameId::Halo4), [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(scenario_lit_clear(&reader, "environments\\solo\\m95_epilogue\\m95_epilogue", Some(0), GameId::Halo4), [0.0; 4]);
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\ca_warhouse\\ca_warhouse", Some(0), GameId::Halo4), DEFAULT_LIT_CLEAR, "control");
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\z11_valhalla\\z11_valhalla", None, GameId::Halo4), DEFAULT_LIT_CLEAR, "control: no zone set");
    }

    /// With the H2AMP kit: `ca_sanctuary` places decorators
    /// (`ca_sanctuary_deco`), and H2AMP draws none of them (MCC Sapien
    /// `render_decorators` 0x140BEC5C0 draws only the decorator brush's
    /// overlay): no decorator stage, no instance, the placements counted
    /// as not drawn. The control is the count itself: the level does place
    /// them, so the gate is what kept them out; Halo 4 still draws its own.
    #[test]
    fn h2amp_draws_no_placed_decorators() {
        use super::super::load::{LevelRequest, load_level};
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_sanctuary\\ca_sanctuary";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_sanctuary/ca_sanctuary.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_sanctuary loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_sanctuary dresses for the Halo 4 frame");
        println!("ca_sanctuary: {:?}", part.stats);
        assert!(part.stats.decorators_not_drawn > 0, "control: ca_sanctuary places decorators");
        assert_eq!((part.stats.decorator_blocks, part.stats.decorator_instances), (0, 0), "H2AMP draws no placed decorator");
        assert!(!part.frame.stages.iter().any(|s| s.name == "decorators"), "no decorator stage");
        assert!(draws_placed_decorators(GameId::Halo4) && !draws_placed_decorators(GameId::Halo2Amp));
    }

    /// H2A-SKY diagnostic: ca_zanzibar's screen-fog input at the user's
    /// Sapien camera (-16.24, -4.85, 6.37), as uploaded (palette entry,
    /// blend, constants, function-table samples), and the kit shader's own
    /// math (`screen_atmospheric_fog.fx`'s table generation, mixed fog with
    /// function tables, and `GetAtmosphericFogTableCoords`) evaluated on the
    /// CPU at three world points. The CPU constants are MCC's (read stage by
    /// stage), so this is MCC's extinction there, and Baboon's GPU fog can be
    /// compared with it. Prints only.
    #[test]
    fn ca_zanzibar_fog_at_sapiens_camera() {
        use super::super::load::{LevelRequest, load_level};
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        let fog = part.fog.as_ref().expect("a screen fog");
        let eye = blam_tags::math::RealPoint3d { x: -16.24, y: -4.85, z: 6.37 };
        println!("palette {:?}; settings {:?}", fog.atmosphere.palette, fog.atmosphere.settings.iter().map(|(r, _)| &r.path).collect::<Vec<_>>());
        if let Some((_, s)) = fog.atmosphere.settings.first() {
            println!("postprocessed setting: flags {:?}\n sky {:?}\n ground {:?}\n fog light {:?}", s.flags, s.sky, s.ground, s.fog_light);
        }
        let (weights, blend, c) = fog.atmosphere.sample(fog.palette_entry(None), eye, fog.sun);
        let tables = fog.atmosphere.function_tables(&weights, &blend);
        println!("weights {weights:?}\nblend {blend:?}\nconstants {c:?}");
        if let Some(t) = &tables {
            println!("ground table [0, 64, 128, 192, 255]: {:?}", [0, 64, 128, 192, 255].map(|i| t.ground[i]));
            println!("sky table [0, 64, 128, 192, 255]: {:?}", [0, 64, 128, 192, 255].map(|i| t.sky[i]));
        }
        // The shader, transcribed (mixed fog, `blendFunctions`).
        let [l0, l1, l2, _] = c.lut;
        let (max_d, floor, ceil, clamped_view_z) = (l0[0], l0[2], l0[3], l1[2]);
        let (coeff_a, coeff_b) = (l1[0], l1[1]);
        let (exp2_neg_a, log_one_over_b) = (l2[2], l2[3]);
        let [sky, ground, _] = c.layers;
        let bias = sky[1][3];
        let table = |t: &[f32; 256], weight: f32, d: f32, max: f32| -> f32 {
            let f = if max == 0.0 { 0.0 } else { weight * d / max };
            let x = (255.0 * f).clamp(0.0, 255.0);
            let i = x.floor() as usize;
            let j = (i + 1).min(255);
            t[i] + (t[j] - t[i]) * x.fract()
        };
        let tw = |rel: f32, h: f32| if h == 0.0 { 0.0 } else { ((h - rel) / h).clamp(0.0, 1.0).powi(2) };
        let extinction = |world: [f32; 3]| -> (f32, [f32; 2]) {
            let v = [world[0] - eye.x, world[1] - eye.y, world[2] - eye.z];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let delta = 0.0001;
            let view_off = v[2].abs() + delta;
            let world_off = (world[2].clamp(floor, ceil) - clamped_view_z).abs() + delta;
            let tx = ((1.0 / max_d) * world_off / (view_off / len)).sqrt().clamp(0.0, 1.0);
            let ty = (((world[2] - floor).max(delta) + log_one_over_b) * exp2_neg_a).clamp(0.0, 1.0);
            let Some(t) = &tables else { return (f32::NAN, [tx, ty]) };
            // Table generation at (tx, ty).
            let world_z = (coeff_a * ty).powf(coeff_b) + floor;
            let view_distance = tx * tx * max_d;
            let (vz, sz) = (eye.z, world_z);
            let top = vz.max(sz) + 0.001;
            let bottom = vz.min(sz);
            let diff = top - bottom;
            let ground_abs = ground[1][0] + ground[1][1];
            // calc_solo for the sky above the ground fog.
            let (s_top, s_bot) = (top - sky[1][1], bottom.max(ground_abs) - sky[1][1]);
            let s_top = s_top.min(sky[1][0]);
            let s_ratio = ((s_top - s_bot) / diff).clamp(0.0, 1.0);
            let s_w = tw(s_bot, sky[1][0]);
            let s_d = ((view_distance + bias) * s_ratio).max(0.0).min(sky[1][2]);
            let sky_ext = table(&t.sky, s_w, s_d, sky[1][2]);
            // calc_mixed for the ground.
            let (g_top, g_bot) = (top.min(ground_abs) - ground[1][1], bottom - ground[1][1]);
            let g_top = g_top.min(ground[1][0]);
            let g_ratio = ((g_top - g_bot) / diff).clamp(0.0, 1.0);
            let g_w = tw(g_bot, ground[1][0]);
            let g_d = ((view_distance + bias) * g_ratio).max(0.0);
            let base_d = g_d.min(sky[1][2] - s_d);
            let g_d = g_d.min(ground[1][2]);
            let ext = table(&t.ground, g_w, g_d, ground[1][2]) * table(&t.sky, 1.0, base_d, sky[1][2]);
            (sky_ext * ext, [tx, ty])
        };
        for (name, p) in [
            ("sea 1000 u out at z -4", [eye.x - 1000.0, eye.y, -4.0]),
            ("city 1500 u out at z 50", [eye.x, eye.y + 1500.0, 50.0]),
            ("sky 20° up at 4300 u", [eye.x + 4300.0 * 20f32.to_radians().cos(), eye.y, eye.z + 4300.0 * 20f32.to_radians().sin()]),
            ("rocks 30 u out at z 0", [eye.x - 30.0, eye.y, 0.0]),
        ] {
            let (e, coords) = extinction(p);
            println!("{name}: table coords {coords:?}, shader extinction {e:.3}");
        }
    }

    /// With the H2AMP kit, at Sapien's ca_zanzibar camera facing the fog
    /// light: the light shafts run with the Fog layer shown, and not with it
    /// hidden. Sapien's `render_atmosphere_fog 0` (`g_rasterizer_game_states
    /// +2`, A 0x140844630) makes `sample_atmosphere` (A 0x140888EF0) leave the
    /// view's parameters zeroed, so `RenderLightShaftBuffer`'s shaft weight
    /// (+364) is 0 and the shafts are skipped; Baboon ran them with the fog
    /// hidden, the cream wash over the fog-off sky. The control is the
    /// shown layer.
    #[test]
    fn ca_zanzibar_shafts_follow_the_fog_layer() {
        use super::super::load::{LevelRequest, load_level};
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        assert!(part.light_shafts.is_some(), "ca_zanzibar's fog has light shafts");
        // Sapien's camera, facing the fog light (yaw 132°, pitch 20°).
        let eye = [-16.26, -4.86, 6.37];
        let toward = [-0.629, 0.698, 0.342];
        part.set_frame_view(camera_at(eye, std::array::from_fn(|k| eye[k] + 100.0 * toward[k])).view([1280, 720]));
        let shafts = |part: &Halo4Part| part.frame_now().stages.iter().filter(|s| s.name.starts_with("light shaft")).count();
        part.lighting.exposure.set_fog_hidden(false);
        assert_eq!(shafts(part), 3, "the control: with the fog shown, the three shaft passes");
        part.lighting.exposure.set_fog_hidden(true);
        let hidden = shafts(part);
        part.lighting.exposure.set_fog_hidden(false);
        assert_eq!(hidden, 0, "the fog hidden still frames the shafts");
    }

    /// With the H2AMP kit: `ca_forge_skybox01`'s `tempcubeshape` (BSP
    /// instance flags 0x0802, `render only` + `cinema only`; material
    /// `ca_forge_invisible`, plain `srf_pbr`) was drawn as a black box around
    /// the start camera. The game's per-instance visibility skips `cinema
    /// only` outside a cinematic (`halo2a_tag_test` 0x140775960), so the
    /// level view leaves it out. Controls: the flag is read by name on that
    /// instance, and the BSP's clusters still reach the scene.
    #[test]
    fn h2amp_leaves_cinema_only_instances_out() {
        use super::super::load::{LevelRequest, load_level};
        use super::super::scene_build::InstanceOrigin;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_forge_skybox01\\ca_forge_skybox01";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_forge_skybox01/ca_forge_skybox01.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_forge_skybox01 loads");
        let mut cinema_only = Vec::new();
        for bsp in &loaded.level.bsps {
            for (i, instance) in bsp.structure.instances.iter().enumerate() {
                if instance.flags.cinema_only {
                    cinema_only.push((bsp.index, i as u16, instance.name.clone()));
                }
            }
        }
        println!("cinema only: {cinema_only:?}");
        assert!(cinema_only.iter().any(|(_, _, name)| name == "tempcubeshape"), "control: tempcubeshape reads as cinema only");
        let origins = &loaded.scene.origins;
        for (bsp, index, name) in &cinema_only {
            let placed = origins.iter().any(|o| matches!(o, InstanceOrigin::Instance { bsp: b, index: i } if b == bsp && i == index));
            assert!(!placed, "{name} (cinema only) reached the scene");
        }
        // That BSP holds only `tempcubeshape`: its clusters are the control.
        let bsp = cinema_only[0].0;
        assert!(origins.iter().any(|o| matches!(o, InstanceOrigin::Cluster { bsp: b, .. } if *b == bsp)), "control: the BSP's clusters are drawn");
    }

    /// With the Halo 4 kit: `ca_blood_crash` (a valid `Lbsp`) dresses for the
    /// Halo 4 frame: its BSP lightmapped, materials built on `world` and
    /// `rigid`, per-pixel instances on their own UVs, every mesh and
    /// instance still named. The control, the same level with its lightmaps
    /// taken away, must disagree: no BSP lightmapped, no per-pixel instance,
    /// every part on the `static_probe` deviation.
    #[test]
    fn ca_blood_crash_dresses_for_the_halo4_frame() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_blood_crash/ca_blood_crash.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let mut level = level_load(&mut provider, "levels\\multi\\ca_blood_crash\\ca_blood_crash", None, &CreationOptions::default()).expect("ca_blood_crash loads");
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let dress = |level: &Level| {
            let mut scene = super::super::scene_build::build_level_scene(level);
            let part = dress_halo4(level, &mut scene, &source, None);
            (scene, part)
        };
        let (scene, part) = dress(&level);
        let per_pixel = scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash: {} bsps, {:?}, {per_pixel} per-pixel instances, timings {:?}", level.bsps.len(), part.stats, part.timings);
        for note in part.notes.iter().take(20) {
            println!("NOTE {note}");
        }
        assert!(part.stats.lightmapped_bsps > 0, "ca_blood_crash's Lbsp is valid");
        assert!(part.stats.built > 0, "no Halo 4 material built");
        assert!(part.stats.materials_failed < part.stats.materials, "every material failed");
        assert!(per_pixel > 0 && part.stats.uv_copies > 0, "no per-pixel instance on its own UVs");
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert!(matches!(part.frame.stages.last().map(|s| s.entry), Some(super::super::super::games::halo4::object_frame::COMPOSITE)));
        for bsp in &mut level.bsps {
            bsp.lightmap = None;
        }
        let (unlit_scene, unlit) = dress(&level);
        let unlit_per_pixel = unlit_scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash without lightmaps: {:?}, {unlit_per_pixel} per-pixel", unlit.stats);
        assert_eq!((unlit.stats.lightmapped_bsps, unlit_per_pixel, unlit.stats.uv_copies), (0, 0, 0));
        assert!(unlit.stats.deviations > part.stats.deviations, "without a lightmap every part takes the deviation");
    }

    /// With the Halo 4 kit: `ca_gore_valley` with H4-A's assembly places its
    /// objects and sky through Halo 4's materials, each object lit by its
    /// root's sample. The control: the same objects with no H4-A lights all
    /// take the default light, where with them some do not.
    #[test]
    fn gore_valley_places_lit_objects_and_its_sky() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_gore_valley: {:?}, timings {:?}", part.stats, part.timings);
        for note in part.notes.iter().take(30) {
            println!("NOTE {note}");
        }
        assert!(part.stats.objects > 0, "no object placed");
        assert!(part.stats.object_materials > 0, "no object material built");
        assert!(part.stats.sky > 0, "the sky did not place");
        assert!(scene.scene.instances.iter().any(|i| i.tags.intersects(DrawableTags::SKY) && matches!(i.lighting, InstanceLighting::Probe(_))));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        let lit = level_object_lights(&objects, &assembly.object_lights);
        let unlit = level_object_lights(&objects, &[]);
        let differing = lit.iter().filter(|l| **l != H4PassLight::DEFAULT).count();
        println!("ca_gore_valley: {} of {} objects lit by a sample; H4-A sampled {}", differing, lit.len(), part.stats.lit_objects);
        assert!(differing > 0, "every object took the default light: H4-A's samples did not reach the objects");
        assert!(unlit.iter().all(|l| *l == H4PassLight::DEFAULT), "the control: no samples, every object default");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s decorators dress as stage 5
    /// draws (one per block, tagged `DECORATOR`) with the stage before the
    /// albedo and explicit 144 after static lighting. The control: the same
    /// level with H4-A's decorators emptied gets neither stage and no block.
    #[test]
    fn gore_valley_dresses_its_decorators() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let mut assembly = halo4_level_assembly(&level, &mut provider);
        let placed: usize = assembly.decorators.bsps.iter().map(|b| b.placed).sum();
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_gore_valley decorators: {placed} placed by H4-A; {:?}", part.stats);
        for note in part.notes.iter().filter(|n| n.contains("decorator") || n.contains("144")).take(20) {
            println!("NOTE {note}");
        }
        assert!(placed > 0, "H4-A placed no decorator in ca_gore_valley");
        assert!(part.stats.decorator_blocks > 0, "no decorator block dressed");
        assert!(part.stats.single_pass_composite, "explicit 144 did not build");
        // One instance per block and LOD model, one pick per block.
        let picks: std::collections::BTreeSet<u32> = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::DECORATOR)).map(|i| i.pick.0).collect();
        assert_eq!(picks.len(), part.stats.decorator_blocks);
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} stage in {names:?}"));
        assert!(at("clear") < at("decorators") && at("decorators") < at("albedo"));
        assert!(at("clear") < at("stipple") && at("stipple") < at("decorators"), "the stipple pattern before the decorators");
        assert!(at("static lighting") < at("single-pass composite") && at("single-pass composite") < at("transparents"));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        for b in &mut assembly.decorators.bsps {
            b.clusters.iter_mut().for_each(Vec::clear);
            b.placed = 0;
        }
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly));
        assert_eq!(control.stats.decorator_blocks, 0);
        assert!(!control.frame.stages.iter().any(|s| s.name == "decorators"), "the control has no decorator stage");
        // The stipple pattern stays only for the object imposters' hand-over.
        let object_imposters = control.object_imposters.is_some();
        assert!(object_imposters || !control.frame.stages.iter().any(|s| s.name == "stipple"), "the control's stipple serves only the object imposters");
        // The composite stays only for what the imposters stamp (stage 12 is
        // added for them when the decorators did not).
        println!("control: {} imposters, composite {}", control.stats.imposters, control.stats.single_pass_composite);
        assert_eq!(control.frame.stages.iter().any(|s| s.name == "single-pass composite"), control.stats.imposters > 0, "the control composites only for imposters");
    }

    /// One frame of `loaded` from `camera`: `edit` changes the frame,
    /// `keep` filters the visible instances. Redrawn until the pipelines
    /// settle.
    fn level_shot(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<u8> {
        level_shot_with_stats(loaded, camera, edit, keep, caches, size).0
    }

    /// The frame's counts beside a shot, for a gate to tell a stage that
    /// drew nothing from one whose draws changed no pixel.
    fn stats_line(stats: &crate::app::model_preview::next::stages::FrameStats) -> String {
        format!(
            "{} stages, {} draws, {} instances, {} waiting, {} failed pipelines, {} parts without pass, {} layout mismatches, {} missing textures, {} frame textures",
            stats.stages, stats.draws, stats.instances, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.frame_textures
        )
    }

    /// [`level_shot`] with the last frame's counts.
    fn level_shot_with_stats(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> (Vec<u8>, crate::app::model_preview::next::stages::FrameStats) {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        edit(&mut frame, &view);
        let targets = SceneTargets::new(gpu, size);
        let mut last = (Vec::new(), crate::app::model_preview::next::stages::FrameStats::default());
        let mut told = std::collections::HashSet::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            // Each distinct error once, on one line, its head (the label) and
            // its tail (naga's reason follows the source excerpt).
            for error in &shot.stats.errors {
                let flat = error.split_whitespace().collect::<Vec<_>>().join(" ");
                if told.insert(flat.clone()) {
                    let chars: Vec<char> = flat.chars().collect();
                    let text = if chars.len() <= 360 {
                        flat
                    } else {
                        format!("{} … {}", chars[..180].iter().collect::<String>(), chars[chars.len() - 180..].iter().collect::<String>())
                    };
                    println!("  error: {text}");
                }
            }
            last = (shot.ldr, shot.stats);
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last
    }

    /// One frame of `loaded` from `camera` (edited by `edit`), read back as
    /// its depth and stencil after the last stage, with the visible
    /// instances it drew. Redrawn until the pipelines settle.
    fn level_depth_stencil(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> (Vec<f32>, Vec<u8>, Vec<u32>) {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::{read_back, read_back_depth};
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        edit(&mut frame, &view);
        let targets = SceneTargets::new(gpu, size);
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let depth = read_back_depth(gpu, &targets.depth);
        let stencil = read_back(gpu, &targets.depth.texture, wgpu::TextureAspect::StencilOnly, 0, 0);
        (depth, stencil, visible.instances.iter().map(|(i, _)| *i).collect())
    }

    /// One frame of `loaded` from `camera` (edited by `edit`), its HDR
    /// target read back after the last stage as RGBA floats, exact (before
    /// the tone map). Redrawn until the pipelines settle.
    fn level_hdr(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        edit(&mut frame, &view);
        let targets = SceneTargets::new(gpu, size);
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let bytes = read_back(gpu, &targets.hdr.texture, wgpu::TextureAspect::All, 0, 0);
        bytes.as_chunks::<8>().0.iter().map(|t| std::array::from_fn(|c| half(u16::from_le_bytes([t[2 * c], t[2 * c + 1]])))).collect()
    }

    /// [`level_hdr`] with only the visible instances `keep` passes.
    fn level_hdr_kept(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        keep: &dyn Fn(u32) -> bool,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(size);
        let frame = loaded.scene.frame(DebugColour::Game);
        let targets = SceneTargets::new(gpu, size);
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let bytes = read_back(gpu, &targets.hdr.texture, wgpu::TextureAspect::All, 0, 0);
        bytes.as_chunks::<8>().0.iter().map(|t| std::array::from_fn(|c| half(u16::from_le_bytes([t[2 * c], t[2 * c + 1]])))).collect()
    }

    /// An IEEE half's value.
    fn half(bits: u16) -> f32 {
        let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
        let exponent = i32::from((bits >> 10) & 0x1f);
        let mantissa = f32::from(bits & 0x3ff);
        match exponent {
            0 => sign * mantissa * 2f32.powi(-24),
            31 if mantissa == 0.0 => sign * f32::INFINITY,
            31 => f32::NAN,
            _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
        }
    }

    /// One frame of `loaded` from `camera` (edited by `edit`), its frame
    /// target `target` (an `Rg16Float` one) read back after the last stage
    /// as (R, G) floats. Redrawn until the pipelines settle. The texture is
    /// the frame-target cache's, looked up again after the frame: empty when
    /// the frame has no such target.
    fn level_frame_target_rg(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
        target: u32,
    ) -> Vec<[f32; 2]> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        edit(&mut frame, &view);
        let targets = SceneTargets::new(gpu, size);
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let Some(desc) = frame.targets.get(target as usize) else { return Vec::new() };
        assert_eq!(desc.format, wgpu::TextureFormat::Rg16Float, "frame target {target} ({}) is not Rg16Float", desc.name);
        let nth = frame.target_ordinals(size)[target as usize];
        let texture = caches.meshes.frame.target_nth(gpu, desc.format, desc.size_at(size), nth);
        let bytes = read_back(gpu, &texture.texture, wgpu::TextureAspect::All, 0, 0);
        bytes.as_chunks::<4>().0.iter().map(|t| [half(u16::from_le_bytes([t[0], t[1]])), half(u16::from_le_bytes([t[2], t[3]]))]).collect()
    }

    /// Vertex `v`'s position (three floats at the record's start).
    fn engine_mesh_position(vertices: &[u8], stride: usize, v: usize) -> [f32; 3] {
        let f = |at: usize| vertices.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        [f(v * stride), f(v * stride + 4), f(v * stride + 8)]
    }

    /// With the H2AMP kit and a GPU, at the user's two ca_relic cameras:
    /// the near-shore sea (`ca_relic_closewater_01` on `water_io_relic`, a
    /// part of the sky model `ca_relic_sky`, drawn among the transparents;
    /// the scenery `ca_relic_oceanwater_close` is in the palette but not
    /// placed) builds and covers pixels. Before, its effect did not parse
    /// (the D3D11 `SamplerState MeshTextureSampler { .. }` block) and no
    /// pass was compiled, so the seabed showed bare. The material must
    /// build: no "closewater … not drawn" note. The control is the same
    /// frame without its transparents stage: the change between the two is
    /// the water's (the level's other transparents there are a few
    /// particles). Then its colour from the user's Sapien camera: lit and
    /// translucent with foam, not the near-black sheet it drew while the
    /// sky read the cleared sample (`objects::H4PassLight::sky`).
    /// `BABOON_WATER_SHOTS=<dir>` writes both pictures from each camera.
    #[test]
    fn ca_relic_near_shore_water_covers_the_shore() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        const TEST: &str = "ca_relic_near_shore_water_covers_the_shore";
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        if device::gpu_for(TEST).is_none() {
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        let unbuilt: Vec<&String> = part.notes.iter().filter(|n| n.contains("closewater") || n.contains("water_io")).collect();
        assert!(unbuilt.is_empty(), "the close water's material did not build: {unbuilt:?}");
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let all = |_: u32| true;
        let dry = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "transparents");
        let shots = std::env::var("BABOON_WATER_SHOTS").ok();
        // The user's cameras (377 and 378); their yaw and pitch were not
        // given, so each looks round, level and down.
        for (name, position) in [("377", [-6.37, -29.92, 6.77]), ("378", [-14.70, -37.29, -2.72])] {
            let mut best = (0, 0.0, 0.0);
            for k in 0..16 {
                let (yaw, pitch) = ((k % 8) as f32 * std::f32::consts::FRAC_PI_4, if k < 8 { -0.35 } else { 0.0 });
                let camera = FreeCamera { position: engine_point(position), yaw, pitch, fov_y: 1.0, speed: 1.0 };
                let wet = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                let bare = level_shot(&loaded, camera, &dry, &all, &mut caches, SIZE);
                let changed = differing(&wet, &bare);
                println!("  camera {name} yaw {yaw:.2} pitch {pitch}: the close water changes {changed} px");
                if let Some(dir) = &shots {
                    let dir = std::path::Path::new(dir);
                    crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_{name}_{k}_water.png")), &wet, SIZE);
                    crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_{name}_{k}_bare.png")), &bare, SIZE);
                }
                if changed > best.0 {
                    best = (changed, yaw, pitch);
                }
            }
            // A tenth of the picture at least: the near-shore sea fills the
            // lower half of both of the user's pictures.
            let floor = (SIZE[0] * SIZE[1] / 10) as usize;
            assert!(best.0 >= floor, "camera {name}: the close water covers {} px at best (yaw {}, pitch {}), under {floor}", best.0, best.1, best.2);
        }
        // The colour, against the user's H2A Sapien shot from (−8.25,
        // −26.46, 1.55) looking out to sea: the near-shore water is
        // translucent (the seabed shows through), lit, with bright foam;
        // it was an opaque near-black sheet while the sky (which carries
        // it) read the cleared sample. Over the pixels the water changes:
        // few near black, the seabed's texture kept, some foam.
        let camera = FreeCamera { position: engine_point([-8.28, -25.45, 1.47]), yaw: 0.0, pitch: -0.45, fov_y: 1.0, speed: 1.0 };
        let wet = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
        let bare = level_shot(&loaded, camera, &dry, &all, &mut caches, SIZE);
        if let Some(dir) = &shots {
            let dir = std::path::Path::new(dir);
            crate::app::model_preview::next::harness::object_shot::save_png(&dir.join("ca_relic_424_water.png"), &wet, SIZE);
            crate::app::model_preview::next::harness::object_shot::save_png(&dir.join("ca_relic_424_bare.png"), &bare, SIZE);
        }
        let traits = |wet: &[u8]| -> (usize, f32, f32, usize) {
            let luma = |p: &[u8; 4]| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            let pairs: Vec<(&[u8; 4], &[u8; 4])> =
                wet.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0.iter()).filter(|(w, b)| w[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2)).collect();
            let deviation = |values: &[f32]| {
                let mean = values.iter().sum::<f32>() / values.len().max(1) as f32;
                (values.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / values.len().max(1) as f32).sqrt()
            };
            let wet_luma: Vec<f32> = pairs.iter().map(|(w, _)| luma(w)).collect();
            let bare_luma: Vec<f32> = pairs.iter().map(|(_, b)| luma(b)).collect();
            let black = pairs.iter().filter(|(w, _)| w[..3].iter().all(|c| *c < 20)).count();
            // Foam: the water's bright tail, over twice its median (a fixed
            // 8-bit cut counted the white spawn markers drawn among the
            // transparents, and missed the foam once they turned blue).
            let mut sorted = wet_luma.clone();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let foam = wet_luma.iter().filter(|l| **l > 2.0 * median.max(1.0)).count();
            (pairs.len(), black as f32 / pairs.len().max(1) as f32, deviation(&wet_luma) / deviation(&bare_luma).max(1e-3), foam)
        };
        let (water, black, texture, foam) = traits(&wet);
        println!("  424: water {water} px, near black {black:.3}, texture kept {texture:.3}, foam {foam} px");
        assert!(water >= (SIZE[0] * SIZE[1] / 10) as usize, "the water covers too little of the shot: {water} px");
        // Measured on the 15:51 build next to the Sapien shot: 0.1% near
        // black, the texture's spread 1.19× the bare seabed's, 5.6% of the
        // water over twice its median luminance; the floors keep about a
        // third of that margin.
        assert!(black < 0.05, "{:.0}% of the water is near black (Sapien: lit, translucent)", black * 100.0);
        assert!(texture > 0.5, "the seabed's texture does not show through the water ({texture:.3})");
        assert!(foam * 50 >= water, "no bright foam along the shore ({foam} of {water} px)");
        // The control: the same water painted the old opaque near-black
        // fails each of the colour traits.
        let painted: Vec<u8> = wet
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bare.as_chunks::<4>().0.iter())
            .flat_map(|(w, b)| if w[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2) { [4, 5, 6, 255] } else { *w })
            .collect();
        let (_, black, texture, foam) = traits(&painted);
        assert!(black >= 0.05 && texture <= 0.5 && foam * 50 < water, "control: a near-black sheet passed ({black:.3}, {texture:.3}, {foam})");
    }

    /// With the H2AMP kit and a GPU: a camera under ca_relic's sea (inside
    /// `structure_design` water volume 281, below its surface at z −4.76)
    /// gets the underwater pass where `render_water` draws it, and loses the
    /// transparents (`render_transparents` skips them under water); the
    /// pass changes the picture (the frame without its two stages is the
    /// comparison). The control: the user's camera 378 at the same x, y,
    /// above the surface, gets no pass, keeps its transparents, and the
    /// same edit changes nothing. `BABOON_WATER_SHOTS=<dir>` writes the
    /// pictures.
    #[test]
    fn ca_relic_underwater_fogs_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::h2a_water::{UNDERWATER_COPY_STAGE, UNDERWATER_STAGE, camera_volume};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some(loaded) = load_ca_relic("ca_relic_underwater_fogs_the_picture") else { return };
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        let under = part.underwater.as_ref().expect("ca_relic has water volumes and its underwater pass builds");
        println!("ca_relic: {} water volumes", under.volumes.len());
        const SIZE: [u32; 2] = [738, 473];
        let below = FreeCamera { position: engine_point([-14.70, -37.29, -8.0]), yaw: 0.6, pitch: 0.0, fov_y: 1.0, speed: 1.0 };
        let above = FreeCamera { position: engine_point([-14.70, -37.29, -2.72]), ..below };
        assert!(camera_volume(&under.volumes, [-14.70, -37.29, -8.0]).is_some(), "the camera below is in a volume");
        assert!(camera_volume(&under.volumes, [-14.70, -37.29, -2.72]).is_none(), "control: the camera above is in none");
        let names = |camera: FreeCamera| {
            let mut frame = part.frame.clone();
            under.apply(&mut frame, &camera.view(SIZE));
            frame.stages.iter().map(|s| s.name).collect::<Vec<_>>()
        };
        let (wet, dry) = (names(below), names(above));
        assert!(wet.contains(&UNDERWATER_STAGE) && wet.contains(&UNDERWATER_COPY_STAGE) && !wet.contains(&"transparents"), "{wet:?}");
        assert!(!dry.contains(&UNDERWATER_STAGE) && dry.contains(&"transparents"), "control: {dry:?}");
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != UNDERWATER_STAGE && s.name != UNDERWATER_COPY_STAGE);
        let shots = std::env::var("BABOON_WATER_SHOTS").ok();
        let mut changed = Vec::new();
        for (name, camera) in [("below", below), ("above", above)] {
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let n = differing(&with, &bare);
            println!("  {name}: the underwater pass changes {n} px");
            if let Some(dir) = &shots {
                let dir = std::path::Path::new(dir);
                crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_underwater_{name}.png")), &with, SIZE);
                crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_underwater_{name}_without.png")), &bare, SIZE);
            }
            changed.push(n);
        }
        let floor = (SIZE[0] * SIZE[1] / 2) as usize;
        assert!(changed[0] >= floor, "under water the pass changes {} px, under {floor}", changed[0]);
        // The frames are not bit-exact run to run (51 px of 349,074 seen):
        // a thousandth of the picture.
        assert!(changed[1] <= (SIZE[0] * SIZE[1] / 1000) as usize, "control: above water nothing changes ({} px)", changed[1]);
    }

    /// `ca_relic` loaded with the H2AMP kit and a GPU (skips without).
    fn load_ca_relic(test: &str) -> Option<Arc<super::super::load::LoadedLevel>> {
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_relic\\ca_relic".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("ca_relic loads"))
    }

    /// SKY-SELECT (Halo 4): every scenario sky is made an object and a view
    /// keeps its camera BSP's `default sky` (`GetSkyObjectFromBspIndex`).
    /// ca_rattler has two skies and both its BSPs name sky 1 (the preview
    /// drew sky 0 before): a camera in BSP 0 keeps all of sky 1's instances
    /// and none of sky 0's. Control: no camera cluster keeps no sky.
    #[test]
    fn a_view_keeps_its_camera_bsps_default_sky() {
        use crate::app::model_preview::next::scene::VisibleSet;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "a_view_keeps_its_camera_bsps_default_sky") else { return };
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 part");
        println!("ca_rattler skies: {:?}", part.skies);
        assert_eq!(part.skies.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![0, 1], "both skies are made objects");
        assert_eq!(loaded.level.scenario.bsps[0].default_sky, Some(1));
        let one = part.skies[1].1.clone();
        let in_sky = |i: u32| part.skies.iter().any(|(_, r)| r.contains(&i));
        let all = VisibleSet { instances: (0..loaded.scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut view = all.clone();
        part.keep_visible_sky(&loaded.level, &mut view, Some((0, 0)));
        let kept: Vec<u32> = view.instances.iter().map(|(i, _)| *i).filter(|&i| in_sky(i)).collect();
        assert!(!one.is_empty() && kept.len() == one.len() && kept.iter().all(|i| one.contains(i)), "sky 1 alone: {kept:?}");
        let mut control = all;
        part.keep_visible_sky(&loaded.level, &mut control, None);
        assert!(control.instances.iter().all(|(i, _)| !in_sky(*i)), "control: no cluster, no sky");
    }

    fn load_halo4(scenario: &str, test: &str) -> Option<Arc<super::super::load::LoadedLevel>> {
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo4,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("the level loads"))
    }

    /// With the Halo 4 and Reach kits (and a GPU for the load): the
    /// camera-path pop reproduction. A camera at the game's own field of
    /// view walks straight across `z11_valhalla`, `ca_gore_valley` and
    /// `30_settlement` (corner to corner of the structure, mid height) in
    /// 0.25 wu steps; every instance fade that jumps by 0.5 or more between
    /// two steps is a pop. A pop whose own rule has a band of at least 1 wu
    /// (four steps) at that view cannot happen and fails the test; cuts the
    /// game makes too (a band under 1 wu, a decorator block's cull) are
    /// printed. The control is the detector's own test
    /// (`scene::instance::tests::the_path_detector_finds_a_cut_and_not_a_band`).
    #[test]
    fn level_camera_paths_pop_only_where_the_game_cuts() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::scene::instance::{fade_band, path_pops, straight_path};
        use crate::app::model_preview::next::scene::{Aabb, DrawableTags};
        use crate::core::game::GameId;
        const SIZE: [u32; 2] = [1920, 1080];
        const STEP: f32 = 0.25;
        for (game, scenario) in [
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
            (GameId::Halo4, "levels\\multi\\ca_gore_valley\\ca_gore_valley"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H4EK / BLAM_TEST_HREK", &file);
                continue;
            }
            if crate::app::model_preview::next::harness::device::gpu_for("level_camera_paths_pop_only_where_the_game_cuts").is_none() {
                return;
            }
            let request = LevelRequest { tags_root: tags, kit_root: None, game, definitions_root: crate::core::bundled::locate_definitions_root(), scenario: scenario.to_owned(), document: None, selection: None };
            let loaded = load_level(request).expect("the level loads");
            let scene = &loaded.scene.scene;
            let bounds = scene
                .instances
                .iter()
                .filter(|i| i.tags.intersects(DrawableTags::STRUCTURE) && !i.tags.intersects(DrawableTags::SKY))
                .map(|i| scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform))
                .fold(Aabb::EMPTY, Aabb::union);
            let z = 0.5 * (bounds.min[2] + bounds.max[2]);
            let (from, to) = ([bounds.min[0], bounds.min[1], z], [bounds.max[0], bounds.max[1], z]);
            let length = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
            let steps = (length / STEP).ceil() as usize;
            let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, SIZE);
            let views = straight_path(from, to, steps, fov_y, SIZE);
            let pops = path_pops(scene, &views, 0.5);
            let mut unexpected = Vec::new();
            let mut kinds = std::collections::BTreeMap::<String, usize>::new();
            for &(index, step, before, after) in &pops {
                let instance = &scene.instances[index as usize];
                let band = fade_band(&instance.fade, &views[step]);
                *kinds.entry(format!("{:?}", instance.tags)).or_default() += 1;
                if band.is_some_and(|band| band >= 4.0 * STEP) {
                    unexpected.push((index, step, before, after, band));
                }
            }
            println!("{scenario}: {steps} steps of {STEP} wu at fov_y {:.1}°: {} pops ({} where the rule has a band) by tags {kinds:?}", fov_y.to_degrees(), pops.len(), unexpected.len());
            for pop in unexpected.iter().take(10) {
                println!("  unexpected: {pop:?}");
            }
            assert!(unexpected.is_empty(), "{scenario}: {} pops inside a fade band", unexpected.len());
        }
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count()
    }

    /// With the Halo 4 kit and a GPU: from cameras framing `ca_gore_valley`'s
    /// decorator blocks, the decorators change the picture (stages 5 and 12
    /// against neither). The control: stage 5 with nothing visible and stage
    /// 12 kept must equal neither (stage 12 composites only what mode 9
    /// stamped).
    #[test]
    fn gore_valley_decorators_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_decorators_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let scene = &loaded.scene.scene;
        let blocks: Vec<[f32; 3]> = scene
            .instances
            .iter()
            .filter(|i| i.tags.intersects(DrawableTags::DECORATOR))
            .map(|i| {
                let b = scene.meshes[i.mesh.0 as usize].desc.bounds;
                std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0)
            })
            .collect();
        assert!(!blocks.is_empty(), "no decorator block in the scene");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        // Stage 12 also moves what the instance imposters stamped (mode 9)
        // into the light, and gore valley has imposters: every shot drops
        // their stage, so the composite carries the decorators' stamps alone.
        let with = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "instance imposters");
        let neither = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "decorators" && s.name != "single-pass composite" && s.name != "instance imposters" && s.name != "object imposters");
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            frame.stages.retain(|s| s.name != "instance imposters" && s.name != "object imposters");
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decorators") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        let step = (blocks.len() / 6).max(1);
        for place in blocks.iter().step_by(step).take(6) {
            // 1280×720: the game's fov scale divides its 1920×1080 by the
            // window in whole numbers, so a small window shortens every LOD.
            const SIZE: [u32; 2] = [1280, 720];
            let camera = FreeCamera { position: engine_point([place[0] - 3.0, place[1], place[2] + 1.0]), yaw: 0.0, pitch: -0.32, fov_y: 1.2, speed: 1.0 };
            let shown = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            // The shot set this camera's view: the frame now holds its stages.
            let imposter_stages = {
                let mut frame = loaded.scene.frame(crate::app::model_preview::next::level::debug_frame::DebugColour::Game);
                let before = frame.stages.len();
                with(&mut frame, &camera.view(SIZE));
                before - frame.stages.len()
            };
            let without = level_shot(&loaded, camera, &neither, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&shown, &without), differing(&control, &without));
            println!("  at {place:?}: decorators change {changed} px; the empty control {agreed} px ({imposter_stages} imposter stages dropped)");
            assert!(agreed <= 4, "stage 12 drew where stage 5 stamped nothing ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the decorators change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s `structure_meta` light
    /// cones change the picture from a camera framing one (the cone
    /// instance kept against dropped alone). The control: the camera turned
    /// round, that cone behind it, must see no change.
    /// With the Halo 4 kit and a GPU: z11_valhalla's base light cone
    /// (`structure_meta` cone 5, `mp_lightcone_default_simple_wide` at
    /// 172.25, 93.33, 8.60) seen from the user's two cameras (f15 shots 339
    /// and 340) is one quad: `RenderCallback` draws a two-triangle fan
    /// (M `0x1408C99F0`, type 4). Its contribution (the frame with it less
    /// the frame without) is sampled at quad points mirrored about its axis,
    /// (−0.125, 0.5) and (0.125, 0.5): the old strip reading left the first
    /// bare (the whole left half at y 0.5) and drew the second twice (the
    /// "X"); the fan covers each once, so they agree. The control: a point
    /// past the quad's side, (−0.75, 0.5), takes nothing.
    ///
    /// Aim: the cameras stand 5 wu out from the cone's axis at the samples'
    /// height (the quad square-on, no angle fade), at bearings 42° (the
    /// user's first) and 25° from +x, where the wall behind both samples is
    /// the same dark recess (at 8°, a lit doorway behind the right sample
    /// split them 24.7 against 7.9; past 55° a pillar hides the left). The user's own cameras were under 3 wu away and below the
    /// cone, so perspective and the wall behind split the sides; and at
    /// x ±0.25 the cone's texture is a dim wing (26 of 255 at its middle
    /// row, against 109 on the axis), which added about 1 to the picture.
    #[test]
    fn valhalla_base_light_cone_is_one_quad() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::light_cones::LIGHT_CONE_PICK_KIND;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::instance::Picked;
        const SIZE: [u32; 2] = [820, 520];
        const CONE: [f32; 3] = [172.24646, 93.32737, 8.601129];
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_base_light_cone_is_one_quad") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let scene = &loaded.scene.scene;
        let cone = (0..scene.instances.len() as u32)
            .filter(|&i| matches!(scene.instances[i as usize].pick.decode(), Picked::Other(kind, _) if kind == LIGHT_CONE_PICK_KIND))
            .min_by(|&a, &b| {
                let d = |i: u32| {
                    let bounds = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                    (0..3).map(|k| ((bounds.min[k] + bounds.max[k]) / 2.0 - CONE[k]).powi(2)).sum::<f32>()
                };
                d(a).total_cmp(&d(b))
            })
            .expect("z11_valhalla places light cones");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let all = |_: u32| true;
        let without = |i: u32| i != cone;
        // The cone points down (its quaternion turns forward to −z), 3 wide
        // and 2.5 long (`size` = smet width, length).
        let (direction, size) = ([0.0f32, 0.0, -1.0], [3.0f32, 2.5]);
        // At the samples' height (the cone's top less half its length).
        let target = [CONE[0], CONE[1], CONE[2] - 0.5 * size[1]];
        for eye in [[175.973, 96.661, target[2]], [176.778, 95.440, target[2]]] {
            let camera = camera_at(eye, target);
            let view = camera.view(SIZE);
            let with = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &none, &without, &mut caches, SIZE);
            // The vertex shader's place for quad point (x, y): the cone's
            // left square to its axis and the view (`light_cone.fxh`).
            let to_cone: [f32; 3] = std::array::from_fn(|k| CONE[k] - eye[k]);
            let n = (to_cone.iter().map(|v| v * v).sum::<f32>()).sqrt();
            let v = to_cone.map(|c| c / n);
            let left = [direction[1] * v[2] - direction[2] * v[1], direction[2] * v[0] - direction[0] * v[2], direction[0] * v[1] - direction[1] * v[0]];
            let l = (left.iter().map(|c| c * c).sum::<f32>()).sqrt();
            let left = left.map(|c| c / l);
            let added = |x: f32, y: f32| -> Option<f32> {
                let p: [f32; 3] = std::array::from_fn(|k| CONE[k] + x * size[0] * left[k] + y * size[1] * direction[k]);
                let c = view.clip(p);
                if c[3] <= 0.0 {
                    return None;
                }
                // The shot's rows are the target's: the view's top on the last row.
                let (px, py) = (((c[0] / c[3] + 1.0) / 2.0 * SIZE[0] as f32) as i64, ((1.0 + c[1] / c[3]) / 2.0 * SIZE[1] as f32) as i64);
                let mut sum = 0.0;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let (x, y) = (px + dx, py + dy);
                        if x < 0 || y < 0 || x >= SIZE[0] as i64 || y >= SIZE[1] as i64 {
                            return None;
                        }
                        let at = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
                        sum += (0..3).map(|k| with[at + k] as f32 - bare[at + k] as f32).sum::<f32>() / 3.0;
                    }
                }
                Some(sum / 25.0)
            };
            let (l, r, out) = (added(-0.125, 0.5), added(0.125, 0.5), added(-0.75, 0.5));
            println!("camera {eye:?}: added left {l:?}, right {r:?}, past the side {out:?}; {} px differ", differing(&with, &bare));
            let (Some(l), Some(r), Some(out)) = (l, r, out) else { panic!("a sample point is off the picture") };
            assert!(l > 2.0 && r > 2.0, "both sides of the axis take the cone (left {l}, right {r})");
            assert!((l - r).abs() <= 0.35 * l.max(r), "the sides agree: one coverage each (left {l}, right {r})");
            assert!(out.abs() < 1.0, "the control: past the quad's side nothing is added ({out})");
        }
    }

    #[test]
    fn warhouse_light_cones_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::light_cones::LIGHT_CONE_PICK_KIND;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::instance::Picked;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_light_cones_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("light cone")).take(10) {
            println!("NOTE {note}");
        }
        let scene = &loaded.scene.scene;
        let is_cone = |i: u32| matches!(scene.instances[i as usize].pick.decode(), Picked::Other(kind, _) if kind == LIGHT_CONE_PICK_KIND);
        let cones: Vec<(u32, [f32; 3])> = (0..scene.instances.len() as u32)
            .filter(|i| is_cone(*i))
            .map(|i| {
                let b = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                (i, std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0))
            })
            .collect();
        assert!(halo4.stats.light_cones > 0 && !cones.is_empty(), "no light cone placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let all = |_: u32| true;
        let mut best = 0;
        let step = (cones.len() / 6).max(1);
        // Each framed cone against the frame without it alone (others may
        // stand anywhere, the turned camera's view included).
        for (target, place) in cones.iter().step_by(step).take(6) {
            let no_cones = |i: u32| i != *target;
            for (offset, yaw) in [([-5.0, 0.0], 0.0f32), ([0.0, -5.0], std::f32::consts::FRAC_PI_2)] {
                let position = engine_point([place[0] + offset[0], place[1] + offset[1], place[2]]);
                let camera = FreeCamera { position, yaw, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
                const SIZE: [u32; 2] = [640, 360];
                let changed = differing(&level_shot(&loaded, camera, &none, &all, &mut caches, SIZE), &level_shot(&loaded, camera, &none, &no_cones, &mut caches, SIZE));
                let behind = FreeCamera { yaw: yaw + std::f32::consts::PI, ..camera };
                let control = differing(&level_shot(&loaded, behind, &none, &all, &mut caches, SIZE), &level_shot(&loaded, behind, &none, &no_cones, &mut caches, SIZE));
                println!("  cone {target} at {place:?} from {offset:?}: changes {changed} px; turned round {control} px");
                assert!(control <= 4, "a cone behind the camera changed the picture ({control} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 100, "no camera saw a light cone change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s screen-space spots
    /// project their gobos. From a camera just behind each gobo spot,
    /// looking down its axis, the picture with the gobo differs from the one
    /// with the gobo bound white (the light as it draws without one). The
    /// control: the camera turned round (the spot's pool out of view) sees
    /// no change from the same switch.
    #[test]
    fn warhouse_gobos_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_gobos_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {} lights, {} left out, {} gobos", halo4.stats.lights, halo4.stats.lights_left_out, halo4.stats.gobos);
        for note in halo4.notes.iter().filter(|n| n.starts_with("light ")).take(10) {
            println!("NOTE {note}");
        }
        assert!(!halo4.gobos.is_empty() && halo4.stats.gobos == halo4.gobos.len(), "ca_warhouse's six gobo spots drew no gobo");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let all = |_: u32| true;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0;
        for gobo in halo4.gobos.iter().take(6) {
            let (p, d) = (gobo.position, gobo.forward);
            let eye = [p[0] - d[0] * 0.5, p[1] - d[1] * 0.5, p[2] - d[2] * 0.5];
            let pitch = d[2].clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
            let camera = FreeCamera { position: engine_point(eye), yaw: d[1].atan2(d[0]), pitch, fov_y: 1.2, speed: 1.0 };
            let turned = FreeCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -pitch, ..camera };
            let mut pair = |camera: FreeCamera| {
                gobo.shown.store(true, Ordering::Relaxed);
                let with = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                gobo.shown.store(false, Ordering::Relaxed);
                let without = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                gobo.shown.store(true, Ordering::Relaxed);
                differing(&with, &without)
            };
            let changed = pair(camera);
            let control = pair(turned);
            println!("  gobo spot at {p:?} facing {d:?}: changes {changed} px; turned round {control} px");
            assert!(control <= 4, "a gobo whose pool is out of view changed the picture ({control} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a gobo change the picture (best {best} px)");
    }

    /// The camera cluster picks its BSP's palette entry; outside every
    /// cluster, past the clusters, or in another BSP, none (the control).
    #[test]
    fn the_camera_cluster_picks_the_fog_palette_entry() {
        let fog = H4FogLayer {
            atmosphere: Default::default(),
            sun: None,
            atmosphere_index: vec![(0, vec![None, Some(3)]), (2, vec![Some(1)])],
            quad: 0,
            passes: Vec::new(),
        };
        assert_eq!(fog.palette_entry(Some((0, 1))), Some(3));
        assert_eq!(fog.palette_entry(Some((2, 0))), Some(1));
        assert_eq!(fog.palette_entry(Some((0, 0))), None);
        assert_eq!(fog.palette_entry(Some((0, 9))), None);
        assert_eq!(fog.palette_entry(Some((1, 0))), None);
        assert_eq!(fog.palette_entry(None), None);
    }

    /// A cluster whose palette entry forces the exposure holds it; a cluster
    /// naming none, or no cluster, holds the engine default's (the control);
    /// the palette's bloom bit is Halo 4's (bit 3, `override inherent bloom`).
    #[test]
    fn the_camera_cluster_picks_the_exposure() {
        use blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry;
        let entry = CameraFxPaletteEntry {
            force_exposure: true,
            forced_exposure: 2.5,
            override_inherent_bloom: true,
            inherent_bloom: 0.75,
            bloom_intensity: 0.5,
            ..CameraFxPaletteEntry::default()
        };
        let fx = H4CameraFx { in_use: CameraFxInUse { palette: vec![entry], ..CameraFxInUse::default() }, clusters: vec![(0, vec![None, Some(0)])] };
        let forced = fx.values(Some((0, 1)));
        assert_eq!(forced.stops(), 2.5);
        assert_eq!((forced.bloom_inherent, forced.bloom_intensity), (0.75, 0.5));
        assert_ne!(fx.values(Some((0, 0))).stops(), 2.5);
        assert_ne!(fx.values(None).stops(), 2.5);
        assert_ne!(fx.values(Some((1, 1))).stops(), 2.5, "another BSP names no entry");
        assert!(fx.paths(Some((0, 1))).is_empty(), "no tags read");
    }

    /// With the Halo 4 kit: `ca_gore_valley` takes its exposure from its
    /// camera fx, per camera cluster (the shared exposure follows
    /// `set_frame_cluster`); the composite's curve is chosen from the tags.
    /// The control: dressed without an assembly it keeps the preview's stops
    /// and has no camera fx.
    #[test]
    fn gore_valley_exposes_by_its_camera_fx() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        let fx = part.camera_fx.as_ref().expect("an assembled level has its camera fx");
        println!(
            "ca_gore_valley camera fx: {} tags, {} palette entries, load stops {} (filmic {}), flares {} of {} sources",
            fx.in_use.tags.len(),
            fx.in_use.palette.len(),
            part.stats.exposure_stops_milli as f32 / 1000.0,
            part.stats.filmic,
            part.stats.flares,
            part.stats.flare_sources
        );
        assert!(!fx.in_use.tags.is_empty(), "no camera_fx_settings read (not even the globals default)");
        let mut seen = std::collections::BTreeSet::new();
        for (bsp, clusters) in &fx.clusters {
            for cluster in 0..clusters.len() as u16 {
                part.set_frame_cluster(Some((*bsp, cluster)));
                let wanted = fx.values(Some((*bsp, cluster))).stops();
                assert_eq!(part.lighting.exposure.stops(), wanted, "the shared exposure follows the cluster");
                seen.insert((wanted * 1000.0).round() as i32);
            }
        }
        println!("  stops by cluster (×1000): {seen:?}");
        assert_eq!(part.flares.is_some(), part.frame.targets.len() > frame_targets().len(), "flare targets only with flares");
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None);
        assert!(control.camera_fx.is_none());
        assert_eq!(control.lighting.exposure.stops(), crate::app::model_preview::h4::lighting::H4_PREVIEW_STOPS);
    }

    /// With the Halo 4 kit: `z05_cliffside`'s instances whose `Lbsp` records
    /// name an `stli` light (9 records name instance 102, an Analytic light;
    /// `ca_blood_crash`'s records name only −1 or the sun's 0xFFFF) carry
    /// that analytic light into their draws. The control: the same level with
    /// H4-A's `stli` taken away resolves none.
    #[test]
    fn cliffside_instances_take_their_analytic_lights() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z05_cliffside/z05_cliffside.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\z05_cliffside\\z05_cliffside", None, &CreationOptions::default()).expect("z05_cliffside loads");
        let mut assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("z05_cliffside: {} instances with an analytic light; stli for {} BSPs", part.stats.analytic_lights, assembly.lighting_info.len());
        assert!(part.stats.analytic_lights > 0, "no instance resolved its analytic light");
        let lit = part.lighting.analytic.iter().position(Option::is_some).expect("one analytic instance");
        let instance = &scene.scene.instances[lit];
        let view = crate::app::model_preview::next::camera::View::default();
        assert_eq!(part.lighting.global("ps_boolean_using_analytic_light", &view, Some(instance)), Some(crate::app::model_preview::gen3::shaders::Gen3Value::Integer(1)));
        assembly.lighting_info.clear();
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly));
        assert_eq!(control.stats.analytic_lights, 0, "the control: no stli, no analytic light");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s bloom is read from its camera
    /// fx (some bloom: a highlight, inherent or self-illumination share and
    /// an intensity), and its frame runs the chain after the transparents
    /// and before the composite, which reads its result. A palette entry
    /// with bit 3 replaces the inherent bloom and intensity; the control,
    /// the same entry without the bit, keeps the tags'.
    #[test]
    fn gore_valley_reads_its_bloom() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        let bloom = part.bloom.as_ref().expect("an assembled level blooms");
        let (load, _) = &bloom.chains[0];
        println!("ca_gore_valley bloom: {load:?}; {} chains", bloom.chains.len());
        assert!(load.intensity > 0.0 && (load.highlight > 0.0 || load.inherent > 0.0 || load.self_illum > 0.0), "no bloom read: {load:?}");
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("transparents") < at("halo4 bloom downsample") && at("halo4 bloom small down") < at("composite"));
        // The bloom's seven surfaces from its base (the patchy fog, shafts,
        // water copy and shadow targets follow them).
        let base = bloom.base as usize;
        let named = |targets: &[crate::app::model_preview::next::stages::desc::TargetDesc]| targets.iter().map(|t| t.name).collect::<Vec<_>>();
        assert!(part.frame.targets.len() >= base + 7, "{} targets, bloom base {base}", part.frame.targets.len());
        assert_eq!(named(&part.frame.targets[base..base + 7]), named(&bloom_targets()));
        assert!(part.frame.target_size(bloom.base + 2, [1280, 720]).is_some_and(|s| s == [320, 180]));
        let tag_source = source.tag_source();
        let reader = TagReader::new(&tag_source);
        let mut fx = part.camera_fx.clone().expect("camera fx");
        let entry = CameraFxPaletteEntry { override_inherent_bloom: true, inherent_bloom: 0.625, bloom_intensity: 0.375, ..CameraFxPaletteEntry::default() };
        fx.in_use.palette.push(entry.clone());
        let overridden = halo4_bloom_settings(&reader, &fx, Some(fx.in_use.palette.len() - 1));
        assert_eq!((overridden.inherent, overridden.intensity), (0.625, 0.375));
        assert_eq!(overridden.highlight, load.highlight, "the highlight is not overridden");
        let last = fx.in_use.palette.len() - 1;
        fx.in_use.palette[last] = CameraFxPaletteEntry { override_inherent_bloom: false, ..entry };
        let kept = halo4_bloom_settings(&reader, &fx, Some(last));
        assert_eq!((kept.inherent, kept.intensity), (load.inherent, load.intensity), "the control: no bit 3, the tags' bloom");
    }

    /// With the Halo 4 kit and a GPU: `ca_gore_valley`'s bloom changes the
    /// picture (its chain against the chain of [`H4BloomSettings::NONE`])
    /// from some camera. The control: the `NONE` chain against no chain at
    /// all, its result cleared to black, must agree (≤ 4 px): the
    /// composite adds the chain's result and nothing else.
    #[test]
    fn gore_valley_bloom_changes_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::bloom::h4_bloom_chain;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::stages::{ClearValues, StageKind, TargetSet};
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_bloom_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let bloom = halo4.bloom.as_ref().expect("the level blooms");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let none = h4_bloom_chain(&H4BloomSettings::NONE, bloom.base);
        let result = bloom_result(bloom.base);
        let dark = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
            swap_bloom(&mut frame.stages, &none);
            frame.shaders.extend(none.shaders.iter().cloned());
        };
        let cleared = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
            frame.stages.retain(|s| !is_bloom_stage(s.name));
            let at = frame.stages.iter().position(|s| s.name == "composite").unwrap_or(frame.stages.len());
            frame.stages.insert(
                at,
                crate::app::model_preview::next::stages::StageDesc {
                    name: "bloom cleared",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: vec![result], depth: None, inputs: Vec::new() },
                    clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                    ..Default::default()
                },
            );
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let start = super::super::scene_build::starting_camera(&loaded.scene.scene);
        let mut best = 0;
        for (k, yaw) in [0.0f32, 1.6, 3.2, 4.8].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FreeCamera { yaw: start.yaw + yaw, ..start };
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let without = level_shot(&loaded, camera, &dark, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &cleared, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &without), differing(&without, &control));
            println!("  view {k}: bloom changes {changed} px; the dark chain against none {agreed} px");
            assert!(agreed <= 4, "the composite adds more than the chain's result ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the bloom change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU (F18, the user's black rocks and trees
    /// on `z11_valhalla`): every per-vertex lit instance's lit pass reads its
    /// vertex's probe, `static_per_vertex_vs`'s `s_vmf_sample_data` out
    /// `TEXCOORD6` (`float4 coefficients[4]`: `TEXCOORD6`..`9`) and
    /// `static_per_vertex_ao`'s `s_vmf_ao_sample_data` (`TEXCOORD6`), written
    /// by its vertex stage; and every lightmap texture a level lit pass reads
    /// that some BSP's Lbsp names binds its bitmap, never a placeholder. Before,
    /// the struct's members wired to nothing and the pixel stage read zeros:
    /// 392 instances black. The control: the per-pixel instances' passes read
    /// no `TEXCOORD6` (the check can tell them apart).
    #[test]
    fn valhalla_per_vertex_passes_read_their_probe() {
        use crate::app::model_preview::next::games::halo4::level_frame::STATIC_LIGHTING;
        use crate::app::model_preview::next::scene::DrawContext;
        use crate::app::model_preview::next::stages::executor::vertex_kind;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_per_vertex_passes_read_their_probe") else { return };
        let scene = &loaded.scene.scene;
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([64, 64]);
        // The lightmap textures some BSP's Lbsp names (`z11_valhalla`'s has
        // no hybrid overlay or refinement: `Disable Hybrid Refinement`); a
        // slot no BSP names binds the stand-in, as the game binds its
        // default for a NONE reference.
        let named: Vec<&str> = LIGHTMAP_TEXTURE_NAMES
            .iter()
            .enumerate()
            .filter(|(slot, _)| {
                loaded.level.bsps.iter().any(|bsp| {
                    let lighting = halo4_bsp_lighting(bsp.index, &bsp.structure, bsp.lightmap.as_ref(), &Halo4BspEntryLighting::default());
                    lighting.textures.get(*slot).is_some_and(|reference| !reference.path.is_empty())
                })
            })
            .map(|(_, (name, _))| *name)
            .collect();
        println!("z11_valhalla names lightmap textures {named:?}");
        let (mut per_vertex, mut per_pixel, mut per_pixel_reading, mut lightmap_bindings) = (0, 0, 0, 0);
        let mut failures = Vec::new();
        for (index, instance) in scene.instances.iter().enumerate() {
            let vertex_lit = matches!(instance.lighting, InstanceLighting::PerVertex { .. });
            let pixel_lit = matches!(instance.lighting, InstanceLighting::PerPixel { .. });
            if !vertex_lit && !pixel_lit {
                continue;
            }
            for (p, part) in scene.meshes[instance.mesh.0 as usize].desc.parts.iter().enumerate() {
                let passes = &scene.materials[part.material.0 as usize].passes;
                let Some(pass) = passes.pass(STATIC_LIGHTING, vertex_kind(instance.tags)) else { continue };
                let Some(interface) = pass.interface.as_ref() else { continue };
                let reads = interface.varyings.iter().any(|varying| varying.semantic == "TEXCOORD6");
                if vertex_lit {
                    per_vertex += 1;
                    if !reads {
                        failures.push(format!("instance {index} part {p}: its per-vertex lit pass reads no TEXCOORD6 ({:?})", interface.varyings.iter().map(|v| &v.semantic).collect::<Vec<_>>()));
                    }
                } else {
                    per_pixel += 1;
                    per_pixel_reading += usize::from(reads);
                }
                let instances = [index as u32];
                let draw = DrawContext { stage: "static lighting", view: &view, scene, instance: index as u32, instances: &instances, mesh: instance.mesh, part: p as u32, pass: &pass };
                let bound = passes.draw_textures(STATIC_LIGHTING, &draw);
                let mut bindings: Vec<_> = interface.textures.iter().collect();
                bindings.sort_by_key(|binding| binding.binding);
                for (binding, texture) in bindings.iter().zip(&bound) {
                    let engine = binding.name.strip_suffix("_texture").unwrap_or(&binding.name);
                    if !named.contains(&engine) {
                        continue;
                    }
                    lightmap_bindings += 1;
                    if texture.key.tag.starts_with("<halo3 solid") {
                        failures.push(format!("instance {index} part {p}: {} binds the placeholder {:?}", binding.name, texture.key));
                    }
                }
            }
        }
        println!("z11_valhalla: {per_vertex} per-vertex lit parts, {per_pixel} per-pixel ({per_pixel_reading} reading TEXCOORD6), {lightmap_bindings} bindings of named lightmap textures");
        for failure in failures.iter().take(12) {
            println!("FAIL {failure}");
        }
        assert!(per_vertex > 0 && per_pixel > 0, "z11_valhalla lights instances both ways");
        assert!(failures.is_empty(), "{} failures", failures.len());
        assert_eq!(per_pixel_reading, 0, "the control: a per-pixel pass reads no vertex probe");
        assert!(lightmap_bindings > 0);
    }

    /// With the Halo 4 kit: `z11_valhalla` dresses its river as stage 14
    /// (parts placed, the copy, colour and depth stages before the
    /// transparents, one more frame target); `ca_warhouse`, with no water,
    /// gets none of it (the control).
    #[test]
    fn valhalla_dresses_its_water() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let source = LevelSource { tags_root: tags.clone(), game: GameId::Halo4, definitions_root: definitions_root.clone(), kit_root: None };
        let dress = |scenario: &str| {
            let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("loads");
            let assembly = halo4_level_assembly(&level, &mut provider);
            let mut scene = super::super::scene_build::build_level_scene(&level);
            dress_halo4(&level, &mut scene, &source, Some(&assembly))
        };
        let part = dress("levels\\multi\\z11_valhalla\\z11_valhalla");
        println!("z11_valhalla water: {} parts, {} triangles, {} left out", part.stats.water_parts, part.stats.water_triangles, part.stats.water_left_out);
        for note in part.notes.iter().filter(|n| n.contains("water")).take(10) {
            println!("NOTE {note}");
        }
        assert!(part.stats.water_parts > 0 && part.water.is_some(), "z11_valhalla's river did not place");
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("static lighting") < at("halo4 water scene copy") && at("halo4 water scene copy") < at("halo4 water") && at("halo4 water") < at("halo4 water depth") && at("halo4 water depth") < at("transparents"));
        let copy = part.water.as_ref().map(|w| w.scene_copy());
        assert_eq!(copy, part.frame.target_named("water_scene_copy"));
        let control = dress("levels\\multi\\ca_warhouse\\ca_warhouse");
        assert!(control.water.is_none() && !control.frame.stages.iter().any(|s| s.name.starts_with("halo4 water")), "the control: no water, no stage");
    }

    /// With the Halo 4 kit and a GPU: `z11_valhalla`'s river changes the
    /// picture (the frame with its water stages against the frame without
    /// them) from cameras above its parts. The control: the two water draws
    /// given an empty visible set, the copy kept, must equal the frame
    /// without water (≤ 4 px): the copy alone draws nothing.
    #[test]
    fn valhalla_water_changes_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::{StageKind, StageView};
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_water_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("z11_valhalla: {:?}", halo4.stats);
        let water = halo4.water.as_ref().expect("z11_valhalla has water");
        let scene = &loaded.scene.scene;
        let places: Vec<[f32; 3]> = water
            .instances
            .iter()
            .map(|&i| {
                let b = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0)
            })
            .collect();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| !s.name.starts_with("halo4 water"));
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name.starts_with("halo4 water") && matches!(s.kind, StageKind::Draw)) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        let step = (places.len() / 6).max(1);
        for place in places.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FreeCamera { position: engine_point([place[0] - 6.0, place[1], place[2] + 4.0]), yaw: 0.0, pitch: -0.5, fov_y: 1.2, speed: 1.0 };
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let dry = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &dry), differing(&control, &dry));
            println!("  at {place:?}: water changes {changed} px; the empty control {agreed} px");
            assert!(agreed <= 4, "the water stages drew with nothing visible ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the water change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras on
    /// `z11_valhalla` (314 and 317), the boulders in the cliff's shadow
    /// (`static_per_vertex_ao` instances whose baked sun scalar is 0 at
    /// every vertex) are about as bright as the shadowed surfaces around
    /// them. A boulder's pixels are those its draw changes (the frame with
    /// and without it); its neighbours are the per-pixel lit rocks' pixels
    /// (those hiding every per-pixel lit instance changes) in its box grown
    /// by half, all of them. The median boulder pixel must stay within 3×
    /// the median neighbour. (Only the darker half, at 317 the box of
    /// boulder 558, cut by the frame's edge, kept just the cliff faces
    /// turned from the sky: 3.21×, though 558 matches boulder 660 in the
    /// same shade, and build 01:26's control read 33×.) The control
    /// rebuilds both halves of the old glow, which must pass 6×: the cleared
    /// probe's SH (row 7 `w` 1: the vMF lobes' diffuse on) as before
    /// `probe_sh_constants`, and the per-vertex AO bitmap (a 2D image bound
    /// as an array) loaded white, sun 1, as `BitmapSource` answered it before
    /// the one-layer array (into its own caches, so the fixed run's texture
    /// is not reused). With the SH alone, build 00:40 measured boulder 599
    /// at only 4.94×.
    #[test]
    fn valhalla_shadowed_boulders_match_their_neighbours() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo3::level_frame::bitmap_control::set_white_2d_as_array;
        use crate::app::model_preview::next::games::halo4::level_frame::control::clear_probe_sh;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::InstanceLighting;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_shadowed_boulders_match_their_neighbours") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The control's own caches: its textures load only while the old
        // white AO is on (no decode workers: they load on this thread).
        let mut control_caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let median = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        // (shot, eye, yaw, pitch, the boulders' scene instances: picked at
        // the shot's glowing boulders).
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let cameras: [(&str, [f32; 3], f32, f32, [u32; 2]); 2] =
            [("314", [166.97, 79.71, 6.42], -0.3754, 0.1074, [910, 599]), ("317", [137.74, 73.58, 6.64], 0.4565, -0.5401, [558, 660])];
        let scene = &loaded.scene.scene;
        for (shot, eye, yaw, pitch, boulders) in cameras {
            let camera = crate::app::model_preview::next::camera::FreeCamera { position: engine_point(eye), yaw, pitch, ..loaded.start_camera() };
            for boulder in boulders {
                assert!(matches!(scene.instances[boulder as usize].lighting, InstanceLighting::PerVertex { .. }), "{shot}: instance {boulder} is not the per-vertex boulder");
                let ratio = |caches: &mut ResourceCaches| -> (f32, usize) {
                    let with = level_hdr_kept(&loaded, camera, &|_| true, caches, SIZE);
                    let without = level_hdr_kept(&loaded, camera, &|i| i != boulder, caches, SIZE);
                    let width = SIZE[0] as usize;
                    let covered: Vec<usize> = (0..with.len()).filter(|&k| (luminance(&with[k]) - luminance(&without[k])).abs() > 1e-5).collect();
                    let (mut lo, mut hi) = ([usize::MAX; 2], [0usize; 2]);
                    for &k in &covered {
                        let (x, y) = (k % width, k / width);
                        lo = [lo[0].min(x), lo[1].min(y)];
                        hi = [hi[0].max(x), hi[1].max(y)];
                    }
                    let grow = [(hi[0].saturating_sub(lo[0])) / 2, (hi[1].saturating_sub(lo[1])) / 2];
                    let (x0, y0) = (lo[0].saturating_sub(grow[0]), lo[1].saturating_sub(grow[1]));
                    let (x1, y1) = ((hi[0] + grow[0]).min(width - 1), (hi[1] + grow[1]).min(SIZE[1] as usize - 1));
                    let inside: std::collections::HashSet<usize> = covered.iter().copied().collect();
                    // The per-pixel lit rocks' pixels: those the frame
                    // changes when every per-pixel lit instance is hidden.
                    let rockless = level_hdr_kept(&loaded, camera, &|i| !matches!(scene.instances[i as usize].lighting, InstanceLighting::PerPixel { .. }), caches, SIZE);
                    let mut around: Vec<f32> = Vec::new();
                    for y in y0..=y1 {
                        for x in x0..=x1 {
                            let k = y * width + x;
                            if !inside.contains(&k) && (luminance(&with[k]) - luminance(&rockless[k])).abs() > 1e-5 {
                                around.push(luminance(&with[k]));
                            }
                        }
                    }
                    let own = median(covered.iter().map(|&k| luminance(&with[k])).collect());
                    let shadowed = median(around).max(1e-6);
                    (own / shadowed, covered.len())
                };
                let (fixed, pixels) = ratio(&mut caches);
                clear_probe_sh(true);
                set_white_2d_as_array(true);
                let (control, _) = ratio(&mut control_caches);
                set_white_2d_as_array(false);
                clear_probe_sh(false);
                println!("{shot}: boulder {boulder} ({pixels} px) at {fixed:.2}× its shadowed neighbours; the control {control:.2}×");
                assert!(pixels >= 200, "{shot}: boulder {boulder} covers only {pixels} px: not the user's view of it");
                assert!(fixed <= 3.0, "{shot}: boulder {boulder} glows at {fixed:.2}× its shadowed neighbours");
                assert!(control >= 6.0, "{shot}: the control's boulder {boulder} is only {control:.2}×: the test cannot see the glow");
            }
        }
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras on
    /// `z11_valhalla` (313: the ground's crack decal `cracks_tough_valhalla`;
    /// 315 and 316: the cliff's `bandage_mesa_grass2`, both
    /// `decals\base_alpha_normal`): the pixels the decal stage changes stay
    /// finite and lit, not black. A decal pixel is black when its HDR
    /// luminance falls under a tenth of the same pixel without the decal
    /// stage; at most 1 in 20 may be. The control: the decal block's model
    /// world matrix left zero, as before `DECAL_MODEL_WORLD` (the normal NaN,
    /// stored 0 by the `Rgb10a2Unorm` normal target), must fail that by at
    /// least twice the bound (1 in 10 black).
    #[test]
    fn valhalla_decals_stay_lit_at_the_users_cameras() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::decals::control::zero_model_world;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_decals_stay_lit_at_the_users_cameras") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "decals");
        // (shot, eye, yaw, pitch): yaw and pitch aim at the status bar's
        // pointer.
        let cameras: [(&str, [f32; 3], f32, f32); 3] =
            [("313", [166.18, 80.01, 5.91], -2.6195, -0.5537), ("315", [147.92, 70.04, 4.78], -2.5179, 0.9190), ("316", [149.04, 68.63, 5.30], -2.3360, 0.4032)];
        for (shot, eye, yaw, pitch) in cameras {
            let camera = crate::app::model_preview::next::camera::FreeCamera { position: engine_point(eye), yaw, pitch, ..loaded.start_camera() };
            let bare = level_hdr(&loaded, camera, &without, &mut caches, SIZE);
            let lit = level_hdr(&loaded, camera, &|_, _| {}, &mut caches, SIZE);
            zero_model_world(true);
            let control = level_hdr(&loaded, camera, &|_, _| {}, &mut caches, SIZE);
            zero_model_world(false);
            let count = |hdr: &[[f32; 4]]| {
                let (mut covered, mut black, mut unfinite) = (0usize, 0usize, 0usize);
                for (with, bare) in hdr.iter().zip(&bare) {
                    if with[..3].iter().any(|v| !v.is_finite()) {
                        unfinite += 1;
                        continue;
                    }
                    let (a, b) = (luminance(with), luminance(bare));
                    if (a - b).abs() <= 1e-4 {
                        continue;
                    }
                    covered += 1;
                    black += usize::from(a < 0.1 * b);
                }
                (covered, black, unfinite)
            };
            let (covered, black, unfinite) = count(&lit);
            let (control_covered, control_black, _) = count(&control);
            println!("{shot}: the decals change {covered} px, {black} black, {unfinite} not finite; the control changes {control_covered} px, {control_black} black");
            assert!(covered >= 200, "{shot}: the decal stage changed only {covered} px: not the user's view of a decal");
            assert_eq!(unfinite, 0, "{shot}: non-finite pixels");
            assert!(black * 20 <= covered, "{shot}: {black} of {covered} decal pixels black");
            // The control fails the same requirement (at most 1 in 20
            // black) by at least twice its bound.
            assert!(control_black * 10 >= control_covered, "{shot}: the control blackens only {control_black} of {control_covered}: the test cannot see the defect");
        }
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s decals change the
    /// picture from cameras facing a decal (both decal stages against
    /// neither). The control: the stages kept with an empty visible set
    /// must agree with neither (≤ 4 px).
    #[test]
    fn warhouse_decals_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::camera::View;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        use crate::app::model_preview::gen3::shaders::Gen3Blend;
        use crate::app::model_preview::next::stages::{ClearValues, StageDesc, StageKind, StageView, TargetSet};
        /// Both decal stages in `RenderDecals`' state for `blend`, but depth
        /// Always and no stencil (a diagnostic).
        fn override_decal_state(frame: &mut FrameDesc, blend: Gen3Blend) {
            use crate::app::model_preview::next::games::halo4::decals::h4_decal_state;
            use crate::app::model_preview::next::gpu::pipeline::{CompareKey, StencilKey};
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decals" || s.name == "decals post lighting") {
                let mut state = h4_decal_state(blend, stage.name == "decals post lighting");
                state.depth_compare = CompareKey::new(wgpu::CompareFunction::Always);
                state.stencil = StencilKey::NONE;
                stage.state_override = Some(state);
            }
        }
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_decals_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("decal")).take(10) {
            println!("NOTE {note}");
        }
        let scene = &loaded.scene.scene;
        let decal_tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
        // Each decal's scene instance, its centre and its first vertex's
        // normal (bytes 16..28).
        let decals: Vec<(u32, [f32; 3], [f32; 3])> = scene
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tags.intersects(decal_tags))
            .map(|(k, i)| {
                let desc = &scene.meshes[i.mesh.0 as usize].desc;
                let b = desc.bounds;
                let f = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                (k as u32, std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0), [f(16), f(20), f(24)])
            })
            .collect();
        assert!(halo4.stats.decals > 0 && !decals.is_empty(), "no decal placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let is_decal = |name: &str| name == "decals" || name == "decals post lighting";
        let neither = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| !is_decal(s.name));
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| is_decal(s.name)) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        // Diagnostic, not gated: the depth target cleared just before the
        // decal stage to a surface twice as far as the decal (`near / 5`
        // under the reversed infinite projection, the decal at `near / 2.5`).
        // A decal rasterized at its own depth passes the test against it; one
        // whose depth is 0, NaN or past 5 wu does not. Read against the same
        // clear with no decal stage: it tells an occluder from a decal drawn
        // at the wrong depth.
        let probe_depth = |frame: &mut FrameDesc, view: &View| {
            let depth = view.projection[3][2] / 5.0;
            if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                let clear = StageDesc {
                    name: "decal probe depth",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() },
                    clear: Some(ClearValues { color: None, depth: Some(depth), stencil: None }),
                    ..StageDesc::default()
                };
                frame.stages.insert(at, clear);
            }
        };
        let probe_without = |frame: &mut FrameDesc, view: &View| {
            probe_depth(frame, view);
            neither(frame, view);
        };
        // The same clear with the stencil cleared too: mode 10 skips bit 5
        // (a decorator's or imposter's stamp), which a depth clear keeps.
        let probe_both = |frame: &mut FrameDesc, view: &View| {
            probe_depth(frame, view);
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decal probe depth") {
                if let Some(clear) = stage.clear.as_mut() {
                    clear.stencil = Some(0);
                }
            }
        };
        let probe_both_without = |frame: &mut FrameDesc, view: &View| {
            probe_both(frame, view);
            neither(frame, view);
        };
        // Both shots without the instance imposters (stage 5, mode 9 stamps
        // bit 5 and writes depth before the albedo), counting what they drew.
        let imposters_drawn = std::cell::Cell::new(0usize);
        let no_imposters = |frame: &mut FrameDesc, _: &View| {
            if let Some(stage) = frame.stages.iter().find(|s| s.name == "instance imposters") {
                imposters_drawn.set(stage.view.as_ref().and_then(|v| v.visible.as_ref()).map_or(0, |v| v.instances.len()));
            }
            frame.stages.retain(|s| s.name != "instance imposters");
        };
        let no_imposters_neither = |frame: &mut FrameDesc, view: &View| {
            no_imposters(frame, view);
            neither(frame, view);
        };
        // The frame cut after the decal stage: its depth and stencil are what
        // the decals were tested against (they write neither).
        let cut_after_decals = |frame: &mut FrameDesc, _: &View| {
            if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                frame.stages.truncate(at + 1);
            }
        };
        // Diagnostic: how the first framed decal is placed on the GPU. Its
        // vertex stage's placing lines as translated, its block's placing
        // members as the material writes them for the decal's camera, its
        // first triangle (world, from the mesh) against its centre, and the
        // first vertex through the written matrix read both ways (HLSL
        // `mul(v, M)` with M's floats as rows, and as columns) against the
        // CPU's clip position.
        {
            use crate::app::model_preview::next::cache::shaders::StageSource;
            use crate::app::model_preview::next::games::halo4::decals::H4_DECAL_ALBEDO;
            use crate::app::model_preview::next::scene::{DrawContext, VertexKind};
            const SIZE: [u32; 2] = [640, 360];
            let (index, centre, n) = decals[0];
            let instance = &scene.instances[index as usize];
            let desc = &scene.meshes[instance.mesh.0 as usize].desc;
            let stride = desc.layout.stride as usize;
            let corner = |v: usize| {
                let p = engine_mesh_position(&desc.vertices, stride, v);
                let f = |at: usize| desc.vertices.get(at..at + 4).map_or(f32::NAN, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (p, f(v * stride + 12), [f(v * stride + 32), f(v * stride + 36)])
            };
            println!("    probe: decal {index} centre {centre:?}, {} vertices, stride {stride}; first triangle (position, w, uv): {:?}", desc.vertices.len() / stride.max(1), (0..3).map(&corner).collect::<Vec<_>>());
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FreeCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let view = camera.view(SIZE);
            let material = &scene.materials[desc.parts[0].material.0 as usize].passes;
            if let Some(pass) = material.pass(H4_DECAL_ALBEDO, VertexKind::World) {
                if let Some(stage) = material.stage(pass.vertex)
                    && let StageSource::Glsl { source, .. } = &stage.source
                {
                    let keys = ["gl_Position", "realOutPosition", "layout(location", "view_projection", "Lifetime", "vsNaN", "vs_time", "uniform", "main("];
                    for line in source.lines().filter(|l| keys.iter().any(|k| l.contains(k))) {
                        println!("    probe: decal VS | {}", line.trim());
                    }
                }
                if let Some(interface) = &pass.interface {
                    for a in &interface.attributes {
                        println!("    probe: decal VS attribute {} at location {} ({:?})", a.semantic, a.location, a.ty);
                    }
                }
                // The pixel stage's discards, outputs and texture reads
                // (`default_default_ps`: the texcoord clip, `outColor`).
                if let Some(stage) = pass.fragment.and_then(|id| material.stage(id))
                    && let StageSource::Glsl { source, .. } = &stage.source
                {
                    let keys = ["hlsl_clip", "discard", "o_target", "texture(", "texelFetch(", "layout(location", "color_map", "main("];
                    for line in source.lines().filter(|l| keys.iter().any(|k| l.contains(k))).take(60) {
                        println!("    probe: decal PS | {}", line.trim());
                    }
                }
                let instances = [index];
                let draw = DrawContext { stage: "decals", view: &view, scene, instance: index, instances: &instances, mesh: instance.mesh, part: 0, pass: &pass };
                if let Some(interface) = &pass.interface {
                    let mut bindings: Vec<_> = interface.textures.iter().collect();
                    bindings.sort_by_key(|binding| binding.binding);
                    let bound = material.draw_textures(H4_DECAL_ALBEDO, &draw);
                    for (k, binding) in bindings.iter().enumerate() {
                        println!("    probe: decal texture {} ({:?}, binding {}, slot {}) bound to {:?}", binding.name, binding.kind, binding.binding, binding.sampler_slot, bound.get(k).map(|t| &t.key));
                    }
                }
                let block = material.draw_uniforms(H4_DECAL_ALBEDO, &draw);
                let read = |at: usize, count: usize| -> Vec<f32> { (0..count).filter_map(|k| block.get(at + 4 * k..at + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
                let mut matrix = Vec::new();
                if let Some(layout) = pass.interface.as_ref().and_then(|i| i.block.as_ref()) {
                    println!("    probe: decal block {} bytes, {} written", layout.size, block.len());
                    for m in layout.members.iter().filter(|m| ["view_projection", "Lifetime", "vsNaN", "vs_time", "compression"].iter().any(|k| m.name.contains(k))) {
                        let values = read(m.offset as usize, if m.name.contains("matrix") { 16 } else { 4 });
                        println!("    probe: decal block {} ({:?}, count {}, stride {}) at {}: {values:?}", m.name, m.ty, m.count, m.stride, m.offset);
                        if m.name == "vs_view_view_projection_matrix" {
                            matrix = values;
                        }
                    }
                }
                let vp = view.view_projection();
                println!("    probe: the view's view_projection (columns): {vp:?}");
                let (p, _, _) = corner(0);
                let v = [p[0], p[1], p[2], 1.0];
                if matrix.len() == 16 {
                    let rows: [f32; 4] = std::array::from_fn(|c| (0..4).map(|r| v[r] * matrix[r * 4 + c]).sum());
                    let columns: [f32; 4] = std::array::from_fn(|c| (0..4).map(|r| v[r] * matrix[c * 4 + r]).sum());
                    println!("    probe: first vertex mul(v, M) with M's floats as rows {rows:?}, as columns {columns:?}; the CPU clip {:?}", view.clip(p));
                }
            }
        }
        let mut best = 0;
        let step = (decals.len() / 6).max(1);
        for &(index, centre, n) in decals.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FreeCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let (with, with_stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let (without, without_stats) = level_shot_with_stats(&loaded, camera, &neither, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &without), differing(&control, &without));
            println!("  decal at {centre:?} facing {n:?}: changes {changed} px; the empty control {agreed} px");
            println!("    with: {}\n    without: {}", stats_line(&with_stats), stats_line(&without_stats));
            let probe_on = level_shot(&loaded, camera, &probe_depth, &all, &mut caches, SIZE);
            let probe_off = level_shot(&loaded, camera, &probe_without, &all, &mut caches, SIZE);
            println!("    probe: the decal stages over the depth cleared to a surface at 5 wu change {} px", differing(&probe_on, &probe_off));
            let both_on = level_shot(&loaded, camera, &probe_both, &all, &mut caches, SIZE);
            let both_off = level_shot(&loaded, camera, &probe_both_without, &all, &mut caches, SIZE);
            println!("    probe: the same with the stencil cleared too change {} px", differing(&both_on, &both_off));
            imposters_drawn.set(0);
            let bare_on = level_shot(&loaded, camera, &no_imposters, &all, &mut caches, SIZE);
            let bare_off = level_shot(&loaded, camera, &no_imposters_neither, &all, &mut caches, SIZE);
            println!(
                "    probe: without the instance imposter stage ({} imposters in it) the decals change {} px; the imposters change the frame by {} px",
                imposters_drawn.get(),
                differing(&bare_on, &bare_off),
                differing(&bare_on, &with)
            );
            // Diagnostic: what the decal stage tests this decal against, over
            // the pixels its vertices span (projected), against its own
            // depth at its centre (reversed: larger is nearer), and the
            // nearest other drawn triangle along the eye ray (CPU pick).
            let (depth, stencil, visible) = level_depth_stencil(&loaded, camera, &cut_after_decals, &mut caches, SIZE);
            let view = camera.view(SIZE);
            let pixel = |p: [f32; 3]| {
                let c = view.clip(p);
                (c[3] > 0.0).then_some(((c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (c[1] / c[3] + 1.0) * 0.5 * SIZE[1] as f32, c[2] / c[3]))
            };
            let own = pixel(centre).map_or(f32::NAN, |p| p.2);
            let desc = &scene.meshes[scene.instances[index as usize].mesh.0 as usize].desc;
            let stride = desc.layout.stride as usize;
            let corners: Vec<(f32, f32, f32)> = (0..desc.vertices.len() / stride.max(1)).filter_map(|v| pixel(engine_mesh_position(&desc.vertices, stride, v))).collect();
            let (mut total, mut stamped, mut nearer, mut blank) = (0usize, 0usize, 0usize, 0usize);
            let mut nearest = 0.0f32;
            if !corners.is_empty() {
                let x0 = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let x1 = (corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil() as usize).min(SIZE[0] as usize);
                let y0 = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let y1 = (corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil() as usize).min(SIZE[1] as usize);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let at = y * SIZE[0] as usize + x;
                        total += 1;
                        stamped += usize::from(stencil[at] & 0x20 != 0);
                        blank += usize::from(depth[at] <= 0.0);
                        nearer += usize::from(depth[at] > own * 1.0001);
                        nearest = nearest.max(depth[at]);
                    }
                }
            }
            println!(
                "    at the decal's {total} px: stencil bit 5 on {stamped}, scene depth nearer than the decal's centre ({own:.6}, {:.3} wu) on {nearer} (nearest {nearest:.6}, {:.3} wu), nothing drawn on {blank}",
                view.projection[3][2] / own,
                view.projection[3][2] / nearest.max(1e-12)
            );
            let eye = view.position;
            let to: [f32; 3] = std::array::from_fn(|k| centre[k] - eye[k]);
            let length = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-6);
            let direction = to.map(|v| v / length);
            let others: Vec<u32> = visible.iter().copied().filter(|&i| !scene.instances[i as usize].tags.intersects(decal_tags)).collect();
            let decal_hit = crate::app::model_preview::next::level::picking::pick(&loaded.scene, &[index], eye, direction);
            let occluder = crate::app::model_preview::next::level::picking::pick(&loaded.scene, &others, eye, direction);
            println!(
                "    eye ray: the decal at {:?} wu (in the visible set: {}); nearest other: {:?}",
                decal_hit.map(|h| h.distance),
                visible.contains(&index),
                occluder.map(|h| (h.instance, h.origin, scene.instances[h.instance as usize].tags, h.distance))
            );
            // Diagnostic: the surface under the decal, as static lighting
            // draws it: each part's lit pass (by the executor's vertex kind),
            // and whether its pixel stage reads the albedo target
            // (`SampleDeferredBuffers`' `ps_view_albedo`); a pass that does
            // not drops every albedo-call decal on it.
            if let Some(hit) = occluder {
                use crate::app::model_preview::next::cache::shaders::StageSource;
                use crate::app::model_preview::next::games::halo4::level_frame::STATIC_LIGHTING;
                use crate::app::model_preview::next::scene::DrawContext;
                use crate::app::model_preview::next::stages::executor::vertex_kind;
                let under = &scene.instances[hit.instance as usize];
                for (p, part) in scene.meshes[under.mesh.0 as usize].desc.parts.iter().enumerate() {
                    let passes = &scene.materials[part.material.0 as usize].passes;
                    let lit = passes.pass(STATIC_LIGHTING, vertex_kind(under.tags));
                    let reads = lit.as_ref().and_then(|pass| pass.fragment).and_then(|id| passes.stage(id)).map(|stage| match &stage.source {
                        StageSource::Glsl { source, .. } => source.contains("ps_view_albedo"),
                        _ => false,
                    });
                    println!("    probe: under the decal, instance {} part {p} ({:?}): a lit pass {}, its pixel stage reads ps_view_albedo: {reads:?}", hit.instance, part.kind, lit.is_some());
                }
                // Part 0's lit pass as the executor draws it: the instance's
                // lighting, each texture binding's key, and the block's
                // lighting members as the material writes them.
                if let Some(part) = scene.meshes[under.mesh.0 as usize].desc.parts.first()
                    && let Some(lit) = scene.materials[part.material.0 as usize].passes.pass(STATIC_LIGHTING, vertex_kind(under.tags))
                {
                    let passes = &scene.materials[part.material.0 as usize].passes;
                    println!("    probe: lit pass of instance {} part 0: lighting {:?}, pick {:?}, tags {:?}, cluster {:?}", hit.instance, under.lighting, under.pick, under.tags, under.cluster);
                    let instances = [hit.instance];
                    let draw = DrawContext { stage: "static lighting", view: &view, scene, instance: hit.instance, instances: &instances, mesh: under.mesh, part: 0, pass: &lit };
                    if let Some(interface) = &lit.interface {
                        let mut bindings: Vec<_> = interface.textures.iter().collect();
                        bindings.sort_by_key(|binding| binding.binding);
                        let bound = passes.draw_textures(STATIC_LIGHTING, &draw);
                        for (k, binding) in bindings.iter().enumerate() {
                            println!("    probe: lit texture {} ({:?}, slot {}) bound to {:?}", binding.name, binding.kind, binding.sampler_slot, bound.get(k).map(|t| &t.key));
                        }
                        let block = passes.draw_uniforms(STATIC_LIGHTING, &draw);
                        if let Some(layout) = &interface.block {
                            let keys = ["lightmap", "lightprobe", "lighting", "exposure", "ps_boolean", "analytic", "floating", "debug", "compress", "shadow", "sun"];
                            for m in layout.members.iter().filter(|m| keys.iter().any(|k| m.name.contains(k))) {
                                let floats = (m.count.max(1) as usize * 4).min(16);
                                let values: Vec<f32> = (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                                println!("    probe: lit block {} ({:?}, count {}) at {}: {values:?}", m.name, m.ty, m.count, m.offset);
                            }
                        }
                    }
                }
            }
            // Diagnostic: the drawn depth at the pixel the eye ray to the
            // centre crosses, as a distance, against the CPU's two hits. A
            // drawn surface nearer than the CPU's nearest other (by more than
            // the decal's 1 mm lift) is geometry the GPU places otherwise.
            if let Some((px, py, _)) = pixel(centre).filter(|p| p.0 >= 0.0 && p.1 >= 0.0 && (p.0 as u32) < SIZE[0] && (p.1 as u32) < SIZE[1]) {
                let drawn = depth[py as usize * SIZE[0] as usize + px as usize];
                println!(
                    "    probe: at the centre's pixel ({px:.0}, {py:.0}) the drawn depth {drawn:.7} lies at {:.4} wu; the eye ray meets the decal at {:?}, the nearest other at {:?}",
                    view.projection[3][2] / drawn.max(1e-12),
                    decal_hit.map(|h| h.distance),
                    occluder.map(|h| h.distance)
                );
            }
            // Diagnostic: the decal stages with depth Always and no stencil,
            // alpha blended (the write masks kept), then opaque (no blend:
            // every fragment's colour lands). Opaque changing the picture
            // where blended does not puts the loss in the decal's alpha;
            // neither changing it, in its fragments (the texcoord clip) or
            // its vertices.
            let blended = level_shot(&loaded, camera, &|frame, _| override_decal_state(frame, Gen3Blend::AlphaBlend), &all, &mut caches, SIZE);
            let opaque = level_shot(&loaded, camera, &|frame, _| override_decal_state(frame, Gen3Blend::Opaque), &all, &mut caches, SIZE);
            println!(
                "    probe: the decal stages with depth Always and no stencil change {} px alpha blended, {} px opaque",
                differing(&blended, &without),
                differing(&opaque, &without)
            );
            // Diagnostic, decisive between the two places the decal can be
            // lost. (1) Its fragments: the albedo-call decal stage drawn into
            // the HDR target instead (zero until then, as the frame is cut
            // just after it), in the game's state and with depth Always, no
            // stencil, opaque; a pixel the decal reached is non-zero there.
            // (2) What static lighting makes of the albedo there: the HDR
            // after static lighting with the decals against without, over
            // the decal's box, beside the box's mean lit value (a lit value
            // near 0 hides any albedo).
            let bounds = (!corners.is_empty()).then(|| {
                (
                    corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor(),
                    corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil(),
                    corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor(),
                    corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil(),
                )
            });
            let in_box = |at: usize| {
                let (x, y) = ((at % SIZE[0] as usize) as f32, (at / SIZE[0] as usize) as f32);
                bounds.is_some_and(|(x0, x1, y0, y1)| x >= x0 && x < x1 && y >= y0 && y < y1)
            };
            let into_hdr = |frame: &mut FrameDesc, override_state: bool| {
                if override_state {
                    override_decal_state(frame, Gen3Blend::Opaque);
                }
                if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                    frame.stages[at].targets.color[0] = TargetRef::Hdr;
                    frame.stages.truncate(at + 1);
                }
            };
            let landed = |hdr: &[[f32; 4]]| {
                let reached: Vec<usize> = (0..hdr.len()).filter(|&at| hdr[at][..3].iter().any(|v| *v != 0.0)).collect();
                let nan = reached.iter().filter(|&&at| hdr[at][..3].iter().any(|v| v.is_nan())).count();
                let mean = reached.iter().map(|&at| hdr[at][0] + hdr[at][1] + hdr[at][2]).sum::<f32>() / (3.0 * reached.len().max(1) as f32);
                (reached.len(), reached.iter().filter(|&&at| in_box(at)).count(), nan, mean)
            };
            let game = level_hdr(&loaded, camera, &|frame, _| into_hdr(frame, false), &mut caches, SIZE);
            let forced = level_hdr(&loaded, camera, &|frame, _| into_hdr(frame, true), &mut caches, SIZE);
            let nothing = level_hdr(
                &loaded,
                camera,
                &|frame, view| {
                    empty(frame, view);
                    into_hdr(frame, true);
                },
                &mut caches,
                SIZE,
            );
            println!(
                "    probe: decal fragments into HDR (total px, in the box of {total}, NaN, mean RGB): game state {:?}; depth Always, no stencil, opaque {:?}; the control (forced, nothing visible) {:?}",
                landed(&game[..]),
                landed(&forced[..]),
                landed(&nothing[..])
            );
            let cut_after_lighting = |frame: &mut FrameDesc| {
                if let Some(at) = frame.stages.iter().position(|s| s.name == "static lighting") {
                    frame.stages.truncate(at + 1);
                }
            };
            let lit_with = level_hdr(&loaded, camera, &|frame, _| cut_after_lighting(frame), &mut caches, SIZE);
            let lit_without = level_hdr(
                &loaded,
                camera,
                &|frame, view| {
                    neither(frame, view);
                    cut_after_lighting(frame);
                },
                &mut caches,
                SIZE,
            );
            let lit_forced = level_hdr(
                &loaded,
                camera,
                &|frame, _| {
                    override_decal_state(frame, Gen3Blend::Opaque);
                    cut_after_lighting(frame);
                },
                &mut caches,
                SIZE,
            );
            let boxed: Vec<usize> = (0..lit_with.len()).filter(|&at| in_box(at)).collect();
            let zero = |hdr: &[[f32; 4]]| hdr.iter().filter(|t| t[..3].iter().all(|v| *v == 0.0)).count();
            let centre_at = SIZE[1] as usize / 2 * SIZE[0] as usize + SIZE[0] as usize / 2;
            println!(
                "    probe: after static lighting {} of {} px are exactly 0 in the frame, {} of the box's {}; the centre pixel {:?}",
                zero(&lit_without[..]),
                lit_without.len(),
                boxed.iter().filter(|&&at| lit_without[at][..3].iter().all(|v| *v == 0.0)).count(),
                boxed.len(),
                lit_without.get(centre_at)
            );
            let changed_in = |a: &[[f32; 4]], b: &[[f32; 4]]| boxed.iter().filter(|&&at| a[at][..3] != b[at][..3]).count();
            let mean_lit = boxed.iter().map(|&at| lit_without[at][0] + lit_without[at][1] + lit_without[at][2]).sum::<f32>() / (3.0 * boxed.len().max(1) as f32);
            println!(
                "    probe: static lighting's HDR over the box's {} px: the decals change {} px in the game's state, {} px forced (Always, opaque); the box's mean lit value without decals {mean_lit:.6}",
                boxed.len(),
                changed_in(&lit_with[..], &lit_without[..]),
                changed_in(&lit_forced[..], &lit_without[..])
            );
            assert!(agreed <= 4, "a decal stage with nothing visible changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a decal change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: the static lighting pass reads the
    /// albedo stage's targets back (`SampleDeferredBuffers`,
    /// `entrypoints/static_lighting.fxh`: `ps_view_albedo.Load` at the
    /// pixel), as decals need. From cameras facing `ca_warhouse`'s decals,
    /// the albedo target cleared to magenta just before static lighting
    /// must change far more of the picture than the same clear just after
    /// it, which only the later readers (the screen-space lights, stage
    /// 12's decorator composite) see. The control is that second clear:
    /// the difference between the two is static lighting's own read.
    #[test]
    fn warhouse_static_lighting_reads_the_albedo_target() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::stages::{ClearValues, StageDesc, StageKind, TargetSet};
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_static_lighting_reads_the_albedo_target") else { return };
        let gpu = crate::app::model_preview::next::harness::device::gpu().expect("a windowless adapter");
        let scene = &loaded.scene.scene;
        let decal_tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
        let decals: Vec<([f32; 3], [f32; 3])> = scene
            .instances
            .iter()
            .filter(|i| i.tags.intersects(decal_tags))
            .map(|i| {
                let desc = &scene.meshes[i.mesh.0 as usize].desc;
                let b = desc.bounds;
                let f = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                (std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0), [f(16), f(20), f(24)])
            })
            .collect();
        assert!(!decals.is_empty(), "no decal placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let clear_at = |frame: &mut FrameDesc, after: bool| {
            let Some(lit) = frame.stages.iter().position(|s| s.name == "static lighting") else { return };
            let clear = StageDesc {
                name: "probe albedo clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![crate::app::model_preview::next::games::halo4::level_frame::ALBEDO_TARGET], depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([1.0, 0.0, 1.0, 1.0]), depth: None, stencil: None }),
                ..StageDesc::default()
            };
            frame.stages.insert(if after { lit + 1 } else { lit }, clear);
        };
        let before = |frame: &mut FrameDesc, _: &View| clear_at(frame, false);
        let after = |frame: &mut FrameDesc, _: &View| clear_at(frame, true);
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0usize;
        let step = (decals.len() / 3).max(1);
        for (centre, n) in decals.iter().step_by(step).take(3) {
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FreeCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let plain = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let early = differing(&level_shot(&loaded, camera, &before, &all, &mut caches, SIZE), &plain);
            let late = differing(&level_shot(&loaded, camera, &after, &all, &mut caches, SIZE), &plain);
            println!("  camera at {eye:?}: the albedo cleared before static lighting changes {early} px, after it {late} px");
            best = best.max(early.saturating_sub(late));
        }
        let tenth = (SIZE[0] * SIZE[1] / 10) as usize;
        assert!(best >= tenth, "static lighting does not read the albedo target: clearing it before the pass changed at most {best} px more than clearing it after (want {tenth})");
    }

    /// With the Halo 4 kit and a GPU: `ca_gore_valley`'s patchy fog
    /// (explicit 56) changes the picture from some yaw at the player start:
    /// its sheets stage, and its apply in the sorted transparents from the
    /// frame's visible set. The control: the sheets drawn but the apply's
    /// quad out of the visible set must equal the frame without it (≤ 4 px).
    #[test]
    fn gore_valley_patchy_fog_changes_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::stages::StageDesc;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let patchy = halo4.patchy_fog.as_ref().expect("ca_gore_valley's fog has patchy sheets");
        let is_patchy = |name: &str| name.starts_with("patchy fog");
        let insert = |frame: &mut FrameDesc, stages: Vec<StageDesc>| {
            frame.stages.retain(|s| !is_patchy(s.name));
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            for (k, stage) in stages.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let stages = patchy.stages(*view, None);
            assert_eq!(stages.len(), 1, "the start view draws patchy fog: {:?}", patchy.constants(view, None).map(|c| c.sheet_depths));
            insert(frame, stages);
        };
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !is_patchy(s.name));
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let unfogged = |i: u32| i != patchy.sorted;
        // At the player start, eye high: the sheets fade by height
        // (`attenuation_data`, full at 0, half at 50 wu here), and the
        // overview's starting camera stands far above the valley, where
        // `evaluate` rightly draws nothing.
        let tags = crate::core::test_kits::kit_tags(crate::core::game::GameId::Halo4);
        let scenario = blam_tags::TagFile::read(tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario")).expect("ca_gore_valley's scenario reads");
        let spawn = scenario.root().field("player starting locations").and_then(|f| f.as_block()).and_then(|b| b.iter().next()).map(|e| e.read_point3d("position")).expect("a player start");
        let start = super::super::scene_build::starting_camera(&loaded.scene.scene);
        let start = FreeCamera { position: crate::app::model_preview::next::level::debug_frame::engine_point([spawn.x, spawn.y, spawn.z + 0.6]), pitch: -0.05, ..start };
        println!("  player start {spawn:?}");
        let mut best = 0;
        for (k, yaw) in [0.0f32, 1.6, 3.2, 4.8].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FreeCamera { yaw: start.yaw + yaw, ..start };
            let on = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            let off = level_shot(&loaded, camera, &without, &unfogged, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &with, &unfogged, &mut caches, SIZE);
            let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
            println!("  view {k}: patchy fog changes {changed} px; sheets with no apply {agreed} px");
            assert!(agreed <= 4, "the sheets alone changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view saw the patchy fog change the picture (best {best} px)");
    }

    /// The user's f15-2339 camera on `ca_gore_valley` (zone set Initial,
    /// cluster 33), and the yaw and pitch toward each pointer they aimed at
    /// (335 to 338).
    const GORE_VALLEY_USER_EYE: [f32; 3] = [-30.30, -1.16, -2.11];
    const GORE_VALLEY_USER_AIMS: [(f32, f32); 4] = [(2.8533, 0.5441), (3.8692, 0.5254), (2.5786, 0.793), (2.1108, 0.7669)];

    /// `BABOON_TEST_AIM=yaw,pitch`: a test's aim, to iterate on one binary.
    fn test_aim() -> Option<(f32, f32)> {
        let v: Vec<f32> = std::env::var("BABOON_TEST_AIM").ok()?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        (v.len() == 2).then(|| (v[0], v[1]))
    }

    /// With the Halo 4 kit and a GPU, at the user's camera on
    /// `ca_gore_valley` (the patchy sheets "rotating like crazy" as they
    /// looked up at the sky): a live sweep from the horizon up to each of
    /// the user's aims, at its yaw, leaves the sheets' texture basis where
    /// it was (the 360's `quaternion_to_euler_angles` puts the turn up in
    /// `[1]`, which scrolls the sheets, and the roll in `[2]`, which alone
    /// turns the basis), while the texture scrolls up. Then a sweep
    /// sideways at the horizon keeps it too. The control: each sweep's turn
    /// up, which Halo 3's order (read as `[2]`) turned the basis by, is the
    /// sweep's pitch.
    #[test]
    fn gore_valley_patchy_fog_keeps_its_basis_as_the_camera_looks_up() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::patchy_fog::patchy_view;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_keeps_its_basis_as_the_camera_looks_up") else { return };
        let patchy = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).expect("ca_gore_valley's fog has patchy sheets");
        let camera = |yaw: f32, pitch: f32| FreeCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() }.view([640, 360]);
        let angle = |b: [f32; 4]| b[1].atan2(b[0]);
        let mut sweeps = Vec::new();
        for &(yaw, pitch) in &GORE_VALLEY_USER_AIMS {
            sweeps.push((0..=20).map(|k| (yaw, pitch * k as f32 / 20.0)).collect::<Vec<_>>());
        }
        sweeps.push((0..=20).map(|k| (2.0 + 2.0 * k as f32 / 20.0, 0.0)).collect());
        for (s, sweep) in sweeps.iter().enumerate() {
            *patchy.state.lock().unwrap() = Default::default();
            let first = patchy.constants(&camera(sweep[0].0, sweep[0].1), None).expect("the user's camera draws patchy fog");
            let mut turned_up = 0.0f32;
            let mut last = first;
            for &(yaw, pitch) in &sweep[1..] {
                let view = camera(yaw, pitch);
                let v = patchy_view(&view);
                let (_, delta) = patchy.state.lock().unwrap().relative_movement(v.eye, v.forward, v.up);
                turned_up += delta[1].abs();
                last = patchy.constants(&view, None).expect("the sweep draws patchy fog");
            }
            let turn = (angle(last.texcoord_basis) - angle(first.texcoord_basis)).abs();
            let pitch = (sweep[sweep.len() - 1].1 - sweep[0].1).abs();
            println!("sweep {s}: basis turned {turn}, turned up {turned_up} (pitch {pitch}); sheet 0 moved {:?}", [last.tex_coord_transform[0][0] - first.tex_coord_transform[0][0], last.tex_coord_transform[0][1] - first.tex_coord_transform[0][1]]);
            assert!(turn < 1e-3, "sweep {s}: the basis turned by {turn}");
            assert!((turned_up - pitch).abs() < 1e-3, "sweep {s}: the control's turn up {turned_up} is not the pitch {pitch}");
            assert_ne!(last.tex_coord_transform[0], first.tex_coord_transform[0], "sweep {s}: the sheets scroll");
        }
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aim 337 on
    /// `ca_gore_valley` (the fog "doesn't move unless the camera moves"):
    /// with the camera still, a second of the live clock
    /// (`H4PatchyFogLayer::advance`, `c_patchy_fog::frame_advance_all`'s
    /// `dt`) scrolls the wind (−2, 1.1, −0.5 wu/s in `ca_gore_valley_fog`)
    /// through the sheets and changes the picture. The control: the same
    /// evaluation with the clock frozen equals the frame before it.
    #[test]
    fn gore_valley_patchy_fog_scrolls_on_the_live_clock() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_scrolls_on_the_live_clock") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let patchy = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).expect("ca_gore_valley's fog has patchy sheets");
        let (yaw, pitch) = GORE_VALLEY_USER_AIMS[2];
        let camera = FreeCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
        const SIZE: [u32; 2] = [640, 360];
        // The state after a first frame at this view, which each shot
        // starts from.
        *patchy.state.lock().unwrap() = Default::default();
        patchy.constants(&camera.view(SIZE), None).expect("the user's camera draws patchy fog");
        let settled = patchy.state.lock().unwrap().clone();
        let is_patchy = |name: &str| name.starts_with("patchy fog");
        let at = |dt: f32| {
            let settled = settled.clone();
            move |frame: &mut FrameDesc, view: &View| {
                *patchy.state.lock().unwrap() = settled.clone();
                *patchy.pending_dt.lock().unwrap() = 0.0;
                patchy.advance(dt);
                frame.stages.retain(|s| !is_patchy(s.name));
                let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
                for (k, stage) in patchy.stages(*view, None).into_iter().enumerate() {
                    frame.stages.insert(at + k, stage);
                }
            }
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let before = level_shot(&loaded, camera, &at(0.0), &all, &mut caches, SIZE);
        let frozen = level_shot(&loaded, camera, &at(0.0), &all, &mut caches, SIZE);
        let second = level_shot(&loaded, camera, &at(1.0), &all, &mut caches, SIZE);
        let (moved, still) = (differing(&second, &before), differing(&frozen, &before));
        println!("ca_gore_valley aim 337: a second of wind changes {moved} px; the frozen clock {still} px");
        assert!(still <= 4, "the frozen clock changed the picture ({still} px)");
        assert!(moved >= 2000, "a second of the clock moved only {moved} px of patchy fog");
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aim 335 on
    /// `ca_gore_valley` (the "lighter rectangle across the top"): the screen
    /// fog's share of the picture (with against without the `screen fog`
    /// stage, patchy fog out of both) changes smoothly down the top third of
    /// the frame: no row's mean steps by more than half the control's
    /// largest step. The control: the apply given the turned matrix
    /// (`H4FogPass::set_turned`), which rebuilt each pixel at its mirrored
    /// row, must step by 2 or more (8-bit) where the horizon's mirror falls,
    /// and must have reached the draw. The shot's rows are the target's: the
    /// top of the view on the last row (the stages turn y; the PNG writer
    /// turns it back), so the view's top third is the last third of rows.
    /// `BABOON_TEST_AIM=yaw,pitch` overrides the aim.
    #[test]
    fn gore_valley_screen_fog_has_no_band_at_the_top() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        const SIZE: [u32; 2] = [640, 360];
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_screen_fog_has_no_band_at_the_top") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let fogless = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).map(|p| p.sorted);
        let keep = |i: u32| Some(i) != fogless;
        let with = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !s.name.starts_with("patchy fog"));
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !s.name.starts_with("patchy fog") && s.name != "screen fog");
        let (yaw, pitch) = test_aim().unwrap_or(GORE_VALLEY_USER_AIMS[0]);
        let camera = FreeCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
        // The largest step between neighbouring rows' mean fog share (the
        // middle half of the columns) in the view's top third, by view row
        // (0 at the top).
        let largest_step = |caches: &mut ResourceCaches| -> (f32, usize) {
            let a = level_shot(&loaded, camera, &with, &keep, caches, SIZE);
            let b = level_shot(&loaded, camera, &without, &keep, caches, SIZE);
            let luminance = |p: &[u8], k: usize| 0.2126 * f32::from(p[k]) + 0.7152 * f32::from(p[k + 1]) + 0.0722 * f32::from(p[k + 2]);
            let [w, h] = SIZE.map(|n| n as usize);
            let row = |y: usize| (w / 4..3 * w / 4).map(|x| luminance(&a, (y * w + x) * 4) - luminance(&b, (y * w + x) * 4)).sum::<f32>() / (w / 2) as f32;
            let rows: Vec<f32> = (0..h / 3).map(|top| row(h - 1 - top)).collect();
            if std::env::var("BABOON_TEST_DUMP").is_ok() {
                println!("fog share by view row (top third): {:?}", rows.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
            }
            (1..rows.len()).map(|y| ((rows[y] - rows[y - 1]).abs(), y)).fold((0.0, 0), |best, step| if step.0 > best.0 { step } else { best })
        };
        let passes = &loaded.scene.halo4.as_ref().and_then(|h| h.fog.as_ref()).expect("ca_gore_valley has screen fog").passes;
        let (fixed, at) = largest_step(&mut caches);
        passes.iter().for_each(|pass| pass.set_turned(true));
        let (control, control_at) = largest_step(&mut caches);
        passes.iter().for_each(|pass| pass.set_turned(false));
        let reached: usize = passes.iter().map(|pass| pass.turned_blocks()).sum();
        assert!(reached > 0, "the control's turned matrix never reached a fog block");
        println!("ca_gore_valley aim ({yaw}, {pitch}): the turned matrix in {reached} blocks; the screen fog's largest row step in the top third {fixed:.2} (row {at}); the turned control {control:.2} (row {control_at})");
        assert!(control >= 2.0, "the turned control steps by only {control:.2}: the test cannot see the band");
        assert!(fixed * 2.0 <= control, "the screen fog still steps by {fixed:.2} at row {at} (the control {control:.2})");
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aims on
    /// `ca_gore_valley` (the sky's "big curved cloud sheets … with hard
    /// edges"): the sky's mist (`ca_gore_mist_distance`, `_distance2`:
    /// `srf_ca_color_warp_vertmask`, alpha blend) multiplies its alpha by the
    /// vertex alpha, the raw `vertex color` red the engine writes into every
    /// vertex type's position w (`h4_vertex_alpha`), 0 along the sheets'
    /// borders. On each border edge of the sky's mist parts (its transparent
    /// parts with painted vertex alphas between 0 and 1: the nebula and the
    /// stars, transparent too, are red 0 throughout and read none; build
    /// 01:51 sampled their borders, 48 of 123 "still showing"), an edge of
    /// one triangle only with both ends at w 0, at its middle's pixel, the
    /// mist's own share of the picture: luminance (patchy fog out of the
    /// frame) less the same without the sorted transparents, where the mist
    /// draws (what lies behind has edges of its own: the planet, the dome's
    /// clouds). A step measured a few pixels either side cannot tell a fade
    /// from a hard edge where the rim's feather is narrower than the gap
    /// (build 01:26: 15 of 21 "steps" with the sheets visibly faded), but
    /// on the edge itself the vertex alpha is 0. The mist's share of the
    /// pixel is taken against a third load with every vertex alpha 0 (the
    /// mist gone, everything else as drawn), so neither the backdrop nor
    /// the sky's other transparents count: against the frame without any
    /// transparents (the earlier comparison) the sky's mountain sheets and
    /// clouds counted as mist, and once the sky's lit parts read its
    /// template's lobes (15:39) the rim's raw share passed the fixed 30.
    /// Where the control's rim shows the mist (share above 30) the fixed
    /// load keeps over half of it at most 1 in 5 times. The control: the
    /// level loaded with every vertex opaque, as the user's build drew it,
    /// must show the mist on its rim at 20 such samples or more.
    #[test]
    fn gore_valley_sky_mist_fades_at_its_rim() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::level_frame::vertex_alpha_control::set_forced;
        use crate::app::model_preview::next::games::halo4::materials::H4_SKINNED_STRIDE;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::bounds::transform_point;
        use crate::app::model_preview::next::scene::{DrawableTags, PartKind};
        use std::collections::HashMap;
        const SCENARIO: &str = "levels\\multi\\ca_gore_valley\\ca_gore_valley";
        const SIZE: [u32; 2] = [640, 360];
        let luminance = |p: &[u8]| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
        // The index counts of the sky render model's mist parts (unique
        // among its parts: 1,200 and 1,080).
        let mist_counts: Vec<u32> = {
            let tags = crate::core::test_kits::kit_tags(crate::core::game::GameId::Halo4);
            let sky = tags.join("levels/multi/ca_gore_valley/ca_gore_valley_sky/ca_gore_valley_sky.render_model");
            if !sky.is_file() {
                eprintln!("skipping: set BLAM_TEST_H4EK to a Halo 4 kit's tags folder");
                return;
            }
            let tag = blam_tags::TagFile::read(sky).expect("the sky's render model reads");
            let root = tag.root();
            let materials: Vec<String> = root.field("materials").and_then(|f| f.as_block()).map(|b| b.iter().map(|m| m.read_tag_ref_path("render method").unwrap_or_default()).collect()).unwrap_or_default();
            let mut counts = Vec::new();
            if let Some(meshes) = root.field_path("render geometry/meshes").and_then(|f| f.as_block()) {
                for mesh in meshes.iter() {
                    let Some(parts) = mesh.field("parts").and_then(|f| f.as_block()) else { continue };
                    for part in parts.iter() {
                        let material = part.read_int_any("render method index").and_then(|i| materials.get(usize::try_from(i).ok()?));
                        if material.is_some_and(|m| m.contains("ca_gore_mist_distance")) {
                            counts.extend(part.read_int_any("index count").and_then(|c| u32::try_from(c).ok()));
                        }
                    }
                }
            }
            println!("ca_gore_valley sky: mist parts of {:?} indices", counts);
            assert!(!counts.is_empty(), "the sky render model names no mist part");
            counts
        };
        // The border edges (in one triangle only, both ends at w 0 in the
        // fixed load's buffer) of the sky's transparent parts, in the world.
        let borders_of = |loaded: &super::super::load::LoadedLevel| -> Vec<[[f32; 3]; 3]> {
            let scene = &loaded.scene.scene;
            let mut out = Vec::new();
            for instance in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::SKY)) {
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                let float = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                let at = |v: u32| v as usize * H4_SKINNED_STRIDE as usize;
                for part in desc.parts.iter().filter(|p| p.kind == PartKind::Transparent) {
                    let indices = &desc.indices[part.index_start as usize..(part.index_start + part.index_count) as usize];
                    // The mist only: the parts the sky's render model draws
                    // with `ca_gore_mist_distance` / `_distance2`
                    // (`srf_ca_color_warp_vertmask`), by their index counts
                    // (read from the tag, `mist_counts`). The sky's other
                    // transparent parts (nebula and stars additive, planet
                    // and cloud dome alpha blended) are `srf_constant` or
                    // `srf_ca_skybox_3tex`, which read no vertex alpha.
                    let mist = mist_counts.contains(&part.index_count);
                    if std::env::var("BABOON_TEST_DUMP").is_ok() {
                        println!("sky transparent part: material {}, {} indices, mist {mist}", part.material.0, indices.len());
                    }
                    if !mist {
                        continue;
                    }
                    // Each edge's count and its triangle's third vertex.
                    let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
                    for t in indices.as_chunks::<3>().0 {
                        for (a, b, c) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
                            let entry = edges.entry((a.min(b), a.max(b))).or_insert((0, c));
                            entry.0 += 1;
                        }
                    }
                    for ((a, b), (_, c)) in edges.into_iter().filter(|(_, (n, _))| *n == 1) {
                        // The third vertex inside the sheet (painted above
                        // 0), where the mist shows at its own strength.
                        if float(at(a) + 12) <= 0.0 && float(at(b) + 12) <= 0.0 && float(at(c) + 12) > 0.0 {
                            let p = |v: u32| transform_point(&instance.transform, [float(at(v)), float(at(v) + 4), float(at(v) + 8)]);
                            out.push([p(a), p(b), p(c)]);
                        }
                    }
                }
            }
            out
        };
        let Some(loaded) = load_halo4(SCENARIO, "gore_valley_sky_mist_fades_at_its_rim") else { return };
        let borders = borders_of(&loaded);
        println!("ca_gore_valley sky: {} transparent border edges at vertex alpha 0", borders.len());
        assert!(borders.len() >= 20, "the sky's mist has no border at vertex alpha 0: {} edges", borders.len());
        // Per aim and border edge on screen, the picture's luminance at the
        // edge's middle (patchy fog out of the frame).
        let rims = |loaded: &super::super::load::LoadedLevel, label: &str| -> Vec<f32> {
            let gpu = crate::app::model_preview::next::harness::device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let fogless = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).map(|p| p.sorted);
            let keep = |i: u32| Some(i) != fogless;
            let no_patchy = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| !s.name.starts_with("patchy fog"));
            let mut out = Vec::new();
            let aims: Vec<(f32, f32)> = test_aim().map_or(GORE_VALLEY_USER_AIMS.to_vec(), |aim| vec![aim]);
            let dump = std::env::var("BABOON_TEST_DUMP").is_ok();
            for &(yaw, pitch) in &aims {
                let camera = FreeCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
                let picture = level_shot(loaded, camera, &no_patchy, &keep, &mut caches, SIZE);
                let view = camera.view(SIZE);
                // The shot's rows are the target's: the top of the view on the
                // last row, so clip y +1 is the last row.
                let screen = |p: [f32; 3]| {
                    let c = view.clip(p);
                    (c[3] > 0.0).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32])
                };
                for [a, b, _] in &borders {
                    let (Some(a), Some(b)) = (screen(*a), screen(*b)) else { continue };
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    if (dx * dx + dy * dy).sqrt() < 2.0 {
                        continue;
                    }
                    let (mx, my) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
                    if (0.0..SIZE[0] as f32).contains(&mx) && (0.0..SIZE[1] as f32).contains(&my) {
                        let k = (my as usize * SIZE[0] as usize + mx as usize) * 4;
                        let value = luminance(&picture[k..k + 4]);
                        if dump {
                            println!("mist border ({label}): aim ({yaw}, {pitch}) pixel ({mx:.1}, {my:.1}) target row (view row {:.1}) luminance {value:.1}", SIZE[1] as f32 - 1.0 - my);
                        }
                        out.push(value);
                    }
                }
            }
            out
        };
        // Three loads that differ in the mist's vertex alpha alone (the
        // sky's other transparent parts read none): its own (fixed), all 1
        // (the control, as the user's build drew it) and all 0 (the mist
        // gone: the picture behind it, every other part as drawn).
        let fixed = rims(&loaded, "fixed");
        drop(loaded);
        let load_forced = |w: f32| {
            set_forced(Some(w));
            let loaded = load_halo4(SCENARIO, "gore_valley_sky_mist_fades_at_its_rim");
            set_forced(None);
            loaded.expect("the level loaded once")
        };
        let opaque = rims(&load_forced(1.0), "control");
        let clear = rims(&load_forced(0.0), "clear");
        assert!(fixed.len() == opaque.len() && fixed.len() == clear.len(), "the loads see the same borders");
        // The mist's share of each rim pixel: against the same picture with
        // the mist gone, so the backdrop and the sky's other transparents
        // (lit since the sky reads its template's lobes; behind the old
        // comparison against no transparents at all, which counted them as
        // the mist) drop out. Where the control shows the mist on the rim
        // (share above 30) the fixed load keeps over half of it at most 1
        // in 5 times.
        let share = |v: &[f32], k: usize| (v[k] - clear[k]).abs();
        let hard_in_control: Vec<usize> = (0..opaque.len()).filter(|&k| share(&opaque, k) > 30.0).collect();
        let still_hard = hard_in_control.iter().filter(|&&k| share(&fixed, k) > 0.5 * share(&opaque, k)).count();
        let mean = |v: &[f32], set: &[usize]| set.iter().map(|&k| share(v, k)).sum::<f32>() / set.len().max(1) as f32;
        println!(
            "ca_gore_valley sky mist: {} border samples on screen over the four aims; the control shows the mist on the rim at {} (mean share {:.1}), of which {still_hard} keep over half of it (fixed mean {:.1})",
            fixed.len(),
            hard_in_control.len(),
            mean(&opaque, &hard_in_control),
            mean(&fixed, &hard_in_control)
        );
        assert!(hard_in_control.len() >= 20, "the control shows the mist on its rim at only {} samples: the test cannot see the hard edge", hard_in_control.len());
        assert!(still_hard * 5 <= hard_in_control.len(), "{still_hard} of {} rim samples keep over half the mist's share on its w-0 border", hard_in_control.len());
    }

    /// With the Halo 4 kit and a GPU: `ca_redoubt`'s light shafts, the camera
    /// turned toward their source, change the picture. The control: the
    /// shaft passes run but their result cleared to black must equal the
    /// frame without shafts (≤ 4 px): the shafted add adds the result and
    /// nothing else.
    #[test]
    fn redoubt_light_shafts_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::games::halo4::light_shafts::{bloom_settings_of, shaft_result, shafted_add_shaders, shafted_small_add};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::stages::{ClearValues, StageDesc, StageKind, TargetSet};
        let Some(loaded) = load_halo4("levels\\multi\\ca_redoubt\\ca_redoubt", "redoubt_light_shafts_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_redoubt: {:?}", halo4.stats);
        let shafts = halo4.light_shafts.as_ref().expect("ca_redoubt has light shafts");
        let bloom = halo4.bloom.as_ref().expect("ca_redoubt blooms");
        let settings = bloom_settings_of(bloom, None);
        let is_shaft = |name: &str| name.starts_with("light shaft");
        let without = |frame: &mut FrameDesc, _: &View| {
            frame.stages.retain(|s| !is_shaft(s.name));
            swap_bloom(&mut frame.stages, bloom.chain(None));
        };
        let place = |frame: &mut FrameDesc, stages: Vec<StageDesc>| {
            without(frame, &View::default());
            shafted_small_add(&mut frame.stages, &settings, shaft_result(shafts.base));
            frame.shaders.extend(shafted_add_shaders(bloom));
            let at = frame.stages.iter().position(|s| is_bloom_stage(s.name) || s.name == "composite").unwrap_or(frame.stages.len());
            for (k, stage) in stages.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let stages = shafts.stages(*view, None);
            assert_eq!(stages.len(), 3, "the shafts run toward their source");
            place(frame, stages);
        };
        let cleared = |frame: &mut FrameDesc, view: &View| {
            let mut stages = shafts.stages(*view, None);
            if let Some(last) = stages.last_mut() {
                *last = StageDesc {
                    name: "light shafts cleared",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: vec![shaft_result(shafts.base)], depth: None, inputs: Vec::new() },
                    clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                    ..Default::default()
                };
            }
            place(frame, stages);
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let start = super::super::scene_build::starting_camera(&loaded.scene.scene);
        const SIZE: [u32; 2] = [640, 360];
        let (source, shaft) = shafts.source(start.view(SIZE).position, None).expect("a shaft source at the start");
        println!("  source {source:?}, shaft {shaft:?}");
        let d = source.direction;
        let mut best = 0;
        for (k, (turn, lift)) in [(0.0f32, 0.2f32), (0.3, 0.2), (-0.3, 0.2), (0.0, 0.45)].into_iter().enumerate() {
            let camera = FreeCamera { yaw: d[1].atan2(d[0]) + turn, pitch: (d[2].clamp(-1.0, 1.0).asin() - lift).max(-1.2), ..start };
            let on = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            let off = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &cleared, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
            println!("  view {k}: shafts change {changed} px; cleared result {agreed} px");
            assert!(agreed <= 4, "the shafted add changed more than the shafts ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view toward the source saw the shafts change the picture (best {best} px)");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s crates and vehicles dress as
    /// object shadows (mirrors, boxes, three more frame targets), and a view
    /// at a caster draws its generate, blurs and apply between the mask's
    /// clear and static lighting. The control: dressed without an assembly
    /// (no samples, no objects) there are none.
    #[test]
    fn gore_valley_dresses_its_object_shadows() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_gore_valley object shadows: {} casters, {} drawn, {} mirrors", part.stats.shadow_casters, part.stats.shadow_casters_drawn, part.stats.shadow_mirrors);
        let shadows = part.object_shadows.as_ref().expect("ca_gore_valley's crates and vehicles cast");
        assert!(part.stats.shadow_casters_drawn > 0 && part.stats.shadow_mirrors >= part.stats.shadow_casters_drawn);
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert!(part.frame.targets.iter().any(|t| t.name == "halo4 shadow variance"));
        let caster = &shadows.casters[0];
        let c = caster.sphere.center;
        part.set_frame_view(camera_at([c[0] - 4.0 * caster.sphere.radius - 2.0, c[1], c[2] + 2.0 * caster.sphere.radius + 1.0], c).view([1280, 720]));
        let names: Vec<&str> = part.frame_now().stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("shadow mask") < at("halo4 shadow generate") && at("halo4 shadow generate") < at("halo4 shadow variance across"));
        assert!(at("halo4 shadow variance down") < at("halo4 shadow apply") && at("halo4 shadow apply") < at("static lighting"));
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None);
        assert!(control.object_shadows.is_none(), "the control: no assembly, no casters");
    }

    /// With the Halo 4 kit and a GPU: cameras framing `ca_gore_valley`'s
    /// casters see their shadows change the picture (the frame against the
    /// frame without the shadow stages). The control: the apply stages with
    /// nothing visible (the generate and blurs kept) must agree with the
    /// frame without them (≤ 4 px): only the apply writes the mask.
    #[test]
    fn gore_valley_object_shadows_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        use crate::app::model_preview::next::stages::{ClearValues, StageView};
        use crate::app::model_preview::next::games::halo4::shadows::ShadowApplyProbe;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_object_shadows_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let shadows = halo4.object_shadows.as_ref().expect("ca_gore_valley has object shadows");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| !s.name.starts_with("halo4 shadow"));
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "halo4 shadow apply") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let dark_mask = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            without(frame, view);
            // R (the floating sun's) kept at its clear, 1 here: only G and B,
            // what the applies write, are zeroed.
            for stage in frame.stages.iter_mut().filter(|s| s.name == "shadow mask") {
                stage.clear = Some(ClearValues { color: Some([1.0, 0.0, 0.0, 1.0]), depth: None, stencil: None });
            }
        };
        // The frame cut after the mask's clear: the depth the applies read.
        let cut_at_mask = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
            if let Some(at) = frame.stages.iter().position(|s| s.name == "shadow mask") {
                frame.stages.truncate(at + 1);
            }
        };
        let applies_lit = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
            let applies: Vec<_> = frame
                .stages
                .iter()
                .filter(|s| s.name == "halo4 shadow apply")
                .cloned()
                .map(|mut s| {
                    s.targets.color = vec![TargetRef::Hdr];
                    s
                })
                .collect();
            let at = frame.stages.iter().position(|s| s.name == "static lighting").map_or(frame.stages.len(), |i| i + 1);
            for (k, stage) in applies.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        // Diagnostic: the blurred moments zeroed after each vertical blur,
        // so every receiver in a box reads an occluder at the light plane
        // and the apply darkens it fully. A change here with none from the
        // real moments puts the fault in the generate or the blurs; none
        // here puts it in the apply or the mask's readers.
        let zero_moments = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
            let mut k = 0;
            while k < frame.stages.len() {
                if frame.stages[k].name == "halo4 shadow variance down" {
                    let clear = crate::app::model_preview::next::stages::StageDesc {
                        name: "probe zero moments",
                        kind: crate::app::model_preview::next::stages::StageKind::Clear,
                        targets: crate::app::model_preview::next::stages::TargetSet { color: frame.stages[k].targets.color.clone(), depth: None, inputs: Vec::new() },
                        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                        ..crate::app::model_preview::next::stages::StageDesc::default()
                    };
                    frame.stages.insert(k + 1, clear);
                    k += 1;
                }
                k += 1;
            }
        };
        let step = (shadows.casters.len() / 6).max(1);
        let mut best = 0;
        for caster in shadows.casters.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let (c, r) = (caster.sphere.center, caster.sphere.radius);
            let camera = camera_at([c[0] - 3.0 * r - 1.5, c[1] - 1.0, c[2] + 2.0 * r + 1.0], [c[0], c[1], c[2] - r]);
            let (with, with_stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let (bare, bare_stats) = level_shot_with_stats(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            let seen = shadows.visible(&camera.view(SIZE)).len();
            println!("  caster {} at {c:?} (blob {}, knockout {:.2}, {seen} casters in view): shadows change {changed} px; the empty apply {agreed} px", caster.object, caster.blob, caster.knockout);
            println!("    with: {}\n    without: {}", stats_line(&with_stats), stats_line(&bare_stats));
            // Diagnostics, not gated: whether the lit passes read the mask's
            // G and B at all (the mask cleared with them at 0, no shadow
            // stage, against the bare frame), and whether the applies darken
            // any pixel (each drawn again onto the accumulation after static
            // lighting, the last caster's moments, against the frame with
            // shadows).
            let dark = level_shot(&loaded, camera, &dark_mask, &all, &mut caches, SIZE);
            let applied = level_shot(&loaded, camera, &applies_lit, &all, &mut caches, SIZE);
            println!("    probes: the mask's G and B cleared to 0 change {} px; the applies drawn onto the accumulation change {} px", differing(&dark, &bare), differing(&applied, &with));
            let zeroed = level_shot(&loaded, camera, &zero_moments, &all, &mut caches, SIZE);
            println!("    probe: the moments zeroed change {} px against the bare frame", differing(&zeroed, &bare));
            // Diagnostic: each apply writes the mask's darkest at one
            // checkpoint of its fragment stage; the pixels each changes
            // against the bare frame name the step that drops them.
            let b = &caster.bounds;
            println!("    probe: direction {:?}, box centre {:?}, half lengths {:?}", caster.direction, b.center, b.extents);
            let mut steps = Vec::new();
            for probe in ShadowApplyProbe::CHECKPOINTS {
                shadows.set_probe(probe);
                let probed = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                steps.push(format!("{probe:?} {}", differing(&probed, &bare)));
            }
            shadows.set_probe(ShadowApplyProbe::Off);
            println!("    probe: apply checkpoints (px against the bare frame): {}", steps.join(", "));
            // Diagnostic: the apply's fragment test replayed on the CPU over
            // the depth the applies read, for every caster this view draws:
            // the pixels with a surface, those whose surface lies in the box
            // (the box's own axes), and those inside the light camera's sides
            // and then its ends (the shader's `c` tests), with the shader's y
            // and with y turned. Receivers in the box with nothing written
            // put the fault on the GPU side; none puts it in the box or the
            // light camera.
            let (depth, _, _) = level_depth_stencil(&loaded, camera, &cut_at_mask, &mut caches, SIZE);
            let view = camera.view(SIZE);
            let mv = |m: &crate::app::model_preview::next::camera::projection::Mat4, v: [f32; 4]| -> [f32; 4] { std::array::from_fn(|r| (0..4).map(|c| m[c][r] * v[c]).sum()) };
            let inverse = crate::app::model_preview::next::games::halo3::shadows::invert4(&view.view_projection()).expect("an invertible view");
            for seen in shadows.visible(&view) {
                let light = seen.view.view_projection();
                let sb = &seen.bounds;
                let (mut surfaced, mut boxed, mut sides, mut ends, mut turned) = (0usize, 0usize, 0usize, 0usize, 0usize);
                for y in 0..SIZE[1] as usize {
                    for x in 0..SIZE[0] as usize {
                        let d = depth[y * SIZE[0] as usize + x];
                        if d <= 0.0 {
                            continue;
                        }
                        surfaced += 1;
                        let nx = (x as f32 + 0.5) / SIZE[0] as f32 * 2.0 - 1.0;
                        for (flip, ny) in [(false, (y as f32 + 0.5) / SIZE[1] as f32 * 2.0 - 1.0), (true, 1.0 - (y as f32 + 0.5) / SIZE[1] as f32 * 2.0)] {
                            let h = mv(&inverse, [nx, ny, d, 1.0]);
                            let w = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
                            let s = mv(&light, [w[0], w[1], w[2], 1.0]);
                            let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
                            let inside = c[0].abs() <= 1.0 && c[1].abs() <= 1.0 && (0.0..=1.0).contains(&c[2]);
                            if flip {
                                turned += usize::from(inside);
                                continue;
                            }
                            let r: [f32; 3] = std::array::from_fn(|k| w[k] - sb.center[k]);
                            let along = |axis: [f32; 3], extent: f32| (axis[0] * r[0] + axis[1] * r[1] + axis[2] * r[2]).abs() <= extent;
                            boxed += usize::from(along(sb.forward, sb.extents[0]) && along(sb.left, sb.extents[1]) && along(sb.up, sb.extents[2]));
                            if c[0].abs() <= 1.0 && c[1].abs() <= 1.0 {
                                sides += 1;
                                ends += usize::from(inside);
                            }
                        }
                    }
                }
                println!(
                    "    probe: CPU apply for caster {} (direction {:?}): {surfaced} px with a surface, {boxed} in its box, {sides} inside the light camera's sides, {ends} inside its ends too; with y turned {turned}",
                    seen.object, seen.direction
                );
            }
            assert!(agreed <= 4, "the shadow stages changed the picture with no apply ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw an object shadow change the picture (best {best} px)");
    }

    /// A camera at `at` looking at `target`.
    fn camera_at(at: [f32; 3], target: [f32; 3]) -> crate::app::model_preview::next::camera::FreeCamera {
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let d: [f32; 3] = std::array::from_fn(|k| target[k] - at[k]);
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
        crate::app::model_preview::next::camera::FreeCamera { position: engine_point(at), yaw: d[1].atan2(d[0]), pitch: (d[2] / length).clamp(-0.99, 0.99).asin(), fov_y: 1.2, speed: 1.0 }
    }

    /// With the Halo 4 kit: `ca_warhouse` dresses W8's instance imposters
    /// (stage 5) with stage 12's composite, and a view from past every
    /// transition distance draws them after the clear and before the
    /// albedo. The control: the same camera turned away from the level
    /// frames none (the stage is left out).
    #[test]
    fn warhouse_dresses_its_imposters() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_warhouse/ca_warhouse.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_warhouse\\ca_warhouse", None, &CreationOptions::default()).expect("ca_warhouse loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_warhouse imposters: {} placed; composite {}", part.stats.imposters, part.stats.single_pass_composite);
        for note in part.notes.iter().filter(|n| n.contains("imposter")).take(10) {
            println!("NOTE {note}");
        }
        let imposters = part.imposters.as_ref().expect("ca_warhouse has instance imposters");
        assert!(part.stats.imposters > 100, "{} imposters", part.stats.imposters);
        assert!(part.stats.single_pass_composite, "stage 12 composites what the imposters stamp");
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        let entries = &imposters.selection.entries;
        let centre: [f32; 3] = std::array::from_fn(|k| entries.iter().map(|e| e.imposter.world_center[k]).sum::<f32>() / entries.len() as f32);
        let farthest = entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let far = [centre[0] + 2.0 * farthest + 100.0, centre[1], centre[2] + farthest];
        let away = [far[0] + 1.0, far[1], far[2]];
        part.set_frame_view(camera_at(far, centre).view([1280, 720]));
        let names: Vec<&str> = part.frame_now().stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("clear") < at("instance imposters") && at("instance imposters") < at("albedo"));
        assert!(at("static lighting") < at("single-pass composite"));
        part.set_frame_view(camera_at(far, away).view([1280, 720]));
        assert!(!part.frame_now().stages.iter().any(|s| s.name == "instance imposters"), "the control: facing away, no imposter is framed");
    }

    /// With the Halo 4 kit and a GPU: from past every transition distance,
    /// `ca_warhouse`'s imposters change the picture (the frame against the
    /// frame without their stage). The control: their stage with nothing
    /// visible must agree with the frame without it (≤ 4 px).
    #[test]
    fn warhouse_imposters_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_imposters_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        let imposters = halo4.imposters.as_ref().expect("ca_warhouse has instance imposters");
        let entries = &imposters.selection.entries;
        let centre: [f32; 3] = std::array::from_fn(|k| entries.iter().map(|e| e.imposter.world_center[k]).sum::<f32>() / entries.len() as f32);
        let farthest = entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "instance imposters");
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "instance imposters") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        for (k, (dx, dy)) in [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let off = 1.5 * farthest + 50.0;
            let camera = camera_at([centre[0] + dx * off, centre[1] + dy * off, centre[2] + 0.5 * off], centre);
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            println!("  view {k}: imposters change {changed} px; the empty stage {agreed} px");
            assert!(agreed <= 4, "an empty imposter stage changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view saw the imposters change the picture (best {best} px)");
    }

    /// With the Halo 4 kit: `ca_rattler`'s forward spot (artistic, not
    /// screen-space: the kit's only Dynamic one, stli instance 783; every
    /// other Dynamic spot in `levels/**` is `Screenspace Light`) re-draws
    /// what it reaches: duplicates on the forward bit, each with an opaque
    /// part whose material built `midnight_spotlight`, every spot counted by
    /// `draws_forward`. The control: the same lights made screen-space give
    /// no forward pass.
    #[test]
    fn rattler_forward_spots_reach_what_they_light() {
        use crate::app::model_preview::next::games::halo4::forward_lights::{FORWARD_SELECT, H4ForwardSpot, draws_forward};
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/dlc/ca_rattler/ca_rattler.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\dlc\\ca_rattler\\ca_rattler", None, &CreationOptions::default()).expect("ca_rattler loads");
        let mut assembly = halo4_level_assembly(&level, &mut provider);
        let lights: Vec<_> = assembly.bsps.iter().flat_map(|b| b.lights.iter()).collect();
        let forward_count = lights.iter().filter(|l| draws_forward(l)).count();
        let drawn_count = lights.iter().filter(|l| H4ForwardSpot::of(l).is_some()).count();
        println!("ca_rattler: {} Dynamic lights, {forward_count} forward, {drawn_count} with light and reach", lights.len());
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_rattler forward: {} spots drawn, {} duplicates; {} screen-space lights", part.stats.forward_spots, part.stats.forward_duplicates, part.stats.lights);
        assert!(forward_count > 0, "ca_rattler's stli holds one Dynamic artistic spot that is not screen-space");
        let forward = part.forward.as_ref().expect("forward spots dressed");
        assert_eq!(forward.spots.len(), drawn_count, "every forward spot with light and reach kept");
        assert!(part.stats.forward_spots > 0 && part.stats.forward_duplicates > 0);
        for &i in forward.reached.iter().flatten() {
            let instance = &scene.scene.instances[i as usize];
            assert!(instance.tags.intersects(FORWARD_SELECT) && instance.tags.intersects(DrawableTags::RIG));
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            assert!(mesh.parts.iter().any(|p| scene.scene.materials[p.material.0 as usize].passes.pass(SPOTLIGHT, crate::app::model_preview::next::scene::VertexKind::World).is_some()));
        }
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        for b in &mut assembly.bsps {
            for light in &mut b.lights {
                light.definition.screenspace = true;
                light.screen_space = true;
            }
        }
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly));
        assert!(control.forward.is_none() && control.stats.forward_duplicates == 0, "the control: every light screen-space");
    }

    /// With the Halo 4 kit and a GPU: from above a `ca_rattler` forward spot
    /// looking along it, the forward stage changes the picture (against the
    /// frame without it) at one of up to six spots (the kit has one). The
    /// control: the stage with nothing visible must agree with the frame
    /// without it (≤ 4 px).
    #[test]
    fn rattler_forward_spots_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::StageView;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_forward_spots_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_rattler: {:?}", halo4.stats);
        let forward = halo4.forward.as_ref().expect("ca_rattler has a forward spot");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "forward lights");
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "forward lights") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let lit: Vec<usize> = (0..forward.spots.len()).filter(|&k| !forward.reached[k].is_empty()).collect();
        let step = (lit.len() / 6).max(1);
        let mut best = 0;
        for &k in lit.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let spot = &forward.spots[k];
            let back = 0.25 * spot.end;
            let at: [f32; 3] = std::array::from_fn(|i| spot.position[i] - spot.forward[i] * back + if i == 2 { 0.5 } else { 0.0 });
            let target: [f32; 3] = std::array::from_fn(|i| spot.position[i] + spot.forward[i] * spot.end * 0.5);
            let camera = camera_at(at, target);
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            println!("  spot {k} (stli {}) at {:?}: changes {changed} px; the empty stage {agreed} px", spot.instance, spot.position);
            assert!(agreed <= 4, "an empty forward stage changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw a forward spot change the picture (best {best} px)");
    }

    /// The per-pixel entries and their single-pass twin read the lightmap's
    /// UVs; per-vertex and probe entries do not.
    #[test]
    fn only_per_pixel_techniques_read_lightmap_uvs() {
        assert!(reads_lightmap_uvs("static_per_pixel_floating_shadow_simple"));
        assert!(reads_lightmap_uvs("single_pass_per_pixel"));
        assert!(!reads_lightmap_uvs("static_per_vertex"));
        assert!(!reads_lightmap_uvs("static_probe"));
    }

    /// A camera outside `part`'s sphere looking at its centre, and one at
    /// the same place turned away.
    fn volume_fog_cameras(part: &crate::app::model_preview::next::games::halo4::volume_fog::H4VolumeFogPart) -> [crate::app::model_preview::next::camera::FreeCamera; 2] {
        let c = part.sphere.center;
        let back = part.sphere.radius.max(1.0) * 1.6;
        let at = [c[0] - back * 0.8, c[1] - back * 0.6, c[2] + back * 0.15];
        let away: [f32; 3] = std::array::from_fn(|k| 2.0 * at[k] - c[k]);
        [camera_at(at, c), camera_at(at, away)]
    }

    /// With the Halo 4 kit: `ca_rattler` (its vista BSP's
    /// `ca_rattler_volume_fog_01`, the atmosphere's volume fog 0.2) dresses
    /// its volume-fog instances, and a camera framing one draws stage 10's
    /// clear, the part's depth pass, its overlap fix and stencil zero, the
    /// downsample and blur, and the apply, the apply reading surface 58.
    /// The control: the camera turned away frames no part, and draws none.
    #[test]
    fn rattler_dresses_its_volume_fog() {
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_dresses_its_volume_fog") else { return };
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_rattler: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("volume fog")).take(10) {
            println!("NOTE {note}");
        }
        assert!(halo4.stats.volume_fog_parts > 0, "no volume-fog instance dressed");
        let fog = halo4.volume_fog.as_ref().expect("ca_rattler's volume fog builds");
        assert!(!fog.parts.is_empty());
        let [toward, away] = volume_fog_cameras(&fog.parts[0]);
        let view = toward.view([640, 360]);
        let blended = fog.blended(&view, None);
        println!("  part 0 {:?}; blended {blended:?}", fog.parts[0].sphere);
        assert!(blended.intensity > 0.0, "the start atmosphere has no volume fog");
        let drawn = fog.stages(&view, None);
        let names: Vec<&str> = drawn.volumes.iter().map(|s| s.name).collect();
        println!("  {} parts ({} inside): {names:?}", drawn.parts, drawn.inside);
        assert!(drawn.parts >= 1);
        assert_eq!(names.first(), Some(&"volume fog clear"));
        assert_eq!(names.iter().filter(|n| **n == "volume fog depth").count(), drawn.parts);
        assert_eq!(names.iter().filter(|n| **n == "volume fog overlap fix").count(), drawn.parts);
        assert_eq!(names.iter().filter(|n| **n == "volume fog stencil").count(), drawn.inside);
        assert_eq!(&names[names.len() - 3..], &["volume fog downsample", "volume fog blur across", "volume fog blur down"]);
        // The apply sorts among the transparents (`QueueVolumeFog`): one of
        // its two quads answers the sorted list, at the nearest part's
        // distance; it is no stage of its own.
        use crate::app::model_preview::next::games::halo4::level_frame::TRANSPARENT;
        use crate::app::model_preview::next::scene::{MaterialPasses, VertexKind};
        let sorted = fog.sorted.as_ref().expect("the apply's sorted quads");
        let answering = |s: &crate::app::model_preview::next::games::halo4::volume_fog::VolumeFogSorted| [s.tested.pass(TRANSPARENT, VertexKind::World).is_some(), s.untested.pass(TRANSPARENT, VertexKind::World).is_some()];
        assert!(drawn.apply.is_none(), "the apply is sorted, not a stage");
        assert_eq!(answering(sorted).iter().filter(|&&a| a).count(), 1, "one depth mode's quad answers the sorted list");
        let none = fog.stages(&away.view([640, 360]), None);
        assert!(none.volumes.is_empty() && none.apply.is_none(), "the turned camera frames {} parts", none.parts);
        assert_eq!(answering(sorted), [false, false], "the control: the turned camera queues no apply");
        let frame = &halo4.frame;
        assert_eq!(frame.targets.get(fog.base() as usize).map(|t| t.name), Some("volume_fog"));
    }

    /// The eyes the volume-fog gate tries around `part` (centre `c`, radius
    /// `r`), each looking at `c`: above it looking down (`c + r·(−0.5, −0.3,
    /// 1.5)`), and 1.6 r out on `(±0.8, ±0.6, 0.15)` (the first is
    /// [`volume_fog_cameras`]' eye). A canyon part's side eyes can sit in
    /// rock, where every fog face fails the depth test.
    fn volume_fog_eyes(part: &crate::app::model_preview::next::games::halo4::volume_fog::H4VolumeFogPart) -> Vec<(&'static str, [f32; 3])> {
        let c = part.sphere.center;
        let r = part.sphere.radius.max(1.0);
        let at = |scale: f32, d: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| c[k] + scale * r * d[k]) };
        vec![
            ("above", at(1.0, [-0.5, -0.3, 1.5])),
            ("side −x −y", at(1.6, [-0.8, -0.6, 0.15])),
            ("side +x −y", at(1.6, [0.8, -0.6, 0.15])),
            ("side −x +y", at(1.6, [-0.8, 0.6, 0.15])),
            ("side +x +y", at(1.6, [0.8, 0.6, 0.15])),
        ]
    }

    /// With the Halo 4 kit and a GPU: from cameras framing `ca_rattler`'s
    /// volume-fog instances (several eyes per part, one above it looking
    /// down), the volume fog changes the picture. The control, per camera:
    /// stage 10 with no part drawn (clear, downsample, blur) and the apply
    /// kept must equal the frame without volume fog (≤ 4 px): the apply
    /// draws only what the parts laid in surface 57. From the best eye,
    /// surface 57 is read back and its largest R and G printed: both 0 means
    /// the parts' depth pass drew nothing (occluded or no pass), G ≥ R
    /// everywhere that the faces drawn give `R − G ≤ 0` (alpha 0).
    #[test]
    fn rattler_volume_fog_changes_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::View;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::stages::StageDesc;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_volume_fog_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let fog = halo4.volume_fog.as_ref().expect("ca_rattler's volume fog builds");
        println!("ca_rattler: {} volume-fog parts ({} left out)", fog.parts.len(), halo4.stats.volume_fog_left_out);
        let is_fog = |name: &str| name.starts_with("volume fog");
        let insert = |frame: &mut FrameDesc, volumes: Vec<StageDesc>, apply: Option<StageDesc>| {
            frame.stages.retain(|s| !is_fog(s.name));
            let at = frame.stages.iter().position(|s| s.name == "static lighting").unwrap_or(frame.stages.len());
            for (k, stage) in volumes.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
            if let Some(apply) = apply {
                let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
                frame.stages.insert(at, apply);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            insert(frame, drawn.volumes, drawn.apply);
        };
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !is_fog(s.name));
        let no_parts = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            let kept = drawn.volumes.into_iter().filter(|s| !matches!(s.name, "volume fog stencil" | "volume fog depth" | "volume fog overlap fix")).collect();
            insert(frame, kept, drawn.apply);
        };
        // Only the parts' passes, no fix (what the depth pass alone lays in
        // surface 57).
        let depth_only = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            let kept = drawn.volumes.into_iter().filter(|s| !matches!(s.name, "volume fog overlap fix")).collect();
            insert(frame, kept, drawn.apply);
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        // The apply draws in the sorted transparents from its quads in the
        // visible set: without volume fog, they are left out.
        let sorted = fog.sorted.as_ref().expect("the apply's sorted quads");
        let unfogged = |i: u32| i != sorted.tested_quad && i != sorted.untested_quad;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = (0, None);
        for (k, part) in fog.parts.iter().enumerate().take(4) {
            for (name, eye) in volume_fog_eyes(part) {
                let camera = camera_at(eye, part.sphere.center);
                let view = camera.view(SIZE);
                let framed = fog.stages(&view, None);
                let d = (0..3).map(|i| (eye[i] - part.sphere.center[i]).powi(2)).sum::<f32>().sqrt();
                let (on, stats) = level_shot_with_stats(&loaded, camera, &with, &all, &mut caches, SIZE);
                let (off, off_stats) = level_shot_with_stats(&loaded, camera, &without, &unfogged, &mut caches, SIZE);
                let control = level_shot(&loaded, camera, &no_parts, &all, &mut caches, SIZE);
                let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
                println!(
                    "  part {k} (instance {}) {:?}, eye {name} {eye:?} ({} the sphere, {d:.1} wu): {} parts framed ({} inside); volume fog changes {changed} px; no parts {agreed} px; with: {}; without: {} parts without pass",
                    part.instance,
                    part.sphere,
                    if d <= part.sphere.radius { "inside" } else { "outside" },
                    framed.parts,
                    framed.inside,
                    stats_line(&stats),
                    off_stats.parts_without_pass
                );
                assert!(agreed <= 4, "the apply changed the picture with no part drawn ({agreed} px, part {k} eye {name})");
                if changed >= best.0 || best.1.is_none() {
                    best = (changed, Some(camera));
                }
            }
        }
        if let Some(camera) = best.1 {
            // Surface 57 from the best eye: with the fix, and from the depth
            // pass alone.
            for (label, edit) in [("with the fix", &with as &dyn Fn(&mut FrameDesc, &View)), ("depth pass alone", &depth_only)] {
                let rg = level_frame_target_rg(&loaded, camera, edit, &mut caches, SIZE, fog.base());
                let max_r = rg.iter().map(|t| t[0]).fold(f32::MIN, f32::max);
                let max_g = rg.iter().map(|t| t[1]).fold(f32::MIN, f32::max);
                let lit = rg.iter().filter(|t| t[0] != 0.0 || t[1] != 0.0).count();
                let positive = rg.iter().filter(|t| t[0] - t[1] > 0.0).count();
                println!("  surface 57 from the best eye ({label}): {} texels, {lit} not 0, {positive} with R > G; max R {max_r}, max G {max_g}", rg.len());
            }
        }
        let best = best.0;
        assert!(best >= 200, "no camera saw the volume fog change the picture (best {best} px)");
    }

    /// With the Halo 4 kit (GPU): `ca_canyon`'s shadowed screen-space spots
    /// (G-H4f) draw their maps. From beside a spot, looking into its pool,
    /// the frame with that spot's casters (and no other spot's) differs from
    /// the frame whose maps hold none (cleared to 1: every pixel lit). The
    /// control: the camera turned away changes ≤ 4 px.
    #[test]
    fn canyon_light_shadows_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::StageView;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\ca_canyon\\ca_canyon", "canyon_light_shadows_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_canyon: {} lights, {} shadowed", halo4.stats.lights, halo4.stats.shadowed_lights);
        for note in halo4.notes.iter().filter(|n| n.starts_with("light")).take(10) {
            println!("NOTE {note}");
        }
        let shadows = halo4.light_shadows.as_ref().expect("ca_canyon has shadowed spots");
        assert!(shadows.lights.iter().any(|l| !l.mirrors.is_empty()), "no shadowed spot reaches a caster");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let all = |_: u32| true;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0;
        for light in shadows.lights.iter().filter(|l| !l.mirrors.is_empty()).take(6) {
            let (p, d) = (light.position, light.forward);
            let r = light.sphere.radius;
            // Beside and behind the light, looking into its pool.
            let side = if d[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
            let eye: [f32; 3] = std::array::from_fn(|k| p[k] - d[k] * 0.2 * r + side[k] * 0.3 * r);
            let target: [f32; 3] = std::array::from_fn(|k| p[k] + d[k] * 0.5 * r);
            let away: [f32; 3] = std::array::from_fn(|k| 2.0 * eye[k] - target[k]);
            // "With" draws this light's casters only: the other shadowed
            // spots' maps hold none (cleared to 1, lit), as in "without".
            // So the pair differs by this light's shadow alone, and a turned
            // camera that frames another spot's pool (the first run's
            // control: 1070 px with 3 spots framed, the spot at x ≈ 23.6
            // lighting what the camera turned from x ≈ 10.4 looks at) does
            // not count that spot's shadow against this one.
            let own = light.quad;
            let only_this = move |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {
                // A generate stage's light is the stage after it
                // (`H4LightShadows::stages`).
                let others: Vec<usize> = frame
                    .stages
                    .windows(2)
                    .enumerate()
                    .filter(|(_, pair)| pair[0].name == "halo4 light shadow generate" && pair[1].view.as_ref().and_then(|v| v.visible.as_ref()).and_then(|v| v.instances.first()).map(|&(q, _)| q) != Some(own))
                    .map(|(i, _)| i)
                    .collect();
                for i in others {
                    let cleared = frame.stages[i].view.as_ref().map(|v| Arc::new(StageView { view: v.view, visible: Some(VisibleSet::default()), viewport: v.viewport }));
                    frame.stages[i].view = cleared;
                }
            };
            let mut pair = |camera: crate::app::model_preview::next::camera::FreeCamera| {
                shadows.casters_shown.store(true, Ordering::Relaxed);
                let with = level_shot(&loaded, camera, &only_this, &all, &mut caches, SIZE);
                shadows.casters_shown.store(false, Ordering::Relaxed);
                let without = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                shadows.casters_shown.store(true, Ordering::Relaxed);
                (differing(&with, &without), shadows.visible(&camera.view(SIZE)).len())
            };
            let (changed, seen) = pair(camera_at(eye, target));
            let (control, seen_away) = pair(camera_at(eye, away));
            println!(
                "  shadowed spot at {p:?} facing {d:?} ({} casters): changes {changed} px ({seen} spots framed); turned away {control} px ({seen_away} spots framed)",
                light.mirrors.len()
            );
            assert!(control <= 4, "a light shadow out of view changed the picture ({control} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a light shadow change the picture (best {best} px)");
    }

    /// With the Halo 4 kit (GPU): `ca_gore_valley`'s objects whose `.model`
    /// keeps its `impo` (G-H4g) draw it past the imposter render distance.
    /// From an eye between that distance and the begin fade (imposter alpha
    /// 1, model alpha 0: the model instance's fade culls it), the frame
    /// differs from the frame without the object imposter stage. The
    /// controls: the stage with nothing visible equals the frame without it
    /// (≤ 4 px), and from inside the imposter distance the same object shows
    /// its model (fade 1) and no imposter.
    #[test]
    fn gore_valley_object_imposters_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::object_imposters::OBJECT_IMPOSTER_STAGE;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::scene::cull::instance_sphere;
        use crate::app::model_preview::next::stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_object_imposters_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {} objects, {} object imposters, {} cleared", halo4.stats.objects, halo4.stats.object_imposters, halo4.stats.object_imposters_cleared);
        for note in halo4.notes.iter().filter(|n| n.contains("imposter")).take(12) {
            println!("NOTE {note}");
        }
        let imposters = halo4.object_imposters.as_ref().expect("ca_gore_valley has object imposters");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != OBJECT_IMPOSTER_STAGE);
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == OBJECT_IMPOSTER_STAGE) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        const SIZE: [u32; 2] = [640, 360];
        let step = (imposters.entries.len() / 6).max(1);
        let mut best = 0;
        for entry in imposters.entries.iter().step_by(step).take(6) {
            let (c, r, lod) = (entry.sphere.center, entry.sphere.radius, entry.lod);
            // The plain case: the default policy, the imposter distance short
            // of the begin fade and wider than the 2 wu band.
            if lod.policy != blam_sim::objects::object_lod_halo4::Halo4ImposterPolicy::Default || lod.begin_fade <= lod.imposter_render + 0.5 || lod.imposter_render < 3.0 {
                continue;
            }
            let dd = lod.imposter_render + 0.25 * (lod.begin_fade - lod.imposter_render);
            let near_dd = (lod.imposter_render - 2.5).max(0.0);
            // LOD distances are world distances (less the radius) times the
            // collection's LOD (the view's field of view, not its place).
            let lod_scale = crate::app::model_preview::next::scene::instance::collection_lod_scale(&camera_at([c[0] + 1.0, c[1], c[2]], c).view(SIZE));
            for d in [[-0.55f32, -0.35, 0.76], [0.6, -0.5, 0.62], [-0.3, 0.7, 0.65]] {
                let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let eye: [f32; 3] = std::array::from_fn(|k| c[k] + d[k] / length * (dd / lod_scale + r));
                let near: [f32; 3] = std::array::from_fn(|k| c[k] + d[k] / length * (near_dd / lod_scale + r));
                let (far_view, near_view) = (camera_at(eye, c).view(SIZE), camera_at(near, c).view(SIZE));
                // The hand-over on the CPU: far, the imposter whole and the
                // model's fade 0; near, the model's fade 1 and no imposter.
                let (model_far, imposter_far) = entry.alphas(&far_view);
                let (model_near, imposter_near) = entry.alphas(&near_view);
                assert!(imposter_far == 1.0 && model_far == 0.0 && model_near == 1.0 && imposter_near == 0.0, "{:?} {:?}", entry.alphas(&far_view), entry.alphas(&near_view));
                let first = entry.model_instances[0];
                let sphere = instance_sphere(&loaded.scene.scene, first).expect("the model instance's sphere");
                let fade = loaded.scene.scene.instances[first as usize].fade;
                assert_eq!((fade.alpha(&far_view, &sphere), fade.alpha(&near_view, &sphere)), (0.0, 1.0), "the model hands over");
                assert!(!imposters.visible(&near_view).iter().any(|(i, _)| *i == entry.scene), "the control: near, no imposter");
                let camera = camera_at(eye, c);
                let (with, stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
                let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
                let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
                println!("  object {} (scene {}) {:?} r {r}, imposter at {} begin {}: eye {eye:?} changes {changed} px; empty stage {agreed} px; {}", entry.object, entry.scene, c, lod.imposter_render, lod.begin_fade, stats_line(&stats));
                assert!(agreed <= 4, "an empty object imposter stage changed the picture ({agreed} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 50, "no camera saw an object imposter change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras 322 and
    /// 325 on `z11_valhalla` (bsp01 cluster 7, the base entrance): the
    /// shadowed `interior_ambient` spot (stli instance 12, inside its ceiling
    /// housing, pointing along the corridor) leaves the floor decals and the
    /// lower walls behind it unlit. The patch pixels are those the defect's
    /// unturned pixel rows (`lights::pixel_to_relative_world`, H4-LSHAPE)
    /// brighten over the frame without the light; with the turned rows they
    /// match that unlit frame. The control: the unturned rows brighten at
    /// least 200 px at each camera.
    #[test]
    fn valhalla_entrance_spot_leaves_what_is_behind_it_unlit() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_entrance_spot_leaves_what_is_behind_it_unlit") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let shadows = halo4.light_shadows.as_ref().expect("z11_valhalla has shadowed spots");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let unlit = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "halo4 shadowed light");
        // The user's viewport's aspect (2460 × 1568); the status bar gives
        // the positions, the angles are matched to the screenshots.
        const SIZE: [u32; 2] = [640, 408];
        let luminance = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        for (name, at, yaw, pitch) in [("322", [83.23f32, 98.92, 4.46], -2.15f32, -0.4f32), ("325", [83.22, 98.97, 4.46], -2.0, -0.5)] {
            let camera = FreeCamera { position: engine_point(at), yaw, pitch, fov_y: 0.0, speed: 1.0 };
            let bare = level_shot(&loaded, camera, &unlit, &all, &mut caches, SIZE);
            shadows.unturned.store(true, Ordering::Relaxed);
            let control = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            shadows.unturned.store(false, Ordering::Relaxed);
            let fixed = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            let (bare, control, fixed) = (bare.as_chunks::<4>().0, control.as_chunks::<4>().0, fixed.as_chunks::<4>().0);
            let patch: Vec<usize> = (0..bare.len()).filter(|&i| luminance(&control[i]) > luminance(&bare[i]) + 24).collect();
            let lit = patch.iter().filter(|&&i| (0..3).any(|c| fixed[i][c].abs_diff(bare[i][c]) > 8)).count();
            let elsewhere = (0..bare.len()).filter(|&i| luminance(&fixed[i]) > luminance(&bare[i]) + 24).count();
            println!("  camera {name}: the unturned rows brighten {} px; turned, {lit} of them differ from the unlit frame by more than 8; the light brightens {elsewhere} px in all", patch.len());
            assert!(patch.len() >= 200, "the control: the unturned rows must brighten the patches at camera {name} ({} px)", patch.len());
            assert!(lit * 50 <= patch.len(), "camera {name}: {lit} of {} patch pixels still lit", patch.len());
        }
    }

    /// H4-WARTHOG, the user's case (f15-2129): at camera 74.19, 101.09, 4.58
    /// above the parked storm warthog, its maps go up as their stored blocks
    /// at the game's 2048 across, so the cage pillar's shading carries the
    /// normal and colour maps' own detail: its local variation (the mean
    /// step between neighbouring pixels) is above the 1024-capped decode's,
    /// the control, drawn by the same frame with the blocks switched off
    /// (this thread's `BLOCKS_OFF`; the frames differ, so the switch held).
    /// The view's texture memory goes down with them (BC blocks against
    /// RGBA8).
    #[test]
    fn valhalla_warthog_metal_draws_its_full_size_maps() {
        use crate::app::model_preview::gen3::materials::BLOCKS_OFF;
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::stages::executor::FRAME_PART_OFF;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_warthog_metal_draws_its_full_size_maps") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        const SIZE: [u32; 2] = [1280, 816];
        let camera = crate::app::model_preview::next::camera::FreeCamera { position: crate::app::model_preview::next::level::debug_frame::engine_point([74.19, 101.09, 4.58]), yaw: -1.9, pitch: -0.9, ..loaded.start_camera() };
        // The control also bypasses FRAME-PERF's per-material `bound` memo:
        // kept, it hands the control the blocks the first shot bound (build
        // 02:01: the pillar 11.275 in both; with `BABOON_FRAME_OFF=bound`,
        // 11.275 against 6.600).
        let shot = |off: bool| {
            BLOCKS_OFF.with(|cell| cell.set(off));
            FRAME_PART_OFF.set(off.then_some("bound"));
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let ldr = level_shot(&loaded, camera, &|_, _| {}, &|_| true, &mut caches, SIZE);
            FRAME_PART_OFF.set(None);
            BLOCKS_OFF.with(|cell| cell.set(false));
            (ldr, caches.textures.store.bytes())
        };
        let (blocks, blocks_bytes) = shot(false);
        let (capped, capped_bytes) = shot(true);
        // The pillar right of the windscreen, in upright rows (the frame
        // reads back upside down).
        let (x0, x1, y0, y1) = (1135usize, 1180usize, 100usize, 230usize);
        let luma = |ldr: &[u8], x: usize, y: usize| {
            let at = ((SIZE[1] as usize - 1 - y) * SIZE[0] as usize + x) * 4;
            0.2126 * f32::from(ldr[at]) + 0.7152 * f32::from(ldr[at + 1]) + 0.0722 * f32::from(ldr[at + 2])
        };
        let variation = |ldr: &[u8]| {
            let mut sum = 0.0;
            let mut count = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let here = luma(ldr, x, y);
                    sum += (luma(ldr, x + 1, y) - here).abs() + (luma(ldr, x, y + 1) - here).abs();
                    count += 2.0;
                }
            }
            sum / count
        };
        let (full, half) = (variation(&blocks), variation(&capped));
        println!("pillar variation: stored blocks {full:.3}, capped decode {half:.3}; texture bytes {blocks_bytes} against {capped_bytes}");
        assert!(differing(&blocks, &capped) > 1000, "the control draws the capped decodes");
        // The requirement is the game's texel density: the maps bound at the
        // bitmap's own 2048 across (checked texel for texel by
        // `the_warthog_normal_map_uploads_as_its_stored_blocks`) put twice
        // the texels under the pillar's pixels, so its detail can only rise;
        // no margin is tuned to a run.
        assert!(full > half, "the full-size maps carry more detail on the pillar ({full:.3} against {half:.3})");
        assert!(blocks_bytes < capped_bytes, "the view's textures take less memory as blocks ({blocks_bytes} against {capped_bytes})");
    }

    /// H4-WARTHOG: a level's CPU texture memory, measured. Valhalla loaded
    /// and drawn at the user's camera holds decoded texels only where a CPU
    /// reader asked for them: the bytes resident are below the bytes its
    /// decodes declare, which the eager decode held whole (the control,
    /// counted by the same `Texels` census).
    #[test]
    fn valhalla_keeps_no_capped_copies_of_its_maps() {
        use crate::app::model_preview::materials::Texels;
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::harness::device;
        let (resident_before, declared_before) = Texels::census();
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_keeps_no_capped_copies_of_its_maps") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let camera = crate::app::model_preview::next::camera::FreeCamera {
            position: crate::app::model_preview::next::level::debug_frame::engine_point([74.19, 101.09, 4.58]),
            yaw: -1.9,
            pitch: -0.9,
            ..loaded.start_camera()
        };
        level_shot(&loaded, camera, &|_, _| {}, &|_| true, &mut caches, [1280, 816]);
        let (resident, declared) = Texels::census();
        let (resident, declared) = (resident.saturating_sub(resident_before), declared.saturating_sub(declared_before));
        println!("valhalla: {:.1} MiB of decoded texels resident, {:.1} MiB declared (the eager decode's)", resident as f64 / 1048576.0, declared as f64 / 1048576.0);
        assert!(declared > 0, "the control: the level's maps declare their decodes");
        assert!(resident < declared, "only what CPU readers asked for is decoded ({resident} of {declared} bytes)");
        drop(loaded);
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2339 camera on
    /// `z11_valhalla` (`BABOON_RIM_CAMERA` overrides it): the waterfall's
    /// drawn coverage follows its vertex alpha. The falls' instances alone
    /// (only the clear and the transparents stage run) are drawn over black
    /// and over white; under `alpha_blend` the two differ by `(1 − α)`, so
    /// `α = 1 − (white − black)` at every pixel. At every pixel a rim
    /// triangle (one with a raw-alpha-0 vertex) covers where its
    /// interpolated vertex alpha is under 0.05, the drawn α is at most 0.15
    /// at nine pixels in ten (an overlapping layer of the sheet may cover a
    /// few). The control: loaded with every vertex opaque (`set_opaque`), α
    /// passes 0.3 at 20 of those pixels or more. On build 02:10: 17155 px,
    /// none over 0.15; the control's 14588 over 0.3. It supersedes
    /// `valhalla_waterfall_fades_at_its_rim`, retired: that test sampled
    /// three points a rim triangle against the frame without the falls, and
    /// the opaque sheet differs from what lies under it by over 10% at too
    /// few of them (its control saw the lip at 2 pixels).
    #[test]
    fn valhalla_waterfall_coverage_follows_its_vertex_alpha() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::level_frame::vertex_alpha_control::set_opaque;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
        use crate::app::model_preview::next::scene::bounds::transform_point;
        use crate::app::model_preview::next::stages::run_frame;
        const SCENARIO: &str = "levels\\multi\\z11_valhalla\\z11_valhalla";
        const SIZE: [u32; 2] = [738, 473];
        let aim: Vec<f32> = std::env::var("BABOON_RIM_CAMERA").map_or_else(|_| vec![89.66, 95.24, 8.0, 0.33, -0.78], |v| v.split(',').map(|n| n.trim().parse().expect("BABOON_RIM_CAMERA: x,y,z,yaw,pitch")).collect());
        // Per load: the drawn α at each near-zero pixel of the rim triangles.
        let coverage = |loaded: &super::super::load::LoadedLevel| -> Vec<f32> {
            let gpu = device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let camera = crate::app::model_preview::next::camera::FreeCamera { position: engine_point([aim[0], aim[1], aim[2]]), yaw: aim[3], pitch: aim[4], ..loaded.start_camera() };
            let view = camera.view(SIZE);
            // The falls' instances and their rim triangles in the world, each
            // corner with its raw vertex alpha.
            let scene = &loaded.scene;
            let mut ids = Vec::new();
            let mut triangles: Vec<[([f32; 3], f32); 3]> = Vec::new();
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Instance { bsp, index } = *origin else { continue };
                let Some(loaded_bsp) = loaded.level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let structure = &loaded_bsp.structure;
                let Some(mesh) = structure.instances.get(usize::from(index)).and_then(|instance| instance.definition).and_then(|d| structure.definitions.get(usize::from(d))).and_then(|d| d.mesh) else { continue };
                let Some(level_mesh) = loaded_bsp.geometry.meshes.get(usize::from(mesh)) else { continue };
                let falls_material = |material| structure.materials.get(usize::from(material)).is_some_and(|m| m.path.ends_with("valhalla_water_falls"));
                if !level_mesh.parts.iter().any(|part| falls_material(part.material)) {
                    continue;
                }
                ids.push(i as u32);
                let transform = scene.scene.instances[i].transform;
                for part in level_mesh.parts.iter().filter(|part| falls_material(part.material)) {
                    let start = part.index_start as usize;
                    let end = (start + part.index_count as usize).min(level_mesh.indices.len());
                    for triangle in level_mesh.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0 {
                        let Some(corners) = triangle.iter().map(|&v| level_mesh.vertices.get(v as usize)).collect::<Option<Vec<_>>>() else { continue };
                        if !corners.iter().any(|v| v.color.i <= 0.0) {
                            continue;
                        }
                        triangles.push(std::array::from_fn(|k| (transform_point(&transform, [corners[k].position.x, corners[k].position.y, corners[k].position.z]), corners[k].color.i.clamp(0.0, 1.0))));
                    }
                }
            }
            assert!(!ids.is_empty(), "z11_valhalla places no waterfall instance");
            // The falls alone over `background`, as the HDR target holds it
            // (rows stored with the view's top last).
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk).visible;
            visible.instances.retain(|(i, _)| ids.contains(i));
            let mut over = |background: f64| -> Vec<f32> {
                let mut frame = loaded.scene.frame(DebugColour::Game);
                frame.stages.retain(|stage| stage.name == "clear" || stage.name == "transparents");
                // The level's "clear" clears the albedo and normal targets;
                // the HDR target is cleared by "static lighting" (dropped
                // here). Left as it was, the HDR held no background: white −
                // black read 0 and every pixel "full coverage" (02:01).
                for stage in frame.stages.iter_mut().filter(|stage| stage.name == "clear") {
                    stage.targets.color = vec![crate::app::model_preview::next::stages::desc::TargetRef::Hdr];
                    if let Some(clear) = stage.clear.as_mut() {
                        clear.color = Some([background, background, background, 1.0]);
                    }
                }
                let targets = SceneTargets::new(gpu, SIZE);
                for _ in 0..12 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, &mut caches, &view, encoder, &targets));
                    if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                let bytes = read_back(gpu, &targets.hdr.texture, wgpu::TextureAspect::All, 0, 0);
                bytes.as_chunks::<8>().0.iter().map(|t| half(u16::from_le_bytes([t[2], t[3]]))).collect()
            };
            let (black, white) = (over(0.0), over(1.0));
            // The background took: most of the picture (no falls) reads white
            // − black = 1.
            let bare = (0..black.len()).filter(|&k| (white[k] - black[k] - 1.0).abs() < 0.01).count();
            assert!(bare * 2 >= black.len(), "only {bare} of {} pixels show the background: the clear did not reach the HDR target", black.len());
            // Every pixel centre a rim triangle covers with an interpolated
            // vertex alpha under 0.05.
            let screen = |p: [f32; 3]| -> Option<[f32; 2]> {
                let c = view.clip(p);
                (c[3] > 0.0).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32])
            };
            let mut drawn = Vec::new();
            let mut covered: Vec<(usize, usize)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for triangle in &triangles {
                let Some(points) = triangle.iter().map(|(p, _)| screen(*p)).collect::<Option<Vec<_>>>() else { continue };
                let [a, b, c] = [points[0], points[1], points[2]];
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                if area.abs() < 1e-6 {
                    continue;
                }
                let lo = |k: usize| points.iter().map(|p| p[k]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let hi = |k: usize, most: u32| (points.iter().map(|p| p[k]).fold(f32::MIN, f32::max).ceil() as i64).clamp(0, i64::from(most) - 1) as usize;
                for y in lo(1)..=hi(1, SIZE[1]) {
                    for x in lo(0)..=hi(0, SIZE[0]) {
                        let p = [x as f32 + 0.5, y as f32 + 0.5];
                        let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (c[0] - p[0]) * (b[1] - p[1])) / area;
                        let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (a[0] - p[0]) * (c[1] - p[1])) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let alpha = w0 * triangle[0].1 + w1 * triangle[1].1 + w2 * triangle[2].1;
                        let k = y * SIZE[0] as usize + x;
                        covered.push((x, y));
                        if alpha < 0.05 && seen.insert(k) {
                            drawn.push((1.0 - (white[k] - black[k])).clamp(0.0, 1.0));
                        }
                    }
                }
            }
            // Row order: the buffers hold the view's top on the last row, so
            // the rim triangles' own pixels (`1 + y`) show the falls more
            // often than their mirror images do; read top-down, it inverts.
            let shows = |k: usize| white[k] - black[k] < 0.99;
            let width = SIZE[0] as usize;
            let here = covered.iter().filter(|&&(x, y)| shows(y * width + x)).count();
            let mirrored = covered.iter().filter(|&&(x, y)| shows((SIZE[1] as usize - 1 - y) * width + x)).count();
            assert!(here > mirrored, "the falls show at {here} of their projected pixels but {mirrored} of the mirrored ones: the row order is flipped");
            drawn
        };
        let Some(loaded) = load_halo4(SCENARIO, "valhalla_waterfall_coverage_follows_its_vertex_alpha") else { return };
        let fixed = coverage(&loaded);
        drop(loaded);
        set_opaque(true);
        let control = load_halo4(SCENARIO, "valhalla_waterfall_coverage_follows_its_vertex_alpha");
        set_opaque(false);
        let opaque = coverage(&control.expect("the level loaded once"));
        let solid = |drawn: &[f32], at: f32| drawn.iter().filter(|&&a| a > at).count();
        println!(
            "z11_valhalla falls rim, near-zero vertex alpha: {} px drawn, {} over 0.15, {} over 0.3; control: {} px, {} over 0.3",
            fixed.len(),
            solid(&fixed, 0.15),
            solid(&fixed, 0.3),
            opaque.len(),
            solid(&opaque, 0.3)
        );
        assert!(solid(&opaque, 0.3) >= 20, "the control covers only {} near-zero rim pixels: the test cannot see the lip", solid(&opaque, 0.3));
        assert!(solid(&fixed, 0.15) * 10 <= fixed.len(), "{} of {} near-zero rim pixels drawn over 0.15", solid(&fixed, 0.15), fixed.len());
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-0056 camera on
    /// `z11_valhalla` (bsp01 cluster 6, (142.05, 89.55, 11.11), facing the
    /// falls at about (150, 95, 10); yaw and pitch were not given): the
    /// view's fog lifts the waterfall's column (every pixel its instances
    /// change by more than 1%) against the hazed cliff behind it. The falls
    /// (`valhalla_water_falls`, `single_pass_per_pixel` / `_per_vertex`, alpha
    /// blend) and the particle sheets fog themselves in their VS with what
    /// `render_transparents` submitted (`H4ViewAtmosphere`), the inscatter
    /// times `vs_material_blend_constant.y` (1 under `alpha_blend`:
    /// `set_alpha_blend_mode`, M `0x1408576D0`; on build 01:26 it was unset,
    /// 0, and the fog only darkened the column: 0.847 of the cliff against
    /// the control's 0.902). Over the screen-fogged rock `B_f = B·ext + I`
    /// the sheet draws `α(L·ext + I) + (1 − α)·B_f`, `α(I − L(1 − ext))`
    /// above the unfogged sheet. The control: the same view with the
    /// atmosphere off for the transparents (the user's build) must show the
    /// dark column (its mean luminance under 95% of the cliff's) — the test
    /// sees the defect. With the Fog layer hidden the transparents draw as
    /// the control does.
    #[test]
    fn valhalla_waterfall_takes_the_views_fog() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::level_frame::atmosphere_control::set_off;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
        const SCENARIO: &str = "levels\\multi\\z11_valhalla\\z11_valhalla";
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let Some(loaded) = load_halo4(SCENARIO, "valhalla_waterfall_takes_the_views_fog") else { return };
        // The falls' scene instances: BSP instances whose mesh draws
        // `valhalla_water_falls`.
        let scene = &loaded.scene;
        let ids: Vec<u32> = scene
            .origins
            .iter()
            .enumerate()
            .filter_map(|(i, origin)| {
                let InstanceOrigin::Instance { bsp, index } = *origin else { return None };
                let loaded_bsp = loaded.level.bsps.iter().find(|b| b.index == bsp)?;
                let structure = &loaded_bsp.structure;
                let mesh = structure.instances.get(usize::from(index))?.definition.and_then(|d| structure.definitions.get(usize::from(d)))?.mesh?;
                let level_mesh = loaded_bsp.geometry.meshes.get(usize::from(mesh))?;
                level_mesh.parts.iter().any(|part| structure.materials.get(usize::from(part.material)).is_some_and(|m| m.path.ends_with("valhalla_water_falls"))).then_some(i as u32)
            })
            .collect();
        assert!(!ids.is_empty(), "z11_valhalla places no waterfall instance");
        let gpu = crate::app::model_preview::next::harness::device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let camera = crate::app::model_preview::next::camera::FreeCamera { position: engine_point([142.05, 89.55, 11.11]), yaw: 0.6, pitch: -0.05, ..loaded.start_camera() };
        // Per path: the column's pixels and its mean luminance with and
        // without the falls.
        let exposure = loaded.scene.halo4.as_ref().expect("a Halo 4 level").lighting.exposure.clone();
        let mut measure = |off: bool, hidden: bool| -> (Vec<usize>, f32, f32) {
            set_off(off);
            exposure.set_fog_hidden(hidden);
            let with = level_hdr_kept(&loaded, camera, &|_| true, &mut caches, SIZE);
            let without = level_hdr_kept(&loaded, camera, &|i| !ids.contains(&i), &mut caches, SIZE);
            set_off(false);
            exposure.set_fog_hidden(false);
            let column: Vec<usize> = (0..with.len()).filter(|&k| (luminance(&with[k]) - luminance(&without[k])).abs() > 0.01 * luminance(&without[k]).max(1e-4)).collect();
            let mean = |picture: &[[f32; 4]]| column.iter().map(|&k| luminance(&picture[k])).sum::<f32>() / column.len().max(1) as f32;
            let (a, b) = (mean(&with), mean(&without));
            (column, a, b)
        };
        let (column, fixed_with, fixed_without) = measure(false, false);
        let (control_column, control_with, control_without) = measure(true, false);
        let (hidden_column, hidden_with, _) = measure(false, true);
        println!(
            "z11_valhalla falls at the user's camera: {} px; fogged: column {fixed_with:.5} against the cliff {fixed_without:.5} ({:.3}); control ({} px): column {control_with:.5} against {control_without:.5} ({:.3}); Fog hidden ({} px): column {hidden_with:.5}",
            column.len(),
            fixed_with / fixed_without.max(1e-9),
            control_column.len(),
            control_with / control_without.max(1e-9),
            hidden_column.len()
        );
        assert!(column.len() >= 500, "the falls cover only {} px: not the user's view of them", column.len());
        assert!(control_with < 0.95 * control_without, "the control's column is not dark ({control_with:.5} against {control_without:.5}): the test cannot see the defect");
        assert!(
            fixed_with / fixed_without.max(1e-9) > control_with / control_without.max(1e-9),
            "the view's fog does not lift the column against the cliff ({fixed_with:.5} / {fixed_without:.5}, unfogged {control_with:.5} / {control_without:.5})"
        );
        assert!(fixed_with > control_with, "the view's fog does not lift the column ({fixed_with:.5}, unfogged {control_with:.5})");
        assert!((hidden_with - control_with).abs() <= 1e-3 * control_with, "with the Fog layer hidden the falls keep fog ({hidden_with:.5}, unfogged {control_with:.5})");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2339 camera on
    /// `m020` (zone set Initial, `01_crater` cluster 0, the burning wreck):
    /// the rock blend overlays (`mp_scurve_rock_blend`,
    /// `srf_blinn_vertalpha_height`, alpha blend) sit 1 cm above the crater's
    /// ground and debris and show only where their raw `vertex color` red
    /// passes the colour map's height mask (`out_alpha = saturate((vertex
    /// alpha - (1 - height)) / threshold_softness)`). The overlays darken
    /// (luminance against the frame without their instances, by more than
    /// 10%) at most half the pixels the control's do. The control: the level
    /// loaded with every vertex opaque, as the user's build drew it (the flat
    /// dark shards), must change the picture at 50 of their vertices' pixels
    /// or more (with build 00:40: 12,839 px darkened against 39,886).
    #[test]
    fn m020_rock_blend_overlays_cut_by_vertex_alpha() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::halo4::level_frame::vertex_alpha_control::set_opaque;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
        use crate::app::model_preview::next::scene::bounds::transform_point;
        const SCENARIO: &str = "environments\\solo\\m020\\m020";
        const SIZE: [u32; 2] = [737, 472];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        // The overlays' scene instances and, per instance, its vertices with
        // raw red 0 in the world.
        let overlays = |loaded: &super::super::load::LoadedLevel| -> Vec<(u32, Vec<[f32; 3]>)> {
            let scene = &loaded.scene;
            let mut found = Vec::new();
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Instance { bsp, index } = *origin else { continue };
                let Some(loaded_bsp) = loaded.level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let structure = &loaded_bsp.structure;
                let Some(mesh) = structure.instances.get(usize::from(index)).and_then(|instance| instance.definition).and_then(|d| structure.definitions.get(usize::from(d))).and_then(|d| d.mesh) else { continue };
                let Some(level_mesh) = loaded_bsp.geometry.meshes.get(usize::from(mesh)) else { continue };
                let is_blend = level_mesh.parts.iter().any(|part| structure.materials.get(usize::from(part.material)).is_some_and(|m| m.path.ends_with("mp_scurve_rock_blend")));
                if !is_blend {
                    continue;
                }
                let transform = scene.scene.instances[i].transform;
                let cut = level_mesh.vertices.iter().filter(|v| v.color.i <= 0.0).map(|v| transform_point(&transform, [v.position.x, v.position.y, v.position.z])).collect();
                found.push((i as u32, cut));
            }
            found
        };
        // At each cut vertex's pixel, the overlays' change: |with − without|
        // over without; and the pixels they darken by more than 10%.
        let cut_changes = |loaded: &super::super::load::LoadedLevel| -> (usize, Vec<f32>) {
            let gpu = crate::app::model_preview::next::harness::device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let camera = crate::app::model_preview::next::camera::FreeCamera { position: engine_point([50.96, -11.55, 28.91]), yaw: -0.93, pitch: -0.5, ..loaded.start_camera() };
            let found = overlays(loaded);
            assert!(!found.is_empty(), "m020 places no rock blend overlay");
            let ids: Vec<u32> = found.iter().map(|(i, _)| *i).collect();
            let with = level_hdr_kept(loaded, camera, &|_| true, &mut caches, SIZE);
            let without = level_hdr_kept(loaded, camera, &|i| !ids.contains(&i), &mut caches, SIZE);
            let change = |k: usize| (luminance(&with[k]) - luminance(&without[k])).abs() / luminance(&without[k]).max(1e-3);
            let darkened = (0..with.len()).filter(|&k| luminance(&with[k]) < 0.9 * luminance(&without[k])).count();
            let view = camera.view(SIZE);
            let mut changes = Vec::new();
            for (_, cut) in &found {
                for &p in cut {
                    let c = view.clip(p);
                    if c[3] <= 0.0 {
                        continue;
                    }
                    // `level_hdr_kept`'s rows are the target's: the view's top on the last row.
                    let (x, y) = ((c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32);
                    if !(0.0..SIZE[0] as f32).contains(&x) || !(0.0..SIZE[1] as f32).contains(&y) {
                        continue;
                    }
                    changes.push(change(y as usize * SIZE[0] as usize + x as usize));
                }
            }
            (darkened, changes)
        };
        let Some(loaded) = load_halo4(SCENARIO, "m020_rock_blend_overlays_cut_by_vertex_alpha") else { return };
        let (darkened, fixed) = cut_changes(&loaded);
        drop(loaded);
        set_opaque(true);
        let control = load_halo4(SCENARIO, "m020_rock_blend_overlays_cut_by_vertex_alpha");
        set_opaque(false);
        let (control_darkened, opaque) = cut_changes(&control.expect("the level loaded once"));
        assert_eq!(fixed.len(), opaque.len(), "both loads see the same cut vertices");
        // The cut pixels where the old path draws the shard.
        let shard: Vec<usize> = (0..opaque.len()).filter(|&k| opaque[k] > 0.1).collect();
        let kept = shard.iter().filter(|&&k| fixed[k] > 0.1).count();
        println!(
            "m020 rock blend: {darkened} px darkened by over 10% ({control_darkened} opaque); {} cut vertices in view, the control's shard at {}, of which {kept} still drawn",
            fixed.len(),
            shard.len()
        );
        assert!(shard.len() >= 50, "the control draws the shards at only {} cut pixels: the test cannot see them", shard.len());
        // Two gates: the overlays' cover, and the cut vertices' own pixels
        // (read at the target's rows: build 01:51, 23 of the control's 248
        // still drawn; the mirrored rows read before gave 198 of 552).
        assert!(darkened * 2 <= control_darkened, "the overlays still darken {darkened} px of the control's {control_darkened}: not cut by their vertex alpha");
        assert!(kept * 5 <= shard.len(), "{kept} of {} cut pixels still draw the shard", shard.len());
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s bloom curve reads its colour
    /// grading lookup's alpha (`gore_16_color_grading`, 16³; its alpha is
    /// the graded colour's Rec. 601 luma) through the stage's constants, as
    /// 159's `colorGradingCount` 1 technique; the control, the level
    /// dressed without an assembly, has no bloom.
    #[test]
    fn gore_valley_bloom_curve_reads_its_grading_lookup() {
        use crate::app::model_preview::next::stages::StageKind;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        let curve = part.frame.stages.iter().find(|s| s.name == "halo4 bloom curve").expect("the bloom curve");
        let StageKind::FullScreenWith { constants, .. } = &curve.kind else { panic!("the curve reads the lookup through constants: {:?}", curve.kind) };
        let words: Vec<u32> = constants.iter().flatten().map(|&w| w as u32).collect();
        let alpha = |k: usize| ((words[k / 3] >> ((k % 3) * 8)) & 255) as u8;
        // The kit's texels (x fastest): black 0, white 254, (5, 10, 3) 143.
        assert_eq!((alpha(0), alpha(4095), alpha(5 + 10 * 16 + 3 * 256)), (0, 254, 143), "{} constants rows", constants.len());
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None);
        assert!(!control.frame.stages.iter().any(|s| s.name == "halo4 bloom curve"), "control: no camera fx, no bloom");
    }

    /// H4-EXPOSURE: settle `loaded`'s exposure at `camera` (`Halo4Part::
    /// settle_exposure` over drawn frames and their exposure surface), with
    /// the shot at the fixed hold and the settled one written to
    /// `BABOON_H4_EXPOSURE_OUT` when set. The settled stops.
    fn settle_at(loaded: &super::super::load::LoadedLevel, caches: &mut crate::app::model_preview::next::cache::ResourceCaches, name: &str, camera: crate::app::model_preview::next::camera::FreeCamera) -> f32 {
        use crate::app::model_preview::next::games::halo3::exposure::read_exposure;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::DebugColour;
        let gpu = device::gpu().expect("a windowless adapter");
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let size = [640, 360];
        let all = |_: u32| true;
        if let Ok(mut meter) = part.exposure_meter.lock() {
            *meter = None;
        }
        let held = level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
        let held_stops = part.lighting.exposure.stops();
        let settled = part
            .settle_exposure(|e| {
                let _ = level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
                let frame = loaded.scene.frame(DebugColour::Game);
                let measured = read_exposure(gpu, caches, &frame, size);
                println!("  {name}: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            })
            .expect("an auto level settles");
        let shot = level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
        println!("{name}: held {held_stops:.3} stops, settled {settled:.3}, view {:.3}", part.lighting.exposure.stops());
        if let Some(dir) = std::env::var("BABOON_H4_EXPOSURE_OUT").ok().map(std::path::PathBuf::from) {
            let _ = std::fs::create_dir_all(&dir);
            for (tag, pixels) in [("held", held), ("settled", shot)] {
                if let Some(picture) = image::RgbaImage::from_raw(size[0], size[1], pixels) {
                    let _ = picture.save(dir.join(format!("{name}_{tag}.png")));
                }
            }
        }
        settled
    }

    /// H4-EXPOSURE (`games::halo4::exposure`), with the Halo 4 kit and a
    /// GPU. `ca_gore_valley`'s camera fx (`ca_gore_valley.camera_fx_settings`:
    /// auto, `[−0.5, 1.25]`, brightness stored 0.5 under `fixed2!`, so
    /// 0.5 − 7.9657841 stops after Halo 4's postprocess; `maximum change`
    /// 0.5, relative) settles a dark interior (the military side's spawn
    /// room) brighter than the fixed hold (the starting target clamped: 0)
    /// and inside its clamp. The control: the starting camera's sunlit snow
    /// stays at the minimum.
    #[test]
    fn gore_valley_auto_exposure_settles_by_the_light() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_auto_exposure_settles_by_the_light") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let fx = part.camera_fx.as_ref().expect("an assembled level has its camera fx");
        let values = fx.values(None);
        let rule = fx.exposure_rule(None);
        println!("ca_gore_valley exposure {:?}, sensitivity {}, rule {rule:?}", values.exposure, values.exposure_sensitivity);
        assert!(values.exposure.auto && part.exposure_stages.is_some(), "an auto level with its exposure surface");
        assert!((values.exposure.brightness - (0.5 - 7.965_784)).abs() < 1e-4, "Halo 4's postprocess: the stored brightness less 7.9657841, not log2 of it");
        assert_eq!(rule, crate::app::model_preview::next::games::halo4::exposure::H4ExposureRule { max_change: 0.5, relative: true });
        let (lo, hi) = (values.exposure.min, values.exposure.max);
        let fixed = values.stops();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dark = settle_at(&loaded, &mut caches, "gore_valley_interior", FreeCamera { position: engine_point([-20.0, 19.0, -1.0]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        let bright = settle_at(&loaded, &mut caches, "gore_valley_snow", FreeCamera { position: engine_point([-29.86, -2.83, -2.1]), yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        assert!(dark > fixed + 0.1 && dark <= hi + 1e-4, "the interior settles brighter than the fixed {fixed} and inside [{lo}, {hi}]: {dark}");
        assert!((bright - lo).abs() < 1e-3, "control: the sunlit snow holds the minimum {lo}: {bright}");
    }

    /// H4-EXPOSURE through H2AMP, with the H2AMP kit and a GPU:
    /// `ca_zanzibar`'s camera fx (`post_fx\zanzibar_default_camera`: auto,
    /// `[0, 1.5]`, `maximum change` 0.1, relative) settles the base's dark
    /// interior room brighter than the fixed hold (0) and inside its clamp;
    /// the control, the starting camera on the sunlit beach, holds the
    /// minimum 0.
    #[test]
    fn zanzibar_auto_exposure_settles_by_the_light() {
        use super::super::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("zanzibar_auto_exposure_settles_by_the_light") else { return };
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        let fx = part.camera_fx.as_ref().expect("camera fx");
        let values = fx.values(None);
        println!("ca_zanzibar exposure {:?}, rule {:?}", values.exposure, fx.exposure_rule(None));
        assert!(values.exposure.auto && part.exposure_stages.is_some(), "an auto level with its exposure surface");
        let (lo, hi) = (values.exposure.min, values.exposure.max);
        let fixed = values.stops();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dark = settle_at(&loaded, &mut caches, "zanzibar_interior", FreeCamera { position: engine_point([25.0, 0.0, 2.0]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        let start = loaded.start_camera();
        let bright = settle_at(&loaded, &mut caches, "zanzibar_beach", start);
        assert!(dark > fixed + 0.1 && dark <= hi + 1e-4, "the interior settles brighter than the fixed {fixed} and inside [{lo}, {hi}]: {dark}");
        assert!((bright - lo).abs() < 1e-3, "control: the sunlit beach holds the minimum {lo}: {bright}");
    }
}
