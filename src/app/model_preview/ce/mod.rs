//! Halo CE: what an object brings with it, its functions, and the effects,
//! lights and shader passes the preview draws for it.

pub(in crate::app::model_preview) mod animation;
#[cfg(test)]
mod antennas;
#[cfg(test)]
mod contrails;
pub(in crate::app::model_preview) mod draw;
#[cfg(test)]
mod effects;
mod features;
#[cfg(test)]
mod flags;
pub(super) mod flag_geometry;
pub(in crate::app::model_preview) mod frame;
#[cfg(test)]
mod functions;
#[cfg(test)]
mod lights;
#[cfg(test)]
mod markers;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod overlays;
pub(super) mod panel;
#[cfg(test)]
mod particle_systems;
pub(in crate::app::model_preview) mod render_model;
pub(in crate::app::model_preview) mod rules;
pub(super) mod shaders;
pub(super) mod weapons;
#[cfg(test)]
mod widgets;

/// What a Halo CE material carries beside the shader it names.
#[derive(Debug, Clone, Default)]
pub(crate) struct CeMaterialLook {
    /// Drawn over the whole model, from no batch of its own: an object's
    /// `modifier shader`.
    pub overlay: bool,
    /// Which image of each bitmap it draws, wrapping at their count.
    pub permutation: usize,
}

impl crate::app::model_preview::data::RenderModelPreviewMaterial {
    /// Whether it is drawn over the whole of its object from no batch of its
    /// own: Halo CE's `modifier shader`.
    pub(in crate::app::model_preview) fn overlays_object(&self) -> bool {
        self.ce.overlay
    }
}

/// What a Halo CE object brings to its preview beyond its geometry: its
/// lights' flares, antennas, effects, firing, contrails and widgets.
#[derive(Debug, Clone, Default)]
pub(crate) struct CeFeatures {
    /// Halo CE: the lens flares of the object and what it holds.
    pub lights: Vec<blam_sim::objects::lights_halo1::CeLight>,
    /// Halo CE: the antennas among the object's widgets.
    pub antennas: Vec<blam_sim::objects::antennas::antenna_halo1::CeAntenna>,
    /// Halo CE effects the object's attachments hang on it, then those it
    /// names for its events.
    pub effects: Vec<blam_sim::effects::effects_halo1::CeEffectAt>,
    /// Halo CE weapons whose triggers the panel fires: the opened one, or
    /// the one the opened unit holds.
    pub firing: Vec<blam_sim::items::weapons_halo1::CeWeaponFiring>,
    pub contrails: Vec<blam_sim::effects::contrails_halo1::CeContrailAt>,
    pub light_volumes: Vec<blam_sim::objects::widgets_halo1::CeLightVolume>,
    pub lightning: Vec<blam_sim::objects::widgets_halo1::CeLightning>,
    pub glows: Vec<blam_sim::objects::widgets_halo1::CeGlow>,
    pub flags: Vec<blam_sim::objects::flags_halo1::CeFlagAt>,
    pub particle_systems: Vec<blam_sim::effects::particle_systems_halo1::CeParticleSystemAt>,
}
