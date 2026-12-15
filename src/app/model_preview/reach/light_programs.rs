//! Reach's `light_apply` explicit shaders, translated once per preview for
//! its screen-space lights.

use crate::app::model_preview::{data::RenderModelPreview, load::TagReader};
use std::sync::Arc;

use crate::app::model_preview::gen3::shaders::Gen3Sources;
use blam_shade::shader_compiler::shader_compiler_gen3::{Gen3Pass, SCREEN_VERTEX, VERTEX_SKINNED, pass_of};
use blam_shade::shader_compiler::shader_define_gen3::base_defines;
use blam_shade::hlsl::emit::{Stage, Translated};

impl Gen3Sources {
    /// One of Reach's `light_apply` explicit shaders (`lights\\<file>`): its
    /// pixel stage only, over a triangle that covers the picture. The game
    /// draws it over the light's volume behind a stencil; outside a light's
    /// reach its falloff is 0, so the whole picture serves.
    pub(crate) fn reach_light_pass(&mut self, file: &str) -> Result<Arc<Gen3Pass>, String> {
        let main = format!("#include \"lights\\{file}.hlsl\"\n");
        let defines = base_defines(self.dialect(), VERTEX_SKINNED, Stage::Pixel);
        let pixel = self.compile(&defines, &main, "default_ps", Stage::Pixel)?;
        let vertex = Translated {
            source: SCREEN_VERTEX.to_owned(),
            uniforms: Vec::new(),
            textures: Vec::new(),
            attributes: Vec::new(),
            interface: None,
            bindings: None,
        };
        // `pass_of` merges the stages' uniforms and textures, which the
        // pixel stage alone has here, but it also rewrites the vertex source
        // as the object passes need it (an invariant position, varyings
        // widened to the pixel stage's, node slots); the full-screen
        // triangle takes none of that, so its own source goes back in.
        let mut pass = pass_of(vertex, pixel, crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES);
        SCREEN_VERTEX.clone_into(&mut pass.vertex);
        pass.fullscreen = true;
        Ok(Arc::new(pass))
    }
}

/// `render_screenspace_light_callback`'s `99 + combo`, gels aside: the
/// `light_apply` passes the object's lights draw with, compiled once.
pub(in crate::app::model_preview) fn read_reach_light_passes(
    reader: &TagReader,
    preview: &mut RenderModelPreview,
) {
    let lit = !(preview.reach.lights.is_empty() && preview.reach.cheap_lights.is_empty());
    if lit && preview.reach.light_passes.is_empty() {
        let mut sources = Gen3Sources::new(reader.source());
        let files = [
            "light_apply",
            "light_apply_frustum",
            "light_apply_specular",
            "light_apply_frustum_specular",
        ];
        preview.reach.light_passes = files
            .iter()
            .map(|file| {
                sources
                    .reach_light_pass(file)
                    .map_err(|error| reader.note(format!("Reach {file} not translated: {error}")))
                    .ok()
            })
            .collect();
    }
}
