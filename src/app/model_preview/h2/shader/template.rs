//! What a Halo 2 shader template's pass reads as: its stages, state,
//! textures, parameters, vertex constants and animations, before it becomes
//! a `Dx9DrawPass`.

use blam_sim::render::pass_animation_dx9::Dx9Animation;
use blam_sim::render::render_blend_dx9::Dx9Blend;
use crate::app::model_preview::dx9::passes::Dx9Cull;
use crate::app::model_preview::dx9::passes::Dx9Depth;
use crate::core::shader_translate::AlphaTest;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) enum Dx9ParameterValue {
    Bitmap(String),
    Value(f32),
    Color([f32; 3]),
    /// Filled at runtime, by this option name of the pass's `source extern`.
    Extern(String),
    /// Nothing in the shader, template or pass supplies it.
    Missing,
}
/// A vertex constant's `component mask`, by option name: what of the
/// register it writes, and for a bitmap's tiling, in what form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ComponentMask {
    /// `x (value)` .. `w (value)`: the one component.
    X,
    Y,
    Z,
    W,
    /// `xyz/rgb (color)`.
    Rgb,
    /// `xyw row1 (2D affine xform)` or `xyzw row1 (3D affine xform)`, and
    /// rows 2 and 3 likewise.
    Row1,
    Row2,
    Row3,
    /// `xyzw (2D simple xform)`.
    SimpleXform,
    /// `xy (2D scale)` and `zw (2D scale)`.
    ScaleXy,
    ScaleZw,
    /// The uniform scales, translations and 3D scale and translation, which
    /// write every component and fill no tiling row; and a number with no name.
    Other,
}

impl ComponentMask {
    /// The mask the option `name` names.
    pub(in crate::app) fn named(name: &str) -> Self {
        match name {
            "x (value)" => Self::X,
            "y (value)" => Self::Y,
            "z (value)" => Self::Z,
            "w (value)" => Self::W,
            "xyz/rgb (color)" => Self::Rgb,
            "xyw row1 (2D affine xform)" | "xyzw row1 (3D affine xform)" => Self::Row1,
            "xyw row2 (2D affine xform)" | "xyzw row2 (3D affine xform)" => Self::Row2,
            "xyzw row3 (3D affine xform)" => Self::Row3,
            "xyzw (2D simple xform)" => Self::SimpleXform,
            "xy (2D scale)" => Self::ScaleXy,
            "zw (2D scale)" => Self::ScaleZw,
            _ => Self::Other,
        }
    }

    /// The component a `(value)` mask writes alone.
    pub(in crate::app) fn value_channel(self) -> Option<usize> {
        match self {
            Self::X => Some(0),
            Self::Y => Some(1),
            Self::Z => Some(2),
            Self::W => Some(3),
            _ => None,
        }
    }
}

/// A vertex constant's `register bank`, by option name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum RegisterBank {
    /// `Vn [0,15]`: the tint registers.
    Vn,
    /// `Cn [0,12]`: the texture rows and lights; and a number with no name.
    Cn,
}

impl RegisterBank {
    /// The bank the option `name` names, as `read_enum_option` gives it: the
    /// name the editors show, which drops the stored name's `[0,15]` as a
    /// range, so `Vn`.
    pub(in crate::app) fn named(name: &str) -> Self {
        if name == "Vn" { Self::Vn } else { Self::Cn }
    }
}

/// A pass implementation's `channels`, by option name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum ChannelMask {
    /// `all`, and a number with no name.
    #[default]
    All,
    ColorOnly,
    AlphaOnly,
    /// `custom`: the pass's `channels state` says.
    Custom,
}

impl ChannelMask {
    pub(in crate::app) fn named(name: &str) -> Self {
        match name {
            "color only" => Self::ColorOnly,
            "alpha only" => Self::AlphaOnly,
            "custom" => Self::Custom,
            _ => Self::All,
        }
    }
}

/// A parameter's `type`, by option name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ParameterKind {
    Bitmap,
    Value,
    Color,
    Switch,
}

impl ParameterKind {
    /// The kind the option `name` names; none for a number with no name.
    pub(in crate::app) fn named(name: &str) -> Option<Self> {
        match name {
            "bitmap" => Some(Self::Bitmap),
            "value" => Some(Self::Value),
            "color" => Some(Self::Color),
            "switch" => Some(Self::Switch),
            _ => None,
        }
    }
}

/// A vertex constant the pass fills from a parameter: for a bitmap, a row of
/// its texture transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct Dx9VertexConstant {
    pub(in crate::app) parameter: String,
    pub(in crate::app) bank: RegisterBank,
    pub(in crate::app) register: i32,
    pub(in crate::app) components: ComponentMask,
}
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct Dx9PassTexture {
    pub(in crate::app) parameter: String,
    pub(in crate::app) mode: String,
    pub(in crate::app) value: Dx9ParameterValue,
    /// The stage's `address state[0]` U, V, W, when the pass has one and
    /// every mode is one read here. MCC sets the sampler's
    /// `AddressU/V/W` from it for every stage of the pass
    /// (`rasterizer_dx11_shader_submit_new.cpp`, halo2_mcc_tool
    /// `sub_B1AB70` → `sub_B23320(stage, 1..3, …)`).
    pub(in crate::app::model_preview) address: Option<[crate::app::model_preview::dx9::passes::Dx9Address; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::app) struct Dx9Pass {
    pub(in crate::app) path: String,
    pub(in crate::app) implementation: usize,
    pub(in crate::app) vertex_shader: String,
    /// `None` draws without blending.
    pub(in crate::app) blend: Option<Dx9Blend>,
    pub(in crate::app) depth: Dx9Depth,
    /// The faces it draws: its `cull state` (`passes::cull_from_mode`).
    pub(in crate::app) cull: Dx9Cull,
    pub(in crate::app) channels: ChannelMask,
    pub(in crate::app) custom_channels: Option<[bool; 4]>,
    pub(in crate::app) alpha_test: Option<AlphaTest>,
    /// One per texture stage, in stage order.
    pub(in crate::app) textures: Vec<Dx9PassTexture>,
    pub(in crate::app) parameters: Vec<(String, Dx9ParameterValue)>,
    pub(in crate::app) vertex_constants: Vec<Dx9VertexConstant>,
    /// What the shader animates of `parameters`, by parameter.
    pub(in crate::app) animations: std::collections::BTreeMap<String, Vec<Dx9Animation>>,
}
impl Dx9Pass {
    /// The kit's generated source for this pass's implementation.
    pub(in crate::app) fn pixel_shader_file(&self) -> String {
        format!(
            "{}_{}.psh",
            self.path.replace(['\\', '/'], "_"),
            self.implementation
        )
    }
}
