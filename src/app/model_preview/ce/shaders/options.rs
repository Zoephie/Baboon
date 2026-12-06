//! The Halo CE shader tags' enum options, read by name, each with the number
//! the kit's shaders and the game's tables switch on.

use crate::app::model_preview::ce::options::{CeOption, ce_options};
use blam_tags::TagStruct;

ce_options! {
    /// A chicago map's `color function` and `alpha function` (both of the
    /// `color function` list).
    pub(in crate::app::model_preview) enum ChicagoFunction {
        Current = "current",
        NextMap = "next map",
        Multiply = "multiply",
        DoubleMultiply = "double-multiply",
        Add = "add",
        AddSignedCurrent = "add-signed current",
        AddSignedNextMap = "add-signed next map",
        SubtractCurrent = "subtract current",
        SubtractNextMap = "subtract next map",
        BlendCurrentAlpha = "blend current alpha",
        BlendCurrentAlphaInverse = "blend current alpha-inverse",
        BlendNextMapAlpha = "blend next map alpha",
        BlendNextMapAlphaInverse = "blend next map alpha-inverse",
    }
}

ce_options! {
    /// A transparent shader's `first map type`, by the chicago shaders' names;
    /// [`FirstMapType::read_any`] takes the generic shader's too.
    pub(in crate::app::model_preview) enum FirstMapType {
        Map2D = "2D map",
        ReflectionCube = "first map is reflection cube map",
        ObjectCenteredCube = "first map is object-centered cube map",
        ViewerCenteredCube = "first map is viewer-centered cube map",
    }
}

impl FirstMapType {
    /// `shader_transparent_generic`'s names for the same list.
    const GENERIC_NAMED: [(Self, &'static str); 4] = [
        (Self::Map2D, "2D map"),
        (Self::ReflectionCube, "reflection cube map"),
        (Self::ObjectCenteredCube, "object-centered cube map"),
        (Self::ViewerCenteredCube, "viewer-centered cube map"),
    ];

    /// `root`'s `first map type`, by either list's names; a 2D map for one
    /// neither names.
    pub(in crate::app::model_preview) fn read_any(root: TagStruct<'_>) -> Self {
        Self::read(root, "first map type")
            .or_else(|| {
                let held = root.read_enum_option("first map type")?;
                Self::GENERIC_NAMED
                    .iter()
                    .find(|(_, name)| *name == held)
                    .map(|(option, _)| *option)
            })
            .unwrap_or_default()
    }

    /// Whether the first map is a cube map.
    pub(in crate::app::model_preview) fn is_cube(self) -> bool {
        self != Self::Map2D
    }
}

ce_options! {
    /// `shader_transparent_glass`'s `reflection type`.
    pub(in crate::app::model_preview) enum GlassReflection {
        BumpedCubeMap = "bumped cube-map",
        FlatCubeMap = "flat cube-map",
        DynamicMirror = "dynamic mirror",
    }
}

ce_options! {
    /// `shader_model`'s `detail mask`; its number is `ShaderModel`'s
    /// `detail_mask` argument.
    pub(in crate::app::model_preview) enum CeDetailMask {
        None = "none",
        ReflectionMaskInverse = "reflection mask inverse",
        ReflectionMask = "reflection mask",
        SelfIlluminationMaskInverse = "self-illumination mask inverse",
        SelfIlluminationMask = "self-illumination mask",
        ChangeColorMaskInverse = "change-color mask inverse",
        ChangeColorMask = "change-color mask",
        MultipurposeMapAlphaInverse = "multipurpose map alpha inverse",
        MultipurposeMapAlpha = "multipurpose map alpha",
    }
}

ce_options! {
    /// `shader_model`'s `detail function` and `shader_environment`'s `detail
    /// map function`; its number is `ShaderModel`'s `detail_function` argument.
    pub(in crate::app::model_preview) enum CeDetailFunction {
        DoubleBiasedMultiply = "double/biased multiply",
        Multiply = "multiply",
        DoubleBiasedAdd = "double/biased add",
    }
}

ce_options! {
    /// A change color source (`color source`, `color0 source`, `change color
    /// source`): none, or the object's change color A to D.
    pub(in crate::app::model_preview) enum ColorSource {
        None = "none",
        A = "A",
        B = "B",
        C = "C",
        D = "D",
    }
}

ce_options! {
    /// An animation, fade or meter source: none, or the object's `A out` to
    /// `D out`.
    pub(in crate::app::model_preview) enum OutputSource {
        None = "none",
        AOut = "A out",
        BOut = "B out",
        COut = "C out",
        DOut = "D out",
    }
}

/// What both source lists hold after `none`: 0 to 3, or none for `none`.
fn after_none(number: usize) -> Option<usize> {
    number.checked_sub(1)
}

/// A color source's change color channel, with `none` (or an option the list
/// does not name) as `None`.
pub(super) fn color_channel(root: TagStruct<'_>, field: &str) -> Option<usize> {
    after_none(ColorSource::read(root, field).unwrap_or_default().number())
}

/// The object output a source field reads, with `none` (or an option the list
/// does not name) as `None`.
pub(super) fn function_source(root: TagStruct<'_>, field: &str) -> Option<usize> {
    after_none(OutputSource::read(root, field).unwrap_or_default().number())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_options_keep_the_numbers_the_kit_switches_on() {
        assert_eq!(ChicagoFunction::BlendNextMapAlphaInverse.number(), 12);
        assert_eq!(FirstMapType::ViewerCenteredCube.number(), 3);
        assert_eq!(GlassReflection::DynamicMirror.number(), 2);
        assert_eq!(CeDetailMask::MultipurposeMapAlpha.number(), 8);
        assert_eq!(CeDetailFunction::DoubleBiasedAdd.number(), 2);
        assert_eq!(after_none(ColorSource::None.number()), None);
        assert_eq!(after_none(OutputSource::DOut.number()), Some(3));
        for (at, (option, _)) in FirstMapType::GENERIC_NAMED.iter().enumerate() {
            assert_eq!(option.number(), at);
        }
    }
}
