//! Halo CE's enum options, read by the name the tag stores, never by number.
//!
//! [`ce_options!`] declares a fieldless enum with each variant's option name,
//! in the definition's list order; [`CeOption::read`] resolves a tag's option
//! by that name, and [`CeOption::number`] gives back its place in the list,
//! which is what the game's tables and the shaders' macros switch on.

use blam_tags::TagStruct;

/// An enum read by option name. Implemented by [`ce_options!`].
pub(in crate::app::model_preview) trait CeOption: Copy + PartialEq + 'static {
    /// Each option and its name, in the definition's list order.
    const NAMED: &'static [(Self, &'static str)];

    /// `holder`'s `field`, by its option name; none when the field is
    /// missing or holds an option the list does not name.
    fn read(holder: TagStruct<'_>, field: &str) -> Option<Self> {
        let held = holder.read_enum_option(field)?;
        Self::NAMED
            .iter()
            .find(|(_, name)| *name == held)
            .map(|(option, _)| *option)
    }

    /// Its place in the list.
    fn number(self) -> usize {
        Self::NAMED
            .iter()
            .position(|(option, _)| *option == self)
            .unwrap_or(0)
    }

    /// The option at `number` in the list, if there is one.
    fn from_number(number: usize) -> Option<Self> {
        Self::NAMED.get(number).map(|(option, _)| *option)
    }
}

/// Declares a fieldless enum of option names in list order, its first
/// variant the default (what an unnamed option reads as), and implements
/// [`CeOption`] for it.
macro_rules! ce_options {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $(#[$first_meta:meta])* $first:ident = $first_label:literal,
            $($(#[$variant_meta:meta])* $variant:ident = $label:literal),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        $vis enum $name {
            #[default]
            $(#[$first_meta])* $first,
            $($(#[$variant_meta])* $variant),*
        }

        impl $crate::app::model_preview::ce::options::CeOption for $name {
            const NAMED: &'static [(Self, &'static str)] =
                &[(Self::$first, $first_label), $((Self::$variant, $label)),*];
        }
    };
}
pub(in crate::app::model_preview) use ce_options;

ce_options! {
    /// `transition_function_evaluate`'s functions: a light's `falloff
    /// function`, an object function's `map to`.
    pub(in crate::app::model_preview) enum TransitionFunction {
        Linear = "linear",
        Early = "early",
        VeryEarly = "very early",
        Late = "late",
        VeryLate = "very late",
        Cosine = "cosine",
    }
}

ce_options! {
    /// `periodic_function_evaluate`'s functions: an object function's
    /// `function`, a shader animation's, a reflection's `animation function`.
    pub(in crate::app::model_preview) enum PeriodicFunction {
        One = "one",
        Zero = "zero",
        Cosine = "cosine",
        CosineVariablePeriod = "cosine (variable period)",
        DiagonalWave = "diagonal wave",
        DiagonalWaveVariablePeriod = "diagonal wave (variable period)",
        Slide = "slide",
        SlideVariablePeriod = "slide (variable period)",
        Noise = "noise",
        Jitter = "jitter",
        Wander = "wander",
        Spark = "spark",
    }
}

impl PeriodicFunction {
    /// `one` or `zero`: the same value at every time.
    pub(in crate::app::model_preview) fn is_constant(self) -> bool {
        matches!(self, Self::One | Self::Zero)
    }
}

ce_options! {
    /// A `framebuffer fade mode`: particles, particle systems, contrails,
    /// lightning and chicago shaders share the list.
    pub(in crate::app::model_preview) enum FadeMode {
        None = "none",
        WhenPerpendicular = "fade when perpendicular",
        WhenParallel = "fade when parallel",
    }
}

ce_options! {
    /// A particle's `orientation` (a weather system's `render mode` shares
    /// the list), which `build_sprite_compute_basis` switches on.
    pub(in crate::app::model_preview) enum ParticleOrientation {
        ScreenFacing = "screen facing",
        ParallelToDirection = "parallel to direction",
        PerpendicularToDirection = "perpendicular to direction",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered<T: CeOption + std::fmt::Debug>() {
        for (at, (option, _)) in T::NAMED.iter().enumerate() {
            assert_eq!(option.number(), at, "{option:?}");
            assert_eq!(T::from_number(at), Some(*option));
        }
        assert_eq!(T::from_number(T::NAMED.len()), None);
    }

    #[test]
    fn each_option_numbers_its_place_in_the_list() {
        numbered::<TransitionFunction>();
        numbered::<PeriodicFunction>();
        numbered::<FadeMode>();
        numbered::<ParticleOrientation>();
        assert_eq!(PeriodicFunction::Spark.number(), 11);
        assert_eq!(TransitionFunction::Cosine.number(), 5);
        assert_eq!(FadeMode::default(), FadeMode::None);
    }
}
