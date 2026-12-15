//! What Halo 4 sets per draw on top of a material's bake is the engine's
//! (`render_methods::material_submit_halo4`); a translated material finds
//! its own here.

pub(crate) use blam_sim::render_methods::material_submit_halo4::*;

use crate::app::model_preview::gen3::shaders::Gen3Material;

impl Gen3Material {
    /// Halo 4's per-draw functions and hologram rig.
    pub(crate) fn h4(&self) -> Option<&H4Submit> {
        self.extension()?.as_any().downcast_ref()
    }

    /// Halo 4's, while the material is still its reader's alone.
    pub(crate) fn h4_mut(&mut self) -> Option<&mut H4Submit> {
        self.extension_mut()?.as_any_mut().downcast_mut()
    }
}

