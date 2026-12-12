//! Halo CE's framebuffer blend modes, which effects, particle systems, contrails and widgets draw with.

use crate::app::model_preview::dx9::passes::{Dx9Blend, Dx9BlendEquation, Dx9BlendFactor};
use blam_tags::TagStruct;

/// A Halo CE `framebuffer blend function`, by name. A number the list does
/// not name blends as alpha blend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FramebufferBlend {
    #[default]
    AlphaBlend = 0,
    Multiply = 1,
    DoubleMultiply = 2,
    Add = 3,
    Subtract = 4,
    ComponentMin = 5,
    ComponentMax = 6,
    AlphaMultiplyAdd = 7,
}

impl FramebufferBlend {
    /// Each blend by its option name, in the list's order, which the
    /// discriminants (and so [`Self::shader_number`]) keep.
    const NAMED: [(Self, &'static str); 8] = [
        (Self::AlphaBlend, "alpha blend"),
        (Self::Multiply, "multiply"),
        (Self::DoubleMultiply, "double multiply"),
        (Self::Add, "add"),
        (Self::Subtract, "subtract"),
        (Self::ComponentMin, "component min"),
        (Self::ComponentMax, "component max"),
        (Self::AlphaMultiplyAdd, "alpha-multiply add"),
    ];

    /// `holder`'s `framebuffer blend function`.
    pub(in crate::app::model_preview) fn read(holder: TagStruct<'_>) -> Self {
        let held = holder.read_enum_option("framebuffer blend function");
        Self::NAMED
            .iter()
            .find(|(_, name)| held.as_deref() == Some(*name))
            .map_or(Self::AlphaBlend, |(blend, _)| *blend)
    }

    /// The blend at `number` in the list (a weather type's
    /// `framebuffer blend function` as blam-sim reads it); a number past
    /// the list blends as alpha blend.
    pub(in crate::app::model_preview) fn from_list_number(number: u8) -> Self {
        Self::NAMED.get(usize::from(number)).map_or(Self::AlphaBlend, |(blend, _)| *blend)
    }

    /// Its place in the list: what the effect shader's `blend` and the
    /// shader passes' stage macros switch on.
    pub(in crate::app::model_preview) fn shader_number(self) -> i32 {
        self as i32
    }

    /// `srcblend_table`, `destblend_table` and `blendop_table`.
    pub(in crate::app::model_preview) fn gl(self) -> Dx9Blend {
        use Dx9BlendFactor::{DstColor, One, OneMinusSrcAlpha, SrcAlpha, SrcColor, Zero};
        let (equation, source, destination) = match self {
            Self::Multiply => (Dx9BlendEquation::Add, DstColor, Zero),
            Self::DoubleMultiply => (Dx9BlendEquation::Add, DstColor, SrcColor),
            Self::Add => (Dx9BlendEquation::Add, One, One),
            Self::Subtract => (Dx9BlendEquation::ReverseSubtract, One, One),
            Self::ComponentMin => (Dx9BlendEquation::Min, One, One),
            Self::ComponentMax => (Dx9BlendEquation::Max, One, One),
            Self::AlphaMultiplyAdd => (Dx9BlendEquation::Add, One, OneMinusSrcAlpha),
            Self::AlphaBlend => (Dx9BlendEquation::Add, SrcAlpha, OneMinusSrcAlpha),
        };
        Dx9Blend {
            equation,
            source,
            destination,
            constant: [0; 4],
        }
    }
}

// The list's order is the discriminants'.
const _: () = {
    let mut at = 0;
    while at < FramebufferBlend::NAMED.len() {
        assert!(FramebufferBlend::NAMED[at].0 as usize == at);
        at += 1;
    }
};

