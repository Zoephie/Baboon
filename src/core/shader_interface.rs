//! The binding convention between translated shaders and the wgpu renderer,
//! and the interface a translation reports (docs/scenario-preview-build.md
//! section 3). The types are frozen; the HLSL emitter's wgpu back end fills
//! them (B-3) and the renderer reads them (B-2).
//!
//! - Group 0: the pass's uniform block, at binding 0, with a dynamic offset.
//! - Group 1: textures at binding `2i`, their samplers at `2i + 1`. Samplers
//!   are shared by state; at most [`MAX_SAMPLERS`].
//! - Group 2: storage buffers.
//! - Group 3: the per-draw instance buffer.

// Scaffold (P0): B-3 fills these and B-2 reads them; remove once used.
#![allow(dead_code)]

/// The pass's uniform block.
pub const UNIFORM_GROUP: u32 = 0;
/// Textures and samplers.
pub const TEXTURE_GROUP: u32 = 1;
/// Storage buffers.
pub const STORAGE_GROUP: u32 = 2;
/// The per-draw instance buffer.
pub const INSTANCE_GROUP: u32 = 3;
/// The most samplers a pass binds.
pub const MAX_SAMPLERS: u32 = 16;

/// Texture `i`'s binding in [`TEXTURE_GROUP`].
pub const fn texture_binding(i: u32) -> u32 {
    2 * i
}

/// Sampler slot `i`'s binding in [`TEXTURE_GROUP`].
pub const fn sampler_binding(i: u32) -> u32 {
    2 * i + 1
}

/// A value's type in the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Int,
    IVec2,
    IVec3,
    IVec4,
    UInt,
    UVec2,
    UVec3,
    UVec4,
    Mat3,
    Mat4,
    Mat4x3,
}

/// A texture's dimensionality as the shader declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureKind {
    D2,
    D2Array,
    Cube,
    D3,
}

/// How a varying is interpolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interpolation {
    Smooth,
    Centroid,
    Flat,
    NoPerspective,
}

/// One member of the uniform block, std140.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniformMember {
    pub name: String,
    pub ty: ValueType,
    /// Byte offset in the block.
    pub offset: u32,
    /// Byte stride between array elements; 0 for a scalar member.
    pub stride: u32,
    /// Array length; 1 for a scalar member.
    pub count: u32,
}

/// The pass's uniform block ([`UNIFORM_GROUP`], binding 0).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UniformBlock {
    /// Bytes, std140.
    pub size: u32,
    pub members: Vec<UniformMember>,
}

/// A texture the pass samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureBinding {
    pub name: String,
    pub kind: TextureKind,
    /// Its binding in [`TEXTURE_GROUP`] ([`texture_binding`]).
    pub binding: u32,
    /// The sampler slot it is sampled with.
    pub sampler_slot: u32,
}

/// A sampler slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplerBinding {
    pub slot: u32,
    /// Its binding in [`TEXTURE_GROUP`] ([`sampler_binding`]).
    pub binding: u32,
}

/// A read-only storage buffer ([`STORAGE_GROUP`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageBinding {
    pub name: String,
    pub binding: u32,
}

/// A vertex attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// The HLSL semantic (`POSITION`, `TEXCOORD0`).
    pub semantic: String,
    pub location: u32,
    pub ty: ValueType,
}

/// A varying between the stages, located by semantic so both agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Varying {
    pub semantic: String,
    pub location: u32,
    pub ty: ValueType,
    pub interpolation: Interpolation,
}

/// What a wgpu translation binds and passes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WgpuInterface {
    pub block: Option<UniformBlock>,
    pub textures: Vec<TextureBinding>,
    pub samplers: Vec<SamplerBinding>,
    pub buffers: Vec<StorageBinding>,
    pub attributes: Vec<Attribute>,
    pub varyings: Vec<Varying>,
}
