//! A material's passes and what they bind: textures, values and the shield.

use blam_sim::render::parameter_animation_gen3::Gen3Animation;
use blam_tags::render_method::dialect::Gen3Dialect;
use blam_sim::render::render_blend::Gen3Blend;
use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;
use std::sync::Arc;
use blam_sim::render_methods::render_method_types::{Gen3MaterialDialect, Gen3MaterialExtension, Gen3Shield, Gen3Texture, Gen3Values};
#[cfg(test)]
use blam_sim::render_methods::render_method_types::SCENE_LDR_TEXTURE;

/// A shader's passes and everything they read.
#[derive(Debug)]
pub(crate) struct Gen3Material {
    /// Whose frame lights it, with Halo 4's per-draw functions and hologram
    /// rig: read through [`Gen3Material::dialect`] and [`Gen3Material::h4`].
    pub(crate) dialect: Gen3MaterialDialect,
    pub(crate) albedo: Option<Arc<Gen3Pass>>,
    pub(crate) lit: Arc<Gen3Pass>,
    /// Halo 4's `opaque_alpha_blend` draws twice: `lit` with the opaque
    /// objects, then this, blended among the transparents.
    pub(crate) fringe: Option<Arc<Gen3Pass>>,
    /// ODST's maps bound to the picture itself, by extern mode.
    pub(crate) screen_maps: Vec<String>,
    /// A decal family: `lit` is its `default`, drawn into the albedo target
    /// unless its `render_pass` puts it after the lights.
    pub(crate) decal: bool,
    /// A Reach decal whose `specular` is `modulate`: only those write the
    /// albedo target's alpha, which holds the specular mask.
    pub(crate) decal_modulates_specular: bool,
    pub(crate) after_lighting: bool,
    /// `sort layer`, for what blends.
    pub(crate) sort_layer: blam_sim::render::render_quads::GlobalSortLayer,
    /// `static_prt_ambient`, `_linear` and `_quadratic`.
    pub(crate) prt: [Option<Arc<Gen3Pass>>; 3],
    pub(crate) camo: Option<Arc<Gen3Pass>>,
    /// Reach's `shadow_generate`, for its own shadow map.
    pub(crate) shadow_generate: Option<Arc<Gen3Pass>>,
    pub(crate) dynamic_light: Option<Arc<Gen3Pass>>,
    pub(crate) blend: Gen3Blend,
    pub(crate) values: Gen3Values,
    pub(crate) textures: Vec<Gen3Texture>,
    /// Uniforms holding the object's change colors, and which channel.
    pub(crate) change_colors: Vec<(String, usize)>,
    pub(crate) animations: Vec<Gen3Animation>,
    pub(crate) shield: Option<Arc<Gen3Shield>>,
    /// A decorator set's: `lit` is drawn instanced, a type's mesh once per
    /// placement of the set (`model_preview::decorators`).
    pub(crate) decorator: bool,
}

impl Gen3Material {
    /// Whose frame lights it.
    pub(crate) fn dialect(&self) -> Gen3Dialect {
        match self.dialect {
            Gen3MaterialDialect::Halo3 => Gen3Dialect::Halo3,
            Gen3MaterialDialect::Reach => Gen3Dialect::Reach,
            Gen3MaterialDialect::Halo4(_) => Gen3Dialect::Halo4,
        }
    }

    /// Whether the game draws this material's own passes with no face culled,
    /// for a material of shader group `group`: Reach's foliage (see
    /// `reach_draws_two_sided`), and a decorator set's when the set renders
    /// two-sided (`decorators_two_sided`). The renderer's cull and Inspect's
    /// pick both follow this, so a face drawn from behind is picked from
    /// behind.
    pub(crate) fn draws_both_sides(&self, group: Option<u32>, decorators_two_sided: bool) -> bool {
        let foliage = group == Some(u32::from_be_bytes(*b"rmfl"));
        (self.dialect() == Gen3Dialect::Reach && foliage) || (self.decorator && decorators_two_sided)
    }

    /// Whether a pass it draws among the transparents reads the scene behind
    /// it: `scene_ldr_texture` (Cortana, water) or one of ODST's screen maps.
    #[cfg(test)]
    pub(crate) fn samples_scene_behind(&self) -> bool {
        std::iter::once(&self.lit)
            .chain(self.fringe.as_ref())
            .any(|pass| {
                pass.textures.iter().any(|(name, _)| {
                    name == SCENE_LDR_TEXTURE
                        || self.screen_maps.iter().any(|map| name.ends_with(map.as_str()))
                })
            })
    }

    /// The game's own extension, if its materials carry one.
    pub(crate) fn extension(&self) -> Option<&dyn Gen3MaterialExtension> {
        match &self.dialect {
            Gen3MaterialDialect::Halo4(extension) => Some(&**extension),
            Gen3MaterialDialect::Halo3 | Gen3MaterialDialect::Reach => None,
        }
    }

    /// The extension to fill in, while the material is still its reader's
    /// alone.
    pub(crate) fn extension_mut(&mut self) -> Option<&mut dyn Gen3MaterialExtension> {
        match &mut self.dialect {
            Gen3MaterialDialect::Halo4(extension) => Arc::get_mut(extension),
            Gen3MaterialDialect::Halo3 | Gen3MaterialDialect::Reach => None,
        }
    }
}

#[cfg(test)]
mod scene_tests {
    use crate::app::model_preview::gen3::shaders::*;
    use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;
    use blam_shade::hlsl::parse::TextureKind;
    use blam_sim::render_methods::render_method_types::{Gen3MaterialDialect, SCENE_LDR_TEXTURE};
    use std::sync::Arc;

    fn material(textures: &[&str], screen_maps: &[&str]) -> Gen3Material {
        let pass = Arc::new(Gen3Pass {
            fullscreen: false,
            vertex: String::new(),
            pixel: String::new(),
            uniforms: Vec::new(),
            textures: textures
                .iter()
                .map(|name| ((*name).to_owned(), TextureKind::Flat))
                .collect(),
        });
        Gen3Material {
            dialect: Gen3MaterialDialect::Reach,
            albedo: None,
            lit: pass,
            screen_maps: screen_maps.iter().map(|map| (*map).to_owned()).collect(),
            decal: false,
            decal_modulates_specular: false,
            after_lighting: false,
            sort_layer: blam_sim::render::render_quads::GlobalSortLayer::Invalid,
            prt: [None, None, None],
            camo: None,
            shadow_generate: None,
            dynamic_light: None,
            blend: Gen3Blend::AlphaBlend,
            values: Default::default(),
            textures: Vec::new(),
            change_colors: Vec::new(),
            animations: Vec::new(),
            shield: None,
            fringe: None,
            decorator: false,
        }
    }

    #[test]
    fn a_material_reading_the_scene_ldr_texture_or_a_screen_map_wants_the_scene_copied() {
        assert!(material(&[SCENE_LDR_TEXTURE], &[]).samples_scene_behind());
        assert!(material(&["p_lighting_screen_map"], &["screen_map"]).samples_scene_behind());
        assert!(
            !material(&["base_map", "albedo_texture"], &[]).samples_scene_behind(),
            "a material reading only its own maps needs no copy"
        );
    }
}
