//! A material's decoded textures and detail composition.

use crate::app::model_preview::materials::{SLOT_COUNT, TextureSlot};
use super::{DX9_LAYER_COUNT, Dx9DrawPass, Gen3Material};
use std::sync::Arc;

/// One decoded texture, ready to become a GL texture.
#[derive(Debug, Clone)]
pub(crate) struct TextureImage {
    /// Shared: every material binding a map holds the one decode, so a
    /// renderer uploads it once.
    pub rgba: std::sync::Arc<Vec<u8>>,
    pub width: usize,
    pub height: usize,
    /// Whether the sampler should repeat rather than clamp, per axis. Halo
    /// authors detail maps to tile many times over a surface, so getting this
    /// wrong smears one texel across the whole model.
    pub repeat_x: bool,
    pub repeat_y: bool,
    /// UV multiplier for this slot, per axis: 329 of the 2,468 Halo 2
    /// parameters that author an x/y scale pair tile the two differently, and
    /// Halo CE's `map u/v scale` and `detail map v scale` are per axis too.
    pub scale: [f32; 2],
}

impl TextureImage {
    /// Whether its pixels fill its size, which is how much GL reads.
    pub(crate) fn whole(&self) -> bool {
        rgba_fills(&self.rgba, &[self.width, self.height])
    }
}

/// Whether `rgba` holds four bytes for every texel of `dimensions`.
pub(crate) fn rgba_fills(rgba: &[u8], dimensions: &[usize]) -> bool {
    let texels = dimensions
        .iter()
        .try_fold(4usize, |bytes, side| bytes.checked_mul(*side));
    texels.is_some_and(|bytes| rgba.len() >= bytes)
}

/// How a material's detail map combines with its base map.
///
/// `LinearBiasedMultiply` is the preview's long-standing Halo 3 / Reach
/// combine and stays theirs. The other three are Halo CE's `detail function`s
/// (`fx/model_common.h`), computed as the engine did, on the stored (gamma)
/// values; Halo 2 uses the first of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DetailFunction {
    #[default]
    LinearBiasedMultiply,
    /// `base · detail · 2`; mid-grey leaves the base untouched.
    BiasedMultiply,
    /// `base · detail`.
    Multiply,
    /// `base + 2 · detail − 1`.
    BiasedAdd,
}

/// What masks a material's detail map, as Halo CE's `detail mask` numbers it:
/// 0 is none; then reflection, self-illumination, change-colour and the
/// multipurpose alpha, each as inverse (odd) then direct (even). Each reads one
/// multipurpose-map channel (`b`, `g`, `a`, `r`) after the optional Xbox
/// channel reorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DetailComposition {
    pub function: DetailFunction,
    pub mask: u8,
    /// `use xbox multipurpose channel order`: sample the map as `agrb`.
    pub xbox_channel_order: bool,
}

/// Every texture one material draws with.
#[derive(Debug, Clone, Default)]
pub(crate) struct MaterialTextures {
    pub slots: [Option<TextureImage>; SLOT_COUNT],
    pub detail: DetailComposition,
    /// Why this material has no textures, when it has none. Kept so the panel
    /// can say what went wrong instead of silently drawing it untextured.
    pub error: Option<String>,
    /// Set when the render-method definition could not be read and the slots
    /// came from the shader's own parameter block alone. Everything the shader
    /// authors is still found; what is missed are values that would have come
    /// from an option default — including the detail maps' tiling, which lives
    /// there and defaults to 16.
    pub used_shader_parameters_only: bool,
    /// The dx9 passes by `Dx9Layer`, drawn in place of the slots above; empty
    /// for other games and outside a loose kit, whose `.psh` sources they need.
    pub dx9_layers: [Vec<Dx9DrawPass>; DX9_LAYER_COUNT],
    /// `dx9_layers` as this material's own shader resolved them, before
    /// `finish_dx9_layers` shared an object's overlay and damage passes
    /// among its materials: what sharing them again starts from when one
    /// material is resolved anew (`resolve_model_materials`).
    pub own_dx9_layers: [Vec<Dx9DrawPass>; DX9_LAYER_COUNT],
    /// A gen3 game's own shader, translated from the kit's source.
    pub gen3: Option<Arc<Gen3Material>>,
    /// Why Game Shaders could not translate the game's own shader for this
    /// material (a gen3 definition, or Halo CE's kit source): it draws its
    /// slots instead, which with Game Shaders on is worth saying.
    pub game_shaders_error: Option<String>,
    /// Reach's `only render for shields`: `render_model_postprocess` (the
    /// 360's) makes its parts a shield's, which no ordinary pass draws.
    pub shield_only: bool,
    /// Reach's `never render for shields`: an ordinary part the shield skips.
    pub never_shield: bool,
    /// Why it draws bare unless its passes do.
    pub bare_without_passes: Option<String>,
    /// Why one of its game passes' layers was left out (Halo 2's, when a
    /// pass's `.psh` is missing or does not translate): the material then
    /// draws without that layer, which with Game Shaders on is worth saying.
    pub passes_dropped: Option<String>,
    /// Its shader tag could not be loaded, so in Halo 3, ODST and Reach it
    /// has no render method and the game draws none of its parts (Ares
    /// `part_is_renderable`, H3 MCC 0x18069EB90).
    pub missing_method: bool,
}

impl MaterialTextures {
    pub(crate) fn get(&self, slot: TextureSlot) -> Option<&TextureImage> {
        self.slots[slot as usize].as_ref()
    }

    /// Puts `image` in `slot`, or empties it.
    pub(crate) fn set(&mut self, slot: TextureSlot, image: Option<TextureImage>) {
        self.slots[slot as usize] = image;
    }

    /// Gives an empty alpha-test slot the base map's image, for a material
    /// that cuts out on its base map's alpha.
    pub(crate) fn alpha_test_from_base(&mut self) {
        if self.get(TextureSlot::AlphaTest).is_none() {
            let base = self.get(TextureSlot::Base).cloned();
            self.set(TextureSlot::AlphaTest, base);
        }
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

    pub(in crate::app::model_preview) fn failed(error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Default::default()
        }
    }
}
