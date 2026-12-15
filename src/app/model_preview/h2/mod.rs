//! Halo 2: an object's functions and what it holds, and the bloom, lights,
//! light volumes, contrails, liquid and PRT the preview draws for it. Its
//! shader passes, which Halo CE's share, are in `dx9`.

pub(in crate::app::model_preview) mod attached;
#[cfg(test)]
mod contrails;
pub(in crate::app::model_preview) mod effect_decals;
mod features;
pub(in crate::app::model_preview) mod frame;
#[cfg(test)]
mod light_volumes;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod overlays;
#[cfg(test)]
mod particles;
pub(in crate::app) mod prt;
pub(in crate::app::model_preview) mod prt_stream;
pub(in crate::app::model_preview) mod gel_mask;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod shader;

/// What a Halo 2 material carries beside the shader it names.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2Features {
    /// Halo 2 precomputed radiance transfer, on the few models that have it.
    pub prt: Option<super::h2::prt::H2Prt>,
    /// Halo 2: the function whose value above nothing turns on the model's
    /// hologram shader.
    pub hologram_control: Option<String>,
    /// Halo 2 lens flares, on the markers of the object and what it holds.
    pub flares: Vec<blam_sim::objects::lights_halo2::H2FlareAt>,
    /// Halo 2 sphere lights on the object and what it holds.
    pub point_lights: Vec<blam_sim::objects::lights_halo2::H2PointLight>,
    pub gel_lights: Vec<blam_sim::objects::lights_halo2::H2GelLight>,
    pub light_volumes: Vec<blam_sim::effects::light_volumes_halo2::H2LightVolume>,
    pub contrails: Vec<blam_sim::effects::contrails_halo2::H2ContrailAt>,
    pub liquids: Vec<blam_sim::effects::liquid_halo2::H2LiquidAt>,
    /// The `decal` parts (and count of `colony` parts) of the effects the
    /// object's own attachments run, for a level to place (H2-FX-AUDIT).
    pub effect_decals: super::h2::effect_decals::H2EffectDecalsFound,
    /// Each model placement's constants (`c203` to `c207`), by batch.
    pub decorator_rigid: std::collections::BTreeMap<usize, [[f32; 4]; 5]>,
    /// Each batch's permutation's fade rate (`c53.x`), by batch.
    pub decorator_fade: std::collections::BTreeMap<usize, f32>,
}
