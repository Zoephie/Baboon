//! The passes a preview's object features draw through, compiled by the
//! preview once the load has read them: Reach's `light_apply` screen-space
//! light passes, Halo 4's light passes and its lens flare pass. They are the
//! renderer's (decision ii: compiled passes leave the load's outputs), so
//! they sit beside the load's [`LoadedRenderModel`], not in it.

use std::collections::BTreeMap;
use std::sync::Arc;

use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::render::render_layers_dx9::DX9_LAYER_COUNT;
use blam_sim::render_methods::material_resolve::textures::MaterialTextures;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use crate::app::model_preview::load::TagReader;

/// One material as a resolve leaves it: what its shader describes
/// ([`MaterialTextures`], the engine's, which it derefs to) and the passes
/// compiled from that shader, which are the renderer's.
#[derive(Debug, Clone, Default)]
pub(crate) struct ResolvedMaterial {
    /// The material's slots, detail composition and what its resolve noted.
    pub description: MaterialTextures,
    /// The dx9 passes by `Dx9Layer`, drawn in place of the slots; empty
    /// for other games and outside a loose kit, whose `.psh` sources they need.
    pub dx9_layers: [Vec<Dx9DrawPass>; DX9_LAYER_COUNT],
    /// `dx9_layers` as this material's own shader resolved them, before
    /// `finish_dx9_layers` shared an object's overlay and damage passes
    /// among its materials: what sharing them again starts from when one
    /// material is resolved anew (`resolve_model_materials`).
    pub own_dx9_layers: [Vec<Dx9DrawPass>; DX9_LAYER_COUNT],
    /// A gen3 game's own shader, translated from the kit's source.
    pub gen3: Option<Arc<Gen3Material>>,
}

impl std::ops::Deref for ResolvedMaterial {
    type Target = MaterialTextures;

    fn deref(&self) -> &MaterialTextures {
        &self.description
    }
}

impl std::ops::DerefMut for ResolvedMaterial {
    fn deref_mut(&mut self) -> &mut MaterialTextures {
        &mut self.description
    }
}

impl From<MaterialTextures> for ResolvedMaterial {
    fn from(description: MaterialTextures) -> Self {
        Self { description, ..Default::default() }
    }
}

impl ResolvedMaterial {
    /// A material that resolved to nothing, and why.
    pub(in crate::app::model_preview) fn failed(error: impl Into<String>) -> Self {
        MaterialTextures::failed(error).into()
    }

    /// Whether the game's own passes draw this material with no face culled:
    /// its translated gen3 material's rule ([`Gen3Material::draws_both_sides`]),
    /// or a dx9 pass that culls nothing or draws the far side (Halo CE's
    /// `two-sided`, drawn as one unculled pass or a back-and-front pair).
    /// Only with Game Shaders on: the slots' own draw culls every material
    /// alike.
    pub(in crate::app::model_preview) fn draws_both_sides(
        &self,
        game_shaders: bool,
        group: Option<u32>,
        decorators_two_sided: bool,
    ) -> bool {
        use crate::app::model_preview::dx9::passes::Dx9Cull;
        if !game_shaders {
            return false;
        }
        self.gen3
            .as_ref()
            .is_some_and(|material| material.draws_both_sides(group, decorators_two_sided))
            || self
                .dx9_layers
                .iter()
                .flatten()
                .any(|pass| matches!(pass.cull, Dx9Cull::None | Dx9Cull::Front))
    }
}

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
pub(in crate::app::model_preview) fn compile_object_passes(reader: &TagReader, preview: &LoadedRenderModel) -> ObjectPasses {
    let mut passes = ObjectPasses::default();
    crate::app::model_preview::h4::light_programs::read_h4_light_passes(reader, preview, &mut passes.h4_light_passes);
    if !preview.h4.flares.is_empty() {
        // `rasterizer_globals`' explicit 46; both stages are usually the one
        // effect, parsed once a load either way.
        let flare_pass = || {
            use blam_render::rasterizer::rasterizer_shader_definitions_halo4::{h4_explicit_path, h4_program};
            use blam_shade::shader_compiler::global_shaders_halo4::{LENS_FLARE, h4_flare_pass};
            use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
            let vertex = h4_program(reader, &h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Vertex)?)?;
            let pixel = h4_program(reader, &h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Pixel)?)?;
            h4_flare_pass(&vertex, &pixel, blam_sim::models::render_models::SKINNING_NODE_LIMIT)
        };
        passes.h4_flare_pass = flare_pass()
            .map_err(|error| reader.note(format!("Halo 4 lens flare pass not translated: {error}")))
            .ok()
            .map(Arc::new);
    }
    passes.reach_light_passes = crate::app::model_preview::reach::light_programs::read_reach_light_passes(reader, preview);
    passes
}
