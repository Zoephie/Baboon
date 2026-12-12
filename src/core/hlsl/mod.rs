//! HLSL as GLSL, for the model preview.
//!
//! Halo 3's kit ships its shaders as source in `.hlsl_include` tags. They are
//! read from the user's kit and translated when needed, so no shader source
//! lives in this repo. The source leans on everything a real compiler offers:
//! pasted macros, overloads, implicit truncation and promotion, structs that
//! pair a sampler with a texture, row-major matrices. So this is a small
//! compiler rather than a text rewrite: [`pre`] preprocesses to tokens,
//! [`parse`] builds a tree, and [`emit`] types it and writes GLSL for what one
//! entry point reaches.

pub(crate) mod emit;
pub(crate) mod parse;
pub(crate) mod pre;
pub(crate) mod wgpu;
#[cfg(test)]
pub(crate) mod wgpu_tests;

/// Serde for an `Arc<str>` (the crate's serde has no `rc` feature): as a
/// string. A translation kept on disk (the shader translation cache) holds
/// type names this way.
pub(crate) mod serde_arc_str {
    use std::sync::Arc;

    pub(crate) fn serialize<S: serde::Serializer>(value: &Arc<str>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value)
    }

    pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Arc<str>, D::Error> {
        let text: String = serde::Deserialize::deserialize(deserializer)?;
        Ok(Arc::from(text))
    }
}

/// Serde for a wgpu stage's textures, `(name, kind, GLSL texture type)`:
/// the type is the kind's ([`wgpu::glsl_texture_type`]), so only the name
/// and kind are kept.
pub(crate) mod serde_binding_textures {
    use crate::core::shader_interface::TextureKind;

    pub(crate) fn serialize<S: serde::Serializer>(value: &[(String, TextureKind, &'static str)], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(value.iter().map(|(name, kind, _)| (name, kind)))
    }

    pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<(String, TextureKind, &'static str)>, D::Error> {
        let kept: Vec<(String, TextureKind)> = serde::Deserialize::deserialize(deserializer)?;
        Ok(kept.into_iter().map(|(name, kind)| { let ty = super::wgpu::glsl_texture_type(kind); (name, kind, ty) }).collect())
    }
}
