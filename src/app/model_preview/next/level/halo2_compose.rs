//! A Halo 2 level composed into its scene, on the load's worker, and its
//! game frame each view (package LV-2). H2-E's `halo2_level_assembly` is the
//! engine side; Halo 3's composition (`halo3_compose`) is the model.
//!
//! The debug scene (`scene_build::build_level_scene`: flat materials, the
//! plain layout) stays as it is, so the debug colourings keep working; the
//! game's drawables are added after it, each answering only the Halo 2
//! frame's entries (a debug frame finds no pass in them and draws nothing of
//! them, and the game frame finds none in the debug materials):
//!
//! 1. **Structure.** For every cluster and placed instance the debug scene
//!    placed, a copy drawn with Halo 2's materials: the section's parts
//!    (H2-E's `SectionPartDraw`s: the shader, the lightmap mode and page,
//!    the bucket), each part once per resolved pass of its shader
//!    (`h2::shader::level_resolve`, layer 3 at the section's lightmap mode),
//!    in layer then pass order (a stage draws a mesh's parts in order, so a
//!    layer's second pass follows its first on the same surface). Sections
//!    lit alike share one mesh (a per-vertex instance has its own: its bucket
//!    is in its vertices); a draw's placement and lightmap page are its
//!    instance's ([`H2Instances`]). The copy keeps the original's cluster
//!    and tags, and is listed in the same cluster buckets, so the portal
//!    walk and the cull treat it as the original.
//! 2. **Skies.** Each scenario sky with a render model, loaded as the object
//!    preview loads a model (default variant), every part's layer-15 passes
//!    (`render_sky`, 1-h2-level §4.3); placed per draw around the camera.
//! 3. **The screen quad**: H2-X's full-screen passes from the kit's
//!    executables (`H2LevelScreens`), one part each.
//!
//! Each view ([`Halo2Part::frame`]): the fog of the camera's cluster
//! (`Halo2FogLevel::render_fog`: the gather, the sky drawn, the clear
//! colour, the bloom override), the screen passes' constants from it, and
//! `render_scene`'s stage table (`level_frame::h2_level_frame`). Halo 2 draws
//! no world while the camera is in no cluster; the all-clusters toggle draws
//! it anyway.
//!
//! Objects follow the structure: each created object's model (its
//! placement's variant, rest pose) at its placement, in the cluster the
//! collision puts its origin in, drawing layer 3's implementation 2 with its
//! own lighting record (H2-E's `object_lights`, `chocolate_mountain`).
//!
//! Decorators (H2-D, `games::halo2::decorators`): the scenario's placements,
//! a model once per placement with its own rows, the quads and decals of a
//! cell per set and cluster in one mesh, each in its group's cluster, drawn
//! by the game's gather (camera ± 40 wu, frustum, ≤ 256 leaves, no portals)
//! in a copy of each world layer stage that holds only them. Water
//! (H2-D, `games::halo2::water`): the drawn definition's grid, one instance
//! the `h2 water` stage draws on its own each view (the grid follows the
//! camera; `render_water` is not cluster-gated).
//!
//! Patchy fog (W9, `games::halo2::patchy_fog`): the view's `render_fog`
//! patchy values (with the planar fog's block folded in), the tag read at
//! load, the layer and composite passes placed before or after the sorted
//! transparents by the tag's `sort behind transparents`. The
//! self-illumination bloom layer (render layer 17) is staged after them
//! when any part draws it (`F` then 1).
//!
//! Objects' change colours and functions (W9b): each object chooses its
//! four colours as `object_new` does (`object_choose_change_colors`, the
//! engine's `object_change_colors_halo2`: the placement's overrides, else a
//! pick hashed from its origin among the permutations of its variant), and
//! each draw works them by the object's function values
//! (`object_compute_change_colors`), which the passes' animations also
//! read by name (the object preview's evaluator, idle inputs).
//!
//! Weather (W9b, `games::halo2::weather`): every weather palette entry a
//! cluster names, its systems' still fields drawn by an `h2 weather` stage
//! before the transparents for the entries the view's clusters name. Their
//! background plates (G-H2, `games::halo2::weather_plates`): one screen quad
//! and `weather.rain_snow` material per plate element, given the first
//! frame's values per view and drawn by an `h2 weather plates` stage right
//! before the particles.
//!
//! Lens flares (W9c, `games::halo2::lens_flares`): every scenario sky's
//! lights with a `lens flare`, one material and placeholder instance per
//! reflection, drawn by an `h2 lens flares` stage before the postprocess
//! for the sky the view's fog draws (`render_scene` step 26); and the
//! scenario lights' flares (G-FL, `light_submit_lens_flares`), drawn
//! whatever the sky; and objects' flares at rest (G-H2d,
//! `games::halo2::objects`), drawn as the scenario lights' are.
//!
//! Dynamic lights (W9d, `games::halo2::dynamic_lights`): the scenario's
//! light volumes and the objects' light attachments that shine (sphere
//! lights), each redrawing the structure copies and objects its sphere
//! meets with their shaders' diffuse light layer (render layer 12) through
//! receiver instances listed with their sources, in an `h2 light diffuse`
//! stage right after self-illumination (`render_scene` step 9), each
//! light's albedo layer (render layer 14) in an `h2 light albedo (lights)`
//! stage before it (G-H2).
//!
//! Lightmap shadows (G-H2b, `games::halo2::shadows`): each object that
//! casts (`lightmap shadow mode`, the engine's
//! `render_lightmap_shadows_halo2`) gets a copy of its parts whose shaders
//! have a `shadow generate` layer (its silhouette's only draw) and, per
//! structure copy and other object in its shadow's box, a receiver copy of
//! the parts whose shaders have a `shadow apply` layer; each view stages,
//! per caster it draws, the silhouette into target 10, the two blur passes
//! and the apply, right before self-illumination (`render_scene` step 7).
//!
//! Rest poses (G-H2c, `games::halo2::rest_pose`): each object's model is
//! built in the pose it rests in (`object_rest_pose_halo2`: a unit's
//! `combat:<class>:<type>:idle`, or `landing_dead` 4 frames from its end
//! when placed dead; scenery's `idle`; a device's `device:position` at its
//! position), its vertices skinned on the CPU; the meshes are keyed by the
//! pose too. A vehicle lays its overlays at rest (G-H2f,
//! `rest_pose::vehicle_rest_skinning`), its suspensions' ground rays cast
//! against the level from its placement, so each vehicle's mesh is its own.
//!
//! Not composed yet: frustum lights. The water's reflection
//! target is cleared to the horizon colour and the view's sky drawn into it
//! from the mirrored camera before the water stage.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use blam_sim::objects::object_change_colors_halo2::{Halo2ChangeColors, choose_change_colors, halo2_change_colors_load};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::objects::object_rest_pose_halo2::{Halo2RestPose, Halo2UnitWeapon, halo2_initial_weapon, halo2_placement_rest_pose};
use blam_sim::physics::collisions::LeafLocator as _;
use blam_sim::render::render_patchy_fog_halo2::{PatchyFogDefinition, halo2_patchy_fog_load, patchy_fog_draws, render_patchy_fog};
use blam_sim::render::render_primitive_halo2::{SectionKind, SectionPartDraw};
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_fog_halo2::{FogMode, Halo2FogLevel, Halo2RenderFog, gamma as fog_gamma};
use blam_sim::scenario::scenario_level_assembly_halo2::Halo2LevelAssembly;
use blam_sim::scenario::scenario_lightmap::LightmapKind;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;

use super::scene_build::{InstanceOrigin, LevelScene, MeshOrigin, Timings, build_level_scene, point3d, starting_camera};
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::h2::shader::level_resolve::{H2LevelResolver, H2LevelUse, H2LightmapMode};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::free::FREE_CAMERA_NEAR;
use crate::app::model_preview::next::games::halo2::level::{
    DEFAULT_LIGHTMAP, H2FogShared, H2FogView, H2InstanceData, H2Instances, H2ObjectState, H2LevelPassMaterial, H2Placement, bitmap_texture, fog_rows, h2_level_layout, lightmap_texture, model_vertex_bytes,
    structure_vertex_bytes,
};
use crate::app::model_preview::next::games::halo2::dynamic_lights::{
    H2DynamicLight, H2LightReceiver, LIGHT_ALBEDO, LIGHT_DIFFUSE, LIGHT_RECEIVER, light_reaches, light_stage_at, receivers_in_view,
};
use crate::app::model_preview::next::games::halo2::level_frame::{
    H2AtmosphericFog, H2Bloom, H2LevelOptions, H2LevelScreens, entries, gamma_constants, h2_level_frame, h2_world_visible, z_target_stage,
};
use crate::app::model_preview::next::games::halo2::object_frame::layer_entry;
use crate::app::model_preview::next::games::halo2::patchy_fog::{H2PatchyShared, H2PatchyView, PATCHY_LAYERS_INDEX, PATCHY_LAYERS_TARGET, layers_size, patchy_entries, patchy_materials};
use crate::app::model_preview::next::games::halo2::screen::{LINEAR_CLAMP, screen_instance, screen_quad};
use crate::app::model_preview::next::games::halo2::shadows::H2ShadowShared;
use crate::app::model_preview::next::games::halo2::rest_pose::{GroundRay, rest_skinning, skin_vertices, vehicle_rest_skinning};
use crate::app::model_preview::next::games::halo2::objects::{H2ObjectFlare, object_flares, posed_markers};
use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    Aabb, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart,
    PartKind, PickId, SortPoint,
};
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetSet};
use crate::core::source::TagSource;

/// The far distance the depth digits and the fog's depth coordinates are
/// scaled by. `render_fog.view_max_distance` pulls the game's far clip in
/// under opaque fog; that is not applied, and the default far clip was not
/// read `[inferred]`. Both sides use this one value, so the fog's distances
/// stay in world units.
pub const H2_Z_FAR: f32 = 1024.0;

/// The composed layers' names, as [`InstanceOrigin::Layer`] numbers them.
pub const LAYERS: [&str; 12] = [
    "halo2 structure",
    "halo2 skies",
    "halo2 screen",
    "halo2 objects",
    "halo2 decals",
    "halo2 decorators",
    "halo2 water",
    "halo2 effect scenery",
    "halo2 weather",
    "halo2 lens flares",
    "halo2 dynamic lights",
    "halo2 lightmap shadows",
];
const STRUCTURE_LAYER: u16 = 0;
const SKY_LAYER: u16 = 1;
const SCREEN_LAYER: u16 = 2;
const OBJECT_LAYER: u16 = 3;
const DECAL_LAYER: u16 = 4;
const DECORATOR_LAYER: u16 = 5;
const WATER_LAYER: u16 = 6;
const EFFECT_LAYER: u16 = 7;
const WEATHER_LAYER: u16 = 8;
const LENS_FLARE_LAYER: u16 = 9;
/// [`Halo2Part::lens_flares`]' sky for a scenario light's flare: it rides
/// no sky, and draws whichever the view's fog draws (G-FL).
pub const LIGHT_FLARE: u16 = u16::MAX;
const LIGHT_LAYER: u16 = 10;
const SHADOW_LAYER: u16 = 11;

/// The planar fog layer's two entries: implementation 0 (atmospheric and
/// planar) is the level frame's `h2 fog layer` stage; implementation 1
/// (atmospheric only) a copy of it (`Halo2Part::frame`).
pub const FOG_LAYER_PLANAR: EntryName = entries::FOG_LAYER;
pub const FOG_LAYER_ATMOSPHERIC_ONLY: EntryName = EntryName("h2 fog layer 1");
pub const FOG_LAYER_PLANAR_ONLY: EntryName = EntryName("h2 fog layer 2");
/// Implementation `i`'s entry.
pub const FOG_LAYER_ENTRIES: [EntryName; 3] = [FOG_LAYER_PLANAR, FOG_LAYER_ATMOSPHERIC_ONLY, FOG_LAYER_PLANAR_ONLY];
/// The fog layer stages' names, by implementation.
const FOG_LAYER_NAMES: [&str; 3] = ["h2 fog layer", "h2 fog layer 1", "h2 fog layer 2"];
/// `globals.rasterizer data.gradients`: the fog's ramps.
const GRADIENTS: &str = "rasterizer\\gradients";

/// `shadow_apply_combined`'s `near_fade_mask` default bitmap (G-H2b).
const NEAR_FADE_MASK: &str = "rasterizer\\linear_corner_fade";

/// What one view draws from: its camera, the cluster it is in, and the
/// all-clusters toggle.
#[derive(Debug, Clone, Copy)]
pub struct H2FrameInputs {
    pub view: View,
    pub camera: Option<ClusterReference>,
    pub all_clusters: bool,
}

/// Which optional layers a frame draws (all by default): a gate's
/// controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2FrameToggles {
    /// The atmospheric, sky and patchy fog passes.
    pub fog: bool,
    pub water: bool,
    pub decorators: bool,
    pub patchy: bool,
    pub bloom: bool,
    /// The weather particles (W9b).
    pub weather: bool,
    /// The weather's background plates (G-H2).
    pub weather_plates: bool,
    /// The sky's lens flares (W9c).
    pub lens_flares: bool,
    /// The dynamic lights' diffuse layer (W9d).
    pub lights: bool,
    /// The objects' lightmap shadows (G-H2b).
    pub shadows: bool,
    /// The bloom's values in place of the view's.
    pub bloom_override: Option<H2Bloom>,
    /// The patchy fog's density bounds in place of the view's.
    pub patchy_density: Option<(f32, f32)>,
}

impl Default for H2FrameToggles {
    fn default() -> Self {
        Self {
            fog: true,
            water: true,
            decorators: true,
            patchy: true,
            bloom: true,
            weather: true,
            weather_plates: true,
            lens_flares: true,
            lights: true,
            shadows: true,
            bloom_override: None,
            patchy_density: None,
        }
    }
}

/// One view's frame values, from its fog (see [`h2_view_settings`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2ViewSettings {
    pub fog: H2AtmosphericFog,
    pub options: H2LevelOptions,
    pub bloom: H2Bloom,
    pub gamma: [f32; 2],
    /// `render_fog`'s clear colour, as `render_player_window` (M `0x69EAD0`)
    /// hands it to the window begin's one clear of the picture;
    /// `h2_level_frame` packs it to bytes with alpha 0 (`h2_clear_color`).
    pub clear: [f32; 3],
}

/// The frame's values for a view whose fog is `fog` (`render_fog`, H2-E):
/// the atmospheric pass for fog mode atmospheric (planar fog's own passes
/// are not composed), the sky fog pass when the sky fog draws, each layer's
/// colour, density and distances, the clear colour, the bloom and gamma
/// override (`rasterizer_postprocess_scene` M `0x90CCA0`,
/// `rasterizer_gamma_brightness_pass` M `0x944AC0`; a preview's display
/// gamma 1 and brightness 0).
pub fn h2_view_settings(fog: &Halo2RenderFog, world: bool, sky_instance: Option<u32>) -> H2ViewSettings {
    let atmospheric = H2AtmosphericFog {
        color: fog.atmospheric.color,
        density: fog.atmospheric.max_density,
        distance: [fog.atmospheric.start, fog.atmospheric.opaque],
        secondary_color: fog.secondary.color,
        secondary_density: fog.secondary.max_density,
        secondary_distance: [fog.secondary.start, fog.secondary.opaque],
        sky_color: fog.sky_fog_color,
        sky_alpha: fog.sky_fog_alpha,
        z_near: FREE_CAMERA_NEAR,
        z_far: H2_Z_FAR,
    };
    let options = H2LevelOptions {
        world,
        sky: sky_instance.is_some(),
        atmospheric_fog: world && fog.mode == FogMode::Atmospheric,
        sky_fog: fog.draw_sky_fog && fog.sky_fog_alpha > 0.0,
        bloom: true,
        sky_instance,
        particles: false,
    };
    let bloom = H2Bloom::overridden(fog.bloom.amount, fog.bloom.threshold, fog.bloom.brightness);
    H2ViewSettings { fog: atmospheric, options, bloom, gamma: gamma_constants(fog_gamma(&fog.bloom), 1.0, 0.0), clear: fog.clear_color }
}

/// What the composed scene counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo2Counts {
    pub structure_instances: usize,
    pub structure_meshes: usize,
    /// Structure parts drawn per lightmap mode (0, 1, 2, 3), one per pass.
    pub parts_by_mode: [usize; 4],
    /// Structure parts whose pass binds the `LIGHTMAP` extern.
    pub lightmap_parts: usize,
    pub materials: usize,
    pub skies: usize,
    pub sky_parts: usize,
    pub screen_passes: usize,
    pub objects: usize,
    /// Distinct object models (definition, variant) that built.
    pub object_models: usize,
    pub object_parts: usize,
    pub decals: usize,
    /// Decorator placements read, drawn, their instances and materials.
    pub decorator_placements: usize,
    pub decorators_drawn: usize,
    pub decorator_instances: usize,
    pub decorator_materials: usize,
    /// Water grids composed (0 or 1).
    pub water: usize,
    /// Structure parts given the planar fog pass (both implementations).
    pub fog_parts: usize,
    /// Patchy fog passes built from the kit (of 4) and patchy fog tags read.
    pub patchy_passes: usize,
    pub patchy_definitions: usize,
    /// Parts drawing render layer 17 (template layer `bloom`).
    pub bloom_parts: usize,
    /// Objects whose definition has change colours, and objects with
    /// functions (W9b).
    pub object_change_colors: usize,
    pub object_functions: usize,
    /// Weather palette entries the clusters name, their particle systems
    /// built (one material and instance each) and the systems left out.
    pub weather_entries: usize,
    pub weather_systems: usize,
    /// Background plate elements built (one screen material and instance
    /// each, G-H2).
    pub weather_plates: usize,
    /// Sky lights with a lens flare (every sky) plus scenario lights with
    /// one, and the reflections built (one material and instance each, W9c).
    pub lens_flare_lights: usize,
    pub lens_flare_reflections: usize,
    /// Of those, the scenario lights (`light volumes`) with a flare and
    /// their reflections built (G-FL2).
    pub lens_flare_scenario_lights: usize,
    pub lens_flare_light_reflections: usize,
    /// Objects' flares submitted at rest and their reflections built (G-H2d).
    pub lens_flare_objects: usize,
    pub lens_flare_object_reflections: usize,
    /// Dynamic sphere lights placed (W9d), those reaching a receiver, and
    /// the receivers (one per light and structure copy or object); frustum
    /// lights left out, lights in no cluster, and object lights out at rest.
    pub dynamic_lights: usize,
    pub lights_reaching: usize,
    pub light_receivers: usize,
    pub frustum_lights: usize,
    pub lights_outside: usize,
    pub lights_out: usize,
    /// Lightmap shadow casters placed (G-H2b), and their receivers (one per
    /// caster and structure copy or other object in its box).
    pub shadow_casters: usize,
    pub shadow_receivers: usize,
    /// Objects drawn in their rest pose (G-H2c), and the distinct posed
    /// models built.
    pub objects_posed: usize,
    pub posed_models: usize,
}

/// What the Halo 2 frame adds to a level's scene.
pub struct Halo2Part {
    pub fog: Halo2FogLevel,
    pub screens: Option<H2LevelScreens>,
    /// The screen quad's instance.
    pub screen_instance: u32,
    /// Each drawn scenario sky's instance.
    pub skies: Vec<(u16, u32)>,
    /// The structure copies' instances.
    pub structure: Range<u32>,
    /// The objects' instances.
    pub objects: Range<u32>,
    /// The objects drawn in their rest pose (G-H2c): instance and index in
    /// the level's objects.
    pub posed_objects: Vec<(u32, usize)>,
    /// The runtime decals' instances, and each one's index in the
    /// assembly's `decals`.
    pub decals: Range<u32>,
    pub decal_sources: Vec<usize>,
    /// The decorators' instances.
    pub decorators: Range<u32>,
    /// The water grid's instance and its definition.
    pub water: Option<u32>,
    pub water_definition: Option<blam_sim::render::render_water_halo2::Halo2Water>,
    /// Whether the alpha-only clear is on the screen quad (the water's and
    /// render layer 17's).
    pub water_alpha_clear: bool,
    /// Whether render layer 6 (`water edge blend`) has parts: the game then
    /// draws them before the water instead of the alpha clear.
    pub water_edge: bool,
    /// The patchy fog the passes draw this frame, and every patchy fog tag
    /// the level's fog can name, by lowercase path.
    pub patchy: Arc<H2PatchyShared>,
    pub patchy_definitions: HashMap<String, Arc<PatchyFogDefinition>>,
    /// Whether any part draws render layer 17 (the self-illumination bloom
    /// layer).
    pub selfibloomination: bool,
    /// Effect scenery's particle parts (W11) and what the layer counted
    /// (`distortions`: frame distortions, W3).
    pub effects: Range<u32>,
    pub effect_counts: crate::app::model_preview::next::effects::layer::LayerCounts,
    /// Effect scenery's sets, which the live view runs on its clock
    /// (`debug_frame::advance_level`); a still holds them at `STILL_TIME`.
    pub effect_feeds: Vec<Arc<crate::app::model_preview::next::effects::layer::SetFeed>>,
    /// Each weather particle system's palette entry and instance, each
    /// cluster's weather palette entry (those with a weather system), the
    /// weights the systems read this view, and the portal graph the weights
    /// are measured on (W9b).
    pub weather: Vec<(usize, u32)>,
    pub cluster_weather: HashMap<(BspIndex, u16), usize>,
    pub weather_shared: Arc<crate::app::model_preview::next::games::halo2::weather::H2WeatherShared>,
    /// Each background plate element and its screen quad's instance (G-H2).
    pub weather_plates: Vec<(crate::app::model_preview::next::games::halo2::weather_plates::H2WeatherPlate, u32)>,
    pub portals: Arc<blam_sim::visibility::visibility_collection::PortalGraph>,
    /// Each lens flare reflection's sky (scenario sky index) and instance
    /// (W9c); a scenario light's reflections carry [`LIGHT_FLARE`].
    pub lens_flares: Vec<(u16, u32)>,
    /// Each scenario light reflection's `light volumes` index and instance
    /// (G-FL2; also in [`Self::lens_flares`]).
    pub light_flares: Vec<(usize, u32)>,
    /// Objects' flares at rest (G-H2d) and each reflection's source (index in
    /// `object_flare_sources`) and instance (also in [`Self::lens_flares`], as [`LIGHT_FLARE`]).
    pub object_flare_sources: Vec<H2ObjectFlare>,
    pub object_flares: Vec<(usize, u32)>,
    /// The dynamic lights placed and their receivers' instances (W9d).
    pub lights: Vec<H2DynamicLight>,
    pub light_receivers: Range<u32>,
    /// Each receiver's light, sphere and fade: the light stage picks those
    /// a view draws ([`receivers_in_view`]).
    pub receivers: Vec<H2LightReceiver>,
    /// The lightmap shadows' casters and this view's alphas (G-H2b), and
    /// the blur passes' screen quad instance (none without the kit's blur
    /// blob: the map is then drawn unblurred).
    pub shadows: Arc<H2ShadowShared>,
    pub shadow_blur: Option<u32>,
    /// The decorators' octree, and each leaf's instances (the gather).
    pub decorator_octree: Option<blam_sim::decorators::decorators_halo2::Halo2Decorators>,
    pub decorator_cells: HashMap<u16, Vec<u32>>,
    /// Each structure copy in a cluster: instance, BSP, cluster (the planar
    /// fog layer's per-view split).
    pub structure_clusters: Vec<(u32, BspIndex, u16)>,
    /// The view's fog as the planar fog materials read it.
    pub fog_view: H2FogShared,
    pub instances: H2Instances,
    pub z_target: ShaderStage,
    /// The view the next frame draws (set by the level view each frame).
    pub inputs: Mutex<Option<H2FrameInputs>>,
    /// Before any view: the starting camera, every cluster.
    pub default_inputs: H2FrameInputs,
    /// The last frame's settings and any screen pass that would not take
    /// its values.
    pub last: Mutex<Option<(H2ViewSettings, Option<String>)>>,
    pub counts: Halo2Counts,
    pub notes: Vec<String>,
    pub layers: Vec<&'static str>,
    pub timings: Vec<(&'static str, Duration)>,
}

impl Halo2Part {
    /// The level view's camera this frame (`debug_frame::visible_level`).
    pub fn set_frame_view(&self, view: View, camera: Option<ClusterReference>, all_clusters: bool) {
        if let Ok(mut inputs) = self.inputs.lock() {
            *inputs = Some(H2FrameInputs { view, camera, all_clusters });
        }
    }

    pub fn frame_inputs(&self) -> H2FrameInputs {
        self.inputs.lock().ok().and_then(|inputs| *inputs).unwrap_or(self.default_inputs)
    }

    /// This view's settings (module doc).
    pub fn settings(&self, inputs: &H2FrameInputs) -> H2ViewSettings {
        self.settings_for(inputs, &self.view_fog(inputs))
    }

    /// `render_fog` for this view's camera cluster (none outside every
    /// cluster).
    pub fn view_fog(&self, inputs: &H2FrameInputs) -> Halo2RenderFog {
        let view = &inputs.view;
        match inputs.camera {
            Some(c) => self.fog.render_fog(c.bsp, Some(c.cluster), point3d(view.position), view.forward),
            None => Halo2RenderFog::default(),
        }
    }

    fn settings_for(&self, inputs: &H2FrameInputs, fog: &Halo2RenderFog) -> H2ViewSettings {
        let sky = fog.sky.filter(|_| fog.draw_sky).and_then(|sky| self.skies.iter().find(|(index, _)| *index == sky).map(|&(_, instance)| instance));
        let mut settings = h2_view_settings(fog, h2_world_visible(inputs.camera.map(|c| c.cluster), inputs.all_clusters), sky);
        settings.options.particles = self.particles_drawn();
        settings
    }

    /// Whether effect scenery's particles have anything to draw (W11): the
    /// level frame's `options.particles`.
    pub fn particles_drawn(&self) -> bool {
        !self.effects.is_empty() && self.effect_counts.drawn > 0
    }

    /// The Halo 2 frame for the last view set (module doc).
    pub fn frame(&self) -> FrameDesc {
        self.frame_with(true)
    }

    /// [`Self::frame`], with the atmospheric and sky fog passes left out
    /// when `fog` is false (a gate's look at the structure itself: High
    /// Charity's indoor sky fogs 80% past 24 wu).
    pub fn frame_with(&self, fog: bool) -> FrameDesc {
        self.frame_options(fog, true, true)
    }

    /// [`Self::frame_with`], the water drawn only when `water` and the
    /// decorators only when `decorators` (a gate's controls). The `h2 water`
    /// stage draws the grid alone: it follows the camera and no cluster
    /// holds it.
    pub fn frame_options(&self, fog: bool, water: bool, decorators: bool) -> FrameDesc {
        self.frame_toggled(H2FrameToggles { fog, water, decorators, ..H2FrameToggles::default() })
    }

    /// The frame with each optional layer on or off ([`H2FrameToggles`]): a
    /// gate's controls.
    pub fn frame_toggled(&self, toggles: H2FrameToggles) -> FrameDesc {
        let H2FrameToggles { fog, water, decorators, .. } = toggles;
        let inputs = self.frame_inputs();
        let view_fog = self.view_fog(&inputs);
        let mut settings = self.settings_for(&inputs, &view_fog);
        if !fog {
            settings.options.atmospheric_fog = false;
            settings.options.sky_fog = false;
        }
        if !toggles.bloom {
            settings.options.bloom = false;
        }
        // `F`: render layer 17 began (`render_layer_begin` M `0x6C5790` case
        // 17: the layer has primitives and the quality's toggle is on). The
        // layer's stage clears the alpha first, so an `F` with nothing of the
        // layer in view blooms nothing, as the game's `F` = 0 would.
        match toggles.bloom_override {
            Some(bloom) => settings.bloom = bloom,
            None => settings.bloom.selfibloomination = self.selfibloomination && settings.options.bloom && settings.options.world,
        }
        let failed = self.screens.as_ref().and_then(|screens| screens.update(inputs.view.size, &settings.fog, settings.bloom, settings.gamma).err());
        if let Ok(mut last) = self.last.lock() {
            *last = Some((settings, failed));
        }
        let mut frame = h2_level_frame(&inputs.view, self.screen_instance, settings.clear, settings.options, self.z_target.clone());
        // Render layer 16 (planar fog mode only): the planar fog pass over
        // each section, implementation 1 where the section is flagged
        // `0x100`, else 0.
        let planar = (fog && settings.options.world && view_fog.mode == FogMode::Planar).then(|| self.planar_split(&view_fog));
        if let Some(at) = frame.stages.iter().position(|stage| stage.entry == FOG_LAYER_PLANAR) {
            let stage = frame.stages.remove(at);
            if let Some(split) = planar {
                if let Ok(mut shared) = self.fog_view.lock() {
                    *shared = H2FogView { rows: fog_rows(&view_fog, inputs.view.position, inputs.view.forward), fog: view_fog.clone() };
                }
                for (implementation, instances) in split.into_iter().enumerate().rev() {
                    let view = Some(Arc::new(StageView {
                        view: inputs.view,
                        visible: Some(VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() }),
                        viewport: None,
                    }));
                    let entry = FOG_LAYER_ENTRIES[implementation];
                    frame.stages.insert(at, StageDesc { name: FOG_LAYER_NAMES[implementation], entry, view, ..stage.clone() });
                }
            }
        }
        // Decorators: the game's gather, not the portal walk
        // (`decorator_visibility_gather`): each world layer stage leaves them
        // out and a copy right after it draws the gathered leaves' alone.
        if let Some(octree) = &self.decorator_octree {
            let gathered: Vec<(u32, f32)> =
                gather_decorators(octree, &self.decorator_cells, &inputs.view).into_iter().filter(|_| decorators).map(|i| (i, 1.0)).collect();
            let own = Arc::new(StageView { view: inputs.view, visible: Some(VisibleSet { instances: gathered, objects: Vec::new() }), viewport: None });
            let mut at = 0;
            while at < frame.stages.len() {
                let stage = &mut frame.stages[at];
                if matches!(stage.kind, StageKind::Draw) && stage.view.is_none() && stage.select.tags.intersects(DrawableTags::DECORATOR) {
                    stage.select.tags = DrawableTags(stage.select.tags.0 & !DrawableTags::DECORATOR.0);
                    let mut select = stage.select;
                    select.tags = DrawableTags::DECORATOR;
                    let copy = StageDesc { name: "h2 decorators", select, view: Some(own.clone()), clear: None, ..stage.clone() };
                    frame.stages.insert(at + 1, copy);
                    at += 2;
                } else {
                    at += 1;
                }
            }
        }
        // The water's reflection (`render_water`): target 21 cleared to the
        // horizon colour, then the view's sky from the mirrored camera.
        if let (true, Some(definition), Some(at)) = (water && self.water.is_some(), &self.water_definition, frame.stages.iter().position(|stage| stage.entry == entries::WATER)) {
            use crate::app::model_preview::next::games::halo2::materials::H2_TARGET_FORMAT;
            use crate::app::model_preview::next::games::halo2::water::{WATER_REFLECTION_INDEX, WATER_REFLECTION_TARGET, mirrored_view};
            if frame.targets.len() == WATER_REFLECTION_INDEX {
                frame.targets.push(TargetDesc { name: "water reflection", format: H2_TARGET_FORMAT, size: None });
                let targets = TargetSet { color: vec![WATER_REFLECTION_TARGET], depth: None, inputs: Vec::new() };
                let [r, g, b] = definition.horizon_color.map(f64::from);
                let mut stages = vec![StageDesc {
                    name: "water reflection clear",
                    kind: StageKind::Clear,
                    targets: targets.clone(),
                    clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
                    ..StageDesc::default()
                }];
                if let Some(sky) = settings.options.sky_instance {
                    stages.push(StageDesc {
                        name: "water reflection sky",
                        kind: StageKind::Draw,
                        targets,
                        select: Select { tags: DrawableTags::SKY, pass: PassFilter::All },
                        entry: entries::SKY,
                        order: DrawOrder::StateSorted,
                        view: Some(Arc::new(StageView { view: mirrored_view(&inputs.view, definition.height), visible: Some(VisibleSet { instances: vec![(sky, 1.0)], objects: Vec::new() }), viewport: None })),
                        ..StageDesc::default()
                    });
                }
                for (k, stage) in stages.into_iter().enumerate() {
                    frame.stages.insert(at + k, stage);
                }
            }
        }
        // `render_water`'s alpha clear, right before the draw (render layer 6
        // is never filled here: `water::H2WaterAlphaClear`).
        if let (true, Some(at)) = (water && self.water.is_some() && self.water_alpha_clear && !self.water_edge, frame.stages.iter().position(|stage| stage.entry == entries::WATER)) {
            use crate::app::model_preview::next::games::halo2::screen::H2_SCREEN;
            use crate::app::model_preview::next::games::halo2::water::ALPHA_CLEAR;
            frame.stages.insert(at, StageDesc {
                name: "h2 water alpha clear",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![crate::app::model_preview::next::stages::TargetRef::Ldr], depth: None, inputs: Vec::new() },
                select: Select { tags: H2_SCREEN, pass: PassFilter::All },
                entry: ALPHA_CLEAR,
                order: DrawOrder::StateSorted,
                view: Some(Arc::new(StageView { view: inputs.view, visible: Some(VisibleSet { instances: vec![(self.screen_instance, 1.0)], objects: Vec::new() }), viewport: None })),
                ..StageDesc::default()
            });
        }
        // Render layer 6 before everything `render_water` does.
        if let (true, Some(at)) = (water && self.water.is_some() && self.water_edge, frame.stages.iter().position(|stage| stage.name == "water reflection clear" || stage.entry == entries::WATER)) {
            use crate::app::model_preview::next::games::halo2::water::WATER_EDGE_BLEND;
            frame.stages.insert(at, StageDesc {
                name: "h2 water edge blend",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![crate::app::model_preview::next::stages::TargetRef::Ldr], depth: Some(crate::app::model_preview::next::stages::TargetRef::Depth), inputs: Vec::new() },
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: WATER_EDGE_BLEND,
                order: DrawOrder::BackToFront,
                ..StageDesc::default()
            });
        }
        if let Some(stage) = frame.stages.iter_mut().find(|stage| stage.entry == entries::WATER) {
            let instances = self.water.filter(|_| water).map(|i| vec![(i, 1.0)]).unwrap_or_default();
            stage.view = Some(Arc::new(StageView { view: inputs.view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
        }
        self.add_late_layers(&mut frame, &inputs, &view_fog, &settings, toggles);
        if toggles.weather && settings.options.world {
            self.add_weather(&mut frame, &inputs, toggles.weather_plates);
        }
        if toggles.lens_flares && settings.options.world {
            self.add_lens_flares(&mut frame, &inputs, &view_fog);
        }
        // `render_lights` (step 9, W9d): the receivers' diffuse light layer
        // right after self-illumination.
        if toggles.lights && settings.options.world {
            light_stage_at(&mut frame, inputs.view, self.receivers_in_view(&inputs.view));
        }
        // `render_lightmap_shadows` (step 7, G-H2b): last, so its targets
        // follow the water's and the patchy fog's.
        if toggles.shadows && settings.options.world {
            self.add_shadows(&mut frame, &inputs.view);
        } else {
            self.shadows.set_alphas(&[]);
        }
        frame
    }

    /// `render_lightmap_shadows` (step 7, G-H2b): this view's casters
    /// (`shadows::caster_alphas`), their alphas shared with the apply
    /// material, and each drawn caster's stages right before
    /// self-illumination. False when nothing casts.
    pub fn add_shadows(&self, frame: &mut FrameDesc, view: &View) -> bool {
        use crate::app::model_preview::next::games::halo2::shadows::{caster_alphas, shadow_stages_at};
        let casters = self.shadows.casters();
        if casters.is_empty() {
            return false;
        }
        let alphas = caster_alphas(casters, view);
        self.shadows.set_alphas(&alphas);
        shadow_stages_at(frame, view, casters, &alphas, self.shadow_blur)
    }

    /// The receivers `view` draws (`dynamic_lights::receivers_in_view`);
    /// `None` when the level has none.
    pub fn receivers_in_view(&self, view: &View) -> Option<Vec<(u32, f32)>> {
        if self.receivers.is_empty() {
            return None;
        }
        let spheres: Vec<_> = self.lights.iter().map(H2DynamicLight::sphere).collect();
        Some(receivers_in_view(&spheres, &self.receivers, view))
    }

    /// `render_sky_submit_lens_flares` then `lens_flares_draw` (step 26,
    /// W9c): the reflections of the sky the view's fog draws, staged before
    /// the postprocess. `[inferred]` the game's sky (`Code_26`) is the view's
    /// `render_fog` sky when it draws.
    pub fn add_lens_flares(&self, frame: &mut FrameDesc, inputs: &H2FrameInputs, view_fog: &Halo2RenderFog) -> bool {
        use crate::app::model_preview::next::games::halo2::lens_flares::lens_flare_stage_at;
        let sky = view_fog.sky.filter(|_| view_fog.draw_sky);
        let instances: Vec<u32> = self.lens_flares.iter().filter(|(s, _)| *s == LIGHT_FLARE || Some(*s) == sky).map(|&(_, i)| i).collect();
        lens_flare_stage_at(frame, inputs.view, instances)
    }

    /// `render_weather` (step 19, W9b): the palette entries the view's
    /// clusters name, weighted (`weather_cluster_weights`), their systems'
    /// instances drawn by an `h2 weather` stage before the transparents. The
    /// visible clusters are the camera cluster's stored PVS row
    /// (`[deviation]`: the game walks collection 0's clusters, the portal
    /// walk's; the level view's walk does not reach the frame). With
    /// `plates`, the drawn entries' background plates (G-H2) get this view's
    /// values and an `h2 weather plates` stage right before the particles.
    pub fn add_weather(&self, frame: &mut FrameDesc, inputs: &H2FrameInputs, plates: bool) -> bool {
        use blam_sim::render::render_weather_halo2::weather_cluster_weights;
        use crate::app::model_preview::next::games::halo2::weather::weather_stage_at;
        use crate::app::model_preview::next::games::halo2::weather_plates::plates_stage_at;
        let Some(camera) = inputs.camera.filter(|_| !self.weather.is_empty() || !self.weather_plates.is_empty()) else {
            self.weather_shared.set(&[]);
            return false;
        };
        let mut visible = self.portals.pvs_row(camera).unwrap_or_default();
        if !visible.contains(&camera) {
            visible.insert(0, camera);
        }
        let weather_of = |c: ClusterReference| self.cluster_weather.get(&(c.bsp, c.cluster)).copied();
        let weights = weather_cluster_weights(&self.portals, camera, inputs.view.position, &visible, &weather_of);
        self.weather_shared.set(&weights);
        let instances: Vec<u32> = self.weather.iter().filter(|(palette, _)| weights.iter().any(|(p, _)| p == palette)).map(|&(_, i)| i).collect();
        let particles = weather_stage_at(frame, inputs.view, instances);
        if plates {
            let mut drawn = Vec::new();
            for (plate, instance) in self.weather_plates.iter().filter(|(plate, _)| weights.iter().any(|(p, _)| *p == plate.palette)) {
                match plate.update(&inputs.view, H2_Z_FAR) {
                    Ok(()) => drawn.push(*instance),
                    Err(why) => {
                        let mut last = self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if let Some((_, failed @ None)) = last.as_mut() {
                            *failed = Some(why);
                        }
                    }
                }
            }
            plates_stage_at(frame, inputs.view, drawn);
        }
        particles
    }

    /// The view's patchy fog: `render_fog`'s values with the planar fog's
    /// block folded in, and its tag's definition, when it draws.
    pub fn view_patchy(&self, view_fog: &Halo2RenderFog) -> Option<H2PatchyView> {
        let patchy = render_patchy_fog(view_fog, &self.fog);
        if !patchy_fog_draws(&patchy) {
            return None;
        }
        let definition = patchy.tag.as_ref().and_then(|tag| self.patchy_definitions.get(&tag.path.to_ascii_lowercase()))?;
        (definition.noise_images > 0).then(|| H2PatchyView { definition: Arc::clone(definition), fog: patchy, z_far: H2_Z_FAR })
    }

    /// `render_scene` steps 17, 24 and 25 around the sorted transparents:
    /// patchy fog (before them when its tag sorts behind transparents, else
    /// after) and the self-illumination bloom layer (render layer 17, when
    /// bloom is on: an alpha-only clear to 0, then the layer's passes).
    fn add_late_layers(&self, frame: &mut FrameDesc, inputs: &H2FrameInputs, view_fog: &Halo2RenderFog, settings: &H2ViewSettings, toggles: H2FrameToggles) {
        use crate::app::model_preview::next::games::halo2::screen::H2_SCREEN;
        use crate::app::model_preview::next::stages::TargetRef;
        let patchy = self.view_patchy(view_fog).filter(|_| toggles.fog && toggles.patchy && settings.options.world && self.counts.patchy_passes > 0).map(|mut view| {
            if let Some(density) = toggles.patchy_density {
                view.fog.density = density;
            }
            view
        });
        self.patchy.set_view(patchy.clone());
        let Some(transparent) = frame.stages.iter().position(|stage| stage.name == "h2 transparent") else { return };
        // Effect scenery's particles follow the transparents (the level
        // frame stages a frame copy and them when `options.particles`):
        // what comes after the transparents goes after them.
        let after = frame.stages.iter().position(|stage| stage.name == "particles").map_or(transparent + 1, |at| at + 1);
        let screen = |view: View, viewport: Option<[u32; 4]>| Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(self.screen_instance, 1.0)], objects: Vec::new() }), viewport }));
        let screen_stage = |name: &'static str, entry: EntryName, color: TargetRef, view| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![color], depth: None, inputs: Vec::new() },
            select: Select { tags: H2_SCREEN, pass: PassFilter::All },
            entry,
            order: DrawOrder::StateSorted,
            view,
            ..StageDesc::default()
        };
        if settings.options.bloom && self.selfibloomination && self.water_alpha_clear {
            use crate::app::model_preview::next::games::halo2::water::ALPHA_CLEAR;
            let layer = StageDesc {
                name: "h2 selfibloomination",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                select: Select { tags: crate::app::model_preview::next::games::halo2::level_frame::WORLD, pass: PassFilter::All },
                entry: entries::SELFIBLOOMINATION,
                order: DrawOrder::BackToFront,
                ..StageDesc::default()
            };
            frame.stages.insert(after, layer);
            frame.stages.insert(after, screen_stage("h2 selfibloomination clear", ALPHA_CLEAR, TargetRef::Ldr, screen(inputs.view, None)));
        }
        let Some(patchy) = patchy else { return };
        while frame.targets.len() < PATCHY_LAYERS_INDEX {
            frame.targets.push(TargetDesc { name: "unused", format: crate::app::model_preview::next::games::halo2::materials::H2_TARGET_FORMAT, size: Some([1, 1]) });
        }
        let (size, viewport) = layers_size(inputs.view.size);
        if frame.targets.len() == PATCHY_LAYERS_INDEX {
            frame.targets.push(TargetDesc { name: "patchy fog layers", format: crate::app::model_preview::next::games::halo2::materials::H2_TARGET_FORMAT, size: Some(size) });
        }
        let (layers_entry, composite_entry) = patchy_entries(patchy.definition.separate_layer_depths);
        let at = if patchy.definition.sort_behind_transparents { transparent } else { after };
        let layers_view = View { size: [viewport[2], viewport[3]], ..inputs.view };
        frame.stages.insert(at, screen_stage("h2 patchy fog", composite_entry, TargetRef::Ldr, screen(inputs.view, None)));
        frame.stages.insert(at, screen_stage("h2 patchy fog layers", layers_entry, PATCHY_LAYERS_TARGET, screen(layers_view, Some(viewport))));
    }

    /// The structure copies by planar fog implementation, from
    /// `visibility_collection_get_section_flags` (M `0x57C0A0`):
    ///
    /// - planar separate mode (`scenario_fog_compute_render_fog` M `0x586F70`:
    ///   mode 3, eye density and atmospheric-planar blend both 0, the fog's
    ///   `render only submerged geometry`, and the console global
    ///   `rasterizer_fog_planar_separate_enabled` = `byte_EB9FFA`, 1 in the
    ///   image's data and written by nothing but the console table entry
    ///   at `0xE897C4`): only sections whose cluster is in this fog
    ///   (visibility bit `0x400`, `structure_cluster_in_planar_fog` M
    ///   `0x4C30C0`) get `0x80`, drawn with implementation 2;
    /// - otherwise every section gets `0x80`; `0x100` (implementation 1) when
    ///   the eye is above the plane (eye density 0), the cluster is not in
    ///   this fog and the fog lacks `extend infinitely while visible`; else
    ///   implementation 0.
    pub fn planar_split(&self, fog: &Halo2RenderFog) -> [Vec<u32>; 3] {
        let tag = fog.planar.tag.as_ref();
        let planar = tag.and_then(|tag| self.fog.planar_palette.iter().flatten().find(|p| p.tag.path.eq_ignore_ascii_case(&tag.path)));
        let flags = PlanarFlags {
            separate: RASTERIZER_FOG_PLANAR_SEPARATE_ENABLED
                && fog.planar.eye_density <= 0.0
                && fog.planar.atmospheric_planar_blend <= 0.0
                && planar.is_some_and(|p| p.render_only_submerged_geometry),
            above: fog.planar.eye_density <= 0.0,
            extends: planar.is_some_and(|p| p.extend_infinitely_while_visible),
        };
        let mut out = [Vec::new(), Vec::new(), Vec::new()];
        for &(instance, bsp, cluster) in &self.structure_clusters {
            let inside = tag.is_some_and(|tag| cluster_in_planar_fog(&self.fog, bsp, cluster, &tag.path));
            if let Some(implementation) = flags.implementation(inside) {
                out[implementation].push(instance);
            }
        }
        out
    }
}

/// `decorator_visibility_gather` for `view`: the instances of every leaf
/// the octree's gather keeps (camera ± 40 wu, the frustum's planes turned
/// inward as `visible_cells` takes them, at most 256 leaves).
pub fn gather_decorators(octree: &blam_sim::decorators::decorators_halo2::Halo2Decorators, cells: &HashMap<u16, Vec<u32>>, view: &View) -> Vec<u32> {
    let planes: Vec<[f32; 4]> = view.frustum().iter().map(|p| [-p[0], -p[1], -p[2], -p[3]]).collect();
    octree.visible_cells(view.position, &planes).into_iter().flat_map(|(cell, _)| cells.get(&cell).into_iter().flatten().copied()).collect()
}

/// `rasterizer_fog_planar_separate_enabled` (`byte_EB9FFA`): 1 in the
/// image, a console global nothing else writes.
pub const RASTERIZER_FOG_PLANAR_SEPARATE_ENABLED: bool = true;

/// The view's planar fog state the section flags read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanarFlags {
    pub separate: bool,
    pub above: bool,
    pub extends: bool,
}

impl PlanarFlags {
    /// A section's implementation (`None`: no `0x80`, not drawn in layer
    /// 16) by whether its cluster is in this fog (see `planar_split`).
    pub fn implementation(self, inside: bool) -> Option<usize> {
        if self.separate {
            return inside.then_some(2);
        }
        Some(if self.above && !inside && !self.extends { 1 } else { 0 })
    }
}

/// `structure_cluster_in_planar_fog` (M `0x4C30C0`, 3-h2-carryover §2.2):
/// the cluster's `planar fog designator` is set and names the fog `path`
/// (bit 7 clear: a planar fog palette index; set: `fog planes[designator &
/// 0x7F]`'s palette index).
pub fn cluster_in_planar_fog(fog: &Halo2FogLevel, bsp: BspIndex, cluster: u16, path: &str) -> bool {
    let Some(b) = fog.bsp(bsp) else { return false };
    let Some(c) = b.clusters.get(usize::from(cluster)) else { return false };
    let designator = c.planar_fog_designator as u8;
    if designator == 0xFF {
        return false;
    }
    let palette = if designator & 0x80 != 0 {
        match b.fog_planes.get(usize::from(designator & 0x7F)).map(|plane| plane.planar_fog) {
            Some(index) if index >= 0 => index as usize,
            _ => return false,
        }
    } else {
        usize::from(designator)
    };
    fog.planar_palette.get(palette).and_then(Option::as_ref).is_some_and(|p| p.tag.path.eq_ignore_ascii_case(path))
}

/// A level's scene with Halo 2's game frame when it is a Halo 2 level
/// (module doc).
pub fn build_halo2_level_scene(level: &Level, source: &LevelSource, assembly: &Halo2LevelAssembly) -> LevelScene {
    build_halo2_level_scene_posed(level, source, assembly, true)
}

/// [`build_halo2_level_scene`], with the objects in their rest poses
/// (G-H2c) or, `rest_poses` off, in their default pose (the gate's
/// control).
pub fn build_halo2_level_scene_posed(level: &Level, source: &LevelSource, assembly: &Halo2LevelAssembly, rest_poses: bool) -> LevelScene {
    let mut scene = build_level_scene(level);
    if level.scenario.game == blam_tags::game::GameId::Halo2 {
        let part = compose_halo2(level, &mut scene, source, assembly, rest_poses);
        scene.halo2 = Some(part);
    }
    scene
}

/// A structure copy's section (W9d): the copy, its BSP and section, its
/// mesh.
struct StructureSource {
    copy: u32,
    bsp: BspIndex,
    kind: SectionKind,
    mesh: MeshId,
}

/// An object drawn (W9d): its index, instance, mesh, placement, its own
/// state and its model's light data.
struct ObjectRecord {
    object: usize,
    instance: u32,
    mesh: MeshId,
    transform: [f32; 12],
    state: Option<Arc<H2ObjectState>>,
    light: Arc<ModelLightData>,
}

/// An object's model as the dynamic lights read it (W9d): each drawn
/// batch's shader and index range, and the model's markers (rest pose, G-H2d).
struct ModelLightData {
    batches: Vec<(String, u32, u32)>,
    markers: Vec<crate::app::model_preview::data::RenderModelPreviewMarker>,
    /// The object preview's flares of the model (G-H2d) and the rest pose's skinning rows.
    flares: Vec<crate::app::model_preview::h2::lights::H2FlareAt>,
    rows: Option<Arc<[[f32; 4]]>>,
}

/// Builds materials, each (shader, use, mode, pass) once.
struct Materials {
    /// The planar fog pass's materials, implementations 0, 1 and 2.
    fog: [Option<MaterialId>; 3],
    resolver: H2LevelResolver,
    built: HashMap<(String, H2LevelUse, H2LightmapMode, usize), Option<MaterialId>>,
    failures: HashMap<String, usize>,
    instances: H2Instances,
    default_lightmap: MaterialTexture,
    /// Parts given a render layer 17 pass.
    bloom_parts: usize,
    /// The `LIGHT falloff` volume a light layer's pass binds (W9d), once
    /// read.
    light_falloff: Option<MaterialTexture>,
}

/// One mesh part per pass of `path`'s shader resolved for `level_use` in
/// `mode`, over `index_start..+index_count`: `(part, binds the lightmap)`.
struct PartRequest<'a> {
    path: &'a str,
    level_use: H2LevelUse,
    mode: H2LightmapMode,
    placement: H2Placement,
    index_start: u32,
    index_count: u32,
    sort: Option<SortPoint>,
}

impl Materials {
    fn parts(&mut self, materials: &mut Vec<MaterialEntry>, request: &PartRequest<'_>, notes: &mut Vec<String>) -> Vec<(MeshPart, bool)> {
        let shader = self.resolver.shader(request.path, request.level_use, request.mode);
        for note in &shader.notes {
            if !notes.contains(note) {
                notes.push(note.clone());
            }
        }
        let mut out = Vec::with_capacity(shader.passes.len());
        for (k, level_pass) in shader.passes.iter().enumerate() {
            let entry: Option<EntryName> = match (request.level_use, level_pass.layer) {
                (H2LevelUse::Sky, _) => Some(entries::SKY),
                // Render layer 14 (G-H2), then 12 (W9d).
                (H2LevelUse::Light { .. }, Dx9Layer::LightAlbedo) => Some(LIGHT_ALBEDO),
                (H2LevelUse::Light { .. }, _) => Some(LIGHT_DIFFUSE),
                // Template layer `bloom`: render layer 17.
                (_, Dx9Layer::Bloom) => Some(entries::SELFIBLOOMINATION),
                (_, layer) => layer_entry(layer, None),
            };
            let Some(entry) = entry else { continue };
            let key = (request.path.to_ascii_lowercase(), request.level_use, request.mode, k);
            let id = match self.built.get(&key) {
                Some(id) => *id,
                None => {
                    // A light layer binds `LIGHT falloff` to the attenuation
                    // volume (W9d); every other pass its own units.
                    let falloff: Vec<(&str, MaterialTexture)> = match (&self.light_falloff, request.level_use) {
                        (Some(texture), H2LevelUse::Light { .. }) => vec![("LIGHT falloff", texture.clone())],
                        _ => Vec::new(),
                    };
                    let built = H2LevelPassMaterial::with_externs(
                        level_pass,
                        entry,
                        shader.specular_brightness,
                        shader.sort_layer,
                        request.placement,
                        Arc::clone(&self.instances),
                        self.default_lightmap.clone(),
                        &falloff,
                        None,
                    );
                    let id = match built {
                        Ok(material) => {
                            materials.push(MaterialEntry { passes: Arc::new(material) });
                            Some(MaterialId(materials.len() as u32 - 1))
                        }
                        Err(why) => {
                            *self.failures.entry(why).or_default() += 1;
                            None
                        }
                    };
                    self.built.insert(key, id);
                    id
                }
            };
            let Some(material) = id else { continue };
            self.bloom_parts += usize::from(entry == entries::SELFIBLOOMINATION);
            let transparent = level_pass.layer == Dx9Layer::Transparent;
            out.push((
                MeshPart {
                    index_start: request.index_start,
                    index_count: request.index_count,
                    material,
                    kind: if transparent { PartKind::Transparent } else { PartKind::Opaque },
                    sort: if transparent { request.sort } else { None },
                },
                level_pass.lightmap_slot.is_some(),
            ));
        }
        out
    }
}

fn mode_index(mode: H2LightmapMode) -> usize {
    match mode {
        H2LightmapMode::PerPixel => 0,
        H2LightmapMode::PerVertex => 1,
        H2LightmapMode::Dynamic => 2,
        H2LightmapMode::Default => 3,
    }
}

/// Push `desc` as a layer mesh of `layer`, named in `out.meshes`.
fn push_mesh(out: &mut LevelScene, layer: u16, local: &mut u16, desc: MeshDesc) -> MeshId {
    out.scene.meshes.push(MeshEntry { desc });
    out.meshes.push(MeshOrigin { bsp: 0, mesh: *local, layer: Some(layer) });
    *local = local.saturating_add(1);
    MeshId(out.scene.meshes.len() as u32 - 1)
}

/// Push `instance` as a layer instance of `layer`, named in `out.origins`.
fn push_instance(out: &mut LevelScene, layer: u16, instance: Instance) -> u32 {
    let pick = instance.pick;
    out.scene.instances.push(instance);
    out.origins.push(InstanceOrigin::Layer { layer, pick });
    out.scene.instances.len() as u32 - 1
}

fn compose_halo2(level: &Level, out: &mut LevelScene, source: &LevelSource, assembly: &Halo2LevelAssembly, rest_poses: bool) -> Halo2Part {
    let mut timings = Timings::start();
    let mut notes: Vec<String> = assembly.warnings.clone();
    let mut counts = Halo2Counts::default();
    let tag_source = source.tag_source();
    let instances: H2Instances = Arc::new(OnceLock::new());
    let mut data: HashMap<u32, H2InstanceData> = HashMap::new();
    let mut materials = Materials {
        fog: [None; 3],
        resolver: H2LevelResolver::new(&tag_source),
        built: HashMap::new(),
        failures: HashMap::new(),
        instances: Arc::clone(&instances),
        default_lightmap: lightmap_texture(&tag_source, DEFAULT_LIGHTMAP, 0),
        bloom_parts: 0,
        light_falloff: None,
    };
    let mut scene_materials = std::mem::take(&mut out.scene.materials);

    // The planar fog pass (render layer 16, `fog_planar` implementations 0,
    // 1 and 2), its gradients images 0 and 1 (externs 14 and 15) and the
    // view's fog shared with it.
    let fog_view: H2FogShared = Arc::new(Mutex::new(H2FogView::default()));
    let gradients = [0, 1].map(|image| bitmap_texture(&tag_source, GRADIENTS, image, LINEAR_CLAMP));
    for (implementation, entry) in FOG_LAYER_ENTRIES.into_iter().enumerate() {
        let built = materials.resolver.fog_planar(implementation).and_then(|level_pass| {
            H2LevelPassMaterial::with_externs(
                &level_pass,
                entry,
                1.0,
                3,
                H2Placement::Instance,
                Arc::clone(&instances),
                materials.default_lightmap.clone(),
                &[("GLOBAL gradient separate", gradients[0].clone()), ("GLOBAL gradient product", gradients[1].clone())],
                Some(Arc::clone(&fog_view)),
            )
        });
        match built {
            Ok(material) => {
                scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                materials.fog[implementation] = Some(MaterialId(scene_materials.len() as u32 - 1));
            }
            Err(why) => notes.push(format!("planar fog implementation {implementation}: {why}")),
        }
    }
    let mut structure_clusters: Vec<(u32, BspIndex, u16)> = Vec::new();

    // 1. Structure: a copy of every cluster and placed instance.
    let originals = out.scene.instances.len();
    let mut listed: HashMap<u32, Vec<(BspIndex, u16)>> = HashMap::new();
    for (key, list) in &out.bucket_instances {
        for &i in list {
            listed.entry(i).or_default().push(*key);
        }
    }
    type StructureMeshes = HashMap<(BspIndex, u16, H2LightmapMode, Option<(u16, u16)>), Option<MeshId>>;
    let mut meshes: StructureMeshes = HashMap::new();
    let mut local_mesh = 0u16;
    let first_structure = out.scene.instances.len() as u32;
    // Each copy's section, for the dynamic lights' receivers (W9d).
    let mut structure_sources: Vec<StructureSource> = Vec::new();
    for i in 0..originals {
        let (bsp, kind) = match out.origins.get(i) {
            Some(InstanceOrigin::Cluster { bsp, cluster }) => (*bsp, SectionKind::Cluster(*cluster)),
            Some(InstanceOrigin::Instance { bsp, index }) => (*bsp, SectionKind::Instance(*index)),
            _ => continue,
        };
        let Some(loaded) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
        let Some(bsp_assembly) = assembly.bsp(bsp) else { continue };
        let draws: Vec<&SectionPartDraw> = bsp_assembly.draws.iter().filter(|d| d.kind == kind).collect();
        let Some(first) = draws.first() else { continue };
        let mode = H2LightmapMode::from_mode(first.lightmap_mode);
        let key = (bsp, first.mesh, mode, first.bucket);
        let mesh_id = match meshes.get(&key) {
            Some(id) => *id,
            None => {
                let id = structure_mesh(loaded, assembly, &draws, mode, &mut materials, &mut scene_materials, &mut counts, &mut notes)
                    .map(|desc| push_mesh(out, STRUCTURE_LAYER, &mut local_mesh, desc));
                counts.structure_meshes += usize::from(id.is_some());
                meshes.insert(key, id);
                id
            }
        };
        let Some(mesh) = mesh_id else { continue };
        let original = out.scene.instances[i].clone();
        let cluster = original.cluster;
        let copy = push_instance(out, STRUCTURE_LAYER, Instance { mesh, ..original });
        if let Some((bsp, cluster)) = cluster {
            structure_clusters.push((copy, bsp, cluster));
        }
        counts.structure_instances += 1;
        for key in listed.get(&(i as u32)).into_iter().flatten() {
            out.bucket_instances.entry(*key).or_default().push(copy);
        }
        structure_sources.push(StructureSource { copy, bsp, kind, mesh });
        // The section's page (`cluster/instance render info[i].bitmap index`).
        let page = lightmap_bitmap(loaded).zip(first.lightmap_image).filter(|_| mode == H2LightmapMode::PerPixel);
        let lightmap = page.map(|(path, image)| lightmap_texture(&tag_source, &path, usize::from(image)));
        data.insert(copy, H2InstanceData { lightmap, lighting: None, object: None, light: None });
    }
    let structure = first_structure..out.scene.instances.len() as u32;
    timings.step("halo2 structure (shaders resolved, passes translated)");

    // 2. Objects: each created object's model in its rest pose (G-H2c), lit by
    // its own record (H2-E's `object_lights`: the lightmap sample under it
    // through the level's `chocolate_mountain`), drawing layer 3's
    // implementation 2 (`lightmap_dynamic_*`, 1-h2-level §2.4).
    let first_object = out.scene.instances.len() as u32;
    // (mesh, functions, geometry id, light data, posed (G-H2c)).
    type ObjectModel = Option<(MeshId, Option<crate::app::model_preview::functions::ObjectFunctions>, u64, Arc<ModelLightData>, bool)>;
    // Why rest poses stayed default, per model (G-H2c).
    let mut pose_failures: HashMap<String, usize> = HashMap::new();
    let mut posed_objects: Vec<(u32, usize)> = Vec::new();
    // Each object drawn, for the dynamic lights (W9d).
    let mut object_records: Vec<ObjectRecord> = Vec::new();
    // Keyed by definition, variant and rest pose (G-H2c: the pose's key).
    let mut object_meshes: HashMap<(String, Option<String>, Option<String>), ObjectModel> = HashMap::new();
    // Each unit definition's initial weapon (`unit_add_initial_weapons`),
    // read once.
    let mut initial_weapons: HashMap<String, Option<Halo2UnitWeapon>> = HashMap::new();
    let mut object_failures: HashMap<String, usize> = HashMap::new();
    // Each definition's change colours (`objects.cpp`, W9b), read once.
    let mut change_definitions: HashMap<String, Option<Arc<Halo2ChangeColors>>> = HashMap::new();
    let mut change_provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let mut change_warnings = Vec::new();
    for (i, object) in level.objects.iter().enumerate() {
        let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
        let Some(definition) = placement.definition.as_ref().filter(|d| !d.path.is_empty()) else { continue };
        let Some(group) = object_group_tag(&definition.group) else { continue };
        // The pose the object rests in (G-H2c, `object_rest_pose_halo2`).
        let weapon = match placement.kind {
            ObjectType::Biped | ObjectType::Vehicle => initial_weapons
                .entry(definition.path.to_ascii_lowercase())
                .or_insert_with(|| halo2_initial_weapon(&mut change_provider, definition, &mut change_warnings))
                .clone(),
            _ => None,
        };
        let rest = halo2_placement_rest_pose(placement, object.device_position, weapon.as_ref()).filter(|_| rest_poses);
        // A vehicle at rest lays its overlays (G-H2f, `rest_pose::vehicle_rest_skinning`):
        // its suspensions read its own ground, so its model is its own.
        let vehicle = (matches!(placement.kind, ObjectType::Vehicle) && rest.is_some()).then(|| {
            let p = placement.position;
            VehicleRest { transform: placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one()), level }
        });
        let key = (
            definition.path.to_ascii_lowercase(),
            placement.variant.clone(),
            rest.as_ref().map(|rest| if vehicle.is_some() { format!("{}#{i}", rest.key()) } else { rest.key() }),
        );
        let model = match object_meshes.get(&key) {
            Some(model) => model.clone(),
            None => {
                let request = ModelRequest {
                    path: &definition.path,
                    extension: &definition.group,
                    group,
                    variant: placement.variant.as_deref(),
                    level_use: H2LevelUse::Object,
                    mode: H2LightmapMode::Dynamic,
                    placement: H2Placement::Instance,
                    rest: rest.as_ref(),
                    vehicle,
                };
                let model = match model_mesh(&tag_source, &source.definitions_root, &request, &mut materials, &mut scene_materials, &mut notes) {
                    Ok(built) => {
                        counts.object_parts += built.parts;
                        counts.object_models += 1;
                        let posed = match &built.pose {
                            Some(Ok(_)) => true,
                            Some(Err(why)) => {
                                *pose_failures.entry(why.split(':').next().unwrap_or_default().to_owned()).or_default() += 1;
                                false
                            }
                            None => false,
                        };
                        counts.posed_models += usize::from(posed);
                        Some((push_mesh(out, OBJECT_LAYER, &mut local_mesh, built.desc), built.functions, built.geometry_id, Arc::new(built.light), posed))
                    }
                    Err(why) => {
                        *object_failures.entry(why).or_default() += 1;
                        None
                    }
                };
                object_meshes.insert(key, model.clone());
                model
            }
        };
        let Some((mesh, functions, geometry_id, light_data, posed)) = model else { continue };
        counts.objects_posed += usize::from(posed);
        let p = placement.position;
        let cluster = level.collision.cluster_at(object.bsps, p).map(|c| (c.bsp, c.cluster));
        let transform = placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one());
        let instance = Instance {
            mesh,
            transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(i as u32),
        };
        let at = push_instance(out, OBJECT_LAYER, instance);
        if posed {
            posed_objects.push((at, i));
        }
        let lighting = assembly.object_lights.get(i).map(|light| light.lighting);
        let change = change_definitions
            .entry(definition.path.to_ascii_lowercase())
            .or_insert_with(|| halo2_change_colors_load(&mut change_provider, definition, &mut change_warnings).map(Arc::new))
            .clone()
            .map(|change| {
                let (mask, overrides) = placement_change_colors(placement.change_colors.as_ref());
                let variant = change.variant(placement.variant.as_deref());
                let chosen = choose_change_colors(&change, [p.x, p.y, p.z], variant, mask, &overrides);
                counts.object_change_colors += usize::from(!change.colors.is_empty());
                (change, chosen)
            });
        let state = (change.is_some() || functions.is_some()).then(|| Arc::new(H2ObjectState::new(change, functions, geometry_id)));
        counts.object_functions += usize::from(state.as_ref().is_some_and(|s| s.functions.is_some()));
        object_records.push(ObjectRecord { object: i, instance: at, mesh, transform, state: state.clone(), light: light_data });
        data.insert(at, H2InstanceData { lightmap: None, lighting, object: state, light: None });
        counts.objects += 1;
    }
    notes.extend(change_warnings.into_iter().map(|w| format!("change colours: {w}")));
    for (why, count) in &object_failures {
        notes.push(format!("{count} object models left out: {why}"));
    }
    for (why, count) in &pose_failures {
        notes.push(format!("{count} object models keep their default pose: {why}"));
    }
    let objects = first_object..out.scene.instances.len() as u32;
    timings.step("halo2 objects (models loaded, passes translated)");

    // Dynamic lights (W9d, `games::halo2::dynamic_lights`): the scenario's
    // light volumes and the objects' light attachments that shine, each
    // drawing its diffuse layer on the structure copies and objects its
    // sphere meets, through receiver instances the light stage names per
    // view (rig-tagged: the frame's cull never keeps one, so they are not
    // listed in the cluster buckets).
    let lights = place_dynamic_lights(level, source, &object_records, &mut counts, &mut notes);
    let mut receivers: Vec<H2LightReceiver> = Vec::new();
    let first_receiver = out.scene.instances.len() as u32;
    if !lights.is_empty() {
        use crate::app::model_preview::next::games::halo2::dynamic_lights::falloff_sampler;
        use crate::app::model_preview::next::games::halo2::materials::image_texture;
        use blam_sim::objects::object_attachments_halo2::HALO2_DISTANCE_ATTENUATION;
        match crate::app::model_preview::materials::decode_game_image(materials.resolver.reader(), HALO2_DISTANCE_ATTENUATION, crate::core::shader_translate::SamplerKind::Volume, 0) {
            Some(image) => materials.light_falloff = Some(image_texture(&image, crate::core::shader_interface::TextureKind::D3, falloff_sampler())),
            None => notes.push(format!("dynamic lights: {HALO2_DISTANCE_ATTENUATION} did not decode: the falloff reads its placeholder")),
        }
    }
    // Each (source mesh, contrast)'s light mesh, built once.
    let mut light_meshes: HashMap<(MeshId, u8), Option<MeshId>> = HashMap::new();
    for (light_index, light) in lights.iter().enumerate() {
        let draw_light = Some(light.draw_light());
        let contrast = light.definition.diffuse_contrast;
        let (center, radius) = (light.position, light.shine.radius);
        let mut reached = 0usize;
        for source_section in &structure_sources {
            let instance = out.scene.instances[source_section.copy as usize].clone();
            let bounds = out.scene.meshes[source_section.mesh.0 as usize].desc.bounds;
            if !light_reaches(center, radius, &bounds, &instance.transform) {
                continue;
            }
            let key = (source_section.mesh, contrast);
            let light_mesh = match light_meshes.get(&key) {
                Some(known) => *known,
                None => {
                    let built = structure_light_mesh(level, assembly, source_section, &out.scene.meshes[source_section.mesh.0 as usize].desc, contrast, &mut materials, &mut scene_materials, &mut notes)
                        .map(|desc| push_mesh(out, LIGHT_LAYER, &mut local_mesh, desc));
                    light_meshes.insert(key, built);
                    built
                }
            };
            let Some(light_mesh) = light_mesh else { continue };
            let sphere = out.scene.meshes[light_mesh.0 as usize].local_sphere().transformed(&instance.transform);
            let fade = instance.fade;
            let receiver = push_instance(out, LIGHT_LAYER, Instance { mesh: light_mesh, tags: LIGHT_RECEIVER, ..instance });
            receivers.push(H2LightReceiver { instance: receiver, light: light_index, sphere, fade });
            data.insert(receiver, H2InstanceData { light: draw_light, ..H2InstanceData::default() });
            reached += 1;
        }
        for record in &object_records {
            if light.ignores_object(record.object) {
                continue;
            }
            let bounds = out.scene.meshes[record.mesh.0 as usize].desc.bounds;
            if !light_reaches(center, radius, &bounds, &record.transform) {
                continue;
            }
            let key = (record.mesh, contrast);
            let light_mesh = match light_meshes.get(&key) {
                Some(known) => *known,
                None => {
                    let built = object_light_mesh(&record.light, &out.scene.meshes[record.mesh.0 as usize].desc, contrast, &mut materials, &mut scene_materials, &mut notes)
                        .map(|desc| push_mesh(out, LIGHT_LAYER, &mut local_mesh, desc));
                    light_meshes.insert(key, built);
                    built
                }
            };
            let Some(light_mesh) = light_mesh else { continue };
            let instance = out.scene.instances[record.instance as usize].clone();
            let sphere = out.scene.meshes[light_mesh.0 as usize].local_sphere().transformed(&instance.transform);
            let fade = instance.fade;
            let receiver = push_instance(out, LIGHT_LAYER, Instance { mesh: light_mesh, tags: LIGHT_RECEIVER, ..instance });
            receivers.push(H2LightReceiver { instance: receiver, light: light_index, sphere, fade });
            data.insert(receiver, H2InstanceData { light: draw_light, ..H2InstanceData::default() });
            reached += 1;
        }
        counts.light_receivers += reached;
        counts.lights_reaching += usize::from(reached > 0);
    }
    counts.dynamic_lights = lights.len();
    let light_receivers = first_receiver..out.scene.instances.len() as u32;
    timings.step("halo2 dynamic lights");

    // Decals: H2-E's meshes, each its own material (layer, bitmap, colour)
    // from the kit's decal blobs, in its cluster (a cluster in the PVS
    // creates its runtime decals, `structure_runtime_decals_update_for_pvs`).
    let kit_root = source.tags_root.parent().map(std::path::Path::to_path_buf);
    let library = kit_root.as_ref().map(|root| crate::core::dxbc::scan::cached(root));
    let first_decal = out.scene.instances.len() as u32;
    let mut decal_sources = Vec::new();
    if !assembly.decals.is_empty() {
        use crate::app::model_preview::next::games::halo2::decals::{DECAL_SAMPLER, H2DecalMaterial, decal_mesh};
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let mut warnings = Vec::new();
        let definitions = blam_sim::structures::structure_runtime_decals_halo2::halo2_decal_definitions_load(&mut provider, level, &mut warnings);
        notes.extend(warnings);
        let mut failures: HashMap<String, usize> = HashMap::new();
        for (index, decal) in assembly.decals.iter().enumerate() {
            let Some(library) = &library else { break };
            let Some(bitmap) = definitions.get(&decal.definition.path.to_ascii_lowercase()).and_then(|d| d.bitmap.as_ref()) else {
                *failures.entry("no bitmap".to_owned()).or_default() += 1;
                continue;
            };
            let texture = bitmap_texture(&tag_source, &bitmap.path, 0, DECAL_SAMPLER);
            let [r, g, b] = decal.color;
            match H2DecalMaterial::new(library, decal.layer, &texture, [r, g, b, 1.0]) {
                Ok(material) => {
                    scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                    let id = MaterialId(scene_materials.len() as u32 - 1);
                    let mesh = push_mesh(out, DECAL_LAYER, &mut local_mesh, decal_mesh(decal, id));
                    let instance = Instance {
                        mesh,
                        transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                        lighting: InstanceLighting::None,
                        cubemap: None,
                        fade: FadeRange::default(),
                        cluster: Some((decal.bsp, decal.cluster)),
                        tags: DrawableTags::DECAL,
                        pick: PickId::NONE,
                    };
                    push_instance(out, DECAL_LAYER, instance);
                    decal_sources.push(index);
                    counts.decals += 1;
                }
                Err(why) => *failures.entry(why).or_default() += 1,
            }
        }
        for (why, count) in failures {
            notes.push(format!("{count} decals left out: {why}"));
        }
    }
    let decals = first_decal..out.scene.instances.len() as u32;
    timings.step("halo2 decals");

    // Lightmap shadows (G-H2b, `games::halo2::shadows`): the casters, their
    // silhouettes' copies and their receivers, drawn per view by the shadow
    // stages alone (rig-tagged, listed in no cluster bucket).
    let near_fade = bitmap_texture(&tag_source, NEAR_FADE_MASK, 0, LINEAR_CLAMP);
    let shadow_inputs = ShadowInputs { structure: &structure_sources, objects: &object_records, library: library.as_deref(), near_fade };
    let (shadows, shadow_blur) = place_lightmap_shadows(level, source, assembly, out, &mut local_mesh, &mut materials, &mut scene_materials, &shadow_inputs, &mut counts, &mut notes);
    timings.step("halo2 lightmap shadows");

    // Decorators: each placement through its set's passes, in its group's
    // cluster (BSP: the level's first `[inferred: which BSP a group's
    // cluster indexes was not read; the game draws the current BSP's]`).
    let first_decorator = out.scene.instances.len() as u32;
    let mut decorator_cells: HashMap<u16, Vec<u32>> = HashMap::new();
    if let Some(decorators) = &assembly.decorators {
        use crate::app::model_preview::next::games::halo2::decorators::{H2DecoratorRows, decorator_drawables};
        let rows: H2DecoratorRows = Arc::new(OnceLock::new());
        let built = decorator_drawables(decorators, materials.resolver.reader(), &mut scene_materials, &rows, &mut notes);
        let meshes: Vec<MeshId> = built.meshes.into_iter().map(|desc| push_mesh(out, DECORATOR_LAYER, &mut local_mesh, desc)).collect();
        let mut own = HashMap::new();
        if let Some(bsp) = level.bsps.first().map(|b| b.index) {
            for placed in built.instances {
                let instance = Instance {
                    mesh: meshes[placed.mesh],
                    transform: placed.transform,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: Some((bsp, placed.cluster)),
                    tags: DrawableTags::DECORATOR,
                    pick: PickId::NONE,
                };
                let at = push_instance(out, DECORATOR_LAYER, instance);
                decorator_cells.entry(placed.cell).or_default().push(at);
                if let Some(placement_rows) = placed.rows {
                    own.insert(at, placement_rows);
                }
            }
        }
        let _ = rows.set(own);
        counts.decorator_placements = built.placements;
        counts.decorators_drawn = built.drawn;
        counts.decorator_materials = built.materials;
    }
    let decorators = first_decorator..out.scene.instances.len() as u32;
    counts.decorator_instances = decorators.len();
    timings.step("halo2 decorators");

    // Water: the first active BSP's drawn definition (`render_water` draws
    // the global structure BSP's), its grid one instance.
    let mut water_instance = None;
    // An alpha-only clear to 0 on the screen quad: `render_water`'s (render
    // layer 6 empty) and render layer 17's (`render_layer_begin` table
    // M `0xCC8F34`, row 17: flags 0x10, colour 0).
    let mut alpha_clear: Option<MaterialId> = None;
    match crate::app::model_preview::next::games::halo2::water::H2WaterAlphaClear::new() {
        Ok(clear) => {
            scene_materials.push(MaterialEntry { passes: Arc::new(clear) });
            alpha_clear = Some(MaterialId(scene_materials.len() as u32 - 1));
        }
        Err(why) => notes.push(format!("alpha clear: {why}")),
    }
    if let Some(water) = level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())) {
        use crate::app::model_preview::next::games::halo2::decorators::{H2TranslatedMaterial, TranslatedUse};
        use crate::app::model_preview::next::games::halo2::water::{reflection_texture, water_mesh, water_pass};
        let path = water.shader.as_ref().map(|s| s.path.clone()).unwrap_or_default();
        let built = water_pass(materials.resolver.reader(), &path).and_then(|(pass, reflection, cull)| {
            let replace: Vec<(u32, MaterialTexture)> = reflection.iter().map(|&slot| (slot, reflection_texture())).collect();
            let usage = TranslatedUse::Water { water: Box::new(water.clone()), z_far: H2_Z_FAR, cull };
            H2TranslatedMaterial::new(&pass, entries::WATER, 1, usage, &replace)
        });
        match built {
            Ok(material) => {
                scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                let id = MaterialId(scene_materials.len() as u32 - 1);
                let part = MeshPart { index_start: 0, index_count: 0, material: id, kind: PartKind::Opaque, sort: None };
                let mesh = push_mesh(out, WATER_LAYER, &mut local_mesh, water_mesh(&water, vec![part]));
                let instance = Instance {
                    mesh,
                    transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: None,
                    tags: DrawableTags::WATER,
                    pick: PickId::NONE,
                };
                water_instance = Some(push_instance(out, WATER_LAYER, instance));
                counts.water = 1;
                let edge_blend = assembly.shaders.iter().filter_map(|shader| shader.template.as_ref().map(|t| t.path.clone())).find(|template| crate::app::model_preview::next::games::halo2::water::template_has_water_edge_blend(materials.resolver.reader(), template));
                if let Some(template) = edge_blend {
                    notes.push(format!("water: {template} fills render layer 6 (water edge blend), drawn before the water in place of the alpha clear"));
                }
            }
            Err(why) => notes.push(format!("water {path}: {why}")),
        }
    }
    // Render layer 6 (`water edge blend`, drawn before `render_water`): a
    // copy of each cluster whose parts' shaders have that layer, drawing its
    // passes alone (they write the alpha the water's blend reads). Clusters
    // only: the layer's vertex shader has only the world classification.
    let mut water_edge = false;
    if water_instance.is_some() {
        use crate::app::model_preview::next::games::halo2::decorators::{DecoratorVertex, H2TranslatedMaterial, TranslatedUse, decorator_layout, fade_row};
        use crate::app::model_preview::next::games::halo2::water::{WATER_EDGE_BLEND, template_has_water_edge_blend, water_edge_blend_passes};
        let reader = materials.resolver.reader();
        let mut edge: HashMap<usize, Vec<MaterialId>> = HashMap::new();
        for (index, shader) in assembly.shaders.iter().enumerate() {
            let Some(template) = shader.template.as_ref() else { continue };
            if !template_has_water_edge_blend(reader, &template.path) {
                continue;
            }
            match water_edge_blend_passes(reader, &shader.tag.path) {
                Ok(passes) => {
                    let mut ids = Vec::new();
                    for pass in &passes {
                        // World positions through c0–c3: the decorator bank,
                        // unshifted (a cluster's transform is the identity).
                        let usage = TranslatedUse::Decorator { rigid: false, fade: fade_row(None), rows: Arc::new(OnceLock::new()) };
                        match H2TranslatedMaterial::new(pass, WATER_EDGE_BLEND, 3, usage, &[]) {
                            Ok(material) => {
                                scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                                ids.push(MaterialId(scene_materials.len() as u32 - 1));
                            }
                            Err(why) => notes.push(format!("water edge blend {}: {why}", shader.tag.path)),
                        }
                    }
                    if !ids.is_empty() {
                        edge.insert(index, ids);
                    }
                }
                Err(why) => notes.push(format!("water edge blend {}: {why}", shader.tag.path)),
            }
        }
        let mut edge_meshes: HashMap<(BspIndex, u16), Option<MeshId>> = HashMap::new();
        for i in 0..originals {
            let (bsp, cluster) = match out.origins.get(i) {
                Some(InstanceOrigin::Cluster { bsp, cluster }) => (*bsp, *cluster),
                _ => continue,
            };
            let Some(loaded) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
            let Some(bsp_assembly) = assembly.bsp(bsp) else { continue };
            let draws: Vec<&SectionPartDraw> = bsp_assembly
                .draws
                .iter()
                .filter(|d| d.kind == SectionKind::Cluster(cluster) && d.shader.is_some_and(|s| edge.contains_key(&(s as usize))))
                .collect();
            let Some(first) = draws.first() else { continue };
            let key = (bsp, first.mesh);
            let mesh_id = match edge_meshes.get(&key) {
                Some(id) => *id,
                None => {
                    let built = loaded.geometry.meshes.get(usize::from(first.mesh)).and_then(|mesh| {
                        let mut parts = Vec::new();
                        for draw in &draws {
                            let (Some(part), Some(ids)) = (mesh.parts.get(usize::from(draw.part)), draw.shader.and_then(|s| edge.get(&(s as usize)))) else { continue };
                            for &material in ids {
                                parts.push(MeshPart { index_start: part.index_start, index_count: part.index_count, material, kind: PartKind::Opaque, sort: None });
                            }
                        }
                        if parts.is_empty() {
                            return None;
                        }
                        let p3 = |v: &blam_tags::math::RealVector3d| [v.i, v.j, v.k];
                        let mut bytes = Vec::with_capacity(mesh.vertices.len() * crate::app::model_preview::next::games::halo2::decorators::DECORATOR_STRIDE as usize);
                        for v in &mesh.vertices {
                            DecoratorVertex {
                                position: [v.position.x, v.position.y, v.position.z],
                                normal: p3(&v.normal),
                                texcoord: [v.texcoord.x, v.texcoord.y],
                                tangent: p3(&v.tangent),
                                binormal: p3(&v.binormal),
                                ..DecoratorVertex::default()
                            }
                            .write(&mut bytes);
                        }
                        let bounds = Aabb::from_points(mesh.vertices.iter().map(|v| [v.position.x, v.position.y, v.position.z]));
                        Some(MeshDesc { layout: decorator_layout(), vertices: Arc::from(bytes), indices: Arc::from(mesh.indices.as_slice()), parts, streams: Vec::new(), bounds })
                    });
                    let id = built.map(|desc| push_mesh(out, WATER_LAYER, &mut local_mesh, desc));
                    edge_meshes.insert(key, id);
                    id
                }
            };
            let Some(mesh) = mesh_id else { continue };
            let original = out.scene.instances[i].clone();
            push_instance(out, WATER_LAYER, Instance { mesh, ..original });
            water_edge = true;
        }
    }
    timings.step("halo2 water");

    // 3. Skies.
    let mut skies = Vec::new();
    for (index, sky) in assembly.fog.skies.iter().enumerate() {
        let Some(sky) = sky else { continue };
        let Some(model) = sky.render_model.as_ref().filter(|m| !m.path.is_empty()) else { continue };
        // `sky_block_postprocess` (M `0x547340`).
        let (scale, movement) = if sky.fixed_in_worldspace {
            (1.0, 0.0)
        } else {
            (if sky.render_model_scale == 0.0 { 0.03 } else { sky.render_model_scale }, if sky.movement_scale == 0.0 { 1.0 } else { sky.movement_scale })
        };
        let placement = H2Placement::Sky { scale, rotation: sky.global_sky_rotation, movement };
        let request = ModelRequest {
            path: &model.path,
            extension: "render_model",
            group: *b"mode",
            variant: None,
            level_use: H2LevelUse::Sky,
            mode: H2LightmapMode::Default,
            placement,
            rest: None,
            vehicle: None,
        };
        match model_mesh(&tag_source, &source.definitions_root, &request, &mut materials, &mut scene_materials, &mut notes) {
            Ok(BuiltModel { desc, parts, .. }) => {
                let mesh = push_mesh(out, SKY_LAYER, &mut local_mesh, desc);
                let instance = Instance {
                    mesh,
                    transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: None,
                    tags: DrawableTags::SKY,
                    pick: PickId::NONE,
                };
                let at = push_instance(out, SKY_LAYER, instance);
                skies.push((index as u16, at));
                counts.skies += 1;
                counts.sky_parts += parts;
            }
            Err(why) => notes.push(format!("sky {}: {why}", model.path)),
        }
    }
    timings.step("halo2 skies (models loaded, passes translated)");

    // 4. The screen quad and H2-X's passes.
    let screens = kit_root
        .filter(|root| root.join("halo2_tag_test.exe").is_file())
        .and(library.as_ref())
        .map(|library| H2LevelScreens::new(library));
    let mut screen_materials = Vec::new();
    match &screens {
        Some(screens) => {
            notes.extend(screens.missing.iter().map(|why| format!("screen pass: {why}")));
            for material in &screens.materials {
                let passes: Arc<dyn MaterialPasses> = material.clone();
                scene_materials.push(MaterialEntry { passes });
                screen_materials.push(MaterialId(scene_materials.len() as u32 - 1));
            }
        }
        None => notes.push("no halo2_tag_test.exe beside the tags folder: no fog, bloom or gamma passes".to_owned()),
    }
    counts.screen_passes = screen_materials.len();
    // Patchy fog: every tag the fog can name (palette entries, skies, the
    // planar fogs' blocks), and the four passes sharing the view's state.
    let patchy = Arc::new(H2PatchyShared::default());
    let mut patchy_definitions: HashMap<String, Arc<PatchyFogDefinition>> = HashMap::new();
    {
        let fog = &assembly.fog;
        let mut tags: Vec<blam_sim::tag_files::TagRef> = fog.palette.iter().filter_map(|entry| entry.patchy.tag.clone()).collect();
        tags.extend(fog.skies.iter().flatten().filter_map(|sky| sky.patchy.as_ref().and_then(|p| p.tag.clone())));
        tags.extend(fog.planar_palette.iter().flatten().filter_map(|planar| planar.patchy.as_ref().and_then(|(p, _)| p.tag.clone())));
        if !tags.is_empty() {
            let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
            for tag in tags {
                let key = tag.path.to_ascii_lowercase();
                if patchy_definitions.contains_key(&key) {
                    continue;
                }
                match halo2_patchy_fog_load(&mut provider, &tag) {
                    Ok(definition) => {
                        patchy_definitions.insert(key, Arc::new(definition));
                    }
                    Err(why) => notes.push(why),
                }
            }
            if let Some(library) = &library {
                let (built, missing) = patchy_materials(library, &patchy, &tag_source);
                notes.extend(missing.iter().map(|why| format!("patchy fog pass: {why}")));
                counts.patchy_passes = built.len();
                for material in built {
                    let passes: Arc<dyn MaterialPasses> = material;
                    scene_materials.push(MaterialEntry { passes });
                    screen_materials.push(MaterialId(scene_materials.len() as u32 - 1));
                }
            }
        }
    }
    counts.patchy_definitions = patchy_definitions.len();
    screen_materials.extend(alpha_clear);
    let quad = push_mesh(out, SCREEN_LAYER, &mut local_mesh, screen_quad(&screen_materials));
    let screen = push_instance(out, SCREEN_LAYER, screen_instance(quad));
    timings.step("halo2 screen passes");

    for (why, count) in &materials.failures {
        notes.push(format!("{count} level passes left out: {why}"));
    }
    counts.materials = scene_materials.len();
    counts.bloom_parts = materials.bloom_parts;
    out.scene.materials = scene_materials;

    // Effect scenery (W11): every created object's attached effects that
    // start at rest (Halo 2 has no effect scenery group: scenery carries
    // them), run to the still, each part in its object's cluster. No depth
    // copy in Halo 2's frame: no soft fade. Frame distortion
    // (`effect_shader_alphablend_distortion`, W3) reads the frame copy the
    // level frame makes before the particles ([`FRAME_COPY_TARGET`],
    // `H2LevelOptions::particles`).
    let (effects, effect_counts, effect_feeds) = {
        use crate::app::model_preview::next::effects::layer::EffectsLayer;
        use crate::app::model_preview::next::effects::scenery::{EffectSceneryLoader, name_layer_origins, object_cluster, place_in_cluster};
        use crate::app::model_preview::next::effects::systems::{STILL_TIME, default_probe_lighting};
        use crate::app::model_preview::next::games::halo2::materials::FRAME_COPY_TARGET;
        let mut loader = EffectSceneryLoader::new(&tag_source, source.game);
        let mut sets = loader.sets(level, STILL_TIME, None);
        notes.extend(loader.notes.iter().map(|n| format!("effect scenery: {n}")));
        let clusters: Vec<Option<(u8, u16)>> = sets.iter().map(|set| object_cluster(level, set.object)).collect();
        for set in &mut sets {
            set.lighting = default_probe_lighting();
        }
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let view = starting_camera(&out.scene).view([1280, 720]);
        let layer = EffectsLayer::attach_reading(sets, &mut out.scene, &view, None, Some(FRAME_COPY_TARGET));
        for (set, cluster) in clusters.iter().enumerate() {
            place_in_cluster(&mut out.scene, layer.instances_of(set), *cluster);
        }
        let effects = first_instance..out.scene.instances.len() as u32;
        name_layer_origins(out, EFFECT_LAYER, effects.clone(), first_mesh);
        notes.extend(layer.notes.iter().map(|n| format!("effect scenery: {n}")));
        notes.push(format!("effect scenery: {:?}", layer.counts));
        (effects, layer.counts, layer.feeds)
    };
    timings.step("halo2 effect scenery");

    // Weather (W9b): every palette entry a cluster names, its tag's particle
    // systems each a material over the kit's weather blobs and a
    // placeholder instance the `h2 weather` stage draws alone.
    let weather_shared = Arc::new(crate::app::model_preview::next::games::halo2::weather::H2WeatherShared::default());
    let mut weather = Vec::new();
    let mut weather_plates = Vec::new();
    let mut cluster_weather: HashMap<(BspIndex, u16), usize> = HashMap::new();
    {
        use blam_sim::render::render_weather_halo2::{halo2_cluster_weather, halo2_weather_system_load, weather_field};
        use crate::app::model_preview::next::games::halo2::screen::H2_SCREEN;
        use crate::app::model_preview::next::games::halo2::weather::H2WeatherMaterial;
        let mut palette: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for b in &level.bsps {
            for c in 0..b.structure.clusters.len() as u16 {
                let entry = halo2_cluster_weather(level, b.index, c).filter(|&i| level.scenario.weather_palette.get(i).is_some_and(|r| !r.path.is_empty()));
                if let Some(entry) = entry {
                    cluster_weather.insert((b.index, c), entry);
                    palette.insert(entry);
                }
            }
        }
        counts.weather_entries = palette.len();
        if !palette.is_empty() {
            let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
            for entry in palette {
                let reference = &level.scenario.weather_palette[entry];
                let system = match halo2_weather_system_load(&mut provider, reference) {
                    Ok(system) => system,
                    Err(why) => {
                        notes.push(why);
                        continue;
                    }
                };
                let Some(library) = &library else {
                    notes.push("weather: no kit executables, no weather blobs".to_owned());
                    break;
                };
                // The background plates (G-H2): one screen quad each, drawn
                // by the plates' stage alone.
                for (k, plate) in system.background_plates.iter().enumerate() {
                    use crate::app::model_preview::next::games::halo2::weather_plates::H2WeatherPlate;
                    match H2WeatherPlate::new(library, &tag_source, entry, plate.clone()) {
                        Ok(built) => {
                            let passes: Arc<dyn MaterialPasses> = built.material.clone();
                            out.scene.materials.push(MaterialEntry { passes });
                            let id = MaterialId(out.scene.materials.len() as u32 - 1);
                            let mesh = push_mesh(out, WEATHER_LAYER, &mut local_mesh, screen_quad(&[id]));
                            let instance = push_instance(out, WEATHER_LAYER, screen_instance(mesh));
                            weather_plates.push((built, instance));
                            counts.weather_plates += 1;
                        }
                        Err(why) => notes.push(format!("weather {} plate {k}: {why}", reference.path)),
                    }
                }
                for (k, particles) in system.systems.iter().enumerate() {
                    let field: Arc<[_]> = Arc::from(weather_field(&system, particles, 0x5EED_0000 ^ ((entry as u32) << 8) ^ (k as u32)));
                    match H2WeatherMaterial::new(library, &tag_source, entry, particles.clone(), field, system.fade_radius, Arc::clone(&weather_shared)) {
                        Ok(material) => {
                            let capacity = material.capacity();
                            out.scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                            let id = MaterialId(out.scene.materials.len() as u32 - 1);
                            let mut mesh = crate::app::model_preview::next::effects::layer::placeholder_mesh(capacity, id, [0.0; 3], Aabb { min: [-1.0e6; 3], max: [1.0e6; 3] });
                            for part in &mut mesh.parts {
                                part.kind = PartKind::Opaque;
                                part.sort = None;
                            }
                            let mesh = push_mesh(out, WEATHER_LAYER, &mut local_mesh, mesh);
                            let instance = Instance {
                                mesh,
                                transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                                lighting: InstanceLighting::None,
                                cubemap: None,
                                fade: FadeRange::default(),
                                cluster: None,
                                tags: H2_SCREEN,
                                pick: PickId::NONE,
                            };
                            weather.push((entry, push_instance(out, WEATHER_LAYER, instance)));
                            counts.weather_systems += 1;
                        }
                        Err(why) => notes.push(format!("weather {} system {k}: {why}", reference.path)),
                    }
                }
            }
        }
    }
    timings.step("halo2 weather");

    // Lens flares (W9c): each scenario sky's lights with a flare, one
    // material and placeholder instance per reflection (each sprite sets its
    // own pixel constants), drawn by the `h2 lens flares` stage for the
    // view's sky.
    let mut lens_flares: Vec<(u16, u32)> = Vec::new();
    let mut light_flares: Vec<(usize, u32)> = Vec::new();
    let mut object_flare_sources: Vec<H2ObjectFlare> = Vec::new();
    let mut object_flare_instances: Vec<(usize, u32)> = Vec::new();
    {
        use blam_sim::render::render_lens_flares_halo2::{LensFlareDefinition, halo2_lens_flare_load, read_sky_lens_flares};
        use blam_sim::tag_files::TagProvider as _;
        use crate::app::model_preview::next::games::halo2::lens_flares::{H2LensFlareMaterial, SPRITE_CORNERS};
        use crate::app::model_preview::next::games::halo2::screen::H2_SCREEN;
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let mut definitions: HashMap<String, Option<Arc<LensFlareDefinition>>> = HashMap::new();
        // One reflection's material, its placeholder sprite mesh (the
        // stage sets the corners) and its instance, for a sky's flare and a
        // light's alike.
        fn flare_instance(out: &mut LevelScene, local_mesh: &mut u16, material: H2LensFlareMaterial) -> u32 {
            out.scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let id = MaterialId(out.scene.materials.len() as u32 - 1);
            let mut mesh = crate::app::model_preview::next::effects::layer::placeholder_mesh(SPRITE_CORNERS as u32, id, [0.0; 3], Aabb { min: [-1.0e6; 3], max: [1.0e6; 3] });
            for part in &mut mesh.parts {
                part.kind = PartKind::Opaque;
                part.sort = None;
            }
            let mesh = push_mesh(out, LENS_FLARE_LAYER, local_mesh, mesh);
            let instance = Instance {
                mesh,
                transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: H2_SCREEN,
                pick: PickId::NONE,
            };
            push_instance(out, LENS_FLARE_LAYER, instance)
        }
        for (index, sky) in assembly.fog.skies.iter().enumerate() {
            let Some(sky) = sky else { continue };
            let flares = match provider.read_tag("sky", &sky.tag.path) {
                Ok(tag) => read_sky_lens_flares(&tag.root()),
                Err(why) => {
                    notes.push(format!("lens flares: sky {}: {why}", sky.tag.path));
                    continue;
                }
            };
            counts.lens_flare_lights += flares.len();
            for flare in flares {
                let key = flare.flare.path.to_ascii_lowercase();
                let definition = definitions
                    .entry(key)
                    .or_insert_with(|| match halo2_lens_flare_load(&mut provider, &flare.flare) {
                        Ok(d) => Some(Arc::new(d)),
                        Err(why) => {
                            notes.push(why);
                            None
                        }
                    })
                    .clone();
                let Some(definition) = definition else { continue };
                let Some(library) = &library else {
                    notes.push("lens flares: no kit executables, no lens flare blob".to_owned());
                    break;
                };
                for reflection in 0..definition.reflections.len() {
                    match H2LensFlareMaterial::new(library, &tag_source, flare.clone(), sky.global_sky_rotation, Arc::clone(&definition), reflection) {
                        Ok(material) => {
                            lens_flares.push((index as u16, flare_instance(out, &mut local_mesh, material)));
                            counts.lens_flare_reflections += 1;
                        }
                        Err(why) => notes.push(format!("lens flare: {why}")),
                    }
                }
            }
        }
        // The scenario's lights with a flare (`light_submit_lens_flares`,
        // M 0x8EC8C0), fixed in the world, drawn whatever sky the view's
        // fog draws (G-FL).
        let mut warnings = Vec::new();
        let scenario_lights = blam_sim::render::render_lens_flares_halo2::scenario_light_lens_flares(level, &mut provider, &mut warnings);
        notes.extend(warnings.into_iter().take(8).map(|w| format!("lens flares: {w}")));
        counts.lens_flare_lights += scenario_lights.len();
        counts.lens_flare_scenario_lights = scenario_lights.len();
        for light in scenario_lights {
            let key = light.submit.flare.path.to_ascii_lowercase();
            let definition = definitions
                .entry(key)
                .or_insert_with(|| match halo2_lens_flare_load(&mut provider, &light.submit.flare) {
                    Ok(d) => Some(Arc::new(d)),
                    Err(why) => {
                        notes.push(why);
                        None
                    }
                })
                .clone();
            let Some(definition) = definition else { continue };
            let Some(library) = &library else {
                notes.push("lens flares: no kit executables, no lens flare blob".to_owned());
                break;
            };
            for reflection in 0..definition.reflections.len() {
                match H2LensFlareMaterial::new_light(library, &tag_source, light.submit.clone(), Arc::clone(&definition), reflection) {
                    Ok(material) => {
                        let at = flare_instance(out, &mut local_mesh, material);
                        lens_flares.push((LIGHT_FLARE, at));
                        light_flares.push((light.light, at));
                        counts.lens_flare_reflections += 1;
                        counts.lens_flare_light_reflections += 1;
                    }
                    Err(why) => notes.push(format!("lens flare: {why}")),
                }
            }
        }
        // Objects' flares at rest (G-H2d, `games::halo2::objects`): their
        // `lens_flare` attachments (`render_submit.cpp` S 0x8208A0), their
        // lights' (`light_submit_lens_flares` S 0x9F7E00) and their effects'
        // `lens_flare` parts, at the rest pose's markers; fixed in the world.
        if let Some(library) = &library {
            for record in &object_records {
                for flare in object_flares(record.object, &record.light.flares, record.light.rows.as_deref(), &record.transform, record.state.as_deref()) {
                    let definition = definitions
                        .entry(flare.submit.flare.path.to_ascii_lowercase())
                        .or_insert_with(|| match halo2_lens_flare_load(&mut provider, &flare.submit.flare) {
                            Ok(d) => Some(Arc::new(d)),
                            Err(why) => {
                                notes.push(format!("object flares: {why}"));
                                None
                            }
                        })
                        .clone();
                    let Some(definition) = definition else { continue };
                    let source = object_flare_sources.len();
                    for reflection in 0..definition.reflections.len() {
                        match H2LensFlareMaterial::new_light(library, &tag_source, flare.submit.clone(), Arc::clone(&definition), reflection) {
                            Ok(material) => {
                                let at = flare_instance(out, &mut local_mesh, material);
                                lens_flares.push((LIGHT_FLARE, at));
                                object_flare_instances.push((source, at));
                                counts.lens_flare_reflections += 1;
                                counts.lens_flare_object_reflections += 1;
                            }
                            Err(why) => notes.push(format!("object flare: {why}")),
                        }
                    }
                    counts.lens_flare_objects += 1;
                    object_flare_sources.push(flare);
                }
            }
        }
    }
    counts.materials = out.scene.materials.len();
    timings.step("halo2 lens flares");
    let _ = instances.set(data);
    let default_inputs = H2FrameInputs { view: starting_camera(&out.scene).view([1280, 720]), camera: None, all_clusters: true };
    Halo2Part {
        fog: assembly.fog.clone(),
        screens,
        screen_instance: screen,
        skies,
        structure,
        objects,
        posed_objects,
        decals,
        decal_sources,
        decorators,
        water: water_instance,
        water_alpha_clear: alpha_clear.is_some(),
        water_edge,
        patchy,
        patchy_definitions,
        selfibloomination: counts.bloom_parts > 0,
        effects,
        effect_counts,
        effect_feeds,
        weather,
        cluster_weather,
        weather_shared,
        weather_plates,
        portals: Arc::new(level.portals.clone()),
        lens_flares,
        light_flares,
        object_flare_sources,
        object_flares: object_flare_instances,
        lights,
        light_receivers,
        receivers,
        shadows,
        shadow_blur,
        water_definition: level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())).filter(|_| water_instance.is_some()),
        decorator_octree: assembly.decorators.clone().filter(|_| !decorator_cells.is_empty()),
        decorator_cells,
        structure_clusters,
        fog_view,
        instances,
        z_target: z_target_stage(FREE_CAMERA_NEAR, H2_Z_FAR, FREE_CAMERA_NEAR),
        inputs: Mutex::new(None),
        default_inputs,
        last: Mutex::new(None),
        counts,
        notes,
        layers: LAYERS.to_vec(),
        timings: timings.done(),
    }
}

/// The lightmap tag's `bitmap group` of `bsp`, when it is Halo 2's.
fn lightmap_bitmap(bsp: &blam_sim::scenario::scenario_zone_state::LoadedBsp) -> Option<String> {
    match &bsp.lightmap.as_ref()?.kind {
        LightmapKind::Halo2 { bitmaps, .. } if !bitmaps.path.is_empty() => Some(bitmaps.path.clone()),
        _ => None,
    }
}

/// One section's mesh: its vertices (with its bucket's when it is a
/// per-vertex instance) and a part per pass of each drawn part's shader.
#[allow(clippy::too_many_arguments)]
fn structure_mesh(
    loaded: &blam_sim::scenario::scenario_zone_state::LoadedBsp,
    assembly: &Halo2LevelAssembly,
    draws: &[&SectionPartDraw],
    mode: H2LightmapMode,
    materials: &mut Materials,
    scene_materials: &mut Vec<MaterialEntry>,
    counts: &mut Halo2Counts,
    notes: &mut Vec<String>,
) -> Option<MeshDesc> {
    let first = draws.first()?;
    let mesh = loaded.geometry.meshes.get(usize::from(first.mesh))?;
    let bucket = first.bucket.filter(|_| mode == H2LightmapMode::PerVertex).and_then(|(index, offset)| {
        let block = loaded.lightmap.as_ref()?.per_vertex.get(usize::from(index))?;
        Some((block, usize::from(offset)))
    });
    let mut parts = Vec::new();
    for draw in draws {
        let Some(shader) = draw.shader.and_then(|s| assembly.shaders.get(s as usize)) else { continue };
        let Some(part) = mesh.parts.get(usize::from(draw.part)) else { continue };
        let request = PartRequest {
            path: &shader.tag.path,
            level_use: H2LevelUse::Structure,
            mode,
            placement: H2Placement::Instance,
            index_start: part.index_start,
            index_count: part.index_count,
            sort: part.sort.map(|s| SortPoint { position: [s.position.x, s.position.y, s.position.z] }),
        };
        for (mesh_part, lightmap) in materials.parts(scene_materials, &request, notes) {
            counts.parts_by_mode[mode_index(mode)] += 1;
            counts.lightmap_parts += usize::from(lightmap);
            parts.push(mesh_part);
        }
        // Layer 16: a section drawn on list 0 (a shader with an opaque
        // layer) gets the planar fog pass over its parts; which
        // implementation draws is the view's (`Halo2Part::frame`).
        if shader.opaque_layers() {
            for material in materials.fog.into_iter().flatten() {
                parts.push(MeshPart { index_start: part.index_start, index_count: part.index_count, material, kind: PartKind::Opaque, sort: None });
                counts.fog_parts += 1;
            }
        }
    }
    if parts.is_empty() {
        return None;
    }
    let bounds = Aabb::from_points(mesh.vertices.iter().map(|v| [v.position.x, v.position.y, v.position.z]));
    Some(MeshDesc {
        layout: h2_level_layout(),
        vertices: Arc::from(structure_vertex_bytes(mesh, bucket)),
        indices: Arc::from(mesh.indices.as_slice()),
        parts,
        streams: Vec::new(),
        bounds,
    })
}

/// The level's dynamic lights (W9d, `games::halo2::dynamic_lights`): the
/// scenario's light volumes (`light_new_from_scenario`, value 1) and each
/// drawn object's `light` attachments (`sub_8EB720`, valued by the
/// attachment's function at rest, at its marker in the model's rest
/// pose), kept when they draw (`sub_6BBFE0`: on, not first-person only, in a
/// cluster) and are spheres (frustum lights are counted and left out).
/// `no illumination` lights draw nothing `[inferred: the flag's own text;
/// a flare still creates the datum]`.
fn place_dynamic_lights(level: &Level, source: &LevelSource, records: &[ObjectRecord], counts: &mut Halo2Counts, notes: &mut Vec<String>) -> Vec<H2DynamicLight> {
    use blam_sim::objects::object_attachments_halo2::{
        Halo2LightDefinition, Halo2LightSource, Halo2LightType, halo2_light_load, halo2_object_attachments, halo2_scenario_lights, light_flags,
    };
    use blam_sim::tag_files::{TagProvider, TagRef};
    use crate::app::model_preview::next::games::halo2::dynamic_lights::{attachment_marker, attachment_value};
    use crate::app::model_preview::next::scene::bounds::{normalize, transform_point, transform_vector};
    if level.scenario.light_volumes.is_empty() && records.is_empty() {
        return Vec::new();
    }
    let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let mut warnings = Vec::new();
    let mut known: HashMap<String, Option<Arc<Halo2LightDefinition>>> = HashMap::new();
    /// `tag`'s definition, read once.
    fn definition_of(
        known: &mut HashMap<String, Option<Arc<Halo2LightDefinition>>>,
        tag: &TagRef,
        provider: &mut dyn TagProvider,
        warnings: &mut Vec<String>,
    ) -> Option<Arc<Halo2LightDefinition>> {
        known.entry(tag.path.to_ascii_lowercase()).or_insert_with(|| halo2_light_load(provider, tag, warnings).map(Arc::new)).clone()
    }
    let draws = |d: &Halo2LightDefinition| !d.has(light_flags::NO_ILLUMINATION) && !d.has(light_flags::ONLY_FIRST_PERSON);
    let mut out = Vec::new();
    for placed in halo2_scenario_lights(level) {
        let Some(definition) = definition_of(&mut known, &placed.tag, &mut provider, &mut warnings) else { continue };
        if !definition.scenario_light_created(false) || !draws(&definition) {
            continue;
        }
        if definition.kind != Halo2LightType::Sphere {
            counts.frustum_lights += 1;
            continue;
        }
        let Some(shine) = definition.shine(1.0) else { continue };
        let Some(cluster) = level.collision.cluster_at(level.active, point3d(placed.position)) else {
            counts.lights_outside += 1;
            continue;
        };
        out.push(H2DynamicLight {
            source: Halo2LightSource::Scenario(placed.index),
            definition,
            position: placed.position,
            forward: placed.forward,
            value: 1.0,
            shine,
            cluster: (cluster.bsp, cluster.cluster),
        });
    }
    let attachments = if records.is_empty() { Vec::new() } else { halo2_object_attachments(level, &mut provider, &mut warnings) };
    for record in records {
        let Some(list) = attachments.get(record.object) else { continue };
        for (index, attachment) in list.iter().enumerate() {
            if attachment.tag.group != "light" {
                continue;
            }
            let Some(definition) = definition_of(&mut known, &attachment.tag, &mut provider, &mut warnings) else { continue };
            if definition.object_light_created() != Some(true) || !draws(&definition) {
                continue;
            }
            if definition.kind != Halo2LightType::Sphere {
                counts.frustum_lights += 1;
                continue;
            }
            let Some((at, axis)) = attachment_marker(&record.light.markers, &attachment.marker) else { continue };
            let name = attachment.primary_scale.as_deref();
            let values = match (&record.state, name) {
                (Some(state), Some(name)) => state.values(0.0, &[name]),
                _ => None,
            };
            let value = attachment_value(name, values.as_deref());
            let Some(shine) = definition.shine(value) else {
                counts.lights_out += 1;
                continue;
            };
            let position = transform_point(&record.transform, at);
            let Some(cluster) = level.collision.cluster_at(level.active, point3d(position)) else {
                counts.lights_outside += 1;
                continue;
            };
            out.push(H2DynamicLight {
                source: Halo2LightSource::Object { object: record.object, attachment: index },
                definition,
                position,
                forward: normalize(transform_vector(&record.transform, axis)),
                value,
                shine,
                cluster: (cluster.bsp, cluster.cluster),
            });
        }
    }
    notes.extend(warnings.into_iter().map(|w| format!("dynamic lights: {w}")));
    out
}

/// A structure copy's light mesh for `contrast` (W9d): its section's parts
/// (those on list 0) through their shaders' diffuse light layer, over the
/// copy's own vertices and indices.
#[allow(clippy::too_many_arguments)]
fn structure_light_mesh(
    level: &Level,
    assembly: &Halo2LevelAssembly,
    section: &StructureSource,
    source: &MeshDesc,
    contrast: u8,
    materials: &mut Materials,
    scene_materials: &mut Vec<MaterialEntry>,
    notes: &mut Vec<String>,
) -> Option<MeshDesc> {
    let loaded = level.bsps.iter().find(|b| b.index == section.bsp)?;
    let bsp_assembly = assembly.bsp(section.bsp)?;
    let draws: Vec<&SectionPartDraw> = bsp_assembly.draws.iter().filter(|d| d.kind == section.kind).collect();
    let mesh = loaded.geometry.meshes.get(usize::from(draws.first()?.mesh))?;
    let mut parts = Vec::new();
    for draw in &draws {
        let Some(shader) = draw.shader.and_then(|s| assembly.shaders.get(s as usize)).filter(|s| s.opaque_layers()) else { continue };
        let Some(part) = mesh.parts.get(usize::from(draw.part)) else { continue };
        let request = PartRequest {
            path: &shader.tag.path,
            level_use: H2LevelUse::Light { contrast },
            mode: H2LightmapMode::Default,
            placement: H2Placement::Instance,
            index_start: part.index_start,
            index_count: part.index_count,
            sort: None,
        };
        parts.extend(materials.parts(scene_materials, &request, notes).into_iter().map(|(part, _)| part));
    }
    light_mesh_over(source, parts)
}

/// An object model's light mesh for `contrast` (W9d): each drawn batch
/// through its shader's diffuse light layer, over the model's vertices.
fn object_light_mesh(model: &ModelLightData, source: &MeshDesc, contrast: u8, materials: &mut Materials, scene_materials: &mut Vec<MaterialEntry>, notes: &mut Vec<String>) -> Option<MeshDesc> {
    let mut parts = Vec::new();
    for (path, index_start, index_count) in &model.batches {
        let request = PartRequest {
            path: path.as_str(),
            level_use: H2LevelUse::Light { contrast },
            mode: H2LightmapMode::Dynamic,
            placement: H2Placement::Instance,
            index_start: *index_start,
            index_count: *index_count,
            sort: None,
        };
        parts.extend(materials.parts(scene_materials, &request, notes).into_iter().map(|(part, _)| part));
    }
    light_mesh_over(source, parts)
}

/// `parts` over `source`'s vertices and indices (shared), its bounds; `None`
/// for no part (no shader has a light layer that builds).
fn light_mesh_over(source: &MeshDesc, parts: Vec<MeshPart>) -> Option<MeshDesc> {
    let parts: Vec<MeshPart> = parts.into_iter().filter(|part| part.kind == PartKind::Opaque).collect();
    (!parts.is_empty()).then(|| MeshDesc {
        layout: source.layout.clone(),
        vertices: Arc::clone(&source.vertices),
        indices: Arc::clone(&source.indices),
        parts,
        streams: Vec::new(),
        bounds: source.bounds,
    })
}

/// What the lightmap shadows read of the composed scene (G-H2b): the
/// structure copies, the objects, the kit's blobs and the
/// `near_fade_mask` texture.
struct ShadowInputs<'a> {
    structure: &'a [StructureSource],
    objects: &'a [ObjectRecord],
    library: Option<&'a crate::core::dxbc::Library>,
    near_fade: MaterialTexture,
}

/// Lightmap shadows (G-H2b, module doc): each object that casts
/// (`render_lightmap_shadows` M `0x6BB480`: its definition's `lightmap
/// shadow mode`, no parent, a creature's blob not ported), lit by its
/// record's shadow direction and opacity, its bounding sphere at its
/// placement; per caster a copy of its parts whose shaders draw `shadow
/// generate`, and a receiver copy of each structure copy's and other
/// object's parts whose shaders draw `shadow apply`, where its box meets
/// the shadow's. None when no structure is lightmapped
/// (`render_lightmaps_available`). Returns the shared casters and the
/// blur quad's instance.
#[allow(clippy::too_many_arguments)]
fn place_lightmap_shadows(
    level: &Level,
    source: &LevelSource,
    assembly: &Halo2LevelAssembly,
    out: &mut LevelScene,
    local_mesh: &mut u16,
    materials: &mut Materials,
    scene_materials: &mut Vec<MaterialEntry>,
    inputs: &ShadowInputs<'_>,
    counts: &mut Halo2Counts,
    notes: &mut Vec<String>,
) -> (Arc<H2ShadowShared>, Option<u32>) {
    use blam_sim::render::render_lightmap_shadows_halo2::{Halo2LightmapShadow, Halo2ShadowCasting, bounding_sphere, casts_by_default, halo2_shadow_castings_load};
    use crate::app::model_preview::next::games::halo2::shadows::{H2ShadowApplyMaterial, H2ShadowCaster, H2ShadowGenerateMaterial, SHADOW_MIRROR, SHADOW_RECEIVER, blur_materials, box_meets, shadow_mesh_over};
    let shared = Arc::new(H2ShadowShared::default());
    if inputs.objects.is_empty() {
        return (shared, None);
    }
    if counts.parts_by_mode[0] + counts.parts_by_mode[1] == 0 {
        notes.push("lightmap shadows: no structure part is lightmapped, so no object casts (`render_lightmap_shadows`)".to_owned());
        return (shared, None);
    }
    let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let mut warnings = Vec::new();
    let castings = halo2_shadow_castings_load(&mut provider, level, &mut warnings);
    notes.extend(warnings.into_iter().map(|w| format!("lightmap shadows: {w}")));
    // The casters, before any material is built.
    let mut candidates: Vec<(&ObjectRecord, Halo2LightmapShadow, Halo2ShadowCasting, f32)> = Vec::new();
    for record in inputs.objects {
        let Some(placement) = level.objects.get(record.object).and_then(|o| level.scenario.placements.get(o.placement as usize)) else { continue };
        let Some(definition) = placement.definition.as_ref() else { continue };
        let Some(Some(casting)) = castings.get(record.object) else { continue };
        if definition.group.eq_ignore_ascii_case("creature") || !casting.mode.casts(casts_by_default(&definition.group), placement.parent.is_some()) {
            continue;
        }
        let Some(lighting) = assembly.object_lights.get(record.object).map(|light| light.lighting) else { continue };
        if lighting.shadow_opacity <= 0.0 {
            continue;
        }
        let p = placement.position;
        let (center, radius) = bounding_sphere(casting, [p.x, p.y, p.z], placement.rotation, placement.scale_or_one());
        let Some(light) = Halo2LightmapShadow::new(center, radius, radius, lighting.shadow_direction) else { continue };
        candidates.push((record, light, casting.clone(), lighting.shadow_opacity));
    }
    if candidates.is_empty() {
        return (shared, None);
    }
    scene_materials.push(MaterialEntry { passes: Arc::new(H2ShadowGenerateMaterial::new(Arc::clone(&shared))) });
    let generate = MaterialId(scene_materials.len() as u32 - 1);
    let apply = match H2ShadowApplyMaterial::new(&inputs.near_fade, Arc::clone(&shared)) {
        Ok(material) => {
            scene_materials.push(MaterialEntry { passes: Arc::new(material) });
            MaterialId(scene_materials.len() as u32 - 1)
        }
        Err(why) => {
            notes.push(format!("lightmap shadows: {why}"));
            return (shared, None);
        }
    };
    let blur = match inputs.library.map(blur_materials) {
        Some(Ok(passes)) => {
            let ids: Vec<MaterialId> = passes
                .into_iter()
                .map(|material| {
                    scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                    MaterialId(scene_materials.len() as u32 - 1)
                })
                .collect();
            let mesh = push_mesh(out, SHADOW_LAYER, local_mesh, screen_quad(&ids));
            Some(push_instance(out, SHADOW_LAYER, screen_instance(mesh)))
        }
        Some(Err(why)) => {
            notes.push(format!("lightmap shadows: the blur: {why}"));
            None
        }
        None => {
            notes.push("lightmap shadows: no kit executables, no blur blob: the map is drawn unblurred".to_owned());
            None
        }
    };
    // Each mesh's caster or receiver copy, built once.
    let mut casting_meshes: HashMap<MeshId, Option<MeshId>> = HashMap::new();
    let mut receiving_meshes: HashMap<MeshId, Option<MeshId>> = HashMap::new();
    let mut casters = Vec::new();
    for (record, light, casting, opacity) in candidates {
        let mirror_mesh = match casting_meshes.get(&record.mesh) {
            Some(known) => *known,
            None => {
                let ranges: Vec<(u32, u32)> = record.light.batches.iter().filter(|(path, _, _)| materials.resolver.shadow_layers(path).generate).map(|&(_, start, count)| (start, count)).collect();
                let built = shadow_mesh_over(&out.scene.meshes[record.mesh.0 as usize].desc, &ranges, generate).map(|desc| push_mesh(out, SHADOW_LAYER, local_mesh, desc));
                casting_meshes.insert(record.mesh, built);
                built
            }
        };
        let Some(mirror_mesh) = mirror_mesh else { continue };
        let mut receivers = Vec::new();
        for section in inputs.structure {
            let instance = out.scene.instances[section.copy as usize].clone();
            let bounds = out.scene.meshes[section.mesh.0 as usize].desc.bounds.transformed(&instance.transform);
            if !box_meets(&light, &bounds) {
                continue;
            }
            let mesh = match receiving_meshes.get(&section.mesh) {
                Some(known) => *known,
                None => {
                    let built = structure_shadow_ranges(level, assembly, section, materials)
                        .and_then(|ranges| shadow_mesh_over(&out.scene.meshes[section.mesh.0 as usize].desc, &ranges, apply))
                        .map(|desc| push_mesh(out, SHADOW_LAYER, local_mesh, desc));
                    receiving_meshes.insert(section.mesh, built);
                    built
                }
            };
            let Some(mesh) = mesh else { continue };
            receivers.push(push_instance(out, SHADOW_LAYER, Instance { mesh, tags: SHADOW_RECEIVER, ..instance }));
        }
        // `lightmap_non_self_shadowing`: the caster does not receive its own.
        for other in inputs.objects.iter().filter(|other| other.object != record.object) {
            let bounds = out.scene.meshes[other.mesh.0 as usize].desc.bounds.transformed(&other.transform);
            if !box_meets(&light, &bounds) {
                continue;
            }
            let mesh = match receiving_meshes.get(&other.mesh) {
                Some(known) => *known,
                None => {
                    let ranges: Vec<(u32, u32)> = other.light.batches.iter().filter(|(path, _, _)| materials.resolver.shadow_layers(path).apply).map(|&(_, start, count)| (start, count)).collect();
                    let built = shadow_mesh_over(&out.scene.meshes[other.mesh.0 as usize].desc, &ranges, apply).map(|desc| push_mesh(out, SHADOW_LAYER, local_mesh, desc));
                    receiving_meshes.insert(other.mesh, built);
                    built
                }
            };
            let Some(mesh) = mesh else { continue };
            let instance = out.scene.instances[other.instance as usize].clone();
            receivers.push(push_instance(out, SHADOW_LAYER, Instance { mesh, tags: SHADOW_RECEIVER, ..instance }));
        }
        if receivers.is_empty() {
            continue;
        }
        let own = out.scene.instances[record.instance as usize].clone();
        let mirror = push_instance(out, SHADOW_LAYER, Instance { mesh: mirror_mesh, tags: SHADOW_MIRROR, ..own });
        counts.shadow_receivers += receivers.len();
        casters.push(H2ShadowCaster { object: record.object, instance: record.instance, radius: light.radius, light, casting, opacity, mirror, receivers });
    }
    counts.shadow_casters = casters.len();
    shared.set(casters);
    (shared, blur)
}

/// A structure copy's parts (those on list 0) whose shaders draw `shadow
/// apply`, as index ranges of its mesh (G-H2b).
fn structure_shadow_ranges(level: &Level, assembly: &Halo2LevelAssembly, section: &StructureSource, materials: &mut Materials) -> Option<Vec<(u32, u32)>> {
    let loaded = level.bsps.iter().find(|b| b.index == section.bsp)?;
    let bsp_assembly = assembly.bsp(section.bsp)?;
    let draws: Vec<&SectionPartDraw> = bsp_assembly.draws.iter().filter(|d| d.kind == section.kind).collect();
    let mesh = loaded.geometry.meshes.get(usize::from(draws.first()?.mesh))?;
    let mut ranges = Vec::new();
    for draw in &draws {
        let Some(shader) = draw.shader.and_then(|s| assembly.shaders.get(s as usize)).filter(|s| s.opaque_layers()) else { continue };
        let Some(part) = mesh.parts.get(usize::from(draw.part)) else { continue };
        if materials.resolver.shadow_layers(&shader.tag.path).apply {
            ranges.push((part.index_start, part.index_count));
        }
    }
    Some(ranges)
}

/// A model a level draws: its tag (a sky's `render_model`, an object's
/// definition), the variant asked for, and what its parts draw.
struct ModelRequest<'a> {
    path: &'a str,
    extension: &'a str,
    group: [u8; 4],
    variant: Option<&'a str>,
    level_use: H2LevelUse,
    mode: H2LightmapMode,
    placement: H2Placement,
    /// The pose an object rests in (G-H2c); `None` draws the default pose.
    rest: Option<&'a Halo2RestPose>,
    /// A vehicle's placement and level, for its overlays at rest (G-H2f).
    vehicle: Option<VehicleRest<'a>>,
}

/// A vehicle placed in a level (G-H2f): its model-to-world transform and
/// the level its suspensions' ground rays are cast in.
struct VehicleRest<'a> {
    transform: [f32; 12],
    level: &'a Level,
}

/// A vehicle suspension's ground ray in `level` (`vehicles.cpp` S
/// `0xA369A0`, G-H2f): the first hit along `vector` from `start` against
/// the active BSPs' structure and instances, and with none whether `start`
/// lies in no leaf (inside the structure). `[divergence: the game casts
/// through Havok, which also meets objects; objects are not tested]`.
fn vehicle_ground(level: &Level, start: [f32; 3], vector: [f32; 3]) -> GroundRay {
    use blam_sim::physics::collision_bsp::CollisionTestFlags;
    let p = point3d(start);
    let v = blam_tags::math::RealVector3d { i: vector[0], j: vector[1], k: vector[2] };
    GroundRay {
        hit: level.collision.test_vector(level.active, p, v, CollisionTestFlags::front_facing()).map(|hit| hit.t),
        start_in_solid: level.collision.leaf_at(level.active, p).is_none(),
    }
}

/// `request`'s model loaded as the object preview loads it (the variant
/// named, else its default; the visible batches), each batch's shader's
/// passes for the request's use a part: the mesh and its part count.
fn model_mesh(
    tag_source: &TagSource,
    definitions_root: &std::path::Path,
    request: &ModelRequest<'_>,
    materials: &mut Materials,
    scene_materials: &mut Vec<MaterialEntry>,
    notes: &mut Vec<String>,
) -> Result<BuiltModel, String> {
    use crate::app::model_preview::frame::visible_batch_indices;
    use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
    use crate::app::model_preview::selection::{default_variant_index, reset_model_preview_selection};
    use crate::app::model_preview::state::ModelPreviewState;
    use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
    use crate::core::source::{TagEntry, TagEntryLocation, intern_group_name};
    let path = request.path;
    let tag = crate::app::export::load_referenced_tag_from_source(tag_source, path, request.extension, request.group).map_err(|e| format!("{e:#}"))?;
    let names = TagNameIndex::load_game(definitions_root, blam_tags::game::GameId::Halo2).map_err(|e| format!("tag names: {e:#}"))?;
    let root = tag_source.loose_root().ok_or("not a loose kit")?;
    let key = format!("{path}.{}", request.extension);
    let entry = TagEntry {
        display_path: key.clone(),
        group_tag: u32::from_be_bytes(request.group),
        group_name: Some(intern_group_name(request.extension)),
        location: TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    };
    let data = load_model_preview(&tag, &entry, &names, Some(tag_source), &PreviewLoadSettings::default())?;
    let mut state = ModelPreviewState::default();
    let named = request.variant.and_then(|name| data.variants.iter().position(|v| v.name.eq_ignore_ascii_case(name)));
    reset_model_preview_selection(&mut state, &data, named.or(default_variant_index(&data)));
    // The pose an object rests in (G-H2c, `games::halo2::rest_pose`): the
    // clip sampled through the object preview's player, then the vertices
    // skinned there.
    // A vehicle lays its overlays at rest (G-H2f).
    let pose = request.rest.map(|rest| match &request.vehicle {
        Some(vehicle) => {
            let mut ground = |start: [f32; 3], vector: [f32; 3]| vehicle_ground(vehicle.level, start, vector);
            vehicle_rest_skinning(tag_source, &entry, &tag, &data, &mut state, rest, &vehicle.transform, &mut ground)
        }
        None => rest_skinning(tag_source, &entry, &tag, &data, &mut state, rest),
    });
    let preview = &data.preview;
    let (posed_vertices, posed_bounds) = match &pose {
        Some(Ok(skinning)) => {
            let (vertices, min, max) = skin_vertices(&preview.vertices, &skinning.rows);
            (Some(vertices), Aabb { min, max })
        }
        _ => (None, Aabb { min: preview.bounds_min, max: preview.bounds_max }),
    };
    let rows: Option<Arc<[[f32; 4]]>> = match &pose {
        Some(Ok(skinning)) => Some(Arc::from(skinning.rows.as_slice())),
        _ => None,
    };
    let mut parts = Vec::new();
    let mut batches = Vec::new();
    for batch_index in visible_batch_indices(preview, &state) {
        let Some(batch) = preview.batches.get(batch_index) else { continue };
        let Some(material) = preview.materials.get(usize::from(batch.material_index)) else { continue };
        if material.shader_path.is_empty() || batch.index_count == 0 || u64::from(batch.index_start) + u64::from(batch.index_count) > preview.indices.len() as u64 {
            continue;
        }
        let part = PartRequest {
            path: &material.shader_path,
            level_use: request.level_use,
            mode: request.mode,
            placement: request.placement,
            index_start: batch.index_start,
            index_count: batch.index_count,
            sort: None,
        };
        batches.push((material.shader_path.clone(), batch.index_start, batch.index_count));
        parts.extend(materials.parts(scene_materials, &part, notes).into_iter().map(|(part, _)| part));
    }
    if parts.is_empty() {
        return Err(format!("no part has a {:?} pass that builds", request.level_use));
    }
    let count = parts.len();
    Ok(BuiltModel {
        desc: MeshDesc {
            layout: h2_level_layout(),
            vertices: Arc::from(model_vertex_bytes(posed_vertices.as_deref().unwrap_or(preview.vertices.as_slice()))),
            indices: Arc::from(preview.indices.as_slice()),
            parts,
            streams: Vec::new(),
            bounds: posed_bounds,
        },
        parts: count,
        light: ModelLightData { batches, markers: posed_markers(&preview.markers, rows.as_deref()), flares: preview.h2.flares.clone(), rows },
        functions: data.object_functions.clone(),
        geometry_id: data.geometry_id,
        pose: pose.map(|pose| pose.map(|skinning| format!("{}@{}", skinning.clip, skinning.frame))),
    })
}

/// A model built for the level: its mesh, its part count, and an object's
/// functions (the object preview's reading of the definition) with the
/// identity they are evaluated under.
struct BuiltModel {
    desc: MeshDesc,
    /// What the dynamic lights read of it (W9d).
    light: ModelLightData,
    parts: usize,
    functions: Option<crate::app::model_preview::functions::ObjectFunctions>,
    geometry_id: u64,
    /// The rest pose asked for (G-H2c): the clip and frame drawn, or why the
    /// default pose stays.
    pose: Option<Result<String, String>>,
}

/// A placement's change colour overrides as `object_new` hands them to
/// `object_choose_change_colors`: the mask of `active change colors` and the
/// colours. The scenario reader keeps the colours with white where a bit is
/// clear and drops the mask, so a white slot is read as a clear bit
/// (`[inferred]`: a placement that sets a bit and stores pure white then
/// picks; the reader's mask is requested in notes-w9b.md).
pub fn placement_change_colors(colors: Option<&[blam_tags::math::RealRgbColor; 4]>) -> (u8, [[f32; 3]; 4]) {
    let Some(colors) = colors else { return (0, [[1.0; 3]; 4]) };
    let overrides = colors.map(|c| [c.red, c.green, c.blue]);
    let mask = overrides.iter().enumerate().filter(|(_, c)| **c != [1.0; 3]).fold(0u8, |m, (i, _)| m | (1 << i));
    (mask, overrides)
}

/// A Halo 2 object definition group's tag (the definitions' group names
/// the scenario's palettes reference).
pub fn object_group_tag(group: &str) -> Option<[u8; 4]> {
    Some(match group {
        "biped" => *b"bipd",
        "vehicle" => *b"vehi",
        "weapon" => *b"weap",
        "equipment" => *b"eqip",
        "scenery" => *b"scen",
        "crate" => *b"bloc",
        "creature" => *b"crea",
        "device_machine" => *b"mach",
        "device_control" => *b"ctrl",
        "device_light_fixture" => *b"lifi",
        "garbage" => *b"garb",
        _ => return None,
    })
}

/// A placement's transform: forward, left and up from its yaw, pitch and
/// roll (`rotate_euler`, H2-E's reading of M `0x423280`), each × its
/// scale, then its position.
pub fn placement_transform(position: [f32; 3], rotation: blam_tags::math::RealEulerAngles3d, scale: f32) -> [f32; 12] {
    use blam_sim::objects::object_lights_halo2::rotate_euler;
    let [f, l, u] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| rotate_euler(rotation, axis).map(|c| c * scale));
    [f[0], f[1], f[2], l[0], l[1], l[2], u[0], u[1], u[2], position[0], position[1], position[2]]
}

/// The scene's instances outside `structure` (a gate's control: the frame
/// without Halo 2's structure).
pub fn without(visible: &crate::app::model_preview::next::scene::VisibleSet, structure: &Range<u32>) -> crate::app::model_preview::next::scene::VisibleSet {
    crate::app::model_preview::next::scene::VisibleSet {
        instances: visible.instances.iter().copied().filter(|(i, _)| !structure.contains(i)).collect(),
        objects: visible.objects.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_fog_halo2::{BloomOverride, FogLayer};

    /// Atmospheric fog draws its pass only in atmospheric mode with the
    /// world shown; the sky fog only with alpha; the bloom and gamma follow
    /// the override's amount (the control: none leaves the defaults).
    #[test]
    fn view_settings_follow_render_fog() {
        let mut fog = Halo2RenderFog {
            mode: FogMode::Atmospheric,
            clear_color: [0.1, 0.2, 0.3],
            atmospheric: FogLayer { color: [0.5, 0.5, 0.5], max_density: 0.8, start: 10.0, opaque: 100.0 },
            draw_sky_fog: true,
            sky_fog_alpha: 0.25,
            ..Halo2RenderFog::default()
        };
        let lit = h2_view_settings(&fog, true, Some(9));
        assert!(lit.options.atmospheric_fog && lit.options.sky_fog && lit.options.sky);
        assert_eq!(lit.options.sky_instance, Some(9));
        assert_eq!((lit.fog.distance, lit.fog.density, lit.clear), ([10.0, 100.0], 0.8, [0.1, 0.2, 0.3]));
        assert_eq!((lit.bloom, lit.gamma), (H2Bloom::default(), [1.0, 0.0]));
        assert!(!h2_view_settings(&fog, false, None).options.atmospheric_fog, "no world, no atmospheric pass");
        fog.mode = FogMode::SkyFogOnly;
        fog.sky_fog_alpha = 0.0;
        let bare = h2_view_settings(&fog, true, None);
        assert!(!bare.options.atmospheric_fog && !bare.options.sky_fog && !bare.options.sky);
        fog.bloom = BloomOverride { amount: 1.0, threshold: 0.5, brightness: 0.8, gamma_power: 2.0 };
        let bloomed = h2_view_settings(&fog, true, None);
        assert_eq!((bloomed.bloom.threshold, bloomed.bloom.brightness, bloomed.gamma), (0.5, 0.8, [2.0, 0.0]));
    }

    /// A cluster is in a planar fog when its designator names that fog,
    /// directly or through a fog plane; the split puts a cluster outside
    /// the fog, eye above, under implementation 1, and inside under 0 (the
    /// control: with the eye below, both are 0).
    #[test]
    fn planar_fog_follows_the_section_flags() {
        use blam_sim::scenario::scenario_fog_halo2::{ClusterFog, FogPlane, Halo2FogBsp, PlanarFog};
        use blam_sim::tag_files::TagRef;
        let tag = TagRef { group: "planar_fog".into(), path: "fog\\deep".into() };
        let cluster = |designator: i8| ClusterFog { sky: -1, visible_sky: -1, atmospheric_fog: -1, planar_fog_designator: designator, visible_fog_plane: -1 };
        let level = Halo2FogLevel {
            planar_palette: vec![Some(PlanarFog { tag, ..PlanarFog::default() })],
            bsps: vec![Halo2FogBsp {
                index: 0,
                clusters: vec![cluster(0), cluster(-1), cluster(0x80u8 as i8)],
                fog_planes: vec![FogPlane { planar_fog: 0, plane: Default::default() }],
                ..Halo2FogBsp::default()
            }],
            ..Halo2FogLevel::default()
        };
        assert!(cluster_in_planar_fog(&level, 0, 0, "FOG\\DEEP"));
        assert!(!cluster_in_planar_fog(&level, 0, 1, "fog\\deep"));
        assert!(cluster_in_planar_fog(&level, 0, 2, "fog\\deep"), "through fog plane 0");
        assert!(!cluster_in_planar_fog(&level, 0, 0, "fog\\other"));
        // The flags: outside and above → 1, inside → 0; eye below → 0 for
        // both (the control); separate mode → 2 inside, nothing outside.
        let plain = PlanarFlags { separate: false, above: true, extends: false };
        assert_eq!((plain.implementation(false), plain.implementation(true)), (Some(1), Some(0)));
        let below = PlanarFlags { above: false, ..plain };
        assert_eq!((below.implementation(false), below.implementation(true)), (Some(0), Some(0)));
        let extends = PlanarFlags { extends: true, ..plain };
        assert_eq!(extends.implementation(false), Some(0));
        let separate = PlanarFlags { separate: true, ..plain };
        assert_eq!((separate.implementation(false), separate.implementation(true)), (None, Some(2)));
    }

    /// The gate's control drops exactly the structure copies.
    /// The gather keeps a leaf the camera looks at from 3 wu (the controls:
    /// from 100 wu away, or looking away, it keeps none).
    #[test]
    fn the_gather_keeps_the_leaves_in_view() {
        use blam_sim::decorators::decorators_halo2::{DecoratorCell, Halo2Decorators};
        use crate::app::model_preview::next::camera::FreeCamera;
        let mut root = DecoratorCell { children: [-1; 8], ..DecoratorCell::default() };
        root.children[7] = 1;
        let octree = Halo2Decorators { grid_origin: [0.0; 3], cell_count_per_dimension: 2, cells: vec![root, DecoratorCell::default()], ..Halo2Decorators::default() };
        let cells = HashMap::from([(1u16, vec![42u32])]);
        let at = |x: f32, yaw: f32| FreeCamera { position: point3d([x, 4.0, 4.0]), yaw, pitch: 0.0, fov_y: 0.0, speed: 1.0 }.view([64, 64]);
        assert_eq!(gather_decorators(&octree, &cells, &at(1.0, 0.0)), vec![42], "leaf (0..8)³ ahead");
        assert!(gather_decorators(&octree, &cells, &at(-100.0, 0.0)).is_empty(), "outside the 40 wu box");
        assert!(gather_decorators(&octree, &cells, &at(-10.0, std::f32::consts::PI)).is_empty(), "behind the camera");
    }

    #[test]
    fn without_drops_the_structure_copies() {
        let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(1, 1.0), (5, 1.0), (9, 0.5)], objects: Vec::new() };
        assert_eq!(without(&visible, &(4..8)).instances, [(1, 1.0), (9, 0.5)]);
    }

    /// A placement's colours become overrides where they are not white;
    /// the control: no colours, no mask (every colour is picked).
    #[test]
    fn placement_overrides_read_white_as_clear() {
        use blam_tags::math::RealRgbColor;
        let c = |red, green, blue| RealRgbColor { red, green, blue };
        let colors = [c(0.5, 0.1, 0.0), c(1.0, 1.0, 1.0), c(1.0, 1.0, 1.0), c(0.0, 0.0, 1.0)];
        let (mask, overrides) = placement_change_colors(Some(&colors));
        assert_eq!(mask, 0b1001);
        assert_eq!(overrides[0], [0.5, 0.1, 0.0]);
        assert_eq!(placement_change_colors(None).0, 0);
    }

    /// The weather stage (`render_scene` step 19) goes right before the
    /// sorted transparents and draws only the view's weather instances; the
    /// control: no instance, no stage.
    #[test]
    fn weather_stage_sits_before_the_transparents() {
        use crate::app::model_preview::next::games::halo2::weather::{WEATHER_ENTRY, weather_stage_at};
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([64, 64]);
        let mut frame = h2_level_frame(&view, 0, [0.0; 3], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        let transparent = frame.stages.iter().position(|s| s.name == "h2 transparent").expect("transparent");
        assert!(weather_stage_at(&mut frame, view, vec![7, 9]));
        let at = frame.stages.iter().position(|s| s.entry == WEATHER_ENTRY).expect("weather stage");
        assert_eq!(at, transparent, "step 19, right before the transparents (20–22)");
        let visible = frame.stages[at].view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.clone());
        assert_eq!(visible, Some(vec![(7, 1.0), (9, 1.0)]));
        // The control: nothing to draw stages nothing.
        let mut empty = h2_level_frame(&view, 0, [0.0; 3], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        assert!(!weather_stage_at(&mut empty, view, Vec::new()));
        assert!(!empty.stages.iter().any(|s| s.entry == WEATHER_ENTRY));
    }

    #[cfg(target_os = "macos")]
    mod gate {
        use super::*;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_constants::BspMask;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::visible_level;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::{Scene, VisibleSet};
        use crate::app::model_preview::next::stages::{FrameStats, run_frame};

        const SIZE: [u32; 2] = [640, 360];

        fn draw(gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches, part: &Halo2Part, scene: &Scene, visible: &VisibleSet, view: &View, fog: bool) -> (Vec<u8>, FrameStats) {
            draw_desc(gpu, caches, &part.frame_with(fog), scene, visible, view)
        }

        fn draw_desc(gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = None;
            for _ in 0..24 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        }

        fn differing(a: &[u8], b: &[u8]) -> usize {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count()
        }

        fn distinct(pixels: &[u8]) -> usize {
            pixels.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len()
        }

        /// A camera inside the level: of the first 32 structure clusters
        /// whose bounds' centre the collision puts in a cluster, the one
        /// whose portal walk (level, looking along +x) sees the most
        /// instances (a cluster centre can sit in a closet).
        fn inside(level: &Level, scene: &LevelScene) -> Option<FreeCamera> {
            let mut best: Option<(usize, FreeCamera)> = None;
            let mut tried = 0;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let centre = scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center();
                let point = point3d(centre);
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none() {
                    continue;
                }
                let camera = FreeCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                // The structure's and objects' instances: decorators are the
                // gather's, not the walk's.
                let decorators = scene.halo2.as_ref().map(|part| part.decorators.clone()).unwrap_or(0..0);
                let seen = visible_level(level, scene, &camera, SIZE, false, &mut state).visible.instances.iter().filter(|(i, _)| !decorators.contains(i)).count();
                if best.as_ref().is_none_or(|(most, _)| seen > *most) {
                    best = Some((seen, camera));
                }
                tried += 1;
                if tried == 32 {
                    break;
                }
            }
            best.map(|(_, camera)| camera)
        }

        /// Winding (the decal table's `cull CCW` needs the decal fans wound
        /// as the structure is): over up to 4,000 structure triangles, how
        /// many have their right-hand normal along their vertices' normals;
        /// over up to 400 decals, how many have their first triangle's
        /// right-hand normal along the front of the collision surface under
        /// it (a front-facing ray from either side). `(agree, total)` each.
        fn winding(level: &Level, assembly: &Halo2LevelAssembly) -> ((usize, usize), (usize, usize)) {
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            use crate::app::model_preview::next::games::halo2::decals::{decal_normal, right_hand_normal};
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let (mut structure, mut structure_total) = (0, 0);
            'meshes: for bsp in &level.bsps {
                for mesh in &bsp.geometry.meshes {
                    for t in mesh.indices.as_chunks::<3>().0.iter().step_by(7) {
                        let v = |i: u32| mesh.vertices.get(i as usize);
                        let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) else { continue };
                        let p = |x: &blam_sim::geometry::geometry_definitions::LevelVertex| [x.position.x, x.position.y, x.position.z];
                        let Some(n) = right_hand_normal(p(a), p(b), p(c)) else { continue };
                        let average = [a.normal.i + b.normal.i + c.normal.i, a.normal.j + b.normal.j + c.normal.j, a.normal.k + b.normal.k + c.normal.k];
                        structure_total += 1;
                        structure += usize::from(dot(n, average) > 0.0);
                        if structure_total >= 4000 {
                            break 'meshes;
                        }
                    }
                }
            }
            let (mut decals, mut decal_total) = (0, 0);
            for decal in assembly.decals.iter().take(400) {
                let Some(n) = decal_normal(decal) else { continue };
                let from = |side: f32| point3d(std::array::from_fn(|k| decal.center[k] + n[k] * 0.25 * side));
                let along = |side: f32| blam_tags::math::RealVector3d { i: -n[0] * 0.5 * side, j: -n[1] * 0.5 * side, k: -n[2] * 0.5 * side };
                let mask = BspMask::single(decal.bsp);
                let hit = [1.0, -1.0].into_iter().find_map(|side| level.collision.test_vector(mask, from(side), along(side), CollisionTestFlags::front_facing()));
                let Some(hit) = hit else { continue };
                decal_total += 1;
                decals += usize::from(dot(n, [hit.normal.i, hit.normal.j, hit.normal.k]) > 0.0);
            }
            ((structure, structure_total), (decals, decal_total))
        }

        /// The gate: the level loads, assembles and composes (per-pixel
        /// lightmapped parts where `expect_per_pixel`); from a camera inside
        /// a cluster the game frame draws with no failed pipeline and no
        /// layout mismatch, a picture of many colours; the control, the same
        /// frame without Halo 2's structure copies, must change at least a
        /// twentieth of the pixels.
        fn gate_level(scenario: &str, expect_per_pixel: bool) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let built = std::time::Instant::now();
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario}: built in {:?}: {:?}", built.elapsed(), part.counts);
            for (step, time) in &part.timings {
                println!("  {step}: {time:?}");
            }
            for note in part.notes.iter().take(24) {
                println!("  note: {note}");
            }
            let counts = part.counts;
            assert!(counts.structure_instances > 0 && counts.materials > 0, "{scenario}: no structure composed");
            if expect_per_pixel {
                assert!(counts.parts_by_mode[0] > 0 && counts.lightmap_parts > 0, "{scenario}: no per-pixel lightmapped part");
            }
            let Some(camera) = inside(&level, &scene) else { panic!("{scenario}: no cluster centre inside the level") };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, visible.start, false);
            assert!(visible.start.is_some(), "{scenario}: the camera is in no cluster");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            // The structure on its own (no atmospheric or sky fog pass), then
            // the whole frame.
            let (picture, stats) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, false);
            let (fogged, _) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            let settings = part.last.lock().ok().and_then(|last| last.clone());
            println!(
                "  frame: {} visible, {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, {} frame textures, settings {settings:?}",
                visible.visible.instances.len(),
                stats.draws,
                stats.draws_waiting,
                stats.pipelines_failed,
                stats.layout_mismatches,
                stats.missing_textures,
                stats.frame_textures
            );
            for error in stats.errors.iter().take(8) {
                println!("  error: {error}");
            }
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                let path = std::path::Path::new(&dir).join(format!("level_h2_{name}.png"));
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture.clone()) {
                    let _ = image.save(&path);
                }
            }
            assert!(stats.draws > 0, "{scenario}: nothing drew");
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}");
            let colours = distinct(&picture);
            let fogged_colours = distinct(&fogged);
            println!("  {colours} colours without fog, {fogged_colours} with");
            assert!(colours > 64, "{scenario}: {colours} colours");
            // The fog pass draws when the view's fog says so (the control:
            // it changes nothing when it does not run).
            let fog_changed = differing(&picture, &fogged);
            let planar = part.view_fog(&part.frame_inputs()).mode == FogMode::Planar;
            // Patchy fog rides the fog toggle too (its view is the last
            // frame's, the fogged one).
            let patchy_on = part.patchy.view().is_some();
            let fog_on = planar || patchy_on || part.last.lock().ok().and_then(|last| last.as_ref().map(|(settings, _)| settings.options.atmospheric_fog || settings.options.sky_fog)).unwrap_or(false);
            println!("  planar fog: mode planar {planar}, {} fog parts", counts.fog_parts);
            println!("  fog: {fog_changed} pixels change, fog passes on: {fog_on} (patchy {patchy_on})");
            if fog_on && part.screens.is_some() {
                assert!(fog_changed > 0, "{scenario}: the fog passes changed nothing");
            } else {
                assert_eq!(fog_changed, 0, "{scenario}: no fog pass ran, yet the picture changed");
            }
            // The control: without Halo 2's structure the picture must change.
            let (bare, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&visible.visible, &part.structure), &view, false);
            let changed = differing(&picture, &bare);
            println!("  control: {changed} of {} pixels change without the structure", SIZE[0] * SIZE[1]);
            assert!(changed > (SIZE[0] * SIZE[1]) as usize / 20, "{scenario}: the structure barely shows ({changed} pixels)");
            gate_bloom(scenario, part, gpu, &mut caches, &scene.scene, &visible.visible, &view);
            // Objects: how many the view keeps, and what leaving them out
            // changes (printed: the camera need not face one).
            let seen_objects = visible.visible.instances.iter().filter(|(i, _)| part.objects.contains(i)).count();
            let (no_objects, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&visible.visible, &part.objects), &view, false);
            println!("  objects: {} placed, {seen_objects} in view, {} pixels change without them", counts.objects, differing(&picture, &no_objects));
            assert!(counts.objects > 0 && counts.object_models > 0, "{scenario}: no object composed");
            // Decals: a camera facing the first decal (along its normal, a
            // few radii off, every cluster drawn); the control, the frame
            // without the decals, must differ.
            println!("  decals: {} meshes from the assembly, {} composed", assembly.decals.len(), counts.decals);
            let ((structure_agree, structure_total), (decal_agree, decal_total)) = winding(&level, &assembly);
            println!("  winding: structure {structure_agree} of {structure_total} right-hand along the vertex normal; decals {decal_agree} of {decal_total} right-hand along the surface front");
            if structure_total > 0 && decal_total > 0 {
                let structure_front = structure_agree * 2 > structure_total;
                let decal_front = decal_agree * 2 > decal_total;
                assert_eq!(
                    structure_front, decal_front,
                    "{scenario}: H2-E's decal fans are wound against the structure (halo2_runtime_decals' fan, structure_runtime_decals_halo2.rs): the table's cull CCW would drop them"
                );
            }
            let facing = part.decal_sources.iter().zip(part.decals.clone()).find_map(|(&index, instance)| {
                let decal = assembly.decals.get(index)?;
                let normal = crate::app::model_preview::next::games::halo2::decals::decal_normal(decal)?;
                Some((decal, instance, normal))
            });
            if let Some((decal, instance, normal)) = facing {
                // The front of the decal: its right-hand normal where the
                // structure's triangles face along theirs, else against it.
                let side = if structure_agree * 2 >= structure_total { 1.0 } else { -1.0 };
                let back = decal.radius.max(0.25) * 4.0 * side;
                let position = point3d(std::array::from_fn(|k| decal.center[k] + normal[k] * back));
                let look = normal.map(|c| -c * side);
                let camera = FreeCamera { position, yaw: look[1].atan2(look[0]), pitch: look[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let seen = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
                let view = camera.view(SIZE);
                part.set_frame_view(view, seen.start, true);
                let in_view = seen.visible.instances.iter().any(|(i, _)| *i == instance);
                let (with, stats) = draw(gpu, &mut caches, part, &scene.scene, &seen.visible, &view, false);
                let (bare, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&seen.visible, &part.decals), &view, false);
                let changed = differing(&with, &bare);
                println!("  decal view: decal {instance} in view {in_view}, {} draws, {} failed, errors {:?}; {changed} pixels change without the decals", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
                assert_eq!(stats.pipelines_failed, 0, "{scenario}: decal pipelines failed");
                assert!(in_view && changed > 0, "{scenario}: the decal facing the camera changed nothing");
            }
            gate_decorators(scenario, &level, &scene, part, gpu, &mut caches);
        }

        /// Bloom (the kit's own chain, W9's picture gate): with every pixel
        /// above a threshold of 0 and a brightness of 1 the chain must
        /// brighten at least a hundredth of the picture against the frame
        /// without bloom; the control, a brightness of 0 (`F` 0), must give
        /// that frame back exactly (the composite adds `2·(blur·b)`, and
        /// `dst + 0·(1 − dst)` is `dst`). The view's own bloom's change is
        /// printed (a dark view need not bloom).
        fn gate_bloom(scenario: &str, part: &Halo2Part, gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches, scene: &Scene, visible: &VisibleSet, view: &View) {
            if part.screens.as_ref().is_none_or(|screens| screens.materials.iter().all(|m| m.role() != crate::core::dxbc::Role::BloomComposite)) {
                println!("  bloom: skipped (no kit bloom passes)");
                return;
            }
            let toggles = |bloom: bool, bloom_override: Option<H2Bloom>| H2FrameToggles { fog: false, patchy: false, bloom, bloom_override, ..H2FrameToggles::default() };
            let (off, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(false, None)), scene, visible, view);
            let (own, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, None)), scene, visible, view);
            let strong = H2Bloom { threshold: 0.0, brightness: 1.0, selfibloomination: false };
            let (bright, stats) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, Some(strong))), scene, visible, view);
            let zero = H2Bloom { threshold: 0.0, brightness: 0.0, selfibloomination: false };
            let (none, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, Some(zero))), scene, visible, view);
            let (own_changed, bright_changed, none_changed) = (differing(&off, &own), differing(&off, &bright), differing(&off, &none));
            println!("  bloom: the view's own bloom changes {own_changed} pixels, threshold 0 / brightness 1 {bright_changed}, brightness 0 {none_changed}; {} failed", stats.pipelines_failed);
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: bloom pipelines failed: {:?}", stats.errors);
            assert!(bright_changed > (SIZE[0] * SIZE[1]) as usize / 100, "{scenario}: the bloom chain brightened nothing ({bright_changed} pixels)");
            assert_eq!(none_changed, 0, "{scenario}: a bloom of brightness 0 changed the picture");
        }

        /// Patchy fog (W9): the level's patchy fog tags load and the kit's
        /// four patchy passes build; from the first structure cluster centre
        /// whose fog draws patchy fog, the frame stages the layer pass and
        /// the composite on the transparents' side the tag names, draws with
        /// no failed pipeline, and changes the picture against the frame
        /// without patchy fog; the control, the same view with the patchy
        /// density bounds 0, gives that frame back.
        fn gate_patchy(scenario: &str, bsp: Option<u8>) {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, bsp.map(BspSelection::SingleBsp), &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            // The clusters' palette indices come from the cluster data
            // (Sapien's copy): count the clusters whose entry names patchy fog.
            let patchy_clusters: usize = assembly
                .fog
                .bsps
                .iter()
                .map(|b| b.clusters.iter().filter(|c| c.atmospheric_fog >= 0 && assembly.fog.palette.get(c.atmospheric_fog as usize).is_some_and(|e| e.patchy.tag.is_some() && e.patchy.density.1 > 0.0)).count())
                .sum();
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario} (bsp {bsp:?}): {} patchy fog tags, {} patchy passes, {patchy_clusters} clusters name patchy fog", part.counts.patchy_definitions, part.counts.patchy_passes);
            for (path, definition) in &part.patchy_definitions {
                println!("  patchy {path}: {} noise images, separate {}, behind transparents {}, period {}", definition.noise_images, definition.separate_layer_depths, definition.sort_behind_transparents, definition.animation_period);
            }
            for note in part.notes.iter().filter(|note| note.contains("patchy")) {
                println!("  note: {note}");
            }
            assert!(part.counts.patchy_definitions > 0, "{scenario}: no patchy fog tag read");
            assert_eq!(part.counts.patchy_passes, 4, "{scenario}: the kit's patchy passes did not all build");
            assert!(patchy_clusters > 0, "{scenario}: no cluster's fog entry names patchy fog");
            let mut chosen = None;
            let mut tried = 0;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none() {
                    continue;
                }
                tried += 1;
                let camera = FreeCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                part.set_frame_view(camera.view(SIZE), visible.start, false);
                if let Some(patchy) = part.view_patchy(&part.view_fog(&part.frame_inputs())) {
                    chosen = Some((camera, visible, patchy));
                    break;
                }
            }
            let Some((camera, visible, patchy)) = chosen else { panic!("{scenario}: no cluster centre of {tried} sees patchy fog") };
            let view = camera.view(SIZE);
            println!("  patchy view at {:?}: {} colour {:?} density {:?} distance {:?}", camera.position, patchy.definition.tag.path, patchy.fog.color, patchy.fog.density, patchy.fog.distance);
            let desc = part.frame_toggled(H2FrameToggles::default());
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (layers, composite, transparent) = (at("h2 patchy fog layers"), at("h2 patchy fog"), at("h2 transparent"));
            println!("  stages: layers {layers:?}, composite {composite:?}, transparent {transparent:?}");
            let (Some(layers), Some(composite), Some(transparent)) = (layers, composite, transparent) else { panic!("{scenario}: the patchy stages are not in the frame") };
            assert_eq!(composite, layers + 1);
            assert_eq!(composite < transparent, patchy.definition.sort_behind_transparents, "{scenario}: the patchy stages are on the wrong side of the transparents");
            let mut caches = caches_for(gpu);
            let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { patchy: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
            let (zero, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { patchy_density: Some((0.0, 0.0)), ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
            let (changed, zero_changed) = (differing(&with, &off), differing(&zero, &off));
            println!("  patchy: {} draws, {} failed, errors {:?}; {changed} pixels change with it, {zero_changed} with density 0", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_patchy.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: patchy pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: patchy layouts");
            assert!(changed > 0, "{scenario}: the patchy fog changed nothing");
            assert_eq!(zero_changed, 0, "{scenario}: patchy fog of density 0 changed the picture");
        }

        fn caches_for(gpu: &crate::app::model_preview::next::gpu::Gpu) -> ResourceCaches {
            ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX })
        }

        /// 06a's `sentinelhq_1b`: 200 clusters take `interior_atmos_fog_med`
        /// or `_short` (patchy `research_indoor_fog`, density 0..1) from the
        /// cluster data resource. (03a's first BSP names no fog entry in any
        /// cluster, and its `bridge_fog`, the patchy one, is named by none of
        /// 03a's clusters.)
        #[test]
        fn sentinelwalls_06a_draws_its_patchy_fog() {
            gate_patchy("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", Some(1));
        }

        /// Weather (W9b): the level's clusters name weather and its systems
        /// build; from a cluster centre whose cluster names weather the
        /// `h2 weather` stage sits before the transparents, draws with no
        /// failed pipeline and changes the picture against the frame
        /// without weather. The control: the same stage with its instance
        /// list emptied changes nothing.
        /// With `plates` (G-H2) the same gate for the background plates: the
        /// level's plates build, the `h2 weather plates` stage sits right
        /// before the particles, draws with no failed pipeline and changes
        /// the picture against the frame without plates; the control: the
        /// plates' stage with its list emptied changes nothing. The particle
        /// gate draws without plates, so each looks at its own stage.
        fn gate_weather(scenario: &str, plates: bool) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario}: {} weather entries, {} systems, {} clusters with weather", part.counts.weather_entries, part.counts.weather_systems, part.cluster_weather.len());
            for note in part.notes.iter().filter(|note| note.contains("weather")) {
                println!("  note: {note}");
            }
            assert!(part.counts.weather_entries > 0, "{scenario}: no cluster names weather");
            assert!(part.counts.weather_systems > 0, "{scenario}: no weather system built");
            println!("  {} background plates built", part.counts.weather_plates);
            if plates {
                assert!(part.counts.weather_plates > 0, "{scenario}: no background plate built");
            }
            let (on, off_toggles, stage_name) = if plates {
                (H2FrameToggles::default(), H2FrameToggles { weather_plates: false, ..H2FrameToggles::default() }, "h2 weather plates")
            } else {
                let on = H2FrameToggles { weather_plates: false, ..H2FrameToggles::default() };
                (on, H2FrameToggles { weather: false, ..on }, "h2 weather")
            };
            let mut chosen = None;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, cluster } = origin else { continue };
                if !part.cluster_weather.contains_key(&(*bsp, *cluster)) {
                    continue;
                }
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none_or(|c| (c.bsp, c.cluster) != (*bsp, *cluster)) {
                    continue;
                }
                let camera = FreeCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                part.set_frame_view(camera.view(SIZE), visible.start, false);
                chosen = Some((camera, visible));
                break;
            }
            let Some((camera, visible)) = chosen else { panic!("{scenario}: no cluster centre in a cluster that names weather") };
            let view = camera.view(SIZE);
            let desc = part.frame_toggled(on);
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (weather, transparent) = (at(stage_name), at("h2 transparent"));
            println!("  weather view at {:?}: stage {stage_name} {weather:?}, transparent {transparent:?}", camera.position);
            let (Some(weather), Some(transparent)) = (weather, transparent) else { panic!("{scenario}: no {stage_name} stage") };
            if plates {
                let next = desc.stages[weather + 1].name;
                assert!(next == "h2 weather" || weather + 1 == transparent, "{scenario}: the plates draw right before the particles (then {next})");
                assert_eq!(at("h2 weather").is_some(), next == "h2 weather");
            } else {
                assert_eq!(weather + 1, transparent, "{scenario}: the weather draws right before the transparents");
            }
            let mut caches = caches_for(gpu);
            let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(off_toggles), &scene.scene, &visible.visible, &view);
            let mut emptied = part.frame_toggled(on);
            if let Some(stage) = emptied.stages.iter_mut().find(|stage| stage.name == stage_name) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            let (changed, empty_changed) = (differing(&with, &off), differing(&empty, &off));
            println!("  weather: {} draws, {} failed, errors {:?}; {changed} pixels change with it, {empty_changed} with the stage emptied", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let suffix = if plates { "weather_plates" } else { "weather" };
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: weather pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: weather layouts");
            assert!(changed > 0, "{scenario}: {stage_name} changed nothing");
            assert_eq!(empty_changed, 0, "{scenario}: an empty {stage_name} stage changed the picture");
        }

        #[test]
        fn sentinelwalls_06a_draws_its_snow() {
            gate_weather("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", false);
        }

        #[test]
        fn deltacliffs_08a_draws_its_rain() {
            gate_weather("scenarios\\solo\\08a_deltacliffs\\08a_deltacliffs", false);
        }

        /// G-H2: 06a's `snow_heavy`/`snow_light` plates (snow sheets, the
        /// depth blend from 10 wu).
        #[test]
        fn sentinelwalls_06a_draws_its_weather_plates() {
            gate_weather("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", true);
        }

        /// G-H2: 08a's `dcr_rain_heavy` plates (rain cloud sheets).
        #[test]
        fn deltacliffs_08a_draws_its_weather_plates() {
            gate_weather("scenarios\\solo\\08a_deltacliffs\\08a_deltacliffs", true);
        }

        /// Lens flares (W9c): the level's sky lights with a flare build their
        /// reflections; from a cluster centre whose fog draws that sky, the
        /// camera turned to the light, the `h2 lens flares` stage sits after
        /// the transparents and before the postprocess, draws with no failed
        /// pipeline and changes the picture against the frame without
        /// flares. Since G-FL the sun is hidden by anything drawn in front of
        /// it, so the view is the first centre (each tried is printed) whose
        /// sky flare changes pixels; one must. The controls: the stage with
        /// its instance list emptied changes nothing; with the camera turned
        /// away from the light (the sprites behind the eye) the flares change
        /// nothing; and from a centre whose fog draws the sky but where the
        /// sun sits behind a wall (a fan of collision rays past the flare's
        /// occlusion square all hit a visible front face within 30 wu) the
        /// flare changes ≤ 2 pixels (a flare that takes no occlusion test
        /// must draw there instead). The draws hold the sky's reflections
        /// alone: the scenario lights' flares (G-FL2) have their own gate.
        fn gate_lens_flares(scenario: &str) {
            use blam_sim::render::render_lens_flares_halo2::{flare_flags, halo2_lens_flare_load, read_sky_lens_flares};
            use blam_sim::tag_files::TagProvider as _;
            use crate::app::model_preview::next::games::halo2::lens_flares::LENS_FLARE_STAGE;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!(
                "{scenario}: {} lights with a flare ({} of them scenario lights), {} reflections built ({} of the scenario lights)",
                part.counts.lens_flare_lights, part.counts.lens_flare_scenario_lights, part.counts.lens_flare_reflections, part.counts.lens_flare_light_reflections
            );
            for note in part.notes.iter().filter(|note| note.contains("lens flare")).take(8) {
                println!("  note: {note}");
            }
            assert!(part.counts.lens_flare_reflections > part.counts.lens_flare_light_reflections, "{scenario}: no sky lens flare reflection built");
            // Each flare sky's first light direction, turned by the sky; its
            // flare's occlusion radius (None: no occlusion test); and how
            // many of the sky's lights carry a flare.
            let mut light_of: HashMap<u16, ([f32; 3], Option<f32>, usize)> = HashMap::new();
            for &(sky, _) in &part.lens_flares {
                if sky == LIGHT_FLARE || light_of.contains_key(&sky) {
                    continue;
                }
                let Some(Some(definition)) = assembly.fog.skies.get(usize::from(sky)) else { continue };
                let tag = provider.read_tag("sky", &definition.tag.path).expect("the sky");
                let flares = read_sky_lens_flares(&tag.root());
                let Some(first) = flares.first() else { continue };
                let flare = halo2_lens_flare_load(&mut provider, &first.flare).expect("the sky's lens flare");
                let tested = (flare.flags & flare_flags::NO_OCCLUSION_TEST == 0).then_some(flare.occlusion_radius);
                let (sin, cos) = definition.global_sky_rotation.sin_cos();
                let d = first.direction;
                println!("  sky {sky}: {} lights with a flare; the first's {} occlusion radius {tested:?}", flares.len(), first.flare.path);
                light_of.insert(sky, ([cos * d[0] - sin * d[1], sin * d[0] + cos * d[1], d[2]], tested, flares.len()));
            }
            // A frame whose flare stage holds `sky`'s reflections alone.
            let sky_only = |sky: u16, view: View| {
                let mut desc = part.frame_toggled(H2FrameToggles::default());
                let instances: Vec<(u32, f32)> = part.lens_flares.iter().filter(|(s, _)| *s == sky).map(|&(_, i)| (i, 1.0)).collect();
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                    stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                }
                desc
            };
            let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
            let mut caches = caches_for(gpu);
            let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FreeCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
            let mut chosen = None;
            let mut wall = None;
            let mut tried = 0usize;
            'centres: for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, cluster } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none_or(|c| (c.bsp, c.cluster) != (*bsp, *cluster)) {
                    continue;
                }
                for (&sky, &(direction, tested, lights)) in &light_of {
                    let camera = look(point, direction);
                    let view = camera.view(SIZE);
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    part.set_frame_view(view, visible.start, false);
                    let fog = part.view_fog(&part.frame_inputs());
                    if !(visible.start.is_some() && fog.draw_sky && fog.sky == Some(sky)) {
                        continue;
                    }
                    // The wall control's view: the sky's only flare light,
                    // its occlusion square behind a wall.
                    if wall.is_none()
                        && lights == 1
                        && let Some(distances) = walled(&level, BspMask::single(*bsp), point, direction, tested.unwrap_or(0.0))
                    {
                        wall = Some((camera, sky, tested, distances));
                    }
                    if chosen.is_none() {
                        let (with, _) = draw_desc(gpu, &mut caches, &sky_only(sky, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried centre {:?} (bsp {bsp:?} cluster {cluster:?}) sky {sky}: {changed} pixels change with its flare", camera.position);
                        if changed > 0 {
                            chosen = Some((camera, visible, direction, sky));
                        }
                    }
                    if chosen.is_some() && wall.is_some() {
                        break 'centres;
                    }
                }
            }
            let Some((camera, visible, direction, sky)) = chosen else { panic!("{scenario}: of {tried} cluster centres whose fog draws a sky with a flare, none sees the flare") };
            let view = camera.view(SIZE);
            part.set_frame_view(view, visible.start, false);
            let full = part.frame_toggled(H2FrameToggles::default());
            let at = |name: &str| full.stages.iter().position(|stage| stage.name == name);
            let (flares, transparent, resolve) = (at(LENS_FLARE_STAGE), at("h2 transparent"), at("resolve"));
            println!("  flare view at {:?} looking {direction:?} (centre {tried} tried): stage {flares:?}, transparent {transparent:?}, resolve {resolve:?}", camera.position);
            let (Some(flares), Some(transparent), Some(resolve)) = (flares, transparent, resolve) else { panic!("{scenario}: no lens flare stage") };
            assert!(transparent < flares && flares + 1 == resolve, "{scenario}: the flares draw after the transparents, right before the postprocess");
            let (with, stats) = draw_desc(gpu, &mut caches, &sky_only(sky, view), &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
            let mut emptied = part.frame_toggled(H2FrameToggles::default());
            if let Some(stage) = emptied.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            let (changed, empty_changed) = (differing(&with, &off), differing(&empty, &off));
            println!("  flares: {} draws, {} failed, errors {:?}; {changed} pixels change with them, {empty_changed} with the stage emptied", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_lens_flares.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: flare pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: flare layouts");
            assert!(changed > 0, "{scenario}: the lens flares changed nothing");
            assert_eq!(empty_changed, 0, "{scenario}: an empty lens flare stage changed the picture");
            // Turned away: the flare sits behind the eye, its axis is 0, every
            // sprite is clipped.
            let away = look(camera.position, direction.map(|v| -v));
            let away_view = away.view(SIZE);
            let mut state = CameraClusterState::default();
            let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away_view, away_visible.start, false);
            let (away_with, _) = draw_desc(gpu, &mut caches, &sky_only(sky, away_view), &scene.scene, &away_visible.visible, &away_view);
            let (away_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
            let away_changed = differing(&away_with, &away_off);
            println!("  turned away: {away_changed} pixels change with the flares");
            assert_eq!(away_changed, 0, "{scenario}: a flare behind the eye changed the picture");
            // The sun behind a wall: hidden (≤ 2 pixels: the square's rim).
            let Some((wall_camera, wall_sky, tested, distances)) = wall else { panic!("{scenario}: no cluster centre whose fog draws a one-flare sky with its sun behind a wall") };
            let wall_view = wall_camera.view(SIZE);
            let mut state = CameraClusterState::default();
            let wall_visible = visible_level(&level, &scene, &wall_camera, SIZE, false, &mut state);
            part.set_frame_view(wall_view, wall_visible.start, false);
            let (wall_with, _) = draw_desc(gpu, &mut caches, &sky_only(wall_sky, wall_view), &scene.scene, &wall_visible.visible, &wall_view);
            let (wall_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &wall_visible.visible, &wall_view);
            let wall_changed = differing(&wall_with, &wall_off);
            println!("  sun behind a wall from {:?} (sky {wall_sky}, rays hit at {distances:?} wu): {wall_changed} pixels change with the flare", wall_camera.position);
            match tested {
                Some(_) => assert!(wall_changed <= 2, "{scenario}: the sun's flare shows through a wall ({wall_changed} pixels)"),
                None => assert!(wall_changed > 0, "{scenario}: a flare with no occlusion test is hidden by a wall"),
            }
        }

        /// Whether the sun along `direction` sits behind a wall seen from
        /// `from`: a 3 × 3 fan of rays around it, spread to 1.5 × the half
        /// angle of a sky flare's occlusion square (`radius` at
        /// `SKY_FLARE_DISTANCE`), each hits a visible front face between
        /// 0.5 and 30 wu. The hit distances.
        fn walled(level: &Level, mask: BspMask, from: blam_tags::math::RealPoint3d, direction: [f32; 3], radius: f32) -> Option<Vec<f32>> {
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            use blam_sim::render::render_lens_flares_halo2::SKY_FLARE_DISTANCE;
            const REACH: f32 = 30.0;
            let normalize = |v: [f32; 3]| {
                let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                v.map(|x| x / length)
            };
            let d = normalize(direction);
            let right = if d[2].abs() > 0.99 { [1.0, 0.0, 0.0] } else { normalize([d[1], -d[0], 0.0]) };
            let up = [right[1] * d[2] - right[2] * d[1], right[2] * d[0] - right[0] * d[2], right[0] * d[1] - right[1] * d[0]];
            let spread = 1.5 * radius / SKY_FLARE_DISTANCE;
            let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
            let mut distances = Vec::with_capacity(9);
            for a in [-1.0f32, 0.0, 1.0] {
                for b in [-1.0f32, 0.0, 1.0] {
                    let ray = normalize(std::array::from_fn(|k| d[k] + spread * (a * right[k] + b * up[k])));
                    let along = blam_tags::math::RealVector3d { i: ray[0] * REACH, j: ray[1] * REACH, k: ray[2] * REACH };
                    let hit = level.collision.test_vector(mask, from, along, flags)?;
                    let distance = hit.t * REACH;
                    if distance < 0.5 {
                        return None;
                    }
                    distances.push(distance);
                }
            }
            Some(distances)
        }

        /// Scenario light flares (G-FL2, `light_submit_lens_flares`
        /// M 0x8EC8C0): of the kit levels whose light palette names a light
        /// with a `lens flare` (a scan of the tags' strings), each prints its
        /// scenario lights with a flare and their reflections; on each that
        /// places one, from in front of a light (1, 2, 4 or 8 wu along its
        /// forward, inside a cluster, the line back to it clear), looking
        /// back at it, that light's reflections alone change the picture
        /// against the frame without flares (the first such view, each tried
        /// printed), with no failed pipeline. The control: the same light
        /// with the camera turned away (behind the eye) changes nothing. When
        /// no level places a light with a flare (the palettes name some), a
        /// NOTE says the draw checks did not run.
        fn gate_light_flares(scenarios: &[&str]) {
            use blam_sim::render::render_lens_flares_halo2::scenario_light_lens_flares;
            use crate::app::model_preview::next::games::halo2::lens_flares::LENS_FLARE_STAGE;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let mut placed = 0usize;
            let mut levels = 0usize;
            for &scenario in scenarios {
                let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
                if !file.exists() {
                    crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                    continue;
                }
                let Some(gpu) = device::gpu_for(scenario) else { return };
                levels += 1;
                let definitions = crate::core::bundled::locate_definitions_root();
                let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
                let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
                let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
                let source = LevelSource { tags_root: tags.clone(), game: GameId::Halo2, definitions_root: definitions };
                let scene = build_halo2_level_scene(&level, &source, &assembly);
                let part = scene.halo2.as_ref().expect("a Halo 2 part");
                let mut warnings = Vec::new();
                let lights = scenario_light_lens_flares(&level, &mut provider, &mut warnings);
                println!(
                    "{scenario}: {} light volumes, {} scenario lights with a flare, {} of their reflections built ({} reflections in all)",
                    level.scenario.light_volumes.len(),
                    part.counts.lens_flare_scenario_lights,
                    part.counts.lens_flare_light_reflections,
                    part.counts.lens_flare_reflections
                );
                for note in part.notes.iter().filter(|note| note.contains("lens flare")).take(8) {
                    println!("  note: {note}");
                }
                // The lights the level places, each with whether its
                // definition names a flare: shows a palette hit that no
                // placement uses apart from a flare the reader missed.
                let mut placed_lights: Vec<(String, bool)> = Vec::new();
                for light in blam_sim::objects::object_attachments_halo2::halo2_scenario_lights(&level) {
                    let flared = blam_sim::objects::object_attachments_halo2::halo2_light_load(&mut provider, &light.tag, &mut warnings).is_some_and(|d| d.has_lens_flare);
                    if !placed_lights.iter().any(|(path, _)| *path == light.tag.path) {
                        placed_lights.push((light.tag.path.clone(), flared));
                    }
                }
                println!("  placed light definitions (path, names a flare): {placed_lights:?}");
                assert_eq!(lights.len(), part.counts.lens_flare_scenario_lights, "{scenario}: the composed scenario light flares");
                if part.light_flares.is_empty() {
                    continue;
                }
                placed += 1;
                // A frame whose flare stage holds light `light`'s reflections alone.
                let light_only = |light: usize, view: View| {
                    let mut desc = part.frame_toggled(H2FrameToggles::default());
                    let instances: Vec<(u32, f32)> = part.light_flares.iter().filter(|(l, _)| *l == light).map(|&(_, i)| (i, 1.0)).collect();
                    if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                        stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                    }
                    desc
                };
                let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
                let mut caches = caches_for(gpu);
                let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FreeCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
                let mut chosen = None;
                let mut tried = 0usize;
                'lights: for light in &lights {
                    if !part.light_flares.iter().any(|(l, _)| *l == light.light) {
                        continue;
                    }
                    let (p, f) = (light.submit.position, light.submit.forward);
                    for distance in [1.0f32, 2.0, 4.0, 8.0] {
                        let eye = point3d(std::array::from_fn(|k| p[k] + f[k] * distance));
                        if level.collision.cluster_at(level.active, eye).is_none() {
                            continue;
                        }
                        let back = blam_tags::math::RealVector3d { i: -f[0] * distance * 0.9, j: -f[1] * distance * 0.9, k: -f[2] * distance * 0.9 };
                        if level.collision.test_vector(level.active, eye, back, blam_sim::physics::collision_bsp::CollisionTestFlags::front_facing()).is_some() {
                            continue;
                        }
                        let camera = look(eye, f.map(|v| -v));
                        let view = camera.view(SIZE);
                        let mut state = CameraClusterState::default();
                        let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                        if visible.start.is_none() {
                            continue;
                        }
                        part.set_frame_view(view, visible.start, false);
                        let (with, stats) = draw_desc(gpu, &mut caches, &light_only(light.light, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried light {} ({}) from {distance} wu in front: {changed} pixels change with its flare", light.light, light.submit.flare.path);
                        if changed > 0 {
                            chosen = Some((light.light, camera, f, stats));
                            break 'lights;
                        }
                    }
                }
                let Some((light, camera, forward, stats)) = chosen else { panic!("{scenario}: of {tried} views in front of a scenario light with a flare, none sees it") };
                assert_eq!(stats.pipelines_failed, 0, "{scenario}: light flare pipelines failed: {:?}", stats.errors);
                assert_eq!(stats.layout_mismatches, 0, "{scenario}: light flare layouts");
                // Turned away: the light behind the eye.
                let away = look(camera.position, forward);
                let away_view = away.view(SIZE);
                let mut state = CameraClusterState::default();
                let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
                part.set_frame_view(away_view, away_visible.start, false);
                let (away_with, _) = draw_desc(gpu, &mut caches, &light_only(light, away_view), &scene.scene, &away_visible.visible, &away_view);
                let (away_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
                let away_changed = differing(&away_with, &away_off);
                println!("  light {light} turned away: {away_changed} pixels change with its flare");
                assert_eq!(away_changed, 0, "{scenario}: a light's flare behind the eye changed the picture");
            }
            println!("{placed} of {levels} levels place a scenario light with a flare");
            if levels > 0 && placed == 0 {
                // The levels were picked by their light palettes (a scan of
                // the tags' strings); none places a palette light with a
                // flare, so the seen/turned-away checks had nothing to draw.
                // The engine count still matched the composed one per level.
                println!("NOTE: no level of {scenarios:?} places a scenario light with a flare: the flare draw checks did not run");
            }
        }

        /// Dynamic lights (W9d): the level's light volumes place sphere
        /// lights that reach receivers; from a light's own position, looking
        /// out four ways and down, the `h2 light diffuse` stage sits right
        /// after self-illumination, draws with no failed pipeline and changes
        /// the picture against the frame without lights. The controls: the
        /// stage with its instance list emptied changes nothing, and the
        /// frame toggled off has no light stage.
        fn gate_lights(scenario: &str) {
            use crate::app::model_preview::next::games::halo2::dynamic_lights::{LIGHT_ALBEDO_STAGE, LIGHT_STAGE};
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let c = part.counts;
            println!(
                "{scenario}: {} light volumes; {} dynamic lights ({} reaching), {} receivers; {} frustum left out, {} outside, {} out at rest",
                level.scenario.light_volumes.len(),
                c.dynamic_lights,
                c.lights_reaching,
                c.light_receivers,
                c.frustum_lights,
                c.lights_outside,
                c.lights_out
            );
            for note in part.notes.iter().filter(|note| note.contains("light") || note.contains("Light")).take(8) {
                println!("  note: {note}");
            }
            assert!(c.dynamic_lights > 0, "{scenario}: no dynamic light placed");
            assert!(c.light_receivers > 0, "{scenario}: no light reaches a receiver");
            assert!(part.light_receivers.clone().all(|i| scene.scene.instances[i as usize].tags == LIGHT_RECEIVER), "receivers are tagged for the light stage alone");
            assert_eq!(part.receivers.len(), c.light_receivers, "each receiver is listed for the light stage");
            let mut caches = caches_for(gpu);
            let mut chosen = None;
            'lights: for light in part.lights.iter().take(12) {
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let camera = FreeCamera { position: point3d(light.position), yaw, pitch: -0.5, fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    let view = camera.view(SIZE);
                    // The cull never keeps a receiver (rig-tagged): the
                    // light stage names those of this view itself.
                    assert!(!visible.visible.instances.iter().any(|(i, _)| part.light_receivers.contains(i)), "a receiver reached the culled set");
                    let staged = part.receivers_in_view(&view).unwrap_or_default();
                    if visible.start.is_none() || staged.is_empty() {
                        println!("  light at {:?} yaw {yaw}: start {:?}, {} receivers in view", light.position, visible.start, staged.len());
                        continue;
                    }
                    part.set_frame_view(view, visible.start, false);
                    let desc = part.frame_toggled(H2FrameToggles::default());
                    let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
                    let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { lights: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
                    let changed = differing(&with, &off);
                    println!(
                        "  light at {:?} (radius {}, colour {:?}) yaw {yaw}: {} receivers in view, {changed} pixels change, {} draws, {} failed",
                        light.position,
                        light.shine.radius,
                        light.shine.diffuse,
                        staged.len(),
                        stats.draws,
                        stats.pipelines_failed
                    );
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: light pipelines failed: {:?}", stats.errors);
                    assert_eq!(stats.layout_mismatches, 0, "{scenario}: light layouts");
                    if changed > 0 {
                        chosen = Some((camera, visible, desc, with, off, changed));
                        break 'lights;
                    }
                }
            }
            let Some((camera, visible, desc, with, off, changed)) = chosen else { panic!("{scenario}: no light changed the picture from its own position") };
            let view = camera.view(SIZE);
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (albedo_at, lights_at, selfillum) = (at(LIGHT_ALBEDO_STAGE), at(LIGHT_STAGE), at("h2 self-illumination"));
            assert!(
                selfillum.is_some() && albedo_at == selfillum.map(|s| s + 1) && lights_at == selfillum.map(|s| s + 2),
                "{scenario}: the albedo then the diffuse stage follow self-illumination ({albedo_at:?}, {lights_at:?}, {selfillum:?})"
            );
            assert!(changed > 0);
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("lights", &with), ("lights_off", &off)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            // The controls: an emptied light stage changes nothing; toggled
            // off, no light stage.
            let mut emptied = desc.clone();
            for stage in emptied.stages.iter_mut().filter(|stage| stage.name == LIGHT_STAGE || stage.name == LIGHT_ALBEDO_STAGE) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            let empty_changed = differing(&empty, &off);
            println!("  control: {empty_changed} pixels change with the light stage emptied");
            assert_eq!(empty_changed, 0, "{scenario}: an empty light stage changed the picture");
            assert!(!part.frame_toggled(H2FrameToggles { lights: false, ..H2FrameToggles::default() }).stages.iter().any(|stage| stage.name == LIGHT_STAGE));
        }

        #[test]
        fn midship_draws_its_dynamic_lights() {
            gate_lights("scenarios\\multi\\midship\\midship");
        }

        /// Lightmap shadows (G-H2b): the level's units cast; from 5 wu off a
        /// caster and 3 up, looking at it four ways, the frame stages its
        /// silhouette, the two blurs and the apply right before
        /// self-illumination, draws them with no failed pipeline, and the
        /// picture darkens against the frame without shadows. The
        /// controls: the generate stage emptied (a white map) changes
        /// nothing, the apply stage emptied changes nothing, and the frame
        /// toggled off stages no shadow.
        fn gate_shadows(scenario: &str) {
            use crate::app::model_preview::next::games::halo2::shadows::{APPLY_STAGE, BLUR_STAGE, GENERATE_STAGE, SHADOW_MIRROR, SHADOW_RECEIVER};
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let c = part.counts;
            println!("{scenario}: {} objects; {} lightmap shadow casters, {} receivers; blur quad {:?}", c.objects, c.shadow_casters, c.shadow_receivers, part.shadow_blur);
            for note in part.notes.iter().filter(|note| note.contains("shadow")).take(8) {
                println!("  note: {note}");
            }
            assert!(c.shadow_casters > 0, "{scenario}: no object casts a lightmap shadow");
            assert!(part.shadow_blur.is_some(), "{scenario}: the blur blob did not build");
            for caster in part.shadows.casters() {
                assert_eq!(scene.scene.instances[caster.mirror as usize].tags, SHADOW_MIRROR);
                assert!(caster.receivers.iter().all(|&i| scene.scene.instances[i as usize].tags == SHADOW_RECEIVER));
            }
            let mut caches = caches_for(gpu);
            let mut chosen = None;
            'casters: for caster in part.shadows.casters().iter().take(16) {
                let c = caster.light.center;
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let position = [c[0] - 5.0 * yaw.cos(), c[1] - 5.0 * yaw.sin(), c[2] + 3.0];
                    let camera = FreeCamera { position: point3d(position), yaw, pitch: -(3.5f32 / 5.0).atan(), fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    let view = camera.view(SIZE);
                    assert!(!visible.visible.instances.iter().any(|(i, _)| *i == caster.mirror || caster.receivers.contains(i)), "a shadow copy reached the culled set");
                    if visible.start.is_none() {
                        continue;
                    }
                    part.set_frame_view(view, visible.start, false);
                    let desc = part.frame_toggled(H2FrameToggles::default());
                    if !desc.stages.iter().any(|stage| stage.name == APPLY_STAGE) {
                        println!("  caster {} yaw {yaw}: no shadow staged", caster.object);
                        continue;
                    }
                    let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
                    let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { shadows: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
                    let changed = differing(&with, &off);
                    println!("  caster {} at {c:?} yaw {yaw}: {changed} pixels change, {} draws, {} failed", caster.object, stats.draws, stats.pipelines_failed);
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: shadow pipelines failed: {:?}", stats.errors);
                    assert_eq!(stats.layout_mismatches, 0, "{scenario}: shadow layouts");
                    if changed > 0 {
                        // Shadows only darken.
                        let brighter = with.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).filter(|(w, o)| w[..3].iter().zip(&o[..3]).any(|(p, q)| *p > q.saturating_add(2))).count();
                        assert_eq!(brighter, 0, "{scenario}: a shadow brightened {brighter} pixels");
                        chosen = Some((camera, visible, desc, with, off, changed));
                        break 'casters;
                    }
                }
            }
            let Some((camera, visible, desc, with, off, changed)) = chosen else { panic!("{scenario}: no caster's shadow changed the picture") };
            let view = camera.view(SIZE);
            let names: Vec<&str> = desc.stages.iter().map(|stage| stage.name).collect();
            let selfillum = names.iter().position(|n| *n == "h2 self-illumination").expect("self-illumination");
            let first = names.iter().position(|n| *n == GENERATE_STAGE).expect("a generate stage");
            assert_eq!(&names[first..first + 4], [GENERATE_STAGE, BLUR_STAGE, BLUR_STAGE, APPLY_STAGE]);
            assert!(first < selfillum && names[first..selfillum].iter().all(|n| [GENERATE_STAGE, BLUR_STAGE, APPLY_STAGE].contains(n)), "{scenario}: the shadow stages sit right before self-illumination");
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("shadows", &with), ("shadows_off", &off)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            assert!(changed > 0);
            // The controls: no silhouette (a white map) and no receiver each
            // leave the picture as it was.
            let emptied = |name: &str| {
                let mut copy = desc.clone();
                for stage in copy.stages.iter_mut().filter(|stage| stage.name == name) {
                    let own = stage.view.as_ref().map_or(view, |v| v.view);
                    stage.view = Some(Arc::new(StageView { view: own, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
                }
                copy
            };
            for name in [GENERATE_STAGE, APPLY_STAGE] {
                let (empty, _) = draw_desc(gpu, &mut caches, &emptied(name), &scene.scene, &visible.visible, &view);
                let empty_changed = differing(&empty, &off);
                println!("  control: {empty_changed} pixels change with {name} emptied");
                assert_eq!(empty_changed, 0, "{scenario}: an emptied {name} stage changed the picture");
            }
            assert!(!part.frame_toggled(H2FrameToggles { shadows: false, ..H2FrameToggles::default() }).stages.iter().any(|stage| stage.name == APPLY_STAGE));
        }

        /// 06a's first BSP: its placed Marines, Elites and vehicles cast.
        #[test]
        fn sentinelwalls_06a_draws_its_lightmap_shadows() {
            gate_shadows("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls");
        }

        /// The rest poses gate (G-H2c): the level composed with rest poses
        /// and without. Posed, some objects take a pose (a placed biped
        /// among them) and the notes say why the rest keep their default;
        /// unposed, none does, and both place the same objects at the same
        /// instances. A posed biped's mesh differs from its default-pose
        /// mesh, and drawn (no failed pipeline) the picture differs where
        /// it stands: the must-fail control, a pose that changes nothing.
        /// The controls that must agree: an object left unposed has the
        /// same vertices in both scenes, and the unposed scene drawn twice
        /// changes no pixel.
        fn gate_rest_poses(scenario: &str) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let posed_scene = build_halo2_level_scene_posed(&level, &source, &assembly, true);
            let bind_scene = build_halo2_level_scene_posed(&level, &source, &assembly, false);
            let posed = posed_scene.halo2.as_ref().expect("a Halo 2 part");
            let bind = bind_scene.halo2.as_ref().expect("a Halo 2 part");
            let kind_of = |object: usize| level.objects.get(object).and_then(|o| level.scenario.placements.get(o.placement as usize)).map(|p| p.kind);
            let mut by_kind: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for &(_, object) in &posed.posed_objects {
                *by_kind.entry(format!("{:?}", kind_of(object))).or_default() += 1;
            }
            println!("{scenario}: {} objects, {} posed ({} posed models) {by_kind:?}; unposed scene: {} posed", posed.counts.objects, posed.counts.objects_posed, posed.counts.posed_models, bind.counts.objects_posed);
            for note in posed.notes.iter().filter(|note| note.contains("pose")).take(12) {
                println!("  note: {note}");
            }
            assert!(posed.counts.objects_posed > 0, "{scenario}: no object took a rest pose");
            assert_eq!(posed.counts.objects_posed, posed.posed_objects.len());
            assert_eq!(bind.counts.objects_posed, 0, "{scenario}: the unposed scene posed an object");
            assert!(bind.posed_objects.is_empty());
            assert_eq!(posed.counts.objects, bind.counts.objects);
            assert_eq!(posed.objects, bind.objects, "{scenario}: the objects sit at the same instances");
            let vertices = |scene: &LevelScene, instance: u32| Arc::clone(&scene.scene.meshes[scene.scene.instances[instance as usize].mesh.0 as usize].desc.vertices);
            let bipeds: Vec<(u32, usize)> = posed.posed_objects.iter().copied().filter(|&(_, object)| kind_of(object) == Some(ObjectType::Biped)).collect();
            assert!(!bipeds.is_empty(), "{scenario}: no placed biped took a rest pose");
            for &(instance, object) in &bipeds {
                assert_ne!(vertices(&posed_scene, instance), vertices(&bind_scene, instance), "{scenario}: biped {object}'s posed mesh is its default pose");
            }
            // The control that must agree: an object left unposed.
            let unposed = posed.objects.clone().find(|instance| !posed.posed_objects.iter().any(|(i, _)| i == instance));
            if let Some(instance) = unposed {
                assert_eq!(vertices(&posed_scene, instance), vertices(&bind_scene, instance), "{scenario}: an unposed object's mesh changed");
            }
            let mut posed_caches = caches_for(gpu);
            let mut bind_caches = caches_for(gpu);
            let mut chosen = None;
            'bipeds: for &(instance, object) in bipeds.iter().take(24) {
                let t = posed_scene.scene.instances[instance as usize].transform;
                let at = [t[9], t[10], t[11] + 0.6];
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let position = [at[0] - 2.5 * yaw.cos(), at[1] - 2.5 * yaw.sin(), at[2] + 0.3];
                    let camera = FreeCamera { position: point3d(position), yaw, pitch: -(0.3f32 / 2.5).atan(), fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &posed_scene, &camera, SIZE, false, &mut state);
                    if visible.start.is_none() || !visible.visible.instances.iter().any(|(i, _)| *i == instance) {
                        continue;
                    }
                    let view = camera.view(SIZE);
                    posed.set_frame_view(view, visible.start, false);
                    let (with, stats) = draw_desc(gpu, &mut posed_caches, &posed.frame_toggled(H2FrameToggles::default()), &posed_scene.scene, &visible.visible, &view);
                    bind.set_frame_view(view, visible.start, false);
                    let bind_desc = bind.frame_toggled(H2FrameToggles::default());
                    let (without, bind_stats) = draw_desc(gpu, &mut bind_caches, &bind_desc, &bind_scene.scene, &visible.visible, &view);
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: posed pipelines failed: {:?}", stats.errors);
                    assert_eq!(bind_stats.pipelines_failed, 0, "{scenario}: default-pose pipelines failed: {:?}", bind_stats.errors);
                    let changed = differing(&with, &without);
                    println!("  biped {object} yaw {yaw}: {changed} pixels change, {} draws", stats.draws);
                    if changed > 0 {
                        // The control that must agree: the same frame drawn again.
                        let (again, _) = draw_desc(gpu, &mut bind_caches, &bind_desc, &bind_scene.scene, &visible.visible, &view);
                        assert_eq!(differing(&without, &again), 0, "{scenario}: the default-pose frame does not repeat");
                        chosen = Some((with, without, changed));
                        break 'bipeds;
                    }
                }
            }
            let Some((with, without, changed)) = chosen else { panic!("{scenario}: no posed biped changed the picture") };
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("rest_pose", &with), ("rest_pose_off", &without)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            assert!(changed > 0);
        }

        /// 06a's placed Marines and Elites stand in their idle.
        #[test]
        fn sentinelwalls_06a_draws_its_rest_poses() {
            gate_rest_poses("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls");
        }

        #[test]
        fn headlong_draws_its_sun_flare() {
            gate_lens_flares("scenarios\\multi\\headlong\\headlong");
        }

        #[test]
        fn waterworks_draws_its_sun_flare() {
            gate_lens_flares("scenarios\\multi\\waterworks\\waterworks");
        }

        /// The levels whose light palette names a light with a `lens flare`
        /// (`frustum_red` → `emerg_flare`, turf's fire and hinge light,
        /// street_sweeper's hanging light, 01a's spot), by a scan of the kit's
        /// tag strings; whether a placement uses one is what the gate prints.
        #[test]
        fn scenario_lights_draw_their_flares() {
            gate_light_flares(&[
                "scenarios\\multi\\waterworks\\waterworks",
                "scenarios\\multi\\midship\\midship",
                "scenarios\\multi\\halo\\warlock\\warlock",
                "scenarios\\multi\\turf\\turf",
                "scenarios\\multi\\street_sweeper\\street_sweeper",
                "scenarios\\solo\\01a_tutorial\\01a_tutorial",
            ]);
        }

        /// Decorators (H2-D): a camera framing the first decorator instance
        /// (3 wu back and 1.5 up from its bounds' centre, looking at it)
        /// gathers its leaf and draws it with no failed pipeline; the
        /// control, the same frame with the gather emptied, must differ.
        fn gate_decorators(scenario: &str, level: &Level, scene: &LevelScene, part: &Halo2Part, gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches) {
            let counts = part.counts;
            println!(
                "  decorators: {} placements, {} drawn, {} instances, {} materials",
                counts.decorator_placements, counts.decorators_drawn, counts.decorator_instances, counts.decorator_materials
            );
            if part.decorators.is_empty() {
                println!("  decorators: none in {scenario}");
                return;
            }
            let octree = part.decorator_octree.as_ref().expect("the decorators' octree");
            let framing = |instance: u32| {
                let placed = &scene.scene.instances[instance as usize];
                let bounds = scene.scene.meshes[placed.mesh.0 as usize].desc.bounds;
                let centre = crate::app::model_preview::next::scene::bounds::transform_point(&placed.transform, bounds.center());
                let look = [3.0f32, 0.0, -1.5];
                let length = (look[0] * look[0] + look[2] * look[2]).sqrt();
                (centre, FreeCamera { position: point3d([centre[0] - 3.0, centre[1], centre[2] + 1.5]), yaw: 0.0, pitch: (look[2] / length).asin(), fov_y: 0.0, speed: 1.0 })
            };
            // The first of up to 256 decorator instances whose leaf the
            // gather keeps from its framing camera; each miss's numbers
            // printed for the first.
            let mut chosen = None;
            for instance in part.decorators.clone().take(256) {
                let (centre, camera) = framing(instance);
                let gathered = gather_decorators(octree, &part.decorator_cells, &camera.view(SIZE));
                if gathered.contains(&instance) {
                    chosen = Some((instance, camera));
                    break;
                }
                if instance == part.decorators.start {
                    let leaf = part.decorator_cells.iter().find(|(_, list)| list.contains(&instance)).map(|(cell, _)| *cell);
                    let planes: Vec<[f32; 4]> = camera.view(SIZE).frustum().iter().map(|p| [-p[0], -p[1], -p[2], -p[3]]).collect();
                    let leaves = octree.visible_cells(camera.view(SIZE).position, &planes);
                    let box_only = octree.visible_cells(camera.view(SIZE).position, &[]);
                    println!(
                        "  decorator gather miss: instance {instance} centre {centre:?} leaf {leaf:?}, {} leaves in view ({} in the box alone), leaf corner {:?}, {} gathered",
                        leaves.len(),
                        box_only.len(),
                        box_only.iter().find(|(cell, _)| Some(*cell) == leaf).map(|(_, corner)| *corner),
                        gathered.len()
                    );
                }
            }
            let Some((instance, camera)) = chosen else { panic!("{scenario}: no decorator's leaf is gathered from its framing camera") };
            let mut state = CameraClusterState::default();
            let seen = visible_level(level, scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, seen.start, true);
            // Gathered (the game's leaves, not the walk): the instance is in
            // a decorator stage's own list.
            let desc = part.frame_options(false, true, true);
            let in_view = desc.stages.iter().filter(|stage| stage.name == "h2 decorators").any(|stage| stage.view.as_ref().and_then(|v| v.visible.as_ref()).is_some_and(|v| v.instances.iter().any(|(i, _)| *i == instance)));
            let (with, stats) = draw_desc(gpu, caches, &desc, &scene.scene, &seen.visible, &view);
            let (bare, _) = draw_desc(gpu, caches, &part.frame_options(false, true, false), &scene.scene, &seen.visible, &view);
            let changed = differing(&with, &bare);
            println!("  decorator view: instance {instance} in view {in_view}, {} draws, {} failed, errors {:?}; {changed} pixels change without the decorators", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_decorators.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: decorator pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: decorator layouts");
            assert!(in_view && changed > 0, "{scenario}: the decorator framed changed nothing");
        }

        /// Water (H2-D): a camera 3 wu above the water's plane over the
        /// first structure cluster, looking down a little, every cluster
        /// drawn: the frame draws the grid with no failed pipeline; the
        /// control, the frame with the water stage empty, must differ.
        fn gate_water(scenario: &str) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let water = level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())).expect("a drawn water definition");
            println!("{scenario}: water {:?} at height {}, fov {}, composed {}", water.shader.as_ref().map(|s| &s.path), water.height, water.fov, part.counts.water);
            for note in part.notes.iter().filter(|n| n.starts_with("water")) {
                println!("  note: {note}");
            }
            let instance = part.water.expect("the water grid composed");
            // Over open water: of a 5 × 5 grid over each cluster's bounds, the
            // first point 3 wu above the plane that is in a cluster with
            // nothing of the collision down to just above the plane (the
            // seabed under it does not count).
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            let mut tried = 0;
            let open = scene.origins.iter().enumerate().find_map(|(i, origin)| {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { return None };
                let bounds = scene.scene.meshes[scene.scene.instances[i].mesh.0 as usize].desc.bounds;
                let mask = BspMask::single(*bsp);
                (0..25).find_map(|k| {
                    let along = |axis: usize, step: usize| bounds.min[axis] + (bounds.max[axis] - bounds.min[axis]) * (step as f32 + 0.5) / 5.0;
                    let point = point3d([along(0, k % 5), along(1, k / 5), water.height + 3.0]);
                    tried += 1;
                    level.collision.cluster_at(mask, point)?;
                    let down = blam_tags::math::RealVector3d { i: 0.0, j: 0.0, k: -2.95 };
                    level.collision.test_vector(mask, point, down, CollisionTestFlags::front_facing()).is_none().then_some(point)
                })
            });
            println!("  water camera: {tried} points tried, found {open:?}");
            let Some(position) = open else { panic!("{scenario}: no cluster column over open water") };
            let camera = FreeCamera { position, yaw: 0.0, pitch: -0.3, fov_y: 0.0, speed: 1.0 };
            let mut state = CameraClusterState::default();
            let seen = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, seen.start, true);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (with, stats) = draw_desc(gpu, &mut caches, &part.frame_options(false, true, true), &scene.scene, &seen.visible, &view);
            let (bare, _) = draw_desc(gpu, &mut caches, &part.frame_options(false, false, true), &scene.scene, &seen.visible, &view);
            let changed = differing(&with, &bare);
            println!("  water view: instance {instance}, {} draws, {} failed, {} layout mismatches, errors {:?}; {changed} pixels change without the water", stats.draws, stats.pipelines_failed, stats.layout_mismatches, stats.errors.iter().take(4).collect::<Vec<_>>());
            // Where it fails: the water stage's own draws and triangles (with
            // less without), any pixel it moves at all, and two probes with
            // the stage's state replaced: (a) no cull, depth always, no
            // blend — whether the grid reaches the screen; (b) the same with
            // the reversed depth test — whether the scene hides it. (a) > 0
            // with the real frame 0 says the pass's own cull, depth or blend
            // (or its colour matching the frame it refracts) is why.
            let (_, bare_stats) = draw_desc(gpu, &mut caches, &part.frame_options(false, false, true), &scene.scene, &seen.visible, &view);
            let any = with.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
            println!(
                "  water stage: {} draws, {} triangles more than without; {any} pixels differ at all; reflection stages in frame: {:?}",
                stats.draws.saturating_sub(bare_stats.draws),
                stats.triangles.saturating_sub(bare_stats.triangles),
                part.frame_options(false, true, true).stages.iter().map(|stage| stage.name).filter(|name| name.contains("water")).collect::<Vec<_>>()
            );
            let probe = |compare: wgpu::CompareFunction, caches: &mut ResourceCaches| {
                use crate::app::model_preview::next::gpu::pipeline::{CompareKey, CullKey, PassState};
                let mut desc = part.frame_options(false, true, true);
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.entry == entries::WATER) {
                    stage.state_override = Some(PassState { depth_compare: CompareKey::new(compare), cull: CullKey::NONE, depth_write: false, ..PassState::opaque() });
                }
                let (pixels, _) = draw_desc(gpu, caches, &desc, &scene.scene, &seen.visible, &view);
                differing(&pixels, &bare)
            };
            // The target's alpha right before the water draws (after layer 6
            // or the alpha clear), and what the water changes: the frame cut
            // just before and just after the `h2 water` stage.
            {
                let full = part.frame_options(false, true, true);
                if let Some(at) = full.stages.iter().position(|stage| stage.entry == entries::WATER) {
                    let cut = |end: usize| FrameDesc { stages: full.stages[..end].to_vec(), ..full.clone() };
                    let (before, _) = draw_desc(gpu, &mut caches, &cut(at), &scene.scene, &seen.visible, &view);
                    let (after, _) = draw_desc(gpu, &mut caches, &cut(at + 1), &scene.scene, &seen.visible, &view);
                    let alphas: Vec<u8> = before.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
                    let zero = alphas.iter().filter(|a| **a == 0).count();
                    let mean = alphas.iter().map(|a| f64::from(*a)).sum::<f64>() / alphas.len().max(1) as f64;
                    let moved = before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
                    println!(
                        "  water alpha before the draw: mean {mean:.1}, {zero} pixels at 0; the draw moves {moved} pixels; stages before it: {:?}",
                        full.stages[..at].iter().rev().take(4).map(|stage| stage.name).collect::<Vec<_>>()
                    );
                }
            }
            let reaches = probe(wgpu::CompareFunction::Always, &mut caches);
            let tested = probe(crate::app::model_preview::next::gpu::DEPTH_COMPARE, &mut caches);
            println!("  water probes: (a) no cull, depth always, no blend: {reaches} pixels; (b) depth tested: {tested} pixels");
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_water.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: water pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: water layout");
            assert!(changed > 0, "{scenario}: the water changed nothing");
        }

        #[test]
        fn zanzibar_draws_its_water() {
            gate_water("scenarios\\multi\\zanzibar\\zanzibar");
        }

        #[test]
        fn ascension_draws_its_lightmapped_structure() {
            gate_level("scenarios\\multi\\ascension\\ascension", true);
        }

        #[test]
        fn oldmombasa_03a_draws_its_lightmapped_structure() {
            gate_level("scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa", true);
        }

        #[test]
        fn highcharity_07a_draws_its_lightmapped_structure() {
            gate_level("scenarios\\solo\\07a_highcharity\\07a_highcharity", true);
        }
    }
}
