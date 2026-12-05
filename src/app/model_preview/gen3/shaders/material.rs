//! A material's passes and what they bind: textures, values and the shield.

use super::animation::Gen3Animation;
use super::dialect::{Gen3Dialect, RenderMethodDialect};
use super::pass::{Gen3Blend, Gen3Pass};
use super::{Image, ImageTexels, Sampler};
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
    pub(crate) mips: Option<Arc<Vec<Image>>>,
    /// What the tag asks of the sampler; none for the engine's own textures.
    pub(crate) sampler: Option<Sampler>,
    /// The bitmap's other images, in order with `image` standing at its index,
    /// for a `FrameIndex` animation to choose among. Empty without one.
    pub(crate) frames: Vec<Arc<Image>>,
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
    pub(crate) sort_layer: i32,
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
/// pipeline reads it.
pub(crate) trait Gen3MaterialExtension:
    std::fmt::Debug + Send + Sync + std::any::Any
{
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
    /// Which of `uniform`'s images draws for an object at `values` and
    /// `time`, owned by its object `owner`, if the extension picks it.
    fn frame(
        &self,
        uniform: &str,
        values: Option<&super::super::super::functions::FunctionValues>,
        time: f32,
        owner: u8,
    ) -> Option<usize>;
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
    /// The frame copies the scene for such a material before its
    /// transparents draw, as the game resolves it then.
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

/// `shield_impact.hlsl` and the settings it runs on.
#[derive(Debug)]
pub(crate) struct Gen3Shield {
    pub(crate) pass: Arc<Gen3Pass>,
    /// ODST's `shield_impact_procedural_uv`, for settings that ask for it.
    pub(crate) procedural: Option<Arc<Gen3Pass>>,
    pub(crate) settings: Arc<Gen3ShieldSettings>,
}

/// A `shield_impact` tag, as constants and its two noise maps by uniform suffix.
#[derive(Debug)]
pub(crate) struct Gen3ShieldSettings {
    pub(crate) procedural: bool,
    pub(crate) values: Gen3Values,
    pub(crate) textures: Vec<Gen3Texture>,
}

#[cfg(test)]
mod texel_tests {
    use super::super::*;
    use blam_tags::bitmap::{BitmapCurve, BitmapFormat};

    fn animation(input: &str, range: &str) -> Gen3Animation {
        Gen3Animation {
            uniform: String::new(),
            writes: Gen3Animated::First,
            function: blam_tags::TagFunction::parse(&[0; 32]).unwrap(),
            input: input.to_owned(),
            range: range.to_owned(),
            period: 1.0,
            clock: Gen3Clock::IndexShift,
        }
    }

    #[test]
    fn an_empty_name_beside_a_named_one_reads_full() {
        let values = FunctionValues::from([("power".to_owned(), 0.25), ("heat".to_owned(), 0.5)]);
        let values = Some(&values);
        assert_eq!(animation("power", "").sample(0.0, 0, values), (0.25, 1.0));
        assert_eq!(animation("", "heat").sample(0.0, 0, values), (1.0, 0.5));
        assert_eq!(
            animation("power", "heat").sample(0.0, 0, values),
            (0.25, 0.5)
        );
        assert_eq!(animation("missing", "").sample(0.0, 0, values), (0.0, 1.0));
    }

    #[test]
    fn render_time_is_the_clock_only_in_odst_screen_shaders() {
        let values = FunctionValues::new();
        let mut timed = animation("render_time", "");
        assert_eq!(
            timed.sample(0.25, 0, Some(&values)),
            (0.0, 1.0),
            "an object function, and none is set"
        );
        timed.clock = Gen3Clock::ScaledIndexShift;
        assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.0, 1.0));
        timed.clock = Gen3Clock::ScaledIndexScreen;
        assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.25, 0.0));
    }

    #[test]
    fn unique_id_runs_each_object_out_of_step() {
        let mut unique = animation("unique_id", "");
        unique.period = 4.0;
        assert_eq!(unique.sample(1.0, 0, None), (0.25, 0.0));
        assert_eq!(
            unique.sample(1.0, 2, None),
            (0.75, 0.0),
            "Halo 3: time plus the object's index"
        );
        unique.clock = Gen3Clock::ScaledIndexShift;
        assert_eq!(unique.sample(1.0, 2, None).0, (1.0 + 2.0 * 1.37317) / 4.0);
    }

    #[test]
    fn reachs_unique_id_holds_still_unless_the_function_is_periodic() {
        let mut unique = animation("unique_id", "");
        unique.period = 4.0;
        unique.clock = Gen3Clock::PeriodicIndexShift;
        let held = (2.0f32 * 1.37317).rem_euclid(1.0);
        assert_eq!(unique.sample(1.0, 2, None), (held, 0.0));
        assert_eq!(unique.sample(3.0, 2, None), (held, 0.0), "no time in it");
        unique.clock = Gen3Clock::ScaledIndexShift;
        assert_ne!(
            unique.sample(1.0, 2, None),
            unique.sample(3.0, 2, None),
            "ODST's runs on"
        );
    }

    /// Whatever `sample` runs on the clock moves, so the viewport keeps
    /// repainting it; an object function's input waits on the object.
    #[test]
    fn a_parameter_moves_exactly_when_it_runs_on_the_clock() {
        assert!(animation("", "").moves(), "nothing named");
        assert!(!animation("power", "").moves(), "an object function");
        let mut unique = animation("unique_id", "");
        for (clock, moves) in [
            (Gen3Clock::IndexShift, true),
            (Gen3Clock::ScaledIndexShift, true),
            (Gen3Clock::ScaledIndexScreen, true),
            (Gen3Clock::PeriodicIndexShift, false),
        ] {
            unique.clock = clock;
            assert_eq!(unique.moves(), moves, "unique_id on {clock:?}");
        }
        let mut timed = animation("time", "");
        for (clock, moves) in [
            (Gen3Clock::IndexShift, false),
            (Gen3Clock::ScaledIndexShift, false),
            (Gen3Clock::ScaledIndexScreen, true),
            (Gen3Clock::PeriodicIndexShift, false),
        ] {
            timed.clock = clock;
            assert_eq!(timed.moves(), moves, "time on {clock:?}");
        }
    }

    #[test]
    fn nothing_named_runs_on_time() {
        assert_eq!(animation("", "").sample(0.25, 0, None), (0.25, 0.0));
    }

    #[test]
    fn the_dxgi_tables_signed_formats_read_signed_whatever_the_curve() {
        for format in [
            BitmapFormat::DxnSnorm,
            BitmapFormat::V8u8,
            BitmapFormat::Q8w8v8u8,
            BitmapFormat::V16u16,
        ] {
            assert_eq!(ImageTexels::of(format, false), ImageTexels::Signed);
            assert_eq!(ImageTexels::of(format, true), ImageTexels::Signed);
        }
    }

    #[test]
    fn unsigned_formats_follow_the_curve() {
        assert_eq!(
            ImageTexels::of(BitmapFormat::A8r8g8b8, true),
            ImageTexels::Srgb
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::A8r8g8b8, false),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::Dxn, false),
            ImageTexels::Linear
        );
    }

    #[test]
    fn halo4_reads_srgb_only_through_formats_with_an_srgb_twin() {
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt1, BitmapCurve::Srgb),
            ImageTexels::Srgb
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::A8r8g8b8, BitmapCurve::Unknown),
            ImageTexels::Srgb,
            "unknown curve, colour format"
        );
        // Halo 3's rule would read these sRGB; Halo 4 has no sRGB view for them.
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5a, BitmapCurve::Srgb),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::A4r4g4b4, BitmapCurve::XrgbGamma2),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5, BitmapCurve::Gamma2),
            ImageTexels::Linear,
            "gamma 2.0 is never sRGB"
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5, BitmapCurve::Linear),
            ImageTexels::Linear,
            "nor linear"
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxn, BitmapCurve::Unknown),
            ImageTexels::Signed,
            "dxn is BC5_SNORM"
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::Dxn, false),
            ImageTexels::Linear,
            "Halo 3 reads its `dxn` differently"
        );
    }

    #[test]
    fn an_unknown_curve_falls_back_on_the_format() {
        assert!(BitmapFormat::Dxt1.is_default_srgb());
        assert!(BitmapFormat::A8r8g8b8.is_default_srgb());
        assert!(!BitmapFormat::DxnSnorm.is_default_srgb());
        assert!(!BitmapFormat::Abgrfp16.is_default_srgb());
    }

    /// The half-float, 16-bit and normal-map formats are linear, as the
    /// engine's list has them, and a signed 16-bit format reads signed.
    #[test]
    fn high_precision_and_normal_map_formats_are_not_srgb() {
        for format in [BitmapFormat::F16Mono, BitmapFormat::F16Red, BitmapFormat::L16, BitmapFormat::R16g16, BitmapFormat::Dxt5nm] {
            assert!(!format.is_default_srgb(), "{format:?}");
        }
        assert_eq!(ImageTexels::of(BitmapFormat::Signedr16g16b16a16, false), ImageTexels::Signed);
    }
}

#[cfg(test)]
mod scene_tests {
    use super::super::*;
    use crate::core::hlsl::parse::TextureKind;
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
            sort_layer: 0,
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
