//! A material's passes and what they bind: textures, values and the shield.

use blam_sim::render::parameter_animation_gen3::Gen3Animation;
use blam_tags::render_method::dialect::{Gen3Dialect, RenderMethodDialect};
use blam_sim::render::render_blend::Gen3Blend;
use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;
use super::{Image, ImageTexels, Sampler};
use blam_sim::tag_files::extension::Extension;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Gen3Value {
    Floats([f32; 4]),
    Integer(i32),
    /// A `float4[n]` uniform, as Halo 4's `ps_material_shader_transforms`.
    FloatArray(Vec<[f32; 4]>),
}

#[derive(Debug)]
pub(crate) struct Gen3Texture {
    pub(crate) uniform: String,
    pub(crate) image: Arc<Image>,
    pub(crate) texels: ImageTexels,
    /// The levels past `image`, as the bitmap stores them (none for one
    /// built without mips); `None` to generate them.
    pub(crate) mips: Option<Arc<[Image]>>,
    /// What the tag asks of the sampler; none for the engine's own textures.
    pub(crate) sampler: Option<Sampler>,
    /// The bitmap's other images, in order with `image` standing at its index,
    /// for a `FrameIndex` animation to choose among. Empty without one.
    pub(crate) frames: Vec<Arc<Image>>,
    /// The sampler's LOD bias (`<uniform>_lod_bias`); [`LodBias::NONE`] but
    /// for Halo 4, H2AMP and Reach materials.
    pub(crate) lod_bias: blam_sim::bitmaps::bitmap_images::LodBias,
}

impl Gen3Texture {
    /// One of the engine's own textures: `image` as it is, linear, its mips
    /// generated, no sampler asked for and no frames.
    #[cfg(test)]
    pub(crate) fn plain(uniform: impl Into<String>, image: Arc<Image>) -> Self {
        Self::sampled(uniform, image, ImageTexels::Linear, None, None)
    }

    /// A texture without frames to choose among.
    pub(crate) fn sampled(
        uniform: impl Into<String>,
        image: Arc<Image>,
        texels: ImageTexels,
        mips: Option<Arc<[Image]>>,
        sampler: Option<Sampler>,
    ) -> Self {
        Self {
            uniform: uniform.into(),
            image,
            texels,
            mips,
            sampler,
            frames: Vec::new(),
            lod_bias: blam_sim::bitmaps::bitmap_images::LodBias::NONE,
        }
    }
}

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

/// A material's dialect, with what only Halo 4's carry: its per-draw
/// functions and hologram rig, as the game's own extension.
#[derive(Debug)]
pub(crate) enum Gen3MaterialDialect {
    Halo3,
    Reach,
    Halo4(Arc<dyn Gen3MaterialExtension>),
}

/// What a game's materials carry past the shared ones, as the shared
/// pipeline reads it. [`Extension`] reads it back as the game's own type, on
/// the `dyn` value rather than the `Arc` that holds it.
pub(crate) trait Gen3MaterialExtension: Extension {
    /// Whether it changes on the clock alone.
    fn moves(&self) -> bool;
    /// Every object function its own draws read.
    fn inputs(&self) -> Vec<&str>;
    /// Every object function what draws after it reads.
    fn after_inputs(&self) -> Vec<&str>;
}

impl From<RenderMethodDialect> for Gen3MaterialDialect {
    fn from(dialect: RenderMethodDialect) -> Self {
        match dialect {
            RenderMethodDialect::Halo3 => Self::Halo3,
            RenderMethodDialect::Reach => Self::Reach,
        }
    }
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

/// The sampler a pass reads the scene behind it through.
pub(crate) const SCENE_LDR_TEXTURE: &str = "GlobalTexture_scene_ldr_texture";

/// Uniform values by name. Ordered only so the loader's snapshot prints them
/// the same every run; everything here looks them up.
pub(crate) type Gen3Values = std::collections::BTreeMap<String, Gen3Value>;

/// The block member a translated pixel stage reads a texture's sampler LOD
/// bias from: `<texture>_lod_bias` (`TranslateOptions::lod_bias`).
pub(crate) const LOD_BIAS_SUFFIX: &str = "_lod_bias";

/// Where a Reach material keeps a texture's LOD bias mode in its values:
/// `<uniform>_lod_bias#mode` → `(mode, by height)`, which no block member is
/// named, so only the bias writers read it (they take it at the view's
/// height, [`LodBias::at`](blam_sim::bitmaps::bitmap_images::LodBias::at)).
const LOD_BIAS_MODE: &str = "#mode";

/// Keep `bias` for the texture `uniform` in `values` ([`LOD_BIAS_MODE`]).
pub(crate) fn keep_lod_bias(values: &mut Gen3Values, uniform: &str, bias: blam_sim::bitmaps::bitmap_images::LodBias) {
    values.insert(format!("{uniform}{LOD_BIAS_SUFFIX}{LOD_BIAS_MODE}"), Gen3Value::Floats([f32::from(bias.mode), f32::from(u8::from(bias.by_height)), 0.0, 0.0]));
}

/// The bias kept for the block member `member` (`<uniform>_lod_bias`).
pub(crate) fn kept_lod_bias(values: &Gen3Values, member: &str) -> Option<blam_sim::bitmaps::bitmap_images::LodBias> {
    match values.get(&format!("{member}{LOD_BIAS_MODE}"))? {
        Gen3Value::Floats([mode, by_height, ..]) => Some(blam_sim::bitmaps::bitmap_images::LodBias { mode: *mode as u8, by_height: *by_height != 0.0 }),
        _ => None,
    }
}

/// Every bias kept in `values`, by texture uniform.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn kept_lod_biases(values: &Gen3Values) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
    values
        .keys()
        .filter_map(|key| {
            let member = key.strip_suffix(LOD_BIAS_MODE)?;
            let uniform = member.strip_suffix(LOD_BIAS_SUFFIX)?;
            Some((uniform.to_owned(), kept_lod_bias(values, member)?))
        })
        .collect()
}

/// `values` with each texture's `<uniform>_lod_bias` (its
/// [`Gen3Texture::lod_bias`] at no height: Halo 4 and H2AMP biases do not
/// follow the window), for a material whose passes take
/// `TranslateOptions::lod_bias` and whose writers read its values by name.
pub(crate) fn insert_lod_biases(values: &mut Gen3Values, textures: &[Gen3Texture]) {
    for texture in textures {
        values.insert(format!("{}{LOD_BIAS_SUFFIX}", texture.uniform), Gen3Value::Floats([texture.lod_bias.at(0), 0.0, 0.0, 0.0]));
    }
}

/// The settings `shield_impact.hlsl` runs on.
#[derive(Debug)]
pub(crate) struct Gen3Shield {
    pub(crate) settings: Arc<Gen3ShieldSettings>,
}

/// What one Halo 3 or ODST object's render info gives its shield impact
/// (Ares `visibility_render_objects.cpp` 485-509, `render_objects.cpp`
/// 790-793, 919-922, 1848): whether it is a unit (`_object_mask_unit`:
/// biped, vehicle or giant), whose shield readings alone are kept, whether its
/// own model sets `has shield impact effect`, and its model's `shield impact
/// parameter override`, if any.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gen3ObjectShield {
    pub(crate) object: u8,
    pub(crate) unit: bool,
    pub(crate) impact_effect: bool,
    pub(crate) settings: Option<Arc<Gen3ShieldSettings>>,
    /// Its bounding sphere, which the shield impact reads as `bound_sphere`;
    /// none for what is no object tag (a `.model` opened alone).
    pub(crate) bound: Option<Gen3BoundSphere>,
}

/// An object's bounding sphere at rest, as
/// `object_compute_bounding_sphere_recursive` (halo3.dll 0x1807E47B0; Ares
/// `objects/objects.cpp` 9663-9713) makes it: the definition's `bounding
/// offset` through node 0's matrix, and its `bounding radius` (the preview's
/// objects are unscaled). `center` is in the preview's rest space, carried by
/// `node`, which the pose moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Gen3BoundSphere {
    pub(crate) center: [f32; 3],
    pub(crate) node: usize,
    pub(crate) radius: f32,
}

impl Gen3BoundSphere {
    /// `object`'s sphere, its node 0 placed by `frame` (the object's own
    /// rest space for the opened object, where attaching puts it for an
    /// attached one).
    pub(in crate::app::model_preview) fn read(
        object: &blam_tags::TagFile,
        frame: &dyn Fn(
            &blam_sim::models::render_model_markers::RenderModelPreviewMarker,
        ) -> (blam_sim::objects::object_markers::MarkerFrame, usize),
    ) -> Option<Self> {
        let fields = crate::app::editor::object_struct(object)?;
        let offset = fields.read_point3d("bounding offset");
        let origin = blam_sim::models::render_model_markers::RenderModelPreviewMarker {
            name: String::new(),
            node_index: 0,
            position: [offset.x, offset.y, offset.z],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: None,
        };
        let (place, node) = frame(&origin);
        Some(Self {
            center: place.position,
            node,
            radius: fields.read_real("bounding radius").unwrap_or(0.0),
        })
    }
}

impl Gen3ObjectShield {
    /// `object`'s, from its tag and its `.model`: `group` is the object
    /// tag's group, `override_settings` its model's override as read.
    pub(crate) fn read(
        object: u8,
        group: [u8; 4],
        model: Option<blam_tags::TagStruct<'_>>,
        override_settings: Option<Arc<Gen3ShieldSettings>>,
        bound: Option<Gen3BoundSphere>,
    ) -> Self {
        Self {
            object,
            unit: matches!(&group, b"bipd" | b"vehi" | b"gint"),
            impact_effect: model.is_some_and(|model| {
                blam_sim::tag_files::tag_fields::has_flag(
                    model,
                    "flags",
                    "has shield impact effect",
                )
            }),
            settings: override_settings,
            bound,
        }
    }
}

/// A `shield_impact` tag, as constants and its two noise maps by uniform suffix.
#[derive(Debug)]
pub(crate) struct Gen3ShieldSettings {
    pub(crate) procedural: bool,
    pub(crate) values: Gen3Values,
    pub(crate) textures: Vec<Gen3Texture>,
}

#[cfg(test)]
mod scene_tests {
    use crate::app::model_preview::gen3::shaders::*;
    use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;
    use blam_shade::hlsl::parse::TextureKind;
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
