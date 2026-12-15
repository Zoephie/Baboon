//! Halo 4: its material shaders and what each draw submits, its objects'
//! features (lights, flares, camo, shield, shadow, particles, tracers and
//! holograms), and its place in the gen3 pipeline (`render.rs`): its frame
//! values and lighting, the passes of each, its bloom and composite.

pub(in crate::app::model_preview) mod attached;
// The GL preview's Halo 4 bloom settings: the wgpu bloom's tests check
// theirs against these (`next::games::halo4::object_bloom`, `object_holograms`).
#[cfg(test)]
pub(in crate::app::model_preview) mod bloom_settings;
pub(in crate::app::model_preview) mod effects;
pub(in crate::app::model_preview) mod grading;
mod features;
pub(super) mod flares;
pub(in crate::app::model_preview) mod holograms;
#[cfg(test)]
mod ik;
pub(in crate::app::model_preview) mod light_programs;
pub(super) mod lighting;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod matrices;
pub(in crate::app::model_preview) mod materials;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod rules;
#[cfg(test)]
mod shadow;
pub(super) mod tracers;
pub(super) mod weapons;

/// What only a Halo 4 object brings to its preview: its lights and their
/// passes, flares, camo, shield, self shadow, tracers, colour grading and
/// bounding sphere.
#[derive(Debug, Clone, Default)]
pub(crate) struct H4Features {
    /// Halo 4's attached `light`s and `cheap_light`s.
    pub lights: Vec<blam_sim::objects::object_lights_halo4::H4Light>,
    pub cheap_lights: Vec<blam_sim::objects::object_lights_halo4::H4CheapLight>,
    /// Explicit 187 and 204's screen-space passes, by (physically correct,
    /// technique).
    pub light_passes:
        std::collections::BTreeMap<(bool, usize), std::sync::Arc<blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass>>,
    /// Halo 4's attached `lens_flare`s, and explicit 46's pass that draws them.
    pub flares: Vec<blam_sim::effects::lens_flares_halo4::H4FlareAt>,
    pub flare_pass: Option<std::sync::Arc<blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass>>,
    /// `globals`' active camo, for a Halo 4 object.
    pub camo: Option<std::sync::Arc<blam_sim::render::render_active_camo_halo4::H4Camo>>,
    /// A Halo 4 object's shield impact.
    pub shield: Option<std::sync::Arc<blam_sim::render::render_shield_halo4::H4Shield>>,
    /// Whether a Halo 4 object shadows itself, and how.
    pub shadow_caster: Option<blam_sim::render::render_lightmap_shadows_halo4::H4ShadowCaster>,
    /// Halo 4's point-to-point tracers.
    pub tracers: Vec<super::h4::tracers::H4TracerAt>,
    /// Halo 4's final composite colour grading: the default camera fx
    /// settings' 16-cube lookup.
    pub color_grading: Option<blam_sim::bitmaps::bitmap_images::Gen3Bitmap>,
    /// A Halo 4 object's `bounding offset` (in its node 0's frame) and
    /// `bounding radius`, which its holograms frame their screen effects by.
    pub bounding_sphere: Option<([f32; 3], f32)>,
    /// How many change colours a Halo 4 object has (its `change colors`
    /// block, at most four): those its materials read as theirs, the rest
    /// as white.
    pub change_color_count: u8,
    /// Beside the preview's vertices: each one's raw `vertex color` red,
    /// saturated, which Halo 4 writes as the position's w for every vertex
    /// type (`next::games::halo4::object_frame::h4_vertex_alpha`).
    pub vertex_alpha: Vec<f32>,
    /// Beside the preview's vertices: each one's raw `texcoord1`, the second
    /// UV, decompressed (`RenderVertex::texcoord1`), which Halo 4's skinned
    /// and rigid vertices carry at `TEXCOORD5` and materials read as
    /// `texcoord.zw` (`next::games::halo4::object_frame::h4_vertex_extra`).
    pub texcoord1: Vec<[f32; 2]>,
}
#[cfg(test)]
mod camo_tests;
#[cfg(test)]
mod shield_tests;
