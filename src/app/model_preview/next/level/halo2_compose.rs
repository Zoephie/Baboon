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
use blam_sim::objects::object_placement::{CreatedObject, ObjectType};
use blam_sim::scenario::scenario::Placement;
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
use blam_sim::render::render_layers_dx9::Dx9Layer;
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
use crate::app::model_preview::next::scene::PickId;
use crate::app::model_preview::next::scene::SortPoint;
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
        holograms: false,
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
    /// Decals the started effects' `decal` parts made and drawn (H2-FX-AUDIT).
    pub effect_decals: usize,
    /// Decorator placements read, drawn, their instances and materials.
    pub decorator_placements: usize,
    pub decorators_drawn: usize,
    pub decorator_instances: usize,
    pub decorator_materials: usize,
    /// Water grids composed (0 or 1).
    pub water: usize,
    /// Structure parts given the planar fog pass (both implementations).
    pub fog_parts: usize,
    /// Object model parts given the planar fog pass (each implementation
    /// counted).
    pub object_fog_parts: usize,
    /// Patchy fog passes built from the kit (of 4) and patchy fog tags read.
    pub patchy_passes: usize,
    pub patchy_definitions: usize,
    /// Parts drawing render layer 17 (template layer `bloom`).
    pub bloom_parts: usize,
    /// Objects whose definition has change colours, and objects with
    /// functions (W9b).
    pub object_change_colors: usize,
    pub object_functions: usize,
    /// Parts drawn in a hologram group (H2-HOLO): an object whose model's
    /// `hologram control function` is up, its own passes and its hologram
    /// shader's.
    pub hologram_parts: usize,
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
    /// Objects whose `sh prt` passes draw, lit at their probe (F16 H2-MAT).
    pub prt_objects: usize,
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
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub structure: Range<u32>,
    /// The objects' instances.
    #[allow(dead_code)]
    pub objects: Range<u32>,
    /// The objects drawn in their rest pose (G-H2c): instance and index in
    /// the level's objects.
    #[allow(dead_code)]
    pub posed_objects: Vec<(u32, usize)>,
    /// The runtime decals' instances, and each one's index in the
    /// assembly's `decals`.
    #[allow(dead_code)]
    pub decals: Range<u32>,
    #[allow(dead_code)]
    pub decal_sources: Vec<usize>,
    /// The decorators' instances.
    #[allow(dead_code)]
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
    /// Whether the drawn water's pass reads `GLOBAL water refraction`
    /// (extern 20): `render_water` then copies the frame before its alpha
    /// clear; otherwise the copy is the first extern-20 draw's
    /// (`rasterizer_dx11_visible_section.cpp`, halo2_mcc_tool `sub_B3A9D0`
    /// → `sub_8E2C00`), after the clear and the water ([`Self::frame_toggled`]).
    pub water_reads_frame_copy: bool,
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
    /// Each effect feed's cluster (its object's), for the particle fog's
    /// per-system c15.w ([`particle_fog_in_cluster`](crate::app::model_preview::next::games::halo2::level::particle_fog_in_cluster)).
    pub effect_clusters: Vec<Option<(BspIndex, u16)>>,
    /// The effect instances of `expensive visibility` systems, in no cluster:
    /// every view draws them (H2-FX-AUDIT).
    pub expensive_effects: Vec<u32>,
    /// Each weather particle system's palette entry and instance, each
    /// cluster's weather palette entry (those with a weather system), the
    /// weights the systems read this view, and the portal graph the weights
    /// are measured on (W9b).
    pub weather: Vec<(usize, u32)>,
    pub cluster_weather: HashMap<(BspIndex, u16), usize>,
    pub weather_shared: Arc<crate::app::model_preview::next::games::halo2::weather::H2WeatherShared>,
    /// Each background plate element and its screen quad's instance (G-H2).
    pub weather_plates: Vec<(crate::app::model_preview::next::games::halo2::weather_plates::H2WeatherPlate, u32)>,
    /// Objects' light volumes and liquids (H2-FX-AUDIT), drawn with the
    /// particles.
    pub sprites: Option<crate::app::model_preview::next::games::halo2::level_volumes::Halo2LevelSprites>,
    pub portals: Arc<blam_sim::visibility::visibility_collection::PortalGraph>,
    /// Each lens flare reflection's sky (scenario sky index) and instance
    /// (W9c); a scenario light's reflections carry [`LIGHT_FLARE`].
    pub lens_flares: Vec<(u16, u32)>,
    /// Each scenario light reflection's `light volumes` index and instance
    /// (G-FL2; also in [`Self::lens_flares`]).
    pub light_flares: Vec<(usize, u32)>,
    /// Objects' flares at rest (G-H2d) and each reflection's source (index in
    /// `object_flare_sources`) and instance (also in [`Self::lens_flares`], as [`LIGHT_FLARE`]).
    #[allow(dead_code)]
    pub object_flare_sources: Vec<H2ObjectFlare>,
    pub object_flares: Vec<(usize, u32)>,
    /// The skies' suns (H2-SUN, `games::halo2::sun_glow`): each sky light
    /// whose flare is a sun, its square and halo instances.
    pub sun_glow: crate::app::model_preview::next::games::halo2::sun_glow::H2SunGlow,
    /// The dynamic lights placed and their receivers' instances (W9d).
    pub lights: Vec<H2DynamicLight>,
    #[allow(dead_code)]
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
    /// Each object instance and every cluster its sphere reaches (the
    /// object partition): the planar fog layer takes it as inside the fog
    /// when any of them is (see [`Self::planar_split`]).
    pub object_clusters: Vec<(u32, Vec<(BspIndex, u16)>)>,
    /// The view's fog as the planar fog materials read it.
    pub fog_view: H2FogShared,
    /// The planar fog pass's materials (implementations 0, 1 and 2), which
    /// an object built later (`H2ObjectBuilder::for_patch`) gives its list-0
    /// parts as the level build did.
    pub fog_materials: [Option<MaterialId>; 3],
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
    #[allow(dead_code)]
    pub notes: Vec<String>,
    #[allow(dead_code)]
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
    #[cfg(test)]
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
        settings.options.holograms = self.counts.hologram_parts > 0;
        settings
    }

    /// Whether effect scenery's particles have anything to draw (W11): the
    /// level frame's `options.particles`.
    pub fn particles_drawn(&self) -> bool {
        (!self.effects.is_empty() && self.effect_counts.drawn > 0) || self.sprites.is_some()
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
        // The particles' fog (`particle.vertex_shader`'s c12..c15, set once
        // per window by `rasterizer_fog_set_vertex_constants` M `0x934BA0`):
        // every effect's alpha takes what the view's fogs let through.
        let particle_fog = (fog && settings.options.world)
            .then(|| crate::app::model_preview::next::games::halo2::level::particle_fog(&view_fog, inputs.view.position, inputs.view.forward));
        let planar_tag = view_fog.planar.tag.as_ref().map(|tag| tag.path.clone());
        for (at, feed) in self.effect_feeds.iter().enumerate() {
            let in_fog = self.effect_clusters.get(at).copied().flatten().zip(planar_tag.as_deref()).is_some_and(|((bsp, cluster), tag)| cluster_in_planar_fog(&self.fog, bsp, cluster, tag));
            feed.set_h2_fog(particle_fog.map(|fog| crate::app::model_preview::next::games::halo2::level::particle_fog_in_cluster(fog, in_fog)));
        }
        // The same constants for every pass's vertex fog (the
        // `transparent_generic*` stages' `oD1`); with the fog off, none
        // (c15 zero lets everything through).
        if let Ok(mut shared) = self.fog_view.lock() {
            *shared = H2FogView {
                rows: fog_rows(&view_fog, inputs.view.position, inputs.view.forward),
                vertex: particle_fog.map_or([[0.0; 4]; 4], |fog| fog.rows),
                fog: view_fog.clone(),
            };
        }
        if let Some(at) = frame.stages.iter().position(|stage| stage.entry == FOG_LAYER_PLANAR) {
            let stage = frame.stages.remove(at);
            if let Some(split) = planar {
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
            use crate::app::model_preview::next::games::halo2::water::{WATER_REFLECTION_INDEX, WATER_REFLECTION_TARGET, mirrored_view};
            if frame.targets.len() == WATER_REFLECTION_INDEX {
                frame.targets.push(crate::app::model_preview::next::games::halo2::water::reflection_target());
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
        // H2-TUNNEL: the refraction copy (`GLOBAL water refraction`, target
        // 22) when the water's own pass does not read it: MCC copies the
        // frame lazily, at the first draw whose pass needs extern 20
        // (`sub_B3A9D0` → `sub_8E2C00`, once a frame), so after
        // `render_water`'s alpha clear and the water. The copy's alpha is
        // then the clear's 0 wherever the water did not draw, and a water
        // pool reading it (`water_pool`'s output alpha is the refraction's)
        // leaves the frame as it is there. One copy before the transparents
        // (the first extern-20 draw among them) `[deviation: the game's is at
        // that draw]`.
        if water && self.water.is_some() && !self.water_reads_frame_copy {
            move_frame_copy_after_water(&mut frame);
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
        // `suns_draw` (H2-SUN): after the shadows, whose targets come first.
        if toggles.lens_flares && settings.options.world {
            self.add_sun_glow(&mut frame, &inputs, &view_fog, &settings);
        }
        frame
    }

    /// `suns_draw` in `rasterizer_postprocess_scene` (H2-SUN): the sun of
    /// the sky the view's fog draws (`games::halo2::sun_glow`), its share of
    /// the sky fog set, its stages before the gamma pass. False when no sun
    /// draws.
    pub fn add_sun_glow(&self, frame: &mut FrameDesc, inputs: &H2FrameInputs, view_fog: &Halo2RenderFog, settings: &H2ViewSettings) -> bool {
        use crate::app::model_preview::next::games::halo2::sun_glow::sun_glow_stages_at;
        let sky = view_fog.sky.filter(|_| view_fog.draw_sky);
        let Some(source) = self.sun_glow.visible(&inputs.view, sky) else { return false };
        self.sun_glow.set_sky_fog_alpha(settings.fog.sky_alpha);
        sun_glow_stages_at(frame, &inputs.view, source)
    }

    /// `render_lightmap_shadows` (step 7, G-H2b): this view's casters
    /// (`H2ShadowShared::frame_alphas`), their alphas shared with the apply
    /// material, and each drawn caster's stages right before
    /// self-illumination. False when nothing casts.
    pub fn add_shadows(&self, frame: &mut FrameDesc, view: &View) -> bool {
        use crate::app::model_preview::next::games::halo2::shadows::shadow_stages_at;
        let casters = self.shadows.casters();
        if casters.is_empty() {
            return false;
        }
        // The view's tracker on the view's clock (`H2ShadowShared::frame_alphas`).
        let alphas = self.shadows.frame_alphas(view);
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

    /// The structure copies and the objects by planar fog implementation,
    /// from `visibility_collection_get_section_flags` (M `0x57C0A0`), which
    /// gives objects their render flags too (an object is inside this fog
    /// when a cluster listing it is; `[deviation]`: the game ORs only the
    /// clusters its walk visits, here every cluster the object's sphere
    /// reaches):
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
        planar_split_instances(&self.fog, tag.map(|tag| tag.path.as_str()), flags, &self.structure_clusters, &self.object_clusters)
    }
}

/// [`Halo2Part::planar_split`] over `structure` (copy, BSP, cluster) and
/// The level frame's `frame copy` moved from before the water to right
/// after the `h2 water` stage (`H2Frame::frame_toggled`, H2-TUNNEL). No
/// change when either is missing or the copy already follows the water.
pub fn move_frame_copy_after_water(frame: &mut FrameDesc) {
    let Some(copy) = frame.stages.iter().position(|stage| stage.name == "frame copy") else { return };
    let Some(water) = frame.stages.iter().position(|stage| stage.entry == entries::WATER) else { return };
    if copy > water {
        return;
    }
    let stage = frame.stages.remove(copy);
    frame.stages.insert(water, stage);
}

/// `objects` (instance, the clusters listing it) for the planar fog `tag`
/// (`None`: no cluster is in it). Objects take the structure's flags
/// (`visibility_collection_get_section_flags`, Sapien `0x673E70`, called
/// for objects by `0x6732C0`), their `0x400` set when any cluster listing
/// them is in this fog (the object walk `0x6746F0`, from `0x671700`, ORs
/// `0x400` per cluster by `structure_cluster_in_planar_fog`).
pub fn planar_split_instances(fog: &Halo2FogLevel, tag: Option<&str>, flags: PlanarFlags, structure: &[(u32, BspIndex, u16)], objects: &[(u32, Vec<(BspIndex, u16)>)]) -> [Vec<u32>; 3] {
    let in_fog = |bsp: BspIndex, cluster: u16| tag.is_some_and(|tag| cluster_in_planar_fog(fog, bsp, cluster, tag));
    let structure = structure.iter().map(|&(instance, bsp, cluster)| (instance, in_fog(bsp, cluster)));
    let objects = objects.iter().map(|(instance, clusters)| (*instance, clusters.iter().any(|&(bsp, cluster)| in_fog(bsp, cluster))));
    let mut out = [Vec::new(), Vec::new(), Vec::new()];
    for (instance, inside) in structure.chain(objects) {
        if let Some(implementation) = flags.implementation(inside) {
            out[implementation].push(instance);
        }
    }
    out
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

/// Each object instance in `objects` and the clusters listing it: the
/// object partition (`cluster_partition_reconnect` →
/// `structure_clusters_in_sphere`, H2 MCC `0x529710`), every cluster the
/// object's sphere reaches from the one holding its centre. An object in no
/// cluster is left out (the game draws it nowhere).
pub fn object_cluster_lists(level: &Level, scene: &crate::app::model_preview::next::scene::Scene, objects: Range<u32>) -> Vec<(u32, Vec<(BspIndex, u16)>)> {
    let partition = super::debug_frame::level_object_partition(level, scene);
    let mut lists: std::collections::BTreeMap<u32, Vec<(BspIndex, u16)>> = std::collections::BTreeMap::new();
    for (&cluster, instances) in &partition.clusters {
        for &instance in instances.iter().filter(|i| objects.contains(i)) {
            lists.entry(instance).or_default().push(cluster);
        }
    }
    lists
        .into_iter()
        .map(|(instance, mut clusters)| {
            clusters.sort_unstable();
            (instance, clusters)
        })
        .collect()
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
pub(in crate::app::model_preview) struct H2ObjectRecord {
    pub object: usize,
    pub instance: u32,
    pub mesh: MeshId,
    pub transform: [f32; 12],
    pub state: Option<Arc<H2ObjectState>>,
    pub light: Arc<ModelLightData>,
}

/// An object's model as the dynamic lights read it (W9d): each drawn
/// batch's shader and index range, and the model's markers (rest pose, G-H2d).
pub(in crate::app::model_preview) struct ModelLightData {
    batches: Vec<(String, u32, u32)>,
    markers: Vec<blam_sim::models::render_model_markers::RenderModelPreviewMarker>,
    /// The object preview's flares of the model (G-H2d) and the rest pose's skinning rows.
    flares: Vec<blam_sim::objects::lights_halo2::H2FlareAt>,
    rows: Option<Arc<[[f32; 4]]>>,
    /// The model's PRT data when its `sh prt` passes draw (F16 H2-MAT):
    /// each placement lights its clusters at its own probe.
    prt: Option<Arc<crate::app::model_preview::h2::prt::H2Prt>>,
    /// The object preview's light volumes and liquids (H2-FX-AUDIT,
    /// `games::halo2::level_volumes`).
    volumes: Vec<blam_sim::effects::light_volumes_halo2::H2LightVolume>,
    liquids: Vec<blam_sim::effects::liquid_halo2::H2LiquidAt>,
    antennas: Vec<blam_sim::objects::antennas::Antenna>,
    /// The lights its effects' `light` parts make (H2-FX-AUDIT,
    /// `dynamic_lights::H2LevelEffectLight`) and its effects' `decal` and
    /// `colony` parts (`games::halo2::effect_decals`).
    effect_lights: Vec<blam_sim::objects::lights_halo2::H2PointLight>,
    effect_decals: crate::app::model_preview::h2::effect_decals::H2EffectDecalsFound,
    /// Drawn in a hologram group (H2-HOLO), which no dynamic light lights:
    /// `visibility_collection_submit_object_sections` (MCC halo2_tag_test
    /// 0x5790A0, through `render_visible_section_add`) keeps an object's model
    /// group in a light's collection (type 1), and
    /// `render_visible_sections_submit_parts` (0x6CE1F0) submits only the
    /// sections of no group (31); the groups are submitted only for the
    /// view's own collection (`render_submit_special_model_groups` 0x6BDF20,
    /// `if (!collection_type)`).
    in_hologram_group: bool,
}

/// Builds materials, each (shader, use, mode, pass) once.
struct Materials {
    /// The planar fog pass's materials, implementations 0, 1 and 2.
    fog: [Option<MaterialId>; 3],
    resolver: H2LevelResolver,
    built: HashMap<(String, H2LevelUse, H2LightmapMode, usize, bool), Option<MaterialId>>,
    failures: HashMap<String, usize>,
    instances: H2Instances,
    default_lightmap: MaterialTexture,
    /// Parts given a render layer 17 pass.
    bloom_parts: usize,
    /// The `LIGHT falloff` volume a light layer's pass binds (W9d), once
    /// read.
    light_falloff: Option<MaterialTexture>,
    /// The view's fog, which every pass reads for its vertex fog (the
    /// `transparent_generic*` stages' c12..c15, `u_h2_fog`).
    fog_view: Option<H2FogShared>,
    /// The level's drawn water definition, whose `render_water` bump turns
    /// the passes that leave c0–c2 to the constant cache read
    /// (`H2LevelPassMaterial::with_carried_water`, H2-TUNNEL).
    carried_water: Option<Arc<blam_sim::render::render_water_halo2::Halo2Water>>,
    /// Each object definition's tag and object preview, read once per load
    /// (POP-IN): a vehicle at rest and a per-vertex lit scenery build their
    /// own mesh per placement, and each read the whole preview again.
    previews: HashMap<String, Arc<(blam_tags::TagFile, crate::app::model_preview::data::ModelPreviewData)>>,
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
    /// The model carries PRT data (F16 H2-MAT): only then do its `sh prt`
    /// passes draw (`rasterizer_visible_section_render` M `0x949950` sets up
    /// PRT only for a model with `PRT info`; without it the section's
    /// streams fail and it is not drawn).
    prt: bool,
    /// The part's object is in a hologram group (H2-HOLO): each pass draws
    /// under its group twin ([`entries::hologram_group_entry`]), none where
    /// the group draws no such layer.
    hologram: bool,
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
            let entry = if request.hologram { entry.and_then(entries::hologram_group_entry) } else { entry };
            let Some(entry) = entry else { continue };
            if level_pass.layer == Dx9Layer::Prt && !request.prt {
                continue;
            }
            let key = (request.path.to_ascii_lowercase(), request.level_use, request.mode, k, request.hologram);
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
                        self.fog_view.clone(),
                    )
                    .map(|material| material.with_carried_water(self.carried_water.clone()));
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
/// Turn each powered gear machine of `machines` (`(instance, object,
/// posed)`) on the level's clock, as Halo 2's machine update does (MCC
/// Sapien: device postprocess `0xA522F0`, `1/max(t, 1/30)`; gear branch at
/// `0xA3F5CF`, `position += tick · ((1 − power) · depowered + power ·
/// powered)`, wrapped at 1; `halo3::device_animation`): its instance moves
/// (`Scene::moving`) by its single node's `device:position` from the rest
/// pose its vertices hold. A gear of more than one node stays at rest,
/// noted.
fn h2_turn_gears(b: &mut H2ObjectBuilder<'_>, level: &Level, machines: &[(u32, usize, bool)], out: &mut LevelScene) {
    use crate::app::model_preview::next::games::halo3::device_animation::{BakedGearMotion, DeviceAnimation, GEAR_VELOCITY_EPSILON, device_rest_ratio, gear_rates, gear_velocity, gear_wrap, position_clip};
    for &(at, i, posed) in machines {
        let Some(object) = level.objects.get(i) else { continue };
        let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
        let Some(definition) = placement.definition.as_ref() else { continue };
        let Some(rest) = crate::app::model_preview::next::games::halo3::objects::device_rest(&level.scenario, placement, object.device_position) else { continue };
        let Some((powered, depowered, drops)) = gear_rates(&mut b.change_provider, definition) else { continue };
        let velocity = gear_velocity(rest.power, powered, depowered);
        if velocity.abs() <= GEAR_VELOCITY_EPSILON {
            continue;
        }
        let clip = match position_clip(b.tag_source, definition) {
            Ok(Some(clip)) => clip,
            Ok(None) => continue,
            Err(why) => {
                b.notes.push(format!("gear {}: {why}", definition.path));
                continue;
            }
        };
        let prefix = format!("{}.{}|", definition.path, definition.group).to_ascii_lowercase();
        let Some(nodes) = b.materials.previews.iter().find(|(key, _)| key.starts_with(&prefix)).map(|(_, memo)| memo.1.preview.nodes.clone()) else { continue };
        if nodes.len() != 1 {
            b.notes.push(format!("gear {}: {} nodes; only a single-node gear turns its instance", definition.path, nodes.len()));
            continue;
        }
        let rest_rows = if posed { DeviceAnimation::new(&nodes, &clip.0, &clip.1, device_rest_ratio(&rest), 0.0).rows_at(0.0).to_vec() } else { Vec::new() };
        let turning = DeviceAnimation::new(&nodes, &clip.0, &clip.1, rest.position, velocity).with_wrap(gear_wrap(drops, clip.1.len()));
        let placed = out.scene.instances[at as usize].transform;
        out.scene.moving.insert(at, Arc::new(BakedGearMotion::new(placed, &rest_rows, turning)));
    }
}

fn push_instance(out: &mut LevelScene, layer: u16, instance: Instance) -> u32 {
    let pick = instance.pick;
    out.scene.instances.push(instance);
    out.origins.push(InstanceOrigin::Layer { layer, pick });
    out.scene.instances.len() as u32 - 1
}

/// An object model built once per (definition, variant, rest pose): its
/// mesh, functions, geometry id, light data, and whether it is posed (G-H2c).
type ObjectModel = Option<(MeshId, Option<blam_sim::objects::object_functions::ObjectFunctions>, u64, Arc<ModelLightData>, bool)>;

/// The object step's material builder and caches (P3-F1): one for a level
/// build's whole object loop, or a fresh one per patch
/// ([`Self::for_patch`]). Each object goes through
/// [`h2_build_level_object`], the call the level build's loop makes.
pub(in crate::app::model_preview) struct H2ObjectBuilder<'a> {
    tag_source: &'a TagSource,
    definitions_root: std::path::PathBuf,
    rest_poses: bool,
    materials: Materials,
    /// The layer meshes' running index (`MeshOrigin::mesh`).
    local_mesh: u16,
    counts: Halo2Counts,
    notes: Vec<String>,
    /// Keyed by definition, variant and rest pose (G-H2c: the pose's key).
    object_meshes: HashMap<(String, Option<String>, Option<String>), ObjectModel>,
    /// Each unit definition's initial weapon (`unit_add_initial_weapons`),
    /// read once.
    initial_weapons: HashMap<String, Option<Halo2UnitWeapon>>,
    object_failures: HashMap<String, usize>,
    /// Why rest poses stayed default, per model (G-H2c).
    pose_failures: HashMap<String, usize>,
    /// Each definition's change colours (`objects.cpp`, W9b), read once.
    change_definitions: HashMap<String, Option<Arc<Halo2ChangeColors>>>,
    change_provider: super::provider::SourceProvider,
    change_warnings: Vec<String>,
    /// Each BSP's lighting environments, read once (F16 H2-MAT).
    probes: HashMap<BspIndex, Arc<Vec<H2Probe>>>,
    /// Each object shader's template layers, read once: a part on list 0
    /// (any layer but transparent) gets the planar fog pass.
    shader_layers: blam_sim::render::render_primitive_halo2::Halo2ShaderCache,
    /// Each built mesh with cloth (`effects::cloth`): its preview, and
    /// whether a placement has it yet (the next gets a copy of its own).
    cloth_meshes: HashMap<MeshId, (Arc<crate::app::model_preview::data::RenderModelPreview>, bool)>,
}

impl<'a> H2ObjectBuilder<'a> {
    fn new(tag_source: &'a TagSource, source: &LevelSource, materials: Materials, rest_poses: bool) -> Self {
        Self {
            tag_source,
            definitions_root: source.definitions_root.clone(),
            rest_poses,
            materials,
            local_mesh: 0,
            counts: Halo2Counts::default(),
            notes: Vec::new(),
            object_meshes: HashMap::new(),
            initial_weapons: HashMap::new(),
            object_failures: HashMap::new(),
            pose_failures: HashMap::new(),
            change_definitions: HashMap::new(),
            change_provider: super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root),
            change_warnings: Vec::new(),
            probes: HashMap::new(),
            shader_layers: Default::default(),
            cloth_meshes: HashMap::new(),
        }
    }

    /// A builder for one object of `out`'s Halo 2 level after an edit: its
    /// materials are built as the level build's are and read `instances`,
    /// the level's instance table (`Halo2Part::instances`, keyed by scene
    /// instance; an `Arc` clone, so `out` stays free to borrow mutably);
    /// its layer meshes are numbered after `out`'s. `rest_poses` as the
    /// level was composed (`build_halo2_level_scene`: on).
    pub fn for_patch(tag_source: &'a TagSource, source: &LevelSource, instances: H2Instances, out: &LevelScene, rest_poses: bool) -> Self {
        let materials = Materials {
            // The level build's planar fog materials: an object built alone
            // gets the fog parts the level build gave it.
            fog: out.halo2.as_ref().map_or([None; 3], |part| part.fog_materials),
            resolver: H2LevelResolver::new(tag_source),
            built: HashMap::new(),
            failures: HashMap::new(),
            instances,
            default_lightmap: lightmap_texture(tag_source, DEFAULT_LIGHTMAP, 0),
            bloom_parts: 0,
            light_falloff: None,
            fog_view: out.halo2.as_ref().map(|part| Arc::clone(&part.fog_view)),
            carried_water: out.halo2.as_ref().and_then(|part| part.water_definition.clone()).map(Arc::new),
            previews: HashMap::new(),
        };
        let mut builder = Self::new(tag_source, source, materials, rest_poses);
        builder.local_mesh = u16::try_from(out.meshes.iter().filter(|m| m.layer.is_some()).count()).unwrap_or(u16::MAX);
        builder
    }

    /// What the objects built so far could not do, as the level build
    /// notes it (models left out, default poses, change colours, passes
    /// that would not build).
    pub fn notes(&self) -> Vec<String> {
        let mut notes = self.notes.clone();
        notes.extend(self.change_warnings.iter().map(|w| format!("change colours: {w}")));
        notes.extend(self.object_failures.iter().map(|(why, count)| format!("{count} object models left out: {why}")));
        notes.extend(self.pose_failures.iter().map(|(why, count)| format!("{count} object models keep their default pose: {why}")));
        notes.extend(self.materials.failures.iter().map(|(why, count)| format!("{count} passes left out: {why}")));
        notes
    }
}

/// What the level build makes for one level object
/// ([`h2_build_level_object`]).
pub(in crate::app::model_preview) struct H2ObjectBuild {
    /// Its `Level::objects` index (`PickId::object(index)`).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub index: usize,
    /// Its instance of an `OBJECT_LAYER` mesh, not yet in the scene;
    /// `None` when nothing draws (no definition, an unknown group, or a
    /// model that would not build).
    pub instance: Option<Instance>,
    /// Its instance data (its lighting record, its change colours and
    /// functions), for the level's `H2Instances` under the instance's
    /// final scene index.
    pub data: H2InstanceData,
    /// Drawn in its rest pose (G-H2c; `Halo2Part::posed_objects`).
    pub posed: bool,
    /// What the dynamic lights, the shadows and the object flares read of
    /// it; its `instance` is the caller's to set (0 here).
    pub record: Option<H2ObjectRecord>,
    /// Its cloth (`effects::cloth`): its mesh (its own, not shared with
    /// another placement), the object preview whose sheets it holds, and
    /// the rest pose its pins follow.
    pub cloth: Option<H2PlacedCloth>,
}

/// A Halo 2 placement's cloth: its mesh, the preview holding its sheets,
/// its rest pose's skinning rows.
pub(in crate::app::model_preview) type H2PlacedCloth = (MeshId, Arc<crate::app::model_preview::data::RenderModelPreview>, Option<Arc<[[f32; 4]]>>);

/// `out`'s Halo 2 cloth: each of `placed` stepped on the level's clock in
/// its mesh's level records (no PRT or bucket colours: a sheet has none).
pub(in crate::app::model_preview) fn h2_level_cloth(placed: Vec<H2PlacedCloth>, scene: &crate::app::model_preview::next::scene::Scene) -> crate::app::model_preview::next::effects::cloth::LevelCloth {
    let mut cloth = crate::app::model_preview::next::effects::cloth::LevelCloth::default();
    for (mesh, preview, rows) in placed {
        let Some(entry) = scene.meshes.get(mesh.0 as usize) else { continue };
        cloth.add(mesh, Arc::clone(&entry.desc.vertices), preview, rows, u64::from(crate::app::model_preview::next::games::halo2::level::H2_LEVEL_STRIDE), h2_cloth_encoder());
    }
    cloth
}

/// Halo 2's level records for a sheet's vertices (`model_vertex_bytes`,
/// no PRT or bucket colours: a sheet has none).
pub(in crate::app::model_preview) fn h2_cloth_encoder() -> crate::app::model_preview::next::effects::cloth::ClothEncoder {
    Box::new(|vertices: &[crate::app::model_preview::data::RenderModelPreviewVertex], _: &[u32]| Ok(crate::app::model_preview::next::games::halo2::level::model_vertex_bytes(vertices, None, None)))
}

/// One level object, `level.objects[index]`, built alone exactly as the
/// level build builds it (its loop calls the same code): its model in its
/// rest pose (G-H2c; a vehicle's overlays on its own ground, G-H2f) meshed
/// once per definition, variant and pose by `builder`, its mesh appended to
/// `out` as an `OBJECT_LAYER` mesh and its passes' materials to
/// `out.scene.materials`; its instance returned, not pushed, picked as
/// `PickId::object(index)` in the cluster its origin lies in. `placement`
/// and `object` are what it is built from: the level's own
/// (`level.scenario.placements[object.placement]`, `level.objects[index]`)
/// in a level build, the document's placement and its creation after an
/// edit (nothing else of them is read from `level`). `light` is its
/// object-lighting record: the assembly's (`object_lights[index]`) in a
/// level build, a fresh `games::halo2::objects::H2ObjectLighting::sample`
/// after an edit.
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn h2_build_level_object(
    builder: &mut H2ObjectBuilder<'_>,
    level: &Level,
    index: usize,
    placement: &Placement,
    object: &CreatedObject,
    light: Option<&blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLight>,
    out: &mut LevelScene,
) -> H2ObjectBuild {
    let mut scene_materials = std::mem::take(&mut out.scene.materials);
    let built = build_object(builder, level, index, placement, object, light, out, &mut scene_materials);
    out.scene.materials = scene_materials;
    built
}

/// [`h2_build_level_object`] with the scene's materials held apart (the
/// level build holds them apart while it composes).
#[allow(clippy::too_many_arguments)]
fn build_object(
    b: &mut H2ObjectBuilder<'_>,
    level: &Level,
    i: usize,
    placement: &Placement,
    object: &CreatedObject,
    light: Option<&blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLight>,
    out: &mut LevelScene,
    scene_materials: &mut Vec<MaterialEntry>,
) -> H2ObjectBuild {
    let mut built = H2ObjectBuild { index: i, instance: None, data: H2InstanceData::default(), posed: false, record: None, cloth: None };
    let Some(definition) = placement.definition.as_ref().filter(|d| !d.path.is_empty()) else { return built };
    let Some(group) = object_group_tag(&definition.group) else { return built };
    // The pose the object rests in (G-H2c, `object_rest_pose_halo2`).
    let weapon = match placement.kind {
        ObjectType::Biped | ObjectType::Vehicle => b
            .initial_weapons
            .entry(definition.path.to_ascii_lowercase())
            .or_insert_with(|| halo2_initial_weapon(&mut b.change_provider, definition, &mut b.change_warnings))
            .clone(),
        _ => None,
    };
    let rest = halo2_placement_rest_pose(placement, object.device_position, weapon.as_ref()).filter(|_| b.rest_poses);
    // A vehicle at rest lays its overlays (G-H2f, `rest_pose::vehicle_rest_skinning`):
    // its suspensions read its own ground, so its model is its own.
    let vehicle = (matches!(placement.kind, ObjectType::Vehicle) && rest.is_some()).then(|| {
        let p = placement.position;
        VehicleRest { transform: placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one()), level }
    });
    // F16 H2-MAT: a scenery the lightmap lit per vertex (`scenery object
    // info`, mode `PerVertex`) draws lightmap implementation 1 with its own
    // bucket's colours and incident directions, so its mesh is its own.
    let per_vertex = light.and_then(|light| scenery_bucket(level, placement, object, light.mode));
    if traced_object(&definition.path) {
        eprintln!(
            "h2 object trace: object {i} {} (placement {}, unique id {}): light mode {:?}, per-vertex bucket {}",
            definition.path,
            object.placement,
            placement.unique_id as i32,
            light.map(|light| light.mode),
            per_vertex.map_or_else(|| "none".to_owned(), |bucket| format!("offsets {:?}, {} halves, stride {}, colour {}, incident {}", bucket.offsets, bucket.block.halves.len(), bucket.block.stride, bucket.block.has_color, bucket.block.has_incident_direction)),
        );
    }
    let key = (
        definition.path.to_ascii_lowercase(),
        placement.variant.clone(),
        match (rest.as_ref().map(|rest| if vehicle.is_some() { format!("{}#{i}", rest.key()) } else { rest.key() }), per_vertex.is_some()) {
            (rest, true) => Some(format!("{}#per-vertex{i}", rest.unwrap_or_default())),
            (rest, false) => rest,
        },
    );
    let model = match b.object_meshes.get(&key) {
        Some(model) => model.clone(),
        None => {
            let request = ModelRequest {
                path: &definition.path,
                extension: &definition.group,
                group,
                variant: placement.variant.as_deref(),
                level_use: H2LevelUse::Object,
                mode: if per_vertex.is_some() { H2LightmapMode::PerVertex } else { H2LightmapMode::Dynamic },
                placement: H2Placement::Instance,
                rest: rest.as_ref(),
                vehicle,
                per_vertex,
            };
            // Render layer 16 (planar fog): an object's parts on list 0 draw
            // the fog pass as the structure's do (the object's render flags
            // come from the same `visibility_collection_get_section_flags`).
            let (provider, layers) = (&mut b.change_provider, &mut b.shader_layers);
            let mut on_list_0 = |path: &str| {
                let shader = blam_sim::tag_files::TagRef { group: "shader".into(), path: path.into() };
                layers.get(provider, &shader).and_then(|i| layers.shaders.get(i as usize)).is_some_and(|info| info.opaque_layers())
            };
            let model = match model_mesh(b.tag_source, &b.definitions_root, &request, &mut b.materials, scene_materials, &mut b.notes, Some(&mut on_list_0)) {
                Ok(model) => {
                    b.counts.object_parts += model.parts;
                    b.counts.object_fog_parts += model.fog_parts;
                    b.counts.hologram_parts += model.hologram_parts;
                    b.counts.object_models += 1;
                    let posed = match &model.pose {
                        Some(Ok(_)) => true,
                        Some(Err(why)) => {
                            *b.pose_failures.entry(why.split(':').next().unwrap_or_default().to_owned()).or_default() += 1;
                            false
                        }
                        None => false,
                    };
                    b.counts.posed_models += usize::from(posed);
                    let cloth = model.cloth.clone();
                    let mesh = push_mesh(out, OBJECT_LAYER, &mut b.local_mesh, model.desc);
                    if let Some(preview) = cloth {
                        b.cloth_meshes.insert(mesh, (preview, false));
                    }
                    Some((mesh, model.functions, model.geometry_id, Arc::new(model.light), posed))
                }
                Err(why) => {
                    *b.object_failures.entry(why).or_default() += 1;
                    None
                }
            };
            b.object_meshes.insert(key, model.clone());
            model
        }
    };
    let Some((mut mesh, functions, geometry_id, light_data, posed)) = model else { return built };
    b.counts.objects_posed += usize::from(posed);
    // A model with cloth: each placement steps its own sheet, so a second
    // placement takes a copy of the mesh, its vertices its own
    // (`effects::cloth`).
    if let Some((preview, taken)) = b.cloth_meshes.get(&mesh).cloned() {
        if taken {
            let mut desc = out.scene.meshes[mesh.0 as usize].desc.clone();
            desc.vertices = Arc::from(desc.vertices.to_vec());
            mesh = push_mesh(out, OBJECT_LAYER, &mut b.local_mesh, desc);
        } else if let Some(entry) = b.cloth_meshes.get_mut(&mesh) {
            entry.1 = true;
        }
        built.cloth = Some((mesh, preview, light_data.rows.clone()));
    }
    let p = placement.position;
    let cluster = level.collision.cluster_at(object.bsps, p).map(|c| (c.bsp, c.cluster));
    let transform = placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one());
    built.instance = Some(Instance {
        mesh,
        transform,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster,
        tags: DrawableTags::OBJECT,
        pick: PickId::object(i as u32),
    });
    built.posed = posed;
    let lighting = light.map(|light| light.lighting);
    let change = b
        .change_definitions
        .entry(definition.path.to_ascii_lowercase())
        .or_insert_with(|| halo2_change_colors_load(&mut b.change_provider, definition, &mut b.change_warnings).map(Arc::new))
        .clone()
        .map(|change| {
            let (mask, overrides) = placement_change_colors(placement.change_colors.as_ref());
            let variant = change.variant(placement.variant.as_deref());
            let chosen = choose_change_colors(&change, [p.x, p.y, p.z], variant, mask, &overrides);
            b.counts.object_change_colors += usize::from(!change.colors.is_empty());
            (change, chosen)
        });
    let state = (change.is_some() || functions.is_some()).then(|| Arc::new(H2ObjectState::new(change, functions, geometry_id)));
    b.counts.object_functions += usize::from(state.as_ref().is_some_and(|s| s.functions.is_some()));
    built.record = Some(H2ObjectRecord { object: i, instance: 0, mesh, transform, state: state.clone(), light: Arc::clone(&light_data) });
    // F16 H2-MAT: a PRT model's clusters lit at the probe its origin samples.
    let prt = light_data.prt.as_ref().and_then(|prt| {
        let bsp = cluster.map(|(bsp, _)| bsp).or_else(|| level.bsps.first().map(|b| b.index))?;
        let probes = b.probes.entry(bsp).or_insert_with(|| Arc::new(h2_lighting_environments(b.tag_source, level, bsp))).clone();
        h2_prt_lighting(prt, &probes, &transform).map(Arc::new)
    });
    b.counts.prt_objects += usize::from(prt.is_some());
    built.data = H2InstanceData { lightmap: None, lighting, object: state, light: None, effect_light: None, prt };
    b.counts.objects += 1;
    built
}

fn compose_halo2(level: &Level, out: &mut LevelScene, source: &LevelSource, assembly: &Halo2LevelAssembly, rest_poses: bool) -> Halo2Part {
    let mut timings = Timings::start();
    let mut notes: Vec<String> = assembly.warnings.clone();
    let mut counts = Halo2Counts::default();
    let tag_source = source.tag_source();
    let instances: H2Instances = Arc::new(std::sync::RwLock::new(Arc::new(HashMap::new())));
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
        fog_view: None,
        carried_water: level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())).map(Arc::new),
        previews: HashMap::new(),
    };
    let mut scene_materials = std::mem::take(&mut out.scene.materials);

    // The planar fog pass (render layer 16, `fog_planar` implementations 0,
    // 1 and 2), its gradients images 0 and 1 (externs 14 and 15) and the
    // view's fog shared with it.
    let fog_view: H2FogShared = Arc::new(Mutex::new(H2FogView::default()));
    materials.fog_view = Some(Arc::clone(&fog_view));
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
    let fog_materials = materials.fog;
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
        data.insert(copy, H2InstanceData { lightmap, lighting: None, object: None, light: None, effect_light: None, prt: None });
    }
    let structure = first_structure..out.scene.instances.len() as u32;
    timings.step("halo2 structure (shaders resolved, passes translated)");

    // 2. Objects: each created object's model in its rest pose (G-H2c), lit by
    // its own record (H2-E's `object_lights`: the lightmap sample under it
    // through the level's `chocolate_mountain`), drawing layer 3's
    // implementation 2 (`lightmap_dynamic_*`, 1-h2-level §2.4).
    let first_object = out.scene.instances.len() as u32;
    let mut posed_objects: Vec<(u32, usize)> = Vec::new();
    // Each object drawn, for the dynamic lights (W9d).
    let mut object_records: Vec<H2ObjectRecord> = Vec::new();
    let mut placed_cloth: Vec<H2PlacedCloth> = Vec::new();
    // Each object through the one-object builder (P3-F1), which takes the
    // material builder, the counts, the notes (a pass's note is noted once)
    // and the mesh counter for the loop.
    let mut object_builder = H2ObjectBuilder::new(&tag_source, source, materials, rest_poses);
    object_builder.local_mesh = local_mesh;
    object_builder.counts = counts;
    object_builder.notes = std::mem::take(&mut notes);
    // The machines placed: `(instance, object, posed)`, for the gears
    // turned below.
    let mut machines: Vec<(u32, usize, bool)> = Vec::new();
    for (i, object) in level.objects.iter().enumerate() {
        let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
        let built = build_object(&mut object_builder, level, i, placement, object, assembly.object_lights.get(i), out, &mut scene_materials);
        let Some(instance) = built.instance else { continue };
        let at = push_instance(out, OBJECT_LAYER, instance);
        if built.posed {
            posed_objects.push((at, i));
        }
        if placement.kind == ObjectType::Machine {
            machines.push((at, i, built.posed));
        }
        if let Some(mut record) = built.record {
            record.instance = at;
            object_records.push(record);
        }
        if let Some(cloth) = built.cloth {
            placed_cloth.push(cloth);
        }
        data.insert(at, built.data);
    }
    // The gear machines turning on the level's clock (zanzibar's wheels).
    h2_turn_gears(&mut object_builder, level, &machines, out);
    // The placed cloth, stepped on the level's clock (`effects::cloth`).
    out.cloth = h2_level_cloth(placed_cloth, &out.scene);
    if !out.cloth.is_empty() {
        object_builder.notes.push(format!("cloth: {} placed sheets step on the level's clock", out.cloth.len()));
    }
    let mut materials = object_builder.materials;
    local_mesh = object_builder.local_mesh;
    counts = object_builder.counts;
    notes = object_builder.notes;
    for note in notes.iter().filter(|note| traced_object(note)) {
        eprintln!("h2 object trace: note: {note}");
    }
    notes.extend(object_builder.change_warnings.into_iter().map(|w| format!("change colours: {w}")));
    for (why, count) in &object_builder.object_failures {
        notes.push(format!("{count} object models left out: {why}"));
    }
    for (why, count) in &object_builder.pose_failures {
        notes.push(format!("{count} object models keep their default pose: {why}"));
    }
    let objects = first_object..out.scene.instances.len() as u32;
    let object_clusters = object_cluster_lists(level, &out.scene, objects.clone());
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
            data.insert(receiver, H2InstanceData { light: draw_light, effect_light: light.effect.clone(), ..H2InstanceData::default() });
            reached += 1;
        }
        for record in &object_records {
            if light.ignores_object(record.object) || record.light.in_hologram_group {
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
            data.insert(receiver, H2InstanceData { light: draw_light, effect_light: light.effect.clone(), ..H2InstanceData::default() });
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
    let kit_root = source.kit_root();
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
                        transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
    // The started effects' decals (H2-FX-AUDIT, `games::halo2::effect_decals`),
    // each standing from when its part makes it; colony parts make nothing
    // (`h2::effect_decals`: the `colonies` global is off).
    {
        use crate::app::model_preview::next::effects::scenery::runs_at_rest;
        use crate::app::model_preview::next::games::halo2::decals::{DECAL_SAMPLER, H2DecalMaterial, decal_mesh};
        use blam_sim::objects::lights_halo2::place::attachment_value;
        use crate::app::model_preview::next::games::halo2::effect_decals::{H2DecalPartAt, place_effect_decals};
        use crate::app::model_preview::next::games::halo2::objects::OBJECT_FLARE_TIME;
        let mut parts = Vec::new();
        let mut colonies = 0usize;
        for record in &object_records {
            let found = &record.light.effect_decals;
            colonies += found.colonies;
            if found.decals.is_empty() {
                continue;
            }
            let Some(placement) = level.objects.get(record.object).and_then(|o| level.scenario.placements.get(o.placement as usize)) else { continue };
            if !runs_at_rest(source.game, placement) {
                continue;
            }
            for part in &found.decals {
                let names = [part.scale_by.as_str(), part.secondary_by.as_str()];
                let values = record.state.as_ref().and_then(|state| state.values(OBJECT_FLARE_TIME, &names));
                let primary = attachment_value(&part.scale_by, values.as_deref());
                // Its effect runs while its A scale is on (`sub_7D2530`).
                if primary <= 0.0 {
                    continue;
                }
                let secondary = attachment_value(&part.secondary_by, values.as_deref());
                parts.push(H2DecalPartAt { part, transform: record.transform, rows: record.light.rows.as_deref(), scale: [primary, secondary] });
            }
        }
        if colonies > 0 {
            notes.push(format!("effect colonies: {colonies} colony parts make nothing (the `colonies` global is off at load)"));
        }
        if !parts.is_empty() {
            let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
            let mut warnings = Vec::new();
            let mut definitions = HashMap::new();
            let heads: Vec<blam_sim::tag_files::TagRef> = parts.iter().map(|p| blam_sim::tag_files::TagRef { group: "decal".to_owned(), path: p.part.decal.clone() }).collect();
            blam_sim::structures::structure_runtime_decals_halo2::halo2_decal_definitions_add(&mut provider, &mut definitions, heads, &mut warnings);
            notes.extend(warnings.into_iter().map(|w| format!("effect decals: {w}")));
            let made = place_effect_decals(level, &definitions, &parts);
            let mut drawn = 0usize;
            for decal in &made {
                let Some(library) = &library else { break };
                let Some(bitmap) = definitions.get(&decal.mesh.definition.path.to_ascii_lowercase()).and_then(|d| d.bitmap.as_ref()) else { continue };
                let texture = bitmap_texture(&tag_source, &bitmap.path, 0, DECAL_SAMPLER);
                let [r, g, b] = decal.mesh.color;
                let Ok(material) = H2DecalMaterial::new(library, decal.mesh.layer, &texture, [r, g, b, 1.0]) else { continue };
                scene_materials.push(MaterialEntry { passes: Arc::new(material.with_window(decal.born, decal.dies)) });
                let id = MaterialId(scene_materials.len() as u32 - 1);
                let mesh = push_mesh(out, DECAL_LAYER, &mut local_mesh, decal_mesh(&decal.mesh, id));
                let instance = Instance {
                    mesh,
                    transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: (decal.mesh.cluster != u16::MAX).then_some((decal.mesh.bsp, decal.mesh.cluster)),
                    tags: DrawableTags::DECAL,
                    pick: PickId::NONE,
                };
                push_instance(out, DECAL_LAYER, instance);
                drawn += 1;
            }
            counts.effect_decals = drawn;
            notes.push(format!("effect decals: {} parts made {} decals, {drawn} drawn", parts.len(), made.len()));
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
    let mut water_reads_frame_copy = false;
    if let Some(water) = level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())) {
        use crate::app::model_preview::next::games::halo2::decorators::{H2TranslatedMaterial, TranslatedUse};
        use crate::app::model_preview::next::games::halo2::water::{water_mesh, water_pass};
        let path = water.shader.as_ref().map(|s| s.path.clone()).unwrap_or_default();
        let built = water_pass(materials.resolver.reader(), &path).and_then(|built| {
            water_reads_frame_copy = built.pass.textures.iter().any(|unit| matches!(unit.source, crate::app::model_preview::dx9::passes::Dx9TextureSource::FrameCopy));
            // The reflection target, and the signed bump as MCC creates it.
            let replace: Vec<(u32, MaterialTexture)> = built.replaced_textures();
            let usage = TranslatedUse::Water { water: Box::new(water.clone()), z_far: H2_Z_FAR, cull: built.cull, named: built.named.clone(), flipbook: built.flipbook.clone() };
            H2TranslatedMaterial::new(&built.pass, entries::WATER, 1, usage, &replace)
        });
        match built {
            Ok(material) => {
                scene_materials.push(MaterialEntry { passes: Arc::new(material) });
                let id = MaterialId(scene_materials.len() as u32 - 1);
                let part = MeshPart { index_start: 0, index_count: 0, material: id, kind: PartKind::Opaque, sort: None };
                let mesh = push_mesh(out, WATER_LAYER, &mut local_mesh, water_mesh(&water, vec![part]));
                let instance = Instance {
                    mesh,
                    transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
            per_vertex: None,
        };
        match model_mesh(&tag_source, &source.definitions_root, &request, &mut materials, &mut scene_materials, &mut notes, None) {
            Ok(BuiltModel { desc, parts, .. }) => {
                let mesh = push_mesh(out, SKY_LAYER, &mut local_mesh, desc);
                let instance = Instance {
                    mesh,
                    transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
    let (effects, effect_counts, effect_feeds, effect_clusters, expensive_effects) = {
        use crate::app::model_preview::next::effects::layer::EffectsLayer;
        use crate::app::model_preview::next::effects::scenery::{EffectSceneryLoader, name_layer_origins, object_cluster, place_in_cluster};
        use blam_sim::game::game_time::STILL_TIME;
        use crate::app::model_preview::next::effects::systems::default_probe_lighting;
        use crate::app::model_preview::next::games::halo2::materials::FRAME_COPY_TARGET;
        // H2-FX-AUDIT: colliders that `collide with media` meet the planar
        // fog planes whose fog names a global material (`H2Media`).
        let media = {
            use blam_sim::tag_files::TagProvider as _;
            use crate::app::model_preview::next::effects::scenery::h2_media_planes;
            let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
            let materials: Vec<String> = provider
                .read_tag("globals", "globals\\globals")
                .ok()
                .map(|tag| blam_sim::tag_files::tag_fields::elements(tag.root(), "materials").iter().filter_map(|m| m.read_string_id("name")).collect())
                .unwrap_or_default();
            h2_media_planes(&assembly.fog, |path| {
                provider
                    .read_tag("planar_fog", path)
                    .ok()
                    .and_then(|tag| tag.root().read_string_id("global material name"))
                    .is_some_and(|name| !name.is_empty() && materials.contains(&name))
            })
        };
        notes.push(format!("effect scenery: {} media planes", media.planes.len()));
        let wind = h2_level_wind(level, source, &mut notes);
        // Placed objects for colliders that `collide with scenery`,
        // `vehicles` or `bipeds` (`next::effects::object_collision`).
        let objects = crate::app::model_preview::next::effects::object_collision::ObjectCollision::build(level, &tag_source, source.game);
        notes.push(format!("effect scenery: {} object collision BSPs placed", objects.len()));
        notes.extend(objects.notes.iter().take(8).map(|n| format!("object collision: {n}")));
        let mut loader = EffectSceneryLoader::new(&tag_source, source.game).with_h2_media(Arc::new(media)).with_object_collision(Arc::new(objects));
        if let Some(wind) = wind {
            loader = loader.with_h2_wind(Arc::new(wind));
        }
        let mut sets = loader.sets(level, STILL_TIME, None);
        notes.extend(loader.notes.iter().map(|n| format!("effect scenery: {n}")));
        let clusters: Vec<Option<(u8, u16)>> = sets.iter().map(|set| object_cluster(level, set.object)).collect();
        for set in &mut sets {
            set.lighting = default_probe_lighting();
            // H2-FX-AUDIT: the object's radiosity sample lights its lit
            // particles (`sub_7D2390`).
            if let Some(light) = set.object.and_then(|o| assembly.object_lights.get(o as usize)) {
                set.h2_radiosity = [light.radiosity.lightmap, light.radiosity.diffuse];
            }
        }
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let view = starting_camera(&out.scene).view([1280, 720]);
        // H2-FX-AUDIT: a system with `expensive visibility` is drawn
        // wherever the view sees it (`sub_815E80` → `sub_8B06F0`, the view's
        // frustum), not by its cluster: no cluster, added to each view's set.
        let expensive: Vec<Vec<bool>> = sets.iter().map(|set| set.systems().iter().map(|system| system.expensive_visibility()).collect()).collect();
        let layer = EffectsLayer::attach_reading(sets, &mut out.scene, &view, None, Some(FRAME_COPY_TARGET));
        let mut expensive_effects = Vec::new();
        for (set, cluster) in clusters.iter().enumerate() {
            for (&instance, &system) in layer.instances_of(set).iter().zip(layer.systems_of(set)) {
                if expensive.get(set).and_then(|flags| flags.get(system)).copied().unwrap_or(false) {
                    expensive_effects.push(instance);
                } else {
                    place_in_cluster(&mut out.scene, &[instance], *cluster);
                }
            }
        }
        let effects = first_instance..out.scene.instances.len() as u32;
        name_layer_origins(out, EFFECT_LAYER, effects.clone(), first_mesh);
        notes.extend(layer.notes.iter().map(|n| format!("effect scenery: {n}")));
        notes.push(format!("effect scenery: {:?}", layer.counts));
        (effects, layer.counts, layer.feeds, clusters, expensive_effects)
    };
    timings.step("halo2 effect scenery");

    // Objects' light volumes and liquids (H2-FX-AUDIT,
    // `games::halo2::level_volumes`): drawn with the particles, from each
    // object the game creates at load.
    let sprites = {
        use crate::app::model_preview::next::effects::scenery::{name_layer_origins, object_cluster, runs_at_rest};
        use crate::app::model_preview::next::games::halo2::level_volumes::{Halo2LevelSprites, LevelSpriteSource};
        use crate::app::model_preview::next::games::halo2::objects::OBJECT_FLARE_TIME;
        let mut sources = Vec::new();
        for record in &object_records {
            let (volumes, liquids, antennas) = (&record.light.volumes, &record.light.liquids, &record.light.antennas);
            let Some(placement) = level.objects.get(record.object).and_then(|o| level.scenario.placements.get(o.placement as usize)) else { continue };
            if (volumes.is_empty() && liquids.is_empty() && antennas.is_empty()) || !runs_at_rest(source.game, placement) {
                continue;
            }
            let names: Vec<&str> = volumes.iter().flat_map(|v| v.input_names()).chain(liquids.iter().map(|l| l.scale_name())).filter(|n| !n.is_empty()).collect();
            let values = record.state.as_ref().and_then(|state| state.values(OBJECT_FLARE_TIME, &names));
            let change_colors = record.state.as_ref().map_or([[1.0; 3]; 4], |state| state.change_colors(values.as_deref()));
            let at = Arc::new(LevelSpriteSource {
                to_world: record.transform,
                values,
                change_colors,
                rows: record.light.rows.clone(),
                time: OBJECT_FLARE_TIME,
                cluster: object_cluster(level, Some(record.object as u32)),
            });
            sources.push((at, volumes.clone(), liquids.clone(), antennas.clone()));
        }
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let sprites = Halo2LevelSprites::attach(sources, &mut out.scene);
        name_layer_origins(out, EFFECT_LAYER, first_instance..out.scene.instances.len() as u32, first_mesh);
        if let Some(sprites) = &sprites {
            notes.push(format!("object sprites: {} light volumes, {} liquid arcs, {} antennas", sprites.volumes, sprites.liquids, sprites.antennas));
        }
        sprites
    };
    // H2-FX-AUDIT: the particles and the objects' sprites are nodes of the
    // one transparent list (`sub_815E80` → `sub_B2DBA0`, `sub_8E0190`): their
    // materials answer the transparent stage's entry, writing its one target.
    {
        use crate::app::model_preview::next::effects::sorted::{SortedEntry, sort_effects};
        let entry = SortedEntry { sorted: crate::app::model_preview::next::games::halo2::level_frame::transparent_entry(), own: crate::app::model_preview::next::effects::shader::PARTICLE_ENTRY };
        sort_effects(&mut out.scene, effects.start, entry, 1, |_, tags| tags.intersects(DrawableTags::PARTICLES));
    }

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
                    match H2WeatherPlate::new(library, &tag_source, entry, plate.clone(), Arc::clone(&weather_shared)) {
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
                                transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
    // Each sky light whose flare is a sun (H2-SUN): sky, light, rotation.
    let mut suns: Vec<(u16, blam_sim::render::render_lens_flares_halo2::SkyLensFlare, f32)> = Vec::new();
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
                transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
                if definition.flags & blam_sim::render::render_lens_flares_halo2::flare_flags::SUN != 0 {
                    suns.push((index as u16, flare.clone(), sky.global_sky_rotation));
                }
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
    // The suns' glow (H2-SUN, `suns_draw`): one material, a square and a
    // sixteen-quad halo instance per sun light.
    let sun_glow = {
        use crate::app::model_preview::next::games::halo2::sun_glow::{GLOW_BITMAP, H2SunGlow, H2SunSource, sun_glow_parts};
        use crate::app::model_preview::next::games::halo2::screen::H2_SCREEN;
        if suns.is_empty() {
            H2SunGlow::default()
        } else {
            let material = MaterialId(out.scene.materials.len() as u32);
            let first = out.scene.instances.len() as u32;
            let sources: Vec<H2SunSource> = suns
                .into_iter()
                .enumerate()
                .map(|(k, (sky, light, rotation))| H2SunSource { sky, light, rotation, square: first + 2 * k as u32, halo: first + 2 * k as u32 + 1 })
                .collect();
            let count = sources.len();
            let glow = bitmap_texture(&tag_source, GLOW_BITMAP, 0, LINEAR_CLAMP);
            let parts = sun_glow_parts(sources, H2_Z_FAR, glow, material);
            out.scene.materials.push(MaterialEntry { passes: Arc::new(parts.material) });
            let square_mesh = push_mesh(out, LENS_FLARE_LAYER, &mut local_mesh, parts.square_mesh);
            let halo_mesh = push_mesh(out, LENS_FLARE_LAYER, &mut local_mesh, parts.halo_mesh);
            for _ in 0..count {
                for mesh in [square_mesh, halo_mesh] {
                    let instance = Instance {
                        mesh,
                        transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                        lighting: InstanceLighting::None,
                        cubemap: None,
                        fade: FadeRange::default(),
                        cluster: None,
                        tags: H2_SCREEN,
                        pick: PickId::NONE,
                    };
                    push_instance(out, LENS_FLARE_LAYER, instance);
                }
            }
            H2SunGlow { table: Some(parts.table) }
        }
    };
    counts.materials = out.scene.materials.len();
    timings.step("halo2 lens flares");
    *instances.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(data);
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
        water_reads_frame_copy,
        patchy,
        patchy_definitions,
        selfibloomination: counts.bloom_parts > 0,
        effects,
        effect_counts,
        effect_feeds,
        effect_clusters,
        expensive_effects,
        weather,
        cluster_weather,
        weather_shared,
        weather_plates,
        sprites,
        portals: Arc::new(level.portals.clone()),
        lens_flares,
        light_flares,
        object_flare_sources,
        object_flares: object_flare_instances,
        sun_glow,
        lights,
        light_receivers,
        receivers,
        shadows,
        shadow_blur,
        water_definition: level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())).filter(|_| water_instance.is_some()),
        decorator_octree: assembly.decorators.clone().filter(|_| !decorator_cells.is_empty()),
        decorator_cells,
        structure_clusters,
        object_clusters,
        fog_view,
        fog_materials,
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
            sort: part.sort.map(|s| SortPoint { position: [s.position.x, s.position.y, s.position.z], farther: 0.0, plane: None }),
            prt: false,
            hologram: false,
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

/// The level's winds (H2-FX-AUDIT, `h2::wind`): each weather palette entry's
/// `wind` tag, `wind direction` and `wind magnitude`, in the order
/// `ScenarioModel::weather_palette` merges them (the scenario's block unless a
/// cluster data resource owns it, then each such resource's), and each
/// cluster's entry. None when nothing has a wind, or when the entries read do
/// not line up with the merged palette (noted).
fn h2_level_wind(level: &Level, source: &LevelSource, notes: &mut Vec<String>) -> Option<crate::app::model_preview::next::effects::scenery::H2LevelWind> {
    use blam_sim::render::render_weather_halo2::halo2_cluster_weather;
    use blam_sim::tag_files::TagProvider as _;
    use blam_sim::scenario::wind_halo2::H2Wind;
    use blam_sim::scenario::wind_halo2::WindDefinition;
    use blam_sim::scenario::wind_halo2::WindEntry;
    let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let scenario = provider.read_tag("scenario", &level.scenario.path).ok()?;
    let mut merges = blam_sim::scenario::scenario::MergeLog::default();
    let resources = blam_sim::scenario::scenario_resources::load_resources(&mut provider, scenario.root(), &mut merges);
    let cluster_data: Vec<_> = resources.iter().filter(|r| r.kind.group == "scenario_cluster_data_resource").collect();
    let mut blocks = Vec::new();
    if cluster_data.iter().all(|r| r.per_bsp) {
        blocks.extend(blam_sim::tag_files::tag_fields::elements(scenario.root(), "weather palette"));
    }
    for r in &cluster_data {
        blocks.extend(blam_sim::tag_files::tag_fields::elements(r.tag.root(), "weather palette"));
    }
    if blocks.len() != level.scenario.weather_palette.len() {
        notes.push(format!("wind: {} weather palette entries read, the level merged {}; no wind", blocks.len(), level.scenario.weather_palette.len()));
        return None;
    }
    let mut definitions: HashMap<String, Option<WindDefinition>> = HashMap::new();
    let entries: Vec<Option<WindEntry>> = blocks
        .iter()
        .map(|entry| {
            let path = entry.read_tag_ref_path("wind").filter(|p| !p.is_empty())?;
            let definition = (*definitions
                .entry(path.to_ascii_lowercase())
                .or_insert_with(|| {
                    let tag = provider.read_tag("wind", &path).ok()?;
                    let root = tag.root();
                    let bounds = root.read_real_bounds("velocity");
                    let area = root.read_euler2d("variation area");
                    Some(WindDefinition {
                        velocity: [bounds.lower, bounds.upper],
                        variation: [area.yaw, area.pitch],
                        local_weight: root.read_real("local variation weight").unwrap_or(0.0),
                        local_rate: root.read_real("local variation rate").unwrap_or(0.0),
                        damping: root.read_real("damping").unwrap_or(0.0),
                    })
                }))?;
            let direction = entry.read_vec3("wind direction");
            Some(WindEntry { definition, direction: [direction.i, direction.j, direction.k], magnitude: entry.read_real("wind magnitude").unwrap_or(0.0) })
        })
        .collect();
    let mut clusters = HashMap::new();
    for b in &level.bsps {
        for c in 0..b.structure.clusters.len() as u16 {
            if let Some(entry) = halo2_cluster_weather(level, b.index, c).filter(|&i| entries.get(i).is_some_and(Option::is_some)) {
                clusters.insert((b.index, c), entry);
            }
        }
    }
    let wind = H2Wind::new(entries, 0x57_1D_00_00 ^ level.scenario.path.len() as u32);
    if !wind.any() || clusters.is_empty() {
        return None;
    }
    notes.push(format!("wind: {} clusters blown", clusters.len()));
    Some(crate::app::model_preview::next::effects::scenery::H2LevelWind { wind, clusters })
}

/// The level's dynamic lights (W9d, `games::halo2::dynamic_lights`): the
/// scenario's light volumes (`light_new_from_scenario`, value 1; none for
/// a placement whose `lightmap type` is `lightmaps only`) and each
/// drawn object's `light` attachments (`sub_8EB720`, valued by the
/// attachment's function at rest, at its marker in the model's rest
/// pose), kept when they draw (`sub_6BBFE0`: on, not first-person only, in a
/// cluster) and are spheres (frustum lights are counted and left out).
/// `no illumination` lights draw nothing `[inferred: the flag's own text;
/// a flare still creates the datum]`.
fn place_dynamic_lights(level: &Level, source: &LevelSource, records: &[H2ObjectRecord], counts: &mut Halo2Counts, notes: &mut Vec<String>) -> Vec<H2DynamicLight> {
    use blam_sim::objects::object_attachments_halo2::{
        Halo2LightDefinition, Halo2LightSource, Halo2LightType, halo2_light_load, halo2_object_attachments, halo2_scenario_lights, light_flags,
    };
    use blam_sim::tag_files::{TagProvider, TagRef};
    use crate::app::model_preview::next::games::halo2::dynamic_lights::attachment_marker;
    use blam_sim::objects::lights_halo2::place::attachment_value;
    use blam_sim::math::bounds::normalize;
    use blam_sim::math::bounds::transform_point;
    use blam_sim::math::bounds::transform_vector;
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
        if !definition.scenario_light_created(placed.lightmaps_only) || !draws(&definition) {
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
            effect: None,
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
            let value = attachment_value(name.unwrap_or(""), values.as_deref());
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
                effect: None,
            });
        }
    }
    // The lights the started effects' `light` parts make (H2-FX-AUDIT,
    // `dynamic_lights::H2LevelEffectLight`): on objects whose effects run at
    // rest, lit per draw at the level's clock; each kept at the largest
    // sphere it reaches, which picks its receivers.
    let mut effect_lights = 0usize;
    for record in records {
        use crate::app::model_preview::next::effects::scenery::runs_at_rest;
        use crate::app::model_preview::next::games::halo2::dynamic_lights::H2LevelEffectLight;
        use crate::app::model_preview::next::games::halo2::objects::OBJECT_FLARE_TIME;
        if record.light.effect_lights.is_empty() {
            continue;
        }
        let Some(placement) = level.objects.get(record.object).and_then(|o| level.scenario.placements.get(o.placement as usize)) else { continue };
        if !runs_at_rest(source.game, placement) {
            continue;
        }
        for (index, point) in record.light.effect_lights.iter().enumerate() {
            let tag = TagRef { group: "light".to_owned(), path: point.path().to_owned() };
            let Some(definition) = definition_of(&mut known, &tag, &mut provider, &mut warnings) else { continue };
            if !draws(&definition) {
                continue;
            }
            if definition.kind != Halo2LightType::Sphere {
                counts.frustum_lights += 1;
                continue;
            }
            let radius = point.largest_radius();
            if radius <= 0.0001 {
                continue;
            }
            let names = [point.scale_name()];
            let values = record.state.as_ref().and_then(|state| state.values(OBJECT_FLARE_TIME, &names));
            let effect = Arc::new(H2LevelEffectLight { point: point.clone(), values, rows: record.light.rows.clone(), transform: record.transform });
            let position = transform_point(&record.transform, point.posed_position(record.light.rows.as_deref()));
            let Some(cluster) = level.collision.cluster_at(level.active, point3d(position)) else {
                counts.lights_outside += 1;
                continue;
            };
            let shine = blam_sim::objects::object_attachments_halo2::Halo2LightShine { diffuse: [0.0; 3], specular: [0.0; 3], brightness: 0.0, size: 1.0, radius };
            out.push(H2DynamicLight {
                source: Halo2LightSource::Effect { object: record.object, light: index, attached: point.attached() },
                definition,
                position,
                forward: [1.0, 0.0, 0.0],
                value: 0.0,
                shine,
                cluster: (cluster.bsp, cluster.cluster),
                effect: Some(effect),
            });
            effect_lights += 1;
        }
    }
    if effect_lights > 0 {
        notes.push(format!("dynamic lights: {effect_lights} made by effects' light parts, lit on the level's clock"));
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
            prt: false,
            hologram: false,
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
            prt: false,
            hologram: false,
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
    objects: &'a [H2ObjectRecord],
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
    use blam_sim::render::render_lightmap_shadows_halo2::{Halo2LightmapShadow, Halo2ShadowCasting, bounding_sphere, halo2_casts_at_rest, halo2_shadow_castings_load};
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
    let mut candidates: Vec<(&H2ObjectRecord, Halo2LightmapShadow, Halo2ShadowCasting, f32)> = Vec::new();
    for record in inputs.objects {
        let Some(placement) = level.objects.get(record.object).and_then(|o| level.scenario.placements.get(o.placement as usize)) else { continue };
        let Some(definition) = placement.definition.as_ref() else { continue };
        let Some(Some(casting)) = castings.get(record.object) else { continue };
        // A biped placed `dead` has lain still past its shadow's three
        // seconds (`halo2_casts_at_rest`).
        if definition.group.eq_ignore_ascii_case("creature") || !halo2_casts_at_rest(casting.mode, &definition.group, placement.parent.is_some(), placement.flags.dead) {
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
    /// A per-vertex scenery's bucket (F16 H2-MAT, [`scenery_bucket`]).
    per_vertex: Option<SceneryBucket<'a>>,
}

/// Each preview vertex's (colour, incident direction) from a per-vertex
/// scenery's bucket (F16 H2-MAT): the render model's sections walked in the
/// preview's order (`preview_mesh_order`, as `read_h2_prt`), section `s`'s
/// vertex `v` at bucket vertex `offsets[s] + v`; a component the bucket
/// does not store reads zero. The model's own vertices lead the preview's:
/// any after them are its variants' children (`attach_variant_objects`,
/// every variant's, so `holo_gen_static`'s 674 are followed by the 21 of
/// its `texture_camera` variant's `holo_cam`), other objects in the game,
/// which the bucket does not light: they read zero (H2-HOLO). `None` when
/// the model has more vertices than the preview or the bucket runs short.
fn scenery_vertex_lighting(tag_source: &TagSource, render_model_path: &str, count: usize, bucket: SceneryBucket<'_>) -> Option<Vec<([f32; 3], [f32; 3])>> {
    use crate::app::model_preview::next::games::halo2::level::bucket_vertex;
    let path = render_model_path.strip_suffix(".render_model").unwrap_or(render_model_path);
    let tag = crate::app::export::load_referenced_tag_from_source(tag_source, path, "render_model", *b"mode").ok()?;
    let model = blam_tags::RenderModel::from_tag(&tag).ok()?;
    let meshes = blam_tags::RenderModel::derive_render_meshes(&tag).ok()?;
    let mut out = Vec::with_capacity(count);
    for (_, _, section) in crate::app::model_preview::load::preview_mesh_order(&model, meshes.len()) {
        let first = usize::from(*bucket.offsets.get(section)?);
        for v in 0..meshes.get(section)?.vertices.len() {
            let (color, incident) = bucket_vertex(bucket.block, first + v)?;
            out.push((if bucket.block.has_color { color } else { [0.0; 3] }, if bucket.block.has_incident_direction { incident } else { [0.0; 3] }));
        }
    }
    if out.len() > count {
        return None;
    }
    out.resize(count, ([0.0; 3], [0.0; 3]));
    Some(out)
}

/// Whether the lasting diagnostic `BABOON_H2_TRACE_OBJECT=<text>` names
/// `path` (a definition, render model or shader path containing the text,
/// letter case ignored): the level build then prints that object's lighting
/// feed (lightmap mode, per-vertex bucket and colours, each part's passes)
/// and the build notes that mention it (H2-HOLO).
fn traced_object(path: &str) -> bool {
    static TRACE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    TRACE
        .get_or_init(|| std::env::var("BABOON_H2_TRACE_OBJECT").ok().map(|text| text.to_ascii_lowercase()).filter(|text| !text.is_empty()))
        .as_deref()
        .is_some_and(|text| path.to_ascii_lowercase().contains(text))
}

/// A per-vertex scenery's lightmap bucket (F16 H2-MAT): its geometry
/// bucket and, per render-model section, that section's first vertex in it
/// (`scenery object bucket refs[i]`).
#[derive(Clone, Copy)]
struct SceneryBucket<'a> {
    block: &'a blam_sim::scenario::scenario_lightmap::PerVertexBlock,
    offsets: &'a [u16],
}

/// The bucket of a scenery whose lightmap mode is `PerVertex(i)`
/// (`object_lightmap_mode_at`: `scenery object info[i]` of a BSP it is in,
/// by unique id and origin BSP); `None` for any other mode or when the
/// entry names no bucket.
fn scenery_bucket<'a>(
    level: &'a Level,
    placement: &Placement,
    object: &CreatedObject,
    mode: blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLightmapMode,
) -> Option<SceneryBucket<'a>> {
    let blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLightmapMode::PerVertex(index) = mode else { return None };
    level.bsps.iter().filter(|b| object.bsps.contains(b.index)).find_map(|b| {
        let lightmap = b.lightmap.as_ref()?;
        let probe = lightmap.scenery_probes.get(usize::from(index))?;
        if probe.unique_id as u32 != placement.unique_id {
            return None;
        }
        let (bucket, offsets) = probe.bucket.as_ref()?;
        Some(SceneryBucket { block: lightmap.per_vertex.get(usize::from(*bucket))?, offsets: offsets.as_slice() })
    })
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

#[cfg(test)]
thread_local! {
    /// POP-IN's counters and control: object previews asked for and read
    /// on this thread; with the memo off, every ask reads.
    static PREVIEW_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PREVIEW_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PREVIEW_MEMO: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// `request`'s model loaded as the object preview loads it (the variant
/// named, else its default; the visible batches), each batch's shader's
/// passes for the request's use a part: the mesh and its part count. With
/// `on_list_0` (objects), a batch whose shader it answers true for also
/// gets the planar fog pass's parts (render layer 16, each implementation;
/// the view's split picks the one that draws).
#[allow(clippy::too_many_arguments)]
fn model_mesh(
    tag_source: &TagSource,
    definitions_root: &std::path::Path,
    request: &ModelRequest<'_>,
    materials: &mut Materials,
    scene_materials: &mut Vec<MaterialEntry>,
    notes: &mut Vec<String>,
    mut on_list_0: Option<&mut dyn FnMut(&str) -> bool>,
) -> Result<BuiltModel, String> {
    use crate::app::model_preview::frame::visible_batch_indices;
    use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
    use crate::app::model_preview::selection::reset_model_preview_selection;
    use crate::app::model_preview::state::ModelPreviewState;
    use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
    use crate::core::source::{TagEntry, TagEntryLocation, intern_group_name};
    let path = request.path;
    let root = tag_source.loose_root().ok_or("not a loose kit")?;
    let key = format!("{path}.{}", request.extension);
    let entry = TagEntry {
        display_path: key.clone(),
        group_tag: u32::from_be_bytes(request.group),
        group_name: Some(intern_group_name(request.extension)),
        location: TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    };
    // The definition's tag and preview, read once per load (POP-IN): the
    // same inputs make the same preview. A preview used again gets its own
    // identity, as a fresh read had (`geometry_id`: the functions'
    // evaluation handle).
    // H2-HOLO: an object attaches only its own variant's children, so the
    // memo keeps each variant apart.
    let variant_children = (request.level_use == H2LevelUse::Object).then(|| request.variant.unwrap_or_default().to_owned());
    let memo_key = format!("{}|{}", entry.key.to_ascii_lowercase(), variant_children.as_deref().unwrap_or("*").to_ascii_lowercase());
    #[cfg(test)]
    PREVIEW_ASKS.set(PREVIEW_ASKS.get() + 1);
    #[cfg(test)]
    if !PREVIEW_MEMO.get() {
        materials.previews.clear();
    }
    let (memo, geometry_id) = match materials.previews.get(&memo_key) {
        Some(memo) => (Arc::clone(memo), crate::app::model_preview::data::NEXT_MODEL_GEOMETRY_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
        None => {
            // Counted as it starts: an ask that fails read too.
            #[cfg(test)]
            PREVIEW_READS.set(PREVIEW_READS.get() + 1);
            let tag = crate::app::export::load_referenced_tag_from_source(tag_source, path, request.extension, request.group).map_err(|e| format!("{e:#}"))?;
            let names = TagNameIndex::load_game(definitions_root, blam_tags::game::GameId::Halo2).map_err(|e| format!("tag names: {e:#}"))?;
            let settings = PreviewLoadSettings { variant_children, ..PreviewLoadSettings::default() };
            let data = load_model_preview(&tag, &entry, &names, Some(tag_source), &settings)?;
            let geometry_id = data.geometry_id;
            let memo = Arc::new((tag, data));
            materials.previews.insert(memo_key, Arc::clone(&memo));
            (memo, geometry_id)
        }
    };
    let (tag, data) = (&memo.0, &memo.1);
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, data, level_variant_index(data, request.variant, request.level_use == H2LevelUse::Object));
    // The pose an object rests in (G-H2c, `games::halo2::rest_pose`): the
    // clip sampled through the object preview's player, then the vertices
    // skinned there.
    // A vehicle lays its overlays at rest (G-H2f).
    let pose = request.rest.map(|rest| match &request.vehicle {
        Some(vehicle) => {
            let mut ground = |start: [f32; 3], vector: [f32; 3]| vehicle_ground(vehicle.level, start, vector);
            vehicle_rest_skinning(tag_source, &entry, tag, data, &mut state, rest, &vehicle.transform, &mut ground)
        }
        None => rest_skinning(tag_source, &entry, tag, data, &mut state, rest),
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
    // F16 H2-MAT: an object model with `PRT info` draws its `sh prt`
    // passes, its cluster and weights in its vertices.
    let prt = preview.h2.prt.as_ref().filter(|_| request.level_use == H2LevelUse::Object && request.per_vertex.is_none()).map(|prt| Arc::new(prt.clone()));
    // F16 H2-MAT: a per-vertex scenery's colour and incident direction per
    // preview vertex, from its bucket by section.
    let lit = request.per_vertex.and_then(|bucket| scenery_vertex_lighting(tag_source, &data.render_model_path, preview.vertices.len(), bucket));
    if request.per_vertex.is_some() && lit.is_none() {
        notes.push(format!("{path}: its per-vertex bucket does not fit the model; drawn dynamic"));
    }
    // As the note says: with no bucket colours in its vertices, the
    // per-vertex pass would draw black (H2-HOLO's base, before its children
    // were allowed for), so such a model draws by its own record.
    let mode = if request.per_vertex.is_some() && lit.is_none() { H2LightmapMode::Dynamic } else { request.mode };
    let traced = traced_object(path) || traced_object(&data.render_model_path);
    if traced {
        let section_vertices: Option<Vec<usize>> = (|| {
            let model_path = data.render_model_path.strip_suffix(".render_model").unwrap_or(&data.render_model_path);
            let tag = crate::app::export::load_referenced_tag_from_source(tag_source, model_path, "render_model", *b"mode").ok()?;
            Some(blam_tags::RenderModel::derive_render_meshes(&tag).ok()?.iter().map(|mesh| mesh.vertices.len()).collect())
        })();
        eprintln!(
            "h2 object trace: {path} (render model {}): mode {:?}, {} preview vertices, section vertices {section_vertices:?}, per-vertex feed {}",
            data.render_model_path,
            mode,
            preview.vertices.len(),
            match (&request.per_vertex, &lit) {
                (None, _) => "none (not per-vertex)".to_owned(),
                (Some(_), None) => "MISSING (does not fit; colours stay zero)".to_owned(),
                (Some(_), Some(lit)) => {
                    let mean = |k: usize| lit.iter().map(|(colour, _)| colour[k]).sum::<f32>() / lit.len().max(1) as f32;
                    let zero = lit.iter().filter(|(colour, _)| colour.iter().all(|c| *c == 0.0)).count();
                    format!("{} vertices, mean colour [{:.3}, {:.3}, {:.3}], {zero} all-zero, first {:?}", lit.len(), mean(0), mean(1), mean(2), lit.first())
                }
            },
        );
    }
    // H2-HOLO: an object whose model's hologram is up draws in a hologram
    // group, its own passes under the group's entries and its hologram
    // shader's over every batch.
    let hologram = if request.level_use == H2LevelUse::Object { hologram_shader_on(preview, data.object_functions.as_ref()) } else { None };
    let mut parts = Vec::new();
    let mut fog = Vec::new();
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
            mode,
            placement: request.placement,
            index_start: batch.index_start,
            index_count: batch.index_count,
            sort: None,
            prt: prt.is_some(),
            hologram: hologram.is_some(),
        };
        batches.push((material.shader_path.clone(), batch.index_start, batch.index_count));
        let built = materials.parts(scene_materials, &part, notes);
        if traced {
            let shader = materials.resolver.shader(&material.shader_path, request.level_use, mode);
            let passes: Vec<String> = shader.passes.iter().map(|p| format!("{:?} {:?}", p.layer, p.pass.stage)).collect();
            eprintln!("h2 object trace:   batch {batch_index} {} ({} indices from {}): {} parts, passes {passes:?}, notes {:?}", material.shader_path, batch.index_count, batch.index_start, built.len(), shader.notes);
        }
        // A group's planar fog layer is not drawn (`hologram_group_stages`).
        if hologram.is_none() && !built.is_empty() && on_list_0.as_mut().is_some_and(|on_list_0| on_list_0(&material.shader_path)) {
            fog.extend(
                materials.fog.into_iter().flatten().map(|material| MeshPart { index_start: batch.index_start, index_count: batch.index_count, material, kind: PartKind::Opaque, sort: None }),
            );
        }
        parts.extend(built.into_iter().map(|(part, _)| part));
    }
    let mut hologram_parts = if hologram.is_some() { parts.len() } else { 0 };
    if let Some(shader) = &hologram {
        // `render_lod_new` (MCC tool `0x8EA830`, `0x77DB20`): the copy of the
        // object in the group takes the hologram shader on every section.
        for (_, index_start, index_count) in batches.clone() {
            let part = PartRequest {
                path: shader,
                level_use: H2LevelUse::Hologram,
                mode,
                placement: request.placement,
                index_start,
                index_count,
                sort: None,
                prt: false,
                hologram: true,
            };
            let built = materials.parts(scene_materials, &part, notes);
            hologram_parts += built.len();
            parts.extend(built.into_iter().map(|(part, _)| part));
        }
        if traced {
            eprintln!("h2 object trace: {path}: in a hologram group, shader {shader}, {hologram_parts} group parts");
        }
    }
    if parts.is_empty() {
        return Err(format!("no part has a {:?} pass that builds", request.level_use));
    }
    let count = parts.len();
    let fog_parts = fog.len();
    parts.extend(fog);
    Ok(BuiltModel {
        desc: MeshDesc {
            layout: h2_level_layout(),
            vertices: Arc::from(model_vertex_bytes(posed_vertices.as_deref().unwrap_or(preview.vertices.as_slice()), prt.as_ref().map(|p| p.vertices.as_slice()), lit.as_deref())),
            indices: Arc::from(preview.indices.as_slice()),
            parts,
            streams: Vec::new(),
            bounds: posed_bounds,
        },
        parts: count,
        fog_parts,
        hologram_parts,
        light: ModelLightData { batches, markers: posed_markers(&preview.markers, rows.as_deref()), flares: preview.h2.flares.clone(), rows, prt, volumes: preview.h2.light_volumes.clone(), liquids: preview.h2.liquids.clone(), antennas: preview.antennas.clone(), effect_lights: preview.h2.point_lights.iter().filter(|p| p.effect_made()).cloned().collect(), effect_decals: preview.h2.effect_decals.clone(), in_hologram_group: hologram.is_some() },
        functions: data.object_functions.clone(),
        geometry_id,
        pose: pose.map(|pose| pose.map(|skinning| format!("{}@{}", skinning.clip, skinning.frame))),
        cloth: (!preview.cloth.is_empty()).then(|| Arc::clone(&data.preview)),
    })
}

/// The variant a level model draws (H2-HOLO): a placed object's as the
/// game makes it (`placed_variant_index`: H2 MCC Sapien `0x9C76D0` /
/// `0x61E300`, the placement's name, else the object's default; a name the
/// model lacks is none; no name, the first variant), the same variant whose
/// children it attaches; anything else (a sky) by `name`, else the preview's
/// default.
fn level_variant_index(data: &crate::app::model_preview::data::ModelPreviewData, name: Option<&str>, placed: bool) -> Option<usize> {
    if placed {
        return crate::app::model_preview::weapons::variants::placed_variant_index(&data.variants, name.unwrap_or_default(), data.default_variant.as_deref());
    }
    let named = name.and_then(|name| data.variants.iter().position(|v| v.name.eq_ignore_ascii_case(name)));
    named.or(crate::app::model_preview::selection::default_variant_index(data))
}

/// The shader of `preview`'s model hologram when it is up at rest
/// (H2-HOLO): `render_lod_new` (MCC tool `0x8EA830`) puts an object in a
/// hologram group when its model names a `hologram shader` and
/// `object_get_function_value` (`0xA75D90`) of its `hologram control
/// function` is above 0. That lookup answers `one` (and no name) with 1 and
/// `zero` with 0 before the object's own functions; any other name is the
/// object's function at rest (`at_rest`, which answers the same), 0 for an
/// object with none (the lookup's miss). The preview's loader keeps the
/// shader as the material whose layer is `HologramBloom`.
fn hologram_shader_on(preview: &crate::app::model_preview::data::RenderModelPreview, functions: Option<&blam_sim::objects::object_functions::ObjectFunctions>) -> Option<String> {
    let control = preview.h2.hologram_control.as_deref()?;
    let shader = preview.materials.iter().find(|material| material.shield_layer() == Some(Dx9Layer::HologramBloom))?;
    let value = match control {
        "" | "one" => 1.0,
        "zero" => 0.0,
        name => functions.map_or(0.0, |functions| functions.at_rest(name, &blam_sim::objects::object_functions::FunctionValues::new(), 0.0, 0).0),
    };
    (value > 0.0).then(|| shader.shader_path.clone())
}

/// A model built for the level: its mesh, its part count, and an object's
/// functions (the object preview's reading of the definition) with the
/// identity they are evaluated under.
struct BuiltModel {
    desc: MeshDesc,
    /// What the dynamic lights read of it (W9d).
    light: ModelLightData,
    parts: usize,
    /// Planar fog parts appended after the `parts` (objects only).
    fog_parts: usize,
    /// Of the `parts`, those drawn in a hologram group (H2-HOLO).
    hologram_parts: usize,
    functions: Option<blam_sim::objects::object_functions::ObjectFunctions>,
    geometry_id: u64,
    /// The rest pose asked for (G-H2c): the clip and frame drawn, or why the
    /// default pose stays.
    pose: Option<Result<String, String>>,
    /// The preview, where cloth hangs on it (`effects::cloth`).
    cloth: Option<Arc<crate::app::model_preview::data::RenderModelPreview>>,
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
/// roll (`rotate_euler`: Sapien's `matrix4x3_rotation_from_angles`
/// `0x5C3F60`, yaw about world Z, then pitch about Y, then roll about X),
/// each × its scale, then its position.
pub fn placement_transform(position: [f32; 3], rotation: blam_tags::math::RealEulerAngles3d, scale: f32) -> [f32; 12] {
    use blam_sim::render::render_objects_static_lighting_halo2::rotate_euler;
    let [f, l, u] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| rotate_euler(rotation, axis).map(|c| c * scale));
    [f[0], f[1], f[2], l[0], l[1], l[2], u[0], u[1], u[2], position[0], position[1], position[2]]
}

/// One of a Halo 2 lightmap's `lighting environments` (F16 H2-MAT): its
/// `sample_point`, its order-3 SH (red, green, blue) and its `bump
/// direction`, what `prt_sample_lightprobes` (M `0x6CA4C0`) reads of the
/// 220-byte element (+0, +12/+48/+84, +164).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(in crate::app::model_preview) struct H2Probe {
    pub point: [f32; 3],
    pub sh: [[f32; 9]; 3],
    pub bump: [f32; 3],
}

/// `bsp`'s lightmap's `lightmap groups[0]/lighting environments`
/// (`global_structure_lightmap_get` + 128, element 0, + 84): empty when the
/// BSP names no lightmap or the tag does not read.
fn h2_lighting_environments(tag_source: &TagSource, level: &Level, bsp: BspIndex) -> Vec<H2Probe> {
    let Some(path) = level.scenario.bsps.get(usize::from(bsp)).and_then(|b| b.lightmap.as_ref()).map(|r| r.path.clone()).filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    let Ok(tag) = crate::app::export::load_referenced_tag_from_source(tag_source, &path, "scenario_structure_lightmap", *b"ltmp") else { return Vec::new() };
    h2_probes_of(&tag.root())
}

/// The probes of a lightmap tag's root ([`h2_lighting_environments`]).
fn h2_probes_of(root: &blam_tags::TagStruct<'_>) -> Vec<H2Probe> {
    fn field<'a>(s: &blam_tags::TagStruct<'a>, name: &str) -> Option<blam_tags::TagField<'a>> {
        s.field(name).or_else(|| s.field(&format!("{name}*")))
    }
    let Some(group) = field(root, "lightmap groups").and_then(|f| f.as_block()).and_then(|b| b.element(0)) else { return Vec::new() };
    let Some(block) = field(&group, "lighting environments").and_then(|f| f.as_block()) else { return Vec::new() };
    block
        .iter()
        .map(|env| {
            let point = |name: &str| {
                let p = env.read_point3d(name);
                if p == blam_tags::math::RealPoint3d::ZERO { env.read_point3d(&format!("{name}*")) } else { p }
            };
            let p = point("sample_point");
            let b = env.read_vec3("bump direction");
            let mut sh = [[0.0f32; 9]; 3];
            for (channel, name) in sh.iter_mut().zip(["red coefficients", "green coefficients", "blue coefficients"]) {
                if let Some(array) = field(&env, name).and_then(|f| f.as_array()) {
                    for (k, slot) in channel.iter_mut().enumerate() {
                        *slot = array.element(k).and_then(|e| e.fields().next().and_then(|f| e.read_real(f.name()))).unwrap_or(0.0);
                    }
                }
            }
            H2Probe { point: [p.x, p.y, p.z], sh, bump: [b.i, b.j, b.k] }
        })
        .collect()
}

/// `prt_sample_lightprobes` (M `0x6CA4C0`) at `at`: one probe as it is;
/// else the nearest, and the nearest of those on the far side of `at` from
/// it (`(at − p)·(at − p0) ≤ 0`); `at` projected on the segment between
/// them, clamped, lerps the coefficients and the bump direction. `None`
/// with no probes (the game's green stand-in from below is not taken).
pub(in crate::app::model_preview) fn h2_probe_sample(probes: &[H2Probe], at: [f32; 3]) -> Option<([[f32; 9]; 3], [f32; 3])> {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let distance = |p: &H2Probe| dot(sub(p.point, at), sub(p.point, at));
    let (first, p0) = probes.iter().enumerate().fold(None, |best: Option<(usize, &H2Probe)>, (i, p)| match best {
        Some((_, b)) if distance(b) <= distance(p) => best,
        _ => Some((i, p)),
    })?;
    if probes.len() == 1 {
        return Some((p0.sh, p0.bump));
    }
    let away = sub(at, p0.point);
    let p1 = probes
        .iter()
        .enumerate()
        .filter(|(i, p)| *i != first && dot(sub(at, p.point), away) <= 0.0)
        .fold(None, |best: Option<&H2Probe>, (_, p)| match best {
            Some(b) if distance(b) <= distance(p) => best,
            _ => Some(p),
        });
    let Some(p1) = p1 else { return Some((p0.sh, p0.bump)) };
    let span = sub(p0.point, p1.point);
    let length = dot(span, span);
    let t = if length.sqrt() > 1e-4 { dot(span, sub(p0.point, at)) / length } else { 0.0 };
    if t <= 0.0 {
        return Some((p0.sh, p0.bump));
    }
    if t >= 1.0 {
        return Some((p1.sh, p1.bump));
    }
    let lerp = |a: f32, b: f32| (b - a) * t + a;
    let sh = std::array::from_fn(|c| std::array::from_fn(|k| lerp(p0.sh[c][k], p1.sh[c][k])));
    let bump = std::array::from_fn(|k| lerp(p0.bump[k], p1.bump[k]));
    Some((sh, bump))
}

/// A PRT object's lighting (F16 H2-MAT, `prt_build_cluster_constants` M
/// `0x6CB6E0`): the probe sample at its origin, rotated into the model's
/// frame by its placement's rotation, projected on every cluster; the
/// probe's bump direction as `c68`. `[divergence: the game samples at each
/// section's node and rotates by that node; a level object at rest is
/// sampled at its origin with its placement's rotation]`.
fn h2_prt_lighting(prt: &crate::app::model_preview::h2::prt::H2Prt, probes: &[H2Probe], transform: &[f32; 12]) -> Option<crate::app::model_preview::next::games::halo2::level::H2PrtLighting> {
    let (sh, bump) = h2_probe_sample(probes, [transform[9], transform[10], transform[11]])?;
    let axis = |c: usize| {
        let v = [transform[3 * c], transform[3 * c + 1], transform[3 * c + 2]];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        v.map(|x| x / l)
    };
    let [x, y, z] = [axis(0), axis(1), axis(2)];
    let rotation = [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]];
    let local = crate::app::model_preview::h2::prt::sh_rotate(&sh, rotation);
    Some(crate::app::model_preview::next::games::halo2::level::H2PrtLighting { clusters: prt.clusters_from_sh(&local), light: bump })
}

/// The scene's instances outside `structure` (a gate's control: the frame
/// without Halo 2's structure).
#[cfg(test)]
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

    /// H2-TUNNEL: with a water whose pass reads no frame copy (`ec_ocean*`,
    /// `ocean_static_opaque`), the refraction copy follows the water and its
    /// alpha clear (MCC's lazy copy at the first extern-20 draw), so a
    /// `water_pool` reading it takes the clear's alpha. The control: the
    /// copy already after the water, or no water stage, is left as it is.
    #[test]
    fn the_refraction_copy_follows_the_water() {
        let stage = |name: &'static str, entry: EntryName| StageDesc { name, entry, ..StageDesc::default() };
        let names = |frame: &FrameDesc| frame.stages.iter().map(|s| s.name).collect::<Vec<_>>();
        let mut frame = FrameDesc {
            stages: vec![
                stage("h2 atmospheric fog", EntryName("fog")),
                stage("frame copy", EntryName("")),
                stage("h2 water alpha clear", EntryName("clear")),
                stage("h2 water", entries::WATER),
                stage("h2 transparent", EntryName("transparent")),
            ],
            ..FrameDesc::default()
        };
        move_frame_copy_after_water(&mut frame);
        assert_eq!(names(&frame), ["h2 atmospheric fog", "h2 water alpha clear", "h2 water", "frame copy", "h2 transparent"]);
        let before = names(&frame);
        move_frame_copy_after_water(&mut frame);
        assert_eq!(names(&frame), before, "already after the water: unchanged");
        let mut dry = FrameDesc { stages: vec![stage("frame copy", EntryName("")), stage("h2 transparent", EntryName("transparent"))], ..FrameDesc::default() };
        move_frame_copy_after_water(&mut dry);
        assert_eq!(names(&dry), ["frame copy", "h2 transparent"], "no water stage: unchanged");
    }

    /// H2-HOLO: a placed object draws the variant the game makes it as,
    /// the one whose children it gets: with no name and no object default,
    /// the model's first variant even when another is called `default`; the
    /// object's default when it names one; none for a name the model lacks.
    /// The control: the preview's own pick (`default_variant_index`, which
    /// a sky still uses) takes `default` over the first.
    #[test]
    fn a_placed_object_draws_the_variant_the_game_makes() {
        use crate::app::model_preview::data::{ModelVariantPreview, RenderModelPreview, model_preview_data};
        let variant = |name: &str| ModelVariantPreview { name: name.to_owned(), regions: Default::default(), hidden_regions: Default::default(), muted_nodes: Vec::new() };
        let mut data = model_preview_data(String::new(), String::new(), RenderModelPreview::default(), vec![variant("first"), variant("default"), variant("chosen")]);
        assert_eq!(level_variant_index(&data, None, true), Some(0), "no name: the first variant, not `default`");
        assert_eq!(level_variant_index(&data, Some(""), true), Some(0));
        assert_eq!(level_variant_index(&data, None, false), Some(1), "the control: the preview's pick takes `default`");
        assert_eq!(level_variant_index(&data, Some("CHOSEN"), true), Some(2));
        assert_eq!(level_variant_index(&data, Some("missing"), true), None, "an unknown name is none in Halo 2");
        data.default_variant = Some("chosen".to_owned());
        assert_eq!(level_variant_index(&data, None, true), Some(2), "the object's default");
        assert_eq!(level_variant_index(&data, Some("first"), true), Some(0), "the placement's name over the object's default");
    }

    /// H2-HOLO: `object_get_function_value`'s answers decide the group: a
    /// control `one` (and no name) is up, `zero` is down, a name the object
    /// has no function for reads 0; the control: a model with no hologram
    /// shader is never in a group, whatever its control says.
    #[test]
    fn a_hologram_is_up_by_its_control_function() {
        use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewMaterial};
        let preview = |control: Option<&str>, shader: bool| {
            let mut preview = RenderModelPreview::default();
            preview.h2.hologram_control = control.map(str::to_owned);
            preview.materials.push(RenderModelPreviewMaterial { shader_path: "a\\plain".into(), ..Default::default() });
            if shader {
                let mut material = RenderModelPreviewMaterial { shader_path: "a\\hologram".into(), ..Default::default() };
                material.h2.shield = Some(Dx9Layer::HologramBloom);
                preview.materials.push(material);
            }
            preview
        };
        assert_eq!(hologram_shader_on(&preview(Some("one"), true), None).as_deref(), Some("a\\hologram"));
        assert_eq!(hologram_shader_on(&preview(Some(""), true), None).as_deref(), Some("a\\hologram"));
        assert_eq!(hologram_shader_on(&preview(Some("zero"), true), None), None);
        assert_eq!(hologram_shader_on(&preview(Some("invincibility"), true), None), None);
        assert_eq!(hologram_shader_on(&preview(Some("one"), false), None), None);
        assert_eq!(hologram_shader_on(&preview(None, true), None), None);
    }

    /// With `BLAM_TEST_H2EK`: zanzibar's gear machines (`big_wheel`,
    /// `flywheel`, `blades`) move their instances on the level's clock
    /// (`h2_turn_gears`): each standing where it was placed at 0 s and
    /// turned a moment on. The control: an instance no motion moves (the
    /// house gate, a door) keeps its placement.
    #[test]
    fn zanzibar_gears_turn_their_instances() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::instance::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\multi\\zanzibar\\zanzibar";
        let file = tags.join("scenarios/multi/zanzibar/zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("zanzibar loads");
        let assembly = halo2_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let path_of = |instance: u32| -> String {
            let Some(Picked::Object(object)) = scene.scene.instances.get(instance as usize).map(|i| i.pick.decode()) else { return String::new() };
            let placement = &level.scenario.placements[level.objects[object as usize].placement as usize];
            placement.definition.as_ref().map_or(String::new(), |d| d.path.clone())
        };
        let turning: Vec<String> = scene.scene.moving.keys().map(|&i| path_of(i)).collect();
        assert!(turning.iter().any(|p| p.ends_with("big_wheel")), "the big wheel turns: {turning:?}");
        for (&instance, motion) in &scene.scene.moving {
            let placed = scene.scene.instances[instance as usize].transform;
            let at_rest = motion.transform_at(0.0).expect("placed");
            assert!(at_rest.iter().zip(&placed).all(|(a, b)| (a - b).abs() < 1e-3), "{} at 0 s: {at_rest:?} vs {placed:?}", path_of(instance));
            assert_ne!(motion.transform_at(1.0), Some(placed), "{} turns", path_of(instance));
        }
        let gate = (0..scene.scene.instances.len() as u32).find(|&i| path_of(i).ends_with("house_gate")).expect("the house gate is drawn");
        assert!(!scene.scene.moving.contains_key(&gate), "control: the gate does not turn");
    }

    /// H2-HOLO, the user's case: 05a BSP 0's courtyard hologram. The
    /// throne (`court_throne`, `gravity_throne_holo`, control `one`) draws
    /// only in its hologram group: its own passes under the group's entries
    /// (none under the world's, so the opaque world stages leave it out)
    /// and its model's hologram shader (`regret_holo`) on the group's last
    /// layer. The control: the projector under it (`court_gen`,
    /// `holo_gen_static`, no hologram shader) draws in the world's stages
    /// and has no group pass. The projector is also the black base: lit per
    /// vertex, its vertices carry its bucket's colours (its variant's child
    /// follows them in the preview); the control, the dynamic throne, none.
    #[test]
    fn kit_hologram_objects_draw_in_their_group() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::VertexKind;
        use crate::app::model_preview::next::scene::instance::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\solo\\05a_deltaapproach\\05a_deltaapproach";
        let file = tags.join("scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&mut provider, scenario, Some(BspSelection::SingleBsp(0)), &CreationOptions::default()).expect("05a loads");
        let assembly = halo2_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let group = |name: &str| entries::HOLOGRAM_GROUP.iter().find(|(_, entry)| entry.0 == name).expect("a group entry").1;
        let colour_of = |instance: &crate::app::model_preview::next::scene::Instance| -> f32 {
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            let stride = crate::app::model_preview::next::games::halo2::level::H2_LEVEL_STRIDE as usize;
            mesh.vertices.chunks_exact(stride).map(|v| (0..3).map(|k| f32::from_le_bytes(v[108 + 4 * k..112 + 4 * k].try_into().unwrap())).sum::<f32>()).sum()
        };
        let (mut thrones, mut projectors) = (0, 0);
        for instance in &scene.scene.instances {
            let Picked::Object(i) = instance.pick.decode() else { continue };
            // The object's own model; its dynamic lights' receiver copies
            // (`dynamic_lights`, `LIGHT_VOLUME`, the object's pick) draw
            // only the light stages and are not what is drawn in the group.
            if !instance.tags.intersects(DrawableTags::OBJECT) {
                continue;
            }
            let placement = &level.scenario.placements[level.objects[i as usize].placement as usize];
            let path = placement.definition.as_ref().map(|d| d.path.to_ascii_lowercase()).unwrap_or_default();
            let parts = &scene.scene.meshes[instance.mesh.0 as usize].desc.parts;
            let answers = |entry: EntryName| parts.iter().any(|p| scene.scene.materials[p.material.0 as usize].passes.pass(entry, VertexKind::Rigid).is_some());
            if path.ends_with("gravity_throne_holo") {
                // Which instance, and what its parts answer, for a failure
                // to name it: object, tags, mesh, each part's material passes.
                let describe = || {
                    let entries: Vec<Vec<&str>> = parts
                        .iter()
                        .map(|p| {
                            let passes = &scene.scene.materials[p.material.0 as usize].passes;
                            ["h2 hologram group hologram", "h2 hologram group texaccum", "h2 hologram group lightmap", "h2 texaccum", "h2 object lightmap", "h2 environment", "h2 hologram"]
                                .into_iter()
                                .filter(|name| {
                                    let entry = entries::HOLOGRAM_GROUP.iter().find(|(_, e)| e.0 == *name).map_or(EntryName(name), |(_, e)| *e);
                                    passes.pass(entry, VertexKind::Rigid).is_some()
                                })
                                .collect()
                        })
                        .collect();
                    format!("object {i} (placement {}), tags {:?}, mesh {:?}, {} parts answering {entries:?}", level.objects[i as usize].placement, instance.tags, instance.mesh, parts.len())
                };
                for name in ["h2 hologram group hologram", "h2 hologram group texaccum", "h2 hologram group lightmap"] {
                    assert!(answers(group(name)), "{path}: no {name} pass: {}", describe());
                }
                for world in ["h2 texaccum", "h2 object lightmap", "h2 environment", "h2 hologram"] {
                    assert!(!answers(EntryName(world)), "{path}: drawn by the world's {world}");
                }
                assert_eq!(colour_of(instance), 0.0, "{path}: a dynamic object has no bucket colour (the control)");
                thrones += 1;
            } else if path.ends_with("holo_gen_static") {
                assert!(answers(EntryName("h2 texaccum")) && answers(EntryName("h2 object lightmap")), "{path}: the control draws in the world");
                assert!(entries::HOLOGRAM_GROUP.iter().all(|(_, entry)| !answers(*entry)), "{path}: the control has a group pass");
                // The base the user saw black: lit per vertex, its bucket's
                // colours reach its vertices although its preview carries
                // its `texture_camera` variant's `holo_cam` after them.
                assert!(colour_of(instance) > 0.0, "{path}: its vertices carry no bucket colour");
                projectors += 1;
            }
        }
        assert!(thrones >= 1 && projectors >= 1, "thrones {thrones}, projectors {projectors}");
        assert!(part.counts.hologram_parts > 0);
        assert!(part.settings(&part.frame_inputs()).options.holograms, "the frame draws the groups");
        // No dynamic light lights an object in a hologram group (a light's
        // collection submits only sections of no model group,
        // `ModelLightData::in_hologram_group`): the throne's own engine
        // lights redraw no receiver of it. The control: those lights do
        // reach other objects' receivers.
        let throne = |instance: &crate::app::model_preview::next::scene::Instance| match instance.pick.decode() {
            Picked::Object(i) => level.scenario.placements[level.objects[i as usize].placement as usize]
                .definition
                .as_ref()
                .is_some_and(|d| d.path.to_ascii_lowercase().ends_with("gravity_throne_holo")),
            _ => false,
        };
        let receivers = || scene.scene.instances.iter().filter(|instance| instance.tags.intersects(DrawableTags::LIGHT_VOLUME));
        assert_eq!(receivers().filter(|instance| throne(instance)).count(), 0, "a hologram throne lit as a receiver");
        assert!(receivers().any(|instance| matches!(instance.pick.decode(), Picked::Object(_))), "the control: some object is a light receiver");
    }

    /// F16 H2-MAT: 03a BSP 1's garage doors, scenery the lightmap lights
    /// per vertex (`scenery object info`), draw with their bucket's colours
    /// in their vertices (not the black dynamic record they sampled); the
    /// control: a dynamic object keeps its lighting record and no colours.
    #[test]
    fn kit_per_vertex_scenery_take_their_bucket() {
        use blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLightmapMode;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::instance::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
        if !tags.join("scenarios/solo/03a_oldmombasa/03a_oldmombasa.scenario").exists() {
            eprintln!("kit_per_vertex_scenery_take_their_bucket: kit skipped");
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&mut provider, scenario, Some(BspSelection::SingleBsp(1)), &CreationOptions::default()).expect("03a loads");
        let assembly = halo2_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let data = part.instances.read().unwrap().clone();
        let colour_of = |instance: usize| -> f32 {
            let mesh = &scene.scene.meshes[scene.scene.instances[instance].mesh.0 as usize].desc;
            let stride = crate::app::model_preview::next::games::halo2::level::H2_LEVEL_STRIDE as usize;
            mesh.vertices.chunks_exact(stride).map(|v| (0..3).map(|k| f32::from_le_bytes(v[108 + 4 * k..112 + 4 * k].try_into().unwrap())).sum::<f32>()).sum()
        };
        let (mut doors, mut dynamic) = (0, 0);
        for (at, instance) in scene.scene.instances.iter().enumerate() {
            let Picked::Object(i) = instance.pick.decode() else { continue };
            let i = i as usize;
            let path = level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().map(|d| d.path.to_ascii_lowercase()).unwrap_or_default();
            let mode = assembly.object_lights.get(i).map(|l| l.mode);
            if path.ends_with("garage_door") {
                assert!(matches!(mode, Some(Halo2ObjectLightmapMode::PerVertex(_))), "{path}: {mode:?}");
                assert!(colour_of(at) > 0.0, "{path} (object {i}): its vertices carry no bucket colour");
                doors += 1;
            } else if matches!(mode, Some(Halo2ObjectLightmapMode::Dynamic)) && dynamic == 0 {
                assert_eq!(colour_of(at), 0.0, "{path}: a dynamic object has no bucket colour");
                assert!(data.get(&(at as u32)).is_some_and(|d| d.lighting.is_some()), "{path}: a dynamic object keeps its record");
                dynamic += 1;
            }
        }
        assert!(doors >= 2 && dynamic == 1, "doors {doors}, dynamic {dynamic}");
    }

    /// F16 H2-MAT: `prt_sample_lightprobes`' choice: one probe as it is;
    /// between the nearest and the nearest across from it, a lerp by the
    /// projection; past either end, that probe alone; the control, no
    /// probes, samples nothing.
    #[test]
    fn prt_probe_sampling_follows_the_game() {
        let probe = |x: f32, red: f32, bump: [f32; 3]| {
            let mut sh = [[0.0; 9]; 3];
            sh[0][0] = red;
            H2Probe { point: [x, 0.0, 0.0], sh, bump }
        };
        let a = probe(0.0, 1.0, [0.0, 0.0, 1.0]);
        let b = probe(10.0, 3.0, [1.0, 0.0, 0.0]);
        assert_eq!(h2_probe_sample(&[], [0.0; 3]), None);
        assert_eq!(h2_probe_sample(&[b], [-50.0, 0.0, 0.0]).map(|(sh, _)| sh[0][0]), Some(3.0));
        // 4 from a, 6 from b: a is nearest, b across; t = 0.4.
        let (sh, bump) = h2_probe_sample(&[a, b], [4.0, 0.0, 0.0]).unwrap();
        assert!((sh[0][0] - 1.8).abs() < 1e-5 && (bump[0] - 0.4).abs() < 1e-5 && (bump[2] - 0.6).abs() < 1e-5);
        // Outside the pair on a's side: no probe across, a alone.
        assert_eq!(h2_probe_sample(&[a, b], [-3.0, 0.0, 0.0]).map(|(sh, _)| sh[0][0]), Some(1.0));
        // A third probe on the same side as b but farther is not chosen.
        let c = probe(30.0, 9.0, [0.0; 3]);
        let (sh, _) = h2_probe_sample(&[c, a, b], [4.0, 0.0, 0.0]).unwrap();
        assert!((sh[0][0] - 1.8).abs() < 1e-5);
    }

    /// F16 H2-MAT, the kit: 05b's lightmaps hold lighting environments
    /// with coefficients and sample points (read by `h2_probes_of`), and a
    /// PRT model lit there gets one cluster constant set per cluster; the
    /// control: an empty probe list lights nothing.
    #[test]
    fn kit_deltatowers_probes_light_the_gondola() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_deltatowers_probes_light_the_gondola: kit skipped (no Halo 2 kit)");
            return;
        };
        let tag = crate::app::export::load_referenced_tag_from_source(&source, "scenarios\\solo\\05b_deltatowers\\05b_deltatowers_bsp_01_lightmap", "scenario_structure_lightmap", *b"ltmp").expect("the lightmap reads");
        let probes = h2_probes_of(&tag.root());
        assert!(!probes.is_empty(), "no lighting environments");
        assert!(probes.iter().any(|p| p.point != [0.0; 3]), "sample points read");
        assert!(probes.iter().any(|p| p.sh[0][0] > 0.0), "coefficients read");
        let model = "scenarios\\objects\\solo\\deltatemple\\gondola\\gondola\\gondola";
        let render = crate::app::export::load_referenced_tag_from_source(&source, model, "render_model", *b"mode").expect("the render model reads");
        let parsed = blam_tags::RenderModel::from_tag(&render).expect("a render model");
        let meshes = blam_tags::RenderModel::derive_render_meshes(&render).expect("meshes");
        let prt = crate::app::model_preview::h2::prt::read_model_prt(&render, &parsed, &meshes).expect("the gondola has PRT data");
        let transform = placement_transform([-9.17, -188.03, 22.76], blam_tags::math::RealEulerAngles3d::default(), 1.0);
        let lit = h2_prt_lighting(&prt, &probes, &transform).expect("lit at a probe");
        assert_eq!(lit.clusters.len(), prt.clusters.len());
        assert!(lit.clusters.iter().any(|c| c[0] != 0.0 || c[1] != 0.0 || c[2] != 0.0));
        assert!(h2_prt_lighting(&prt, &[], &transform).is_none());
    }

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

    /// Objects draw the planar fog layer as the structure does (06b's crates
    /// stayed unfogged in planar fog mode): an object listed in a cluster in
    /// the fog is inside (implementation 0 with the eye above), one listed
    /// only outside takes implementation 1, one listed in both is inside, and
    /// separate mode keeps only the inside one. The control: with no object
    /// lists (the old split) no object instance is drawn by any
    /// implementation, while the structure's split is unchanged.
    #[test]
    fn objects_take_the_planar_fog_layer_by_their_clusters() {
        use blam_sim::scenario::scenario_fog_halo2::{ClusterFog, Halo2FogBsp, PlanarFog};
        use blam_sim::tag_files::TagRef;
        let tag = TagRef { group: "planar_fog".into(), path: "fog\\deep".into() };
        let cluster = |designator: i8| ClusterFog { sky: -1, visible_sky: -1, atmospheric_fog: -1, planar_fog_designator: designator, visible_fog_plane: -1 };
        let level = Halo2FogLevel {
            planar_palette: vec![Some(PlanarFog { tag, ..PlanarFog::default() })],
            bsps: vec![Halo2FogBsp { index: 0, clusters: vec![cluster(0), cluster(-1)], ..Halo2FogBsp::default() }],
            ..Halo2FogLevel::default()
        };
        let structure = [(1, 0, 0), (2, 0, 1)];
        let objects = vec![(10, vec![(0, 0)]), (11, vec![(0, 1)]), (12, vec![(0, 1), (0, 0)])];
        let above = PlanarFlags { separate: false, above: true, extends: false };
        let split = planar_split_instances(&level, Some("fog\\deep"), above, &structure, &objects);
        assert_eq!(split, [vec![1, 10, 12], vec![2, 11], vec![]]);
        let separate = PlanarFlags { separate: true, ..above };
        assert_eq!(planar_split_instances(&level, Some("fog\\deep"), separate, &structure, &objects), [vec![], vec![], vec![1, 10, 12]]);
        // No planar fog tag: nothing is inside.
        assert_eq!(planar_split_instances(&level, None, above, &structure, &objects), [vec![], vec![1, 2, 10, 11, 12], vec![]]);
        // The control: without the object lists only the structure splits.
        assert_eq!(planar_split_instances(&level, Some("fog\\deep"), above, &structure, &[]), [vec![1], vec![2], vec![]]);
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
                // Not inside or against an object (F16 H2-MAT): since the
                // portal walk draws the clusters' instances, 07a's best
                // count came from a centre 1.2 wu inside a scenery's box,
                // where nothing past the fog's 16 wu start is in view.
                let boxed = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::OBJECT)).any(|i| {
                    let b = scene.scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform);
                    (0..3).all(|k| centre[k] >= b.min[k] - 2.0 && centre[k] <= b.max[k] + 2.0)
                });
                if boxed {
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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
            println!("  camera: {:?} yaw {} pitch {}", camera.position, camera.yaw, camera.pitch);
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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

        /// The user's case (06b `sentinelhq_4`, camera in cluster 22, planar
        /// fog mode): the crates down the corridor stayed dark while the
        /// structure around them fogged. The objects' parts carry the planar
        /// fog pass and an object is in the view's split exactly when a
        /// cluster listing it is in the fog, as the structure is.
        ///
        /// F16 H2-FOG: the camera is below `fog_of_fire`'s plane in a cluster
        /// the fog does not name, so `scenario_fog_compute_planar` (M
        /// `0x582AC0`) puts it on the plane (eye density 0), and with
        /// `render only submerged geometry` the view is in separate mode:
        /// only in-fog sections and objects draw the pass (implementation 2).
        /// Cluster 22's structure and the objects near the camera agree,
        /// neither fogged (the old eye density 1 fogged both through
        /// implementation 0). The control: emptying the object lists leaves
        /// every object out of the split.
        #[test]
        fn floodzone_06b_objects_take_the_planar_fog() {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            let scenario = "scenarios\\solo\\06b_floodzone\\06b_floodzone";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, Some(BspSelection::SingleBsp(2)), &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let mut scene = build_halo2_level_scene(&level, &source, &assembly);
            let camera = FreeCamera { position: point3d([413.66, -3.63, -189.63]), yaw: -1.527, pitch: -0.05, fov_y: 70f32.to_radians(), speed: 1.0 };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            assert_eq!(visible.start.map(|c| c.cluster), Some(22), "the user's camera cluster");
            let objects = scene.halo2.as_ref().expect("a Halo 2 part").objects.clone();
            let near: Vec<u32> = objects
                .filter(|&i| {
                    crate::app::model_preview::next::scene::cull::instance_sphere(&scene.scene, i).is_some_and(|sphere| {
                        let p = [413.66f32, -3.63, -189.63];
                        (0..3).map(|k| (sphere.center[k] - p[k]).powi(2)).sum::<f32>().sqrt() < 30.0
                    })
                })
                .collect();
            let part = scene.halo2.as_mut().expect("a Halo 2 part");
            println!("{} object fog parts, {} objects listed in clusters, {} objects within 30 wu", part.counts.object_fog_parts, part.object_clusters.len(), near.len());
            assert!(part.counts.object_fog_parts > 0, "no object part got the planar fog pass");
            assert!(!near.is_empty(), "no object near the user's camera");
            part.set_frame_view(view, visible.start, true);
            let fog = part.view_fog(&part.frame_inputs());
            assert_eq!(fog.mode, FogMode::Planar, "cluster 22's fog");
            assert_eq!(fog.planar.eye_density, 0.0, "below the plane in a cluster out of the fog: on the plane");
            let split = part.planar_split(&fog);
            println!("split: {:?}", split.iter().map(Vec::len).collect::<Vec<_>>());
            assert!(split[0].is_empty() && split[1].is_empty() && !split[2].is_empty(), "separate mode: implementation 2 alone");
            let drawn: std::collections::HashSet<u32> = split.concat().into_iter().collect();
            let tag = fog.planar.tag.as_ref().map(|t| t.path.clone()).expect("a planar fog");
            let fog_level = &part.fog;
            let in_fog = |bsp: BspIndex, cluster: u16| cluster_in_planar_fog(fog_level, bsp, cluster, &tag);
            for &(instance, bsp, cluster) in &part.structure_clusters {
                assert_eq!(drawn.contains(&instance), in_fog(bsp, cluster), "structure copy {instance} in cluster {cluster}");
            }
            assert!(part.structure_clusters.iter().any(|&(i, _, c)| c == 22 && !drawn.contains(&i)), "cluster 22's structure is out of the split");
            for (instance, clusters) in &part.object_clusters {
                assert_eq!(drawn.contains(instance), clusters.iter().any(|&(b, c)| in_fog(b, c)), "object {instance} by its clusters {clusters:?}");
            }
            let objects_drawn = part.object_clusters.iter().filter(|(i, _)| drawn.contains(i)).count();
            println!("{objects_drawn} objects in the split");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (fixed, stats) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0);
            // The control: the old split, the objects left out.
            let lists = std::mem::take(&mut scene.halo2.as_mut().expect("a Halo 2 part").object_clusters);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let control = part.planar_split(&fog).concat();
            assert!(near.iter().all(|i| !control.contains(i)), "the control still splits objects");
            let (old, _) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            let changed = differing(&fixed, &old);
            println!("{changed} pixels change when the objects take the planar fog ({} object lists, {objects_drawn} in the split)", lists.len());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                for (name, picture) in [("fixed", &fixed), ("control", &old)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("h2-ofog-06b-{name}.png")));
                    }
                }
            }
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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
            // The emptied stage's control is the same frame without it: the
            // `lens_flares` toggle also takes the sun glow (`suns_draw`, H2-SUN),
            // which `flares_off` leaves out and this frame keeps.
            let mut removed = emptied.clone();
            removed.stages.retain(|stage| stage.name != LENS_FLARE_STAGE);
            let (without, _) = draw_desc(gpu, &mut caches, &removed, &scene.scene, &visible.visible, &view);
            let (changed, empty_changed) = (differing(&with, &off), differing(&empty, &without));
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
                let source = LevelSource { tags_root: tags.clone(), game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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

        /// Lockout's one light volume is placed `dynamic only` (a sphere in
        /// cluster 11). Midship, the gate before, places its 13 `lightmaps
        /// only`: the game makes none of them (`light_new_from_scenario`).
        #[test]
        fn lockout_draws_its_dynamic_lights() {
            gate_lights("scenarios\\multi\\lockout\\lockout");
        }

        /// Coagulation (the user's blown-out bases and caves): 20 of its 21
        /// light volumes are placed `lightmaps only`, so no dynamic light
        /// comes from them (`light_new_from_scenario` M `0x8EB8E0` skips a
        /// placement whose `lightmap type` is 3 outside game modes 4 and
        /// 5); their light is in the lightmap already. The control: each
        /// of those placements' definitions would make a light were the
        /// placement not `lightmaps only`, so the placement alone drops it.
        #[test]
        fn coagulation_lightmaps_only_volumes_make_no_dynamic_light() {
            use blam_sim::objects::object_attachments_halo2::{Halo2LightSource, halo2_light_load, halo2_scenario_lights};
            let scenario = "scenarios\\multi\\halo\\coagulation\\coagulation";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let placed = halo2_scenario_lights(&level);
            let baked: Vec<usize> = placed.iter().filter(|l| l.lightmaps_only).map(|l| l.index).collect();
            assert_eq!(baked.len(), 20, "{baked:?}");
            let mut warnings = Vec::new();
            for light in placed.iter().filter(|l| l.lightmaps_only) {
                let definition = halo2_light_load(&mut provider, &light.tag, &mut warnings).expect("the light tag reads");
                assert!(definition.scenario_light_created(false), "control: volume {} would make a light but for its placement", light.index);
            }
            let from_baked: Vec<usize> = part
                .lights
                .iter()
                .filter_map(|l| match l.source {
                    Halo2LightSource::Scenario(i) if baked.contains(&i) => Some(i),
                    _ => None,
                })
                .collect();
            println!("{scenario}: {} dynamic lights composed, {} frustum left out", part.lights.len(), part.counts.frustum_lights);
            assert!(from_baked.is_empty(), "lightmaps-only volumes made dynamic lights: {from_baked:?}");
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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

        /// The sun glow (H2-SUN, `suns_draw`) on 03a's BSP 1 from the
        /// user's rooftop (-514.99, -485.50, 56.09): `bsp2.sky`'s light
        /// carries `sun_earthcity`, a `sun` flare, so one sun is placed; its
        /// chain sits after the bloom, right before the gamma's resolve, and
        /// draws without a failed pipeline. Looking at the sun the picture
        /// is brighter with it than without (the disk and halo add), and
        /// with the sun 16° off the axis (the user's view) it still adds.
        /// The controls: the mask's draw left out (the sky not seen, as
        /// behind a wall) changes nothing; turned away there is no chain.
        #[test]
        fn oldmombasa_03a_draws_its_sun_glow() {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            use crate::app::model_preview::next::games::halo2::lens_flares::flare_camera;
            use crate::app::model_preview::next::games::halo2::sun_glow::SUN_GLOW_STAGE_NAMES;
            let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, Some(BspSelection::SingleBsp(1)), &CreationOptions::default()).expect("03a loads");
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let table = part.sun_glow.table.as_ref().expect("03a's skies carry a sun flare");
            println!("03a: {} sun lights (skies {:?})", table.sources.len(), table.sources.iter().map(|s| s.sky).collect::<Vec<_>>());
            let is_glow = |name: &str| SUN_GLOW_STAGE_NAMES.contains(&name);
            let position = blam_tags::math::RealPoint3d { x: -514.99, y: -485.50, z: 56.09 };
            let mut caches = caches_for(gpu);
            let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
            // Find the sun of the sky the rooftop's fog draws.
            let probe = FreeCamera { position, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &probe, SIZE, false, &mut state);
            part.set_frame_view(probe.view(SIZE), visible.start, false);
            let fog = part.view_fog(&part.frame_inputs());
            let sky = fog.sky.filter(|_| fog.draw_sky).expect("the rooftop draws a sky");
            let sun = table.sources.iter().find(|s| s.sky == sky).expect("the rooftop's sky has a sun");
            let d = sun.direction(&flare_camera(&probe.view(SIZE)));
            let flat = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let (yaw, pitch) = (d[1].atan2(d[0]), d[2].atan2(flat));
            let shoot = |camera: &FreeCamera, caches: &mut ResourceCaches| {
                let view = camera.view(SIZE);
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, camera, SIZE, false, &mut state);
                part.set_frame_view(view, visible.start, false);
                let frame = part.frame_toggled(H2FrameToggles::default());
                let mut bare = frame.clone();
                bare.stages.retain(|s| !is_glow(s.name));
                let (with, stats) = draw_desc(gpu, caches, &frame, &scene.scene, &visible.visible, &view);
                let (without, _) = draw_desc(gpu, caches, &bare, &scene.scene, &visible.visible, &view);
                (frame, with, without, stats, visible, view)
            };
            for (label, camera) in [("at the sun", FreeCamera { yaw, pitch, ..probe }), ("16° off", FreeCamera { yaw: yaw + 0.288, pitch: pitch - 0.155, ..probe })] {
                let (frame, with, without, stats, visible, view) = shoot(&camera, &mut caches);
                let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
                let first = names.iter().position(|n| is_glow(n)).unwrap_or_else(|| panic!("{label}: no sun glow stages: {names:?}"));
                let last = names.iter().rposition(|n| is_glow(n)).expect("the halo");
                let composite = names.iter().position(|n| *n == "h2 bloom composite").expect("the bloom");
                assert!(composite < first && names[last + 1] == "resolve" && names[last + 2] == "h2 gamma", "{label}: the glow follows the bloom, before the gamma: {names:?}");
                assert_eq!(stats.pipelines_failed, 0, "{label}: {:?}", stats.errors);
                assert_eq!(stats.layout_mismatches, 0, "{label}");
                let changed = differing(&with, &without);
                println!("  {label}: {changed} pixels change with the glow, sum {} → {}", sum(&without), sum(&with));
                if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                    let slug = label.replace([' ', '°'], "_");
                    for (suffix, pixels) in [("with", &with), ("without", &without)] {
                        if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                            let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_03a_sun_glow_{slug}_{suffix}.png")));
                        }
                    }
                }
                assert!(changed > 50, "{label}: the sun glow changed {changed} pixels");
                assert!(sum(&with) > sum(&without), "{label}: the glow adds");
                // The control: the mask's draw left out, the chain adds
                // nothing.
                let mut unmasked = frame.clone();
                for stage in &mut unmasked.stages {
                    if stage.name == SUN_GLOW_STAGE_NAMES[0]
                        && let Some(own) = stage.view.as_mut()
                    {
                        *own = Arc::new(StageView { view: own.view, visible: Some(VisibleSet::default()), viewport: None });
                    }
                }
                let mut bare = frame.clone();
                bare.stages.retain(|s| !is_glow(s.name));
                let (hidden, _) = draw_desc(gpu, &mut caches, &unmasked, &scene.scene, &visible.visible, &view);
                let (without, _) = draw_desc(gpu, &mut caches, &bare, &scene.scene, &visible.visible, &view);
                assert_eq!(differing(&hidden, &without), 0, "{label}: a sun nothing shows draws no glow");
            }
            // Turned away: no chain.
            let away = FreeCamera { yaw: yaw + std::f32::consts::PI, pitch: -pitch, ..probe };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away.view(SIZE), visible.start, false);
            assert!(!part.frame_toggled(H2FrameToggles::default()).stages.iter().any(|s| is_glow(s.name)), "a sun behind the eye draws no glow");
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
                let centre = blam_sim::math::bounds::transform_point(&placed.transform, bounds.center());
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
            let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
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

/// P3-F1: one Halo 2 object built alone against the level build (07a).
#[cfg(test)]
mod object_builder_tests {
    use super::*;
    use crate::app::model_preview::next::games::halo2::objects::H2ObjectLighting;
    use crate::app::model_preview::next::level::provider::SourceProvider;
    use crate::app::model_preview::next::scene::instance::Picked;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;

    const SCENARIO: &str = "scenarios\\solo\\07a_highcharity\\07a_highcharity";

    /// 07a loaded, assembled and composed as the app does; `None` (and a
    /// skip line) without the kit.
    fn highcharity() -> Option<(Level, LevelSource, Halo2LevelAssembly, LevelScene)> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", SCENARIO.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
        let level = level_load(&mut provider, SCENARIO, None, &CreationOptions::default()).expect("07a loads");
        let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        Some((level, source, assembly, scene))
    }

    /// An instance as a comparable string, its mesh id and pick left out,
    /// with its mesh's content (layout, vertex and index bytes, bounds, each
    /// part's range, kind and sort; material ids are the builder's own).
    fn instance_key(scene: &Scene, instance: &Instance) -> String {
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let parts: Vec<String> = desc.parts.iter().map(|p| format!("{:?}", MeshPart { material: MaterialId(0), ..p.clone() })).collect();
        let plain = Instance { mesh: MeshId(0), pick: PickId::object(0), ..instance.clone() };
        format!("{plain:?} | {:?} | {:?} | {:?} | {:?} | {parts:?}", desc.layout, desc.vertices, desc.indices, desc.bounds)
    }

    /// What an object's instance data carries, comparable.
    fn data_key(data: &H2InstanceData) -> String {
        // Not `geometry_id`: a per-load handle (`NEXT_MODEL_GEOMETRY_ID`) that keys
        // the panel's inputs, different for every builder by construction.
        let state = data.object.as_ref().map(|s| (s.change.as_ref().map(|c| c.1), s.functions.is_some()));
        format!("{:?} | {state:?} | {} {}", data.lighting, data.lightmap.is_some(), data.light.is_some())
    }

    use crate::app::model_preview::next::scene::Scene;

    /// Every 07a object built alone (a fresh patch builder, its own
    /// caches and materials) gives the instance and instance data the level
    /// build gave it; the control, another placement's build, differs.
    #[test]
    fn one_object_built_alone_matches_the_level_build() {
        let Some((level, source, assembly, mut scene)) = highcharity() else { return };
        let (objects, instances, posed) = {
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            (part.objects.clone(), Arc::clone(&part.instances), part.posed_objects.clone())
        };
        let mut placed: HashMap<usize, u32> = HashMap::new();
        for at in objects {
            if let Picked::Object(i) = scene.scene.instances[at as usize].pick.decode() {
                placed.insert(i as usize, at);
            }
        }
        let tag_source = source.tag_source();
        let mut builder = H2ObjectBuilder::for_patch(&tag_source, &source, Arc::clone(&instances), &scene, true);
        let table = Arc::clone(&instances.read().unwrap_or_else(std::sync::PoisonError::into_inner));
        let (mut drawn, mut posed_alone) = (0usize, 0usize);
        let mut keys: Vec<(usize, String)> = Vec::new();
        for index in 0..level.objects.len() {
            let object = &level.objects[index];
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            let alone = h2_build_level_object(&mut builder, &level, index, placement, object, assembly.object_lights.get(index), &mut scene);
            assert_eq!(alone.index, index);
            match (&alone.instance, placed.get(&index)) {
                (Some(a), Some(&at)) => {
                    drawn += 1;
                    assert_eq!(a.pick, PickId::object(index as u32), "object {index}: its pick");
                    let key = instance_key(&scene.scene, a);
                    assert_eq!(key, instance_key(&scene.scene, &scene.scene.instances[at as usize]), "object {index}: built alone differs from the level build");
                    let full = table.get(&at).expect("the level build's data");
                    assert_eq!(data_key(&alone.data), data_key(full), "object {index}: its instance data");
                    assert_eq!(alone.posed, posed.iter().any(|(i, o)| *i == at && *o == index), "object {index}: its rest pose");
                    posed_alone += usize::from(alone.posed);
                    let record = alone.record.as_ref().expect("a drawn object's record");
                    assert_eq!((record.object, record.transform), (index, a.transform));
                    keys.push((index, key));
                }
                (None, None) => {}
                (a, f) => panic!("object {index}: alone drew {}, the level build drew {}", a.is_some(), f.is_some()),
            }
        }
        println!("07a: {} objects, {drawn} drawn alone and matched, {posed_alone} in their rest pose; builder notes: {:?}", level.objects.len(), builder.notes().iter().take(6).collect::<Vec<_>>());
        assert!(drawn > 20, "07a draws its objects: {drawn}");
        // The control: another placement's build is not this one's.
        let position = |i: usize| level.scenario.placements[level.objects[i].placement as usize].position;
        let pair = keys.windows(2).find(|w| position(w[0].0) != position(w[1].0)).expect("two objects at different positions");
        assert_ne!(pair[0].1, pair[1].1, "objects {} and {}: different placements build differently", pair[0].0, pair[1].0);
    }

    /// The lighting context's sample is the assembly's record for every
    /// 07a object; the controls: two objects' records differ, and an object
    /// moved 2 units samples another point (and builds moved by exactly 2).
    #[test]
    fn one_object_lighting_sample_matches_the_assembly() {
        let Some((level, source, assembly, mut scene)) = highcharity() else { return };
        let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let mut lighting = H2ObjectLighting::new(&level, &mut provider);
        assert_eq!(assembly.object_lights.len(), level.objects.len());
        for (index, expected) in assembly.object_lights.iter().enumerate() {
            let sample = lighting.sample_level_object(&level, &mut provider, index).expect("an object");
            assert_eq!(&sample, expected, "object {index}: its sample");
        }
        assert!(
            (1..level.objects.len()).any(|j| assembly.object_lights[j].lighting != assembly.object_lights[0].lighting),
            "07a's objects are not all lit alike"
        );
        let hits = assembly.object_lights.iter().filter(|l| l.hit.is_some()).count();
        println!("07a: {} samples equal the assembly's ({hits} lightmap hits); warnings {:?}", level.objects.len(), lighting.warnings().iter().take(4).collect::<Vec<_>>());
        // The document's placement of a drawn object with a lightmap hit,
        // moved 2 units along x (the level itself is left as loaded).
        let instances = Arc::clone(&scene.halo2.as_ref().expect("a Halo 2 part").instances);
        let tag_source = source.tag_source();
        let mut builder = H2ObjectBuilder::for_patch(&tag_source, &source, instances, &scene, true);
        let own = |i: usize| (&level.scenario.placements[level.objects[i].placement as usize], &level.objects[i]);
        let index = (0..level.objects.len())
            .filter(|&i| assembly.object_lights[i].hit.is_some())
            .find(|&i| h2_build_level_object(&mut builder, &level, i, own(i).0, own(i).1, assembly.object_lights.get(i), &mut scene).instance.is_some())
            .expect("a drawn object with a lightmap hit");
        let (placement, object) = own(index);
        let before = h2_build_level_object(&mut builder, &level, index, placement, object, assembly.object_lights.get(index), &mut scene).instance.expect("drawn");
        let mut moved_placement = placement.clone();
        moved_placement.position.x += 2.0;
        let moved = lighting.sample(&level, &mut provider, &moved_placement, object);
        assert_ne!(moved.hit.map(|h| h.point), assembly.object_lights[index].hit.map(|h| h.point), "the moved object samples another point");
        let after = h2_build_level_object(&mut builder, &level, index, &moved_placement, object, Some(&moved), &mut scene);
        let after_instance = after.instance.expect("drawn");
        assert!((after_instance.transform[9] - before.transform[9] - 2.0).abs() < 1e-4, "moved 2 along x: {} → {}", before.transform[9], after_instance.transform[9]);
        assert_eq!(after_instance.transform[..9], before.transform[..9], "the axes stay");
        assert_eq!((after_instance.transform[10], after_instance.transform[11]), (before.transform[10], before.transform[11]));
        assert_eq!(after.data.lighting, Some(moved.lighting), "the moved object takes the new sample");
    }
}


#[cfg(test)]
mod shadow_selection_tests {
    use super::*;
    use crate::app::model_preview::next::camera::free::FreeCamera;
    use crate::app::model_preview::next::games::halo2::shadows::caster_alphas;
    use crate::app::model_preview::next::level::provider::SourceProvider;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::render::render_lightmap_shadows_halo2::{halo2_casts_at_rest, halo2_shadow_castings_load};
    use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;
    use blam_tags::math::RealPoint3d;

    /// F15 H2-SHADOW-POP (build f15-2129): 06a's dead grunt by the crates
    /// (≈ −458.5, 26.7, 55.0) lost and regained its shadow when the camera
    /// moved 0.13 units (−462.54, 25.79, 56.02 ↔ −462.41, 25.80, 56.04): the
    /// four-caster budget's cut fell between it and another caster. The game
    /// (`render_object_get_lightmap_shadow_alpha` M `0x6B66A0`) gives a
    /// killed biped no shadow three seconds after it last moved, so a body
    /// placed `dead` casts at neither camera, and the two cameras cast the
    /// same set. The controls: the same placement read alive is admitted by
    /// the rule, and 06a still has live casters, one of which casts from a
    /// camera 4 units behind it.
    #[test]
    fn kit_sentinelwalls_dead_grunt_casts_at_neither_camera() {
        let scenario = "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("06a loads");
        let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
        let mut warnings = Vec::new();
        let castings = halo2_shadow_castings_load(&mut provider, &level, &mut warnings);
        let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let casters = part.shadows.casters();
        let placement_of = |object: usize| &level.scenario.placements[level.objects[object].placement as usize];
        // The grunt: the biped placed nearest the user's pointer.
        let grunt_at = [-458.5f32, 26.7, 55.04];
        let near = |object: usize| {
            let p = placement_of(object).position;
            ((p.x - grunt_at[0]).powi(2) + (p.y - grunt_at[1]).powi(2) + (p.z - grunt_at[2]).powi(2)).sqrt()
        };
        let grunt = (0..level.objects.len())
            .filter(|&o| placement_of(o).definition.as_ref().is_some_and(|d| d.group.eq_ignore_ascii_case("biped")))
            .min_by(|&a, &b| near(a).total_cmp(&near(b)))
            .expect("a biped");
        let placement = placement_of(grunt);
        let definition = placement.definition.as_ref().expect("a definition");
        println!("grunt: object {grunt}, {} at {:?}, {:.2} from the pointer, dead {}", definition.path, placement.position, near(grunt), placement.flags.dead);
        assert!(near(grunt) < 1.5, "the grunt stands by the pointer");
        assert!(definition.path.contains("grunt"), "{}", definition.path);
        assert!(placement.flags.dead, "the grunt is placed dead");
        let casting = castings[grunt].as_ref().expect("the grunt's shadow values");
        // The control: alive, the same placement would cast.
        assert!(halo2_casts_at_rest(casting.mode, &definition.group, placement.parent.is_some(), false), "the control: the grunt alive casts");
        assert!(!casters.iter().any(|c| c.object == grunt), "the dead grunt is no caster");
        let at = |x: f32, y: f32, z: f32, yaw: f32, pitch: f32| FreeCamera { position: RealPoint3d { x, y, z }, yaw, pitch, ..FreeCamera::default() }.view([1230, 784]);
        let on = |alphas: &[f32]| -> Vec<usize> { alphas.iter().enumerate().filter(|(_, a)| **a > 0.0).map(|(k, _)| k).collect() };
        for (yaw, pitch) in [(0.0f32, -0.12f32), (0.2, -0.24), (-0.1, -0.05)] {
            let first = caster_alphas(casters, &at(-462.54, 25.79, 56.02, yaw, pitch));
            let second = caster_alphas(casters, &at(-462.41, 25.80, 56.04, yaw, pitch));
            println!("yaw {yaw} pitch {pitch}: casting {:?} / {:?}", on(&first), on(&second));
        }
        // The control: live casters remain, and one casts from 4 units
        // behind it, looking at it.
        assert!(!casters.is_empty(), "06a's live units still cast");
        assert!(casters.iter().all(|c| !(placement_of(c.object).flags.dead && placement_of(c.object).definition.as_ref().is_some_and(|d| d.group.eq_ignore_ascii_case("biped")))), "no dead biped casts");
        let live = &casters[0];
        let c = live.light.center;
        let view = at(c[0] - 4.0, c[1], c[2] + 1.0, 0.0, -0.24);
        let alphas = caster_alphas(casters, &view);
        assert!(alphas[0] > 0.0, "the control: a live caster in front of the camera casts ({:?})", placement_of(live.object).definition.as_ref().map(|d| &d.path));
    }
}

/// POP-IN: a Halo 2 level reads each object definition's preview once. On
/// 05a_deltaapproach (BSP 0) its per-vertex lit sceneries and vehicles at
/// rest each build their own mesh, and each read the whole preview again.
/// The scene is the same either way (every mesh's vertices, indices and
/// parts; every instance's mesh and transform). Control: with the memo off,
/// every ask is a read. With `BLAM_TEST_H2EK`.
#[cfg(test)]
mod preview_memo {
    use super::*;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};

    fn scene_print(scene: &crate::app::model_preview::next::scene::Scene) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        for mesh in &scene.meshes {
            mesh.desc.vertices.hash(&mut h);
            mesh.desc.indices.hash(&mut h);
            mesh.desc.parts.len().hash(&mut h);
        }
        for instance in &scene.instances {
            instance.mesh.0.hash(&mut h);
            instance.transform.map(f32::to_bits).hash(&mut h);
        }
        h.finish()
    }

    #[test]
    fn each_object_preview_is_read_once_per_load() {
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let file = tags.join("scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let run = |memo: bool| {
            PREVIEW_MEMO.set(memo);
            PREVIEW_ASKS.set(0);
            PREVIEW_READS.set(0);
            let started = std::time::Instant::now();
            let loaded = load_level(LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: blam_tags::game::GameId::Halo2,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scenarios\\solo\\05a_deltaapproach\\05a_deltaapproach".to_owned(),
                document: None,
                selection: Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(0)),
            })
            .expect("05a loads");
            PREVIEW_MEMO.set(true);
            (scene_print(&loaded.scene.scene), PREVIEW_ASKS.get(), PREVIEW_READS.get(), started.elapsed(), loaded.scene.scene.meshes.len())
        };
        let (with, asks, reads, took, warned) = run(true);
        let (without, asks_off, reads_off, took_off, _) = run(false);
        println!("05a: memo {asks} asks, {reads} reads, {took:?}; without {asks_off} asks, {reads_off} reads, {took_off:?}");
        // TAG-LOAD: the tag store changes no preview: the same scene and
        // the same warnings with it off.
        crate::core::source::store::set_enabled(false);
        let (store_off, asks_store_off, reads_store_off, _, warned_off) = run(true);
        crate::core::source::store::set_enabled(true);
        assert_eq!(with, store_off, "the scene is the same without the tag store");
        assert_eq!((asks, reads, warned), (asks_store_off, reads_store_off, warned_off), "the same previews without the tag store");
        assert_eq!(with, without, "the scene is the same with the memo");
        assert_eq!(asks, asks_off);
        assert!(reads < asks, "a definition asked for again is not read again");
        assert_eq!(reads_off, asks_off, "control: without the memo every ask reads");
    }
}
