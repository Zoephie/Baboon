//! The passes a preview's object features draw through, compiled by the
//! preview once the load has read them: Reach's `light_apply` screen-space
//! light passes, Halo 4's light passes and its lens flare pass. They are the
//! renderer's (decision ii: compiled passes leave the load's outputs), so
//! they sit beside the load's [`RenderModelPreview`], not in it.

use std::collections::BTreeMap;
use std::sync::Arc;

use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;

use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::load::TagReader;

/// The passes [`compile_object_passes`] compiled for one preview.
#[derive(Debug, Clone, Default)]
pub(crate) struct ObjectPasses {
    /// Reach's `light_apply`, `_frustum`, `_specular` and
    /// `_frustum_specular`, by `combo` (frustum 1, specular 2), for its
    /// screen-space lights.
    pub reach_light_passes: Vec<Option<Arc<Gen3Pass>>>,
    /// Halo 4's explicit 187 and 204's screen-space passes, by (physically
    /// correct, technique).
    pub h4_light_passes: BTreeMap<(bool, usize), Arc<Gen3Pass>>,
    /// Halo 4's explicit 46, which draws its lens flares.
    pub h4_flare_pass: Option<Arc<Gen3Pass>>,
}

/// The passes `preview`'s lights and flares draw through, compiled once for
/// the whole load: Reach's when it has a light, Halo 4's for each light's
/// technique, and Halo 4's flare pass when it has a flare. A pass that does
/// not translate is noted on `reader` and left out.
pub(in crate::app::model_preview) fn compile_object_passes(reader: &TagReader, preview: &RenderModelPreview) -> ObjectPasses {
    let mut passes = ObjectPasses::default();
    crate::app::model_preview::h4::light_programs::read_h4_light_passes(reader, preview, &mut passes.h4_light_passes);
    if !preview.h4.flares.is_empty() {
        passes.h4_flare_pass = crate::app::model_preview::h4::flares::h4_flare_pass(reader)
            .map_err(|error| reader.note(format!("Halo 4 lens flare pass not translated: {error}")))
            .ok()
            .map(Arc::new);
    }
    passes.reach_light_passes = crate::app::model_preview::reach::light_programs::read_reach_light_passes(reader, preview);
    passes
}
