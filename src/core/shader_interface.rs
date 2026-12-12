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

/// The pass's uniform block.
pub const UNIFORM_GROUP: u32 = 0;
/// Textures and samplers.
pub const TEXTURE_GROUP: u32 = 1;
/// Storage buffers.
pub const STORAGE_GROUP: u32 = 2;
/// The per-draw instance buffer. Only the wgpu renderer binds it.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TextureKind {
    D2,
    D2Array,
    Cube,
    D3,
}

/// Where a texture binding's name comes from in the gen-3 DX11 sources, by
/// the prefix their declaration macros paste on:
/// - `GlobalTexture_<name>`: an engine texture declared with its own or a
///   shared sampler (`_TEXTURE_AND_SAMPLER`, `_TEXTURE_USING_SAMPLER`:
///   `scene_ldr_texture`, `dynamic_environment_map_0`, the lightprobe maps,
///   `k_vs_sampler_atm_fog_table`, …);
/// - `LocalTexture_<name>`: an explicit shader's own sampler
///   (`LOCAL_SAMPLER_*`, `global_localsampler.fx`);
/// - `UserParameterTexture_<name>`: a render method parameter
///   (`PARAM_SAMPLER_*` under `PARAM_ALLOC_FIRST_PASS`,
///   `global_parameters.fx`), bound from the method's resolved parameters;
/// - no prefix: an engine texture declared bare (`PIXEL_TEXTURE`,
///   `VERTEX_TEXTURE`: `albedo_texture`, `normal_texture`, `depth_buffer`,
///   `shadow_mask_texture`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureOrigin {
    Global,
    Local,
    UserParameter,
    Bare,
}

/// F17 attribution (tests only): `BABOON_F17_OFF=<list>` turns off one of
/// round 17's translation changes so a gate can be run without it: `ddy`
/// (the DX11 `ddy` sign in `patch_stage`), `params` (parameter textures the
/// GL preview's material lacked), `arrays` (2D-array parameters bound by
/// path), `dead` (dead-local removal in the wgpu emitter).
pub fn f17_off(change: &str) -> bool {
    #[cfg(test)]
    {
        std::env::var("BABOON_F17_OFF").is_ok_and(|list| list.split(',').any(|c| c.trim() == change))
    }
    #[cfg(not(test))]
    {
        let _ = change;
        false
    }
}

/// A texture binding's origin and its name without the prefix: every
/// resolver matching a binding by the name the sources give it goes
/// through this, so a name is never compared with its prefix on.
pub fn texture_binding_name(binding: &str) -> (TextureOrigin, &str) {
    const PREFIXES: [(&str, TextureOrigin); 3] =
        [("GlobalTexture_", TextureOrigin::Global), ("LocalTexture_", TextureOrigin::Local), ("UserParameterTexture_", TextureOrigin::UserParameter)];
    PREFIXES
        .iter()
        .find_map(|(prefix, origin)| binding.strip_prefix(prefix).map(|name| (*origin, name)))
        .unwrap_or((TextureOrigin::Bare, binding))
}

/// How a varying is interpolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Interpolation {
    Smooth,
    Centroid,
    Flat,
    NoPerspective,
}

/// One member of the uniform block, std140.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UniformBlock {
    /// Bytes, std140.
    pub size: u32,
    pub members: Vec<UniformMember>,
}

/// A texture the pass samples.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextureBinding {
    pub name: String,
    pub kind: TextureKind,
    /// Its binding in [`TEXTURE_GROUP`] ([`texture_binding`]).
    pub binding: u32,
    /// The sampler slot it is sampled with.
    pub sampler_slot: u32,
}

/// A sampler slot.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SamplerBinding {
    pub slot: u32,
    /// Its binding in [`TEXTURE_GROUP`] ([`sampler_binding`]).
    pub binding: u32,
}

/// A read-only storage buffer ([`STORAGE_GROUP`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StorageBinding {
    pub name: String,
    pub binding: u32,
}

/// A vertex attribute.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attribute {
    /// The HLSL semantic (`POSITION`, `TEXCOORD0`).
    pub semantic: String,
    pub location: u32,
    pub ty: ValueType,
}

/// A varying between the stages, located by semantic so both agree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Varying {
    pub semantic: String,
    pub location: u32,
    pub ty: ValueType,
    pub interpolation: Interpolation,
}

/// What a wgpu translation binds and passes.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WgpuInterface {
    pub block: Option<UniformBlock>,
    pub textures: Vec<TextureBinding>,
    pub samplers: Vec<SamplerBinding>,
    pub buffers: Vec<StorageBinding>,
    pub attributes: Vec<Attribute>,
    pub varyings: Vec<Varying>,
}

#[cfg(test)]
mod texture_name_tests {
    use super::*;

    /// Each declaration macro's prefix comes off with its origin; a bare
    /// engine name keeps its whole name. The control: a prefix inside a
    /// name (not leading) is not one.
    #[test]
    fn binding_names_lose_their_macro_prefix() {
        assert_eq!(texture_binding_name("GlobalTexture_scene_ldr_texture"), (TextureOrigin::Global, "scene_ldr_texture"));
        assert_eq!(texture_binding_name("LocalTexture_noise"), (TextureOrigin::Local, "noise"));
        assert_eq!(texture_binding_name("UserParameterTexture_g_direction_lut"), (TextureOrigin::UserParameter, "g_direction_lut"));
        assert_eq!(texture_binding_name("albedo_texture"), (TextureOrigin::Bare, "albedo_texture"));
        assert_eq!(texture_binding_name("my_GlobalTexture_x"), (TextureOrigin::Bare, "my_GlobalTexture_x"));
    }
}
