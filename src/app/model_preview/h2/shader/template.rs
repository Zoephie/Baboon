//! What a Halo 2 shader template's pass reads as is the engine's
//! (`render_methods::render_method_definitions_halo2`).

pub(in crate::app) use blam_sim::render_methods::render_method_definitions_halo2::{
    ChannelMask, ComponentMask, Dx9ParameterValue, Dx9Pass, RegisterBank,
};
#[cfg(test)]
pub(in crate::app) use blam_sim::render_methods::render_method_definitions_halo2::{
    Dx9PassTexture, Dx9VertexConstant, ParameterKind,
};
