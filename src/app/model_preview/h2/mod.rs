//! Halo 2: an object's functions and what it holds, and the bloom, lights,
//! light volumes, contrails, liquid and PRT the preview draws for it. Its
//! shader passes, which Halo CE's share, are in `dx9`.

pub(in crate::app::model_preview) mod attached;
mod attachments;
pub(super) mod bloom;
pub(in crate::app::model_preview) mod cloth;
pub(super) mod contrails;
pub(in crate::app::model_preview) mod effect_decals;
pub(super) mod effect_part;
mod features;
pub(in crate::app::model_preview) mod frame;
pub(in crate::app::model_preview) mod function_exports;
pub(super) mod light_volumes;
pub(super) mod lighting;
pub(super) mod lights;
pub(super) mod liquid;
pub(in crate::app::model_preview) mod overlays;
pub(in crate::app::model_preview) mod particles;
pub(in crate::app) mod prt;
pub(in crate::app::model_preview) mod render;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod shader;
pub(in crate::app::model_preview) mod slot;
pub(in crate::app::model_preview) mod wind;

/// What a Halo 2 material carries beside the shader it names.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2MaterialLook {
    /// Which of a model's damage or hologram shaders this is, drawn from no
    /// batch of its own while the object says so.
    pub shield: Option<super::dx9::passes::Dx9Layer>,
    /// A decorator set's shader, and the classification of its vertex shader
    /// its class draws through. Without Game Shaders it cuts out on its base
    /// map's alpha.
    pub decorator: Option<shader::decorator_stage::DecoratorSlot>,
}

impl crate::app::model_preview::data::RenderModelPreviewMaterial {
    /// The shield layer a model's damage or hologram shader draws in, from
    /// no batch of its own: Halo 2's.
    pub(in crate::app::model_preview) fn shield_layer(
        &self,
    ) -> Option<super::dx9::passes::Dx9Layer> {
        self.h2.shield
    }
}

/// What a Halo 2 object brings to its preview beyond its geometry: its PRT,
/// hologram control, flares, lights, light volumes, contrails and liquids.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2Features {
    /// Halo 2 precomputed radiance transfer, on the few models that have it.
    pub prt: Option<super::h2::prt::H2Prt>,
    /// Halo 2: the function whose value above nothing turns on the model's
    /// hologram shader.
    pub hologram_control: Option<String>,
    /// Halo 2 lens flares, on the markers of the object and what it holds.
    pub flares: Vec<super::h2::lights::H2FlareAt>,
    /// Halo 2 sphere lights on the object and what it holds.
    pub point_lights: Vec<super::h2::lights::H2PointLight>,
    pub gel_lights: Vec<super::h2::lights::H2GelLight>,
    pub light_volumes: Vec<super::h2::light_volumes::H2LightVolume>,
    pub contrails: Vec<super::h2::contrails::H2ContrailAt>,
    pub liquids: Vec<super::h2::liquid::H2LiquidAt>,
    /// The `decal` parts (and count of `colony` parts) of the effects the
    /// object's own attachments run, for a level to place (H2-FX-AUDIT).
    pub effect_decals: super::h2::effect_decals::H2EffectDecalsFound,
    /// Each model placement's constants (`c203` to `c207`), by batch.
    pub decorator_rigid: std::collections::BTreeMap<usize, [[f32; 4]; 5]>,
    /// Each batch's permutation's fade rate (`c53.x`), by batch.
    pub decorator_fade: std::collections::BTreeMap<usize, f32>,
}
