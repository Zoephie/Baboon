//! Texture uploads every pipeline shares: a decoded map in any of its shapes,
//! with or without the bake's sampler, and the placeholder, black and solid
//! maps a pass binds where it has none.

use std::borrow::Cow;

use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

use eframe::glow::{self, HasContext as _};

use crate::app::model_preview::common::image::{Image, ImageTexels, Sampler};
use crate::app::model_preview::materials::stored_levels;

/// The texture bound to a slot whose material has none: one opaque white
/// texel, never sampled for its value (the slot's `have` flag is zero), only
/// there so the unit holds a complete texture. Complete means a non-mipmap
/// minification filter. GL's default filter expects mipmaps, and with one
/// level it would leave this texture as incomplete as texture 0.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_placeholder_texture(
    gl: &glow::Context,
) -> Option<glow::NativeTexture> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe { upload_solid(gl, glow::TEXTURE_2D, [255, 255, 255, 255]) }
}

/// A 1x1 texture of one color, nearest-filtered so it is complete, for a 2D
/// `target`, a cube map (every face that color), or a volume or an array of
/// 2D layers (1x1x1): a stand-in for a map that is not read.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_solid(
    gl: &glow::Context,
    target: u32,
    color: [u8; 4],
) -> Option<glow::NativeTexture> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let texture = gl.create_texture().ok()?;
        gl.bind_texture(target, Some(texture));
        let faces = if target == glow::TEXTURE_CUBE_MAP {
            glow::TEXTURE_CUBE_MAP_POSITIVE_X..glow::TEXTURE_CUBE_MAP_POSITIVE_X + 6
        } else if target == glow::TEXTURE_3D || target == glow::TEXTURE_2D_ARRAY {
            gl.tex_image_3d(
                target,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&color)),
            );
            0..0
        } else {
            target..target + 1
        };
        for face in faces {
            gl.tex_image_2d(
                face,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&color)),
            );
        }
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
        ] {
            gl.tex_parameter_i32(target, name, value as i32);
        }
        gl.bind_texture(target, None);
        Some(texture)
    }
}

/// [`upload_image_linear`] of RGBA8 texels and no bake's sampler; a cube
/// map is clamped at its edges. MIP-RULE: a game bitmap's decode goes up
/// with the levels its bitmap stores ([`stored_levels`], one level for a
/// bitmap built without mips, as every engine creates it); only an image no
/// bitmap stores (the UI's, a generated map) gets a generated chain.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_image(
    gl: &glow::Context,
    image: &Image,
) -> Option<glow::NativeTexture> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe { upload_image_linear(gl, image, ImageTexels::Linear, None, None) }
}

/// The stored levels of `top` that can go up: those up to the first that is
/// cut short of its size or not of `top`'s shape. MIP-RULE: a level that
/// cannot go up ends the levels; a generated chain never stands in for a
/// game bitmap's.
pub(in crate::app::model_preview) fn whole_levels<'a>(top: &Image, levels: &'a [Image]) -> &'a [Image] {
    let same_shape = |level: &Image| {
        matches!(
            (top, level),
            (Image::Flat(_), Image::Flat(_)) | (Image::Cube { .. }, Image::Cube { .. }) | (Image::Volume { .. }, Image::Volume { .. })
        )
    };
    let whole = levels.iter().take_while(|level| level.whole() && same_shape(level)).count();
    &levels[..whole]
}

/// The levels past `image` that go up: `mips` (its loader's), else those its
/// bitmap decode registered ([`stored_levels`]), cut to [`whole_levels`];
/// `None` only for an image no game bitmap stores.
pub(in crate::app::model_preview) fn upload_levels<'a>(image: &Image, mips: Option<&'a [Image]>) -> Option<Cow<'a, [Image]>> {
    match mips {
        Some(mips) => Some(Cow::Borrowed(whole_levels(image, mips))),
        None => stored_levels(image).map(|levels| Cow::Owned(whole_levels(image, &levels).to_vec())),
    }
}

/// A dx9 pass's map (Halo 2's, Halo CE's) with the levels its bitmap
/// stores ([`upload_levels`]: `mips`, else its decode's), or, for an image
/// no bitmap stores, the chain [`generated_mips`] builds on the CPU. Never
/// `glGenerateMipmap`: the game samples the levels the bitmap stores and
/// generates none (MIP-RULE: Halo 2 MCC 0x90AEE0, Halo CE's
/// `hcex_tex_2d_copytohw` 0x823F0478), and the wgpu path
/// (`games::halo2::materials`, `games::halo_ce::materials`) uploads the
/// same levels. A volume no bitmap stores generates as before.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_dx9_image(
    gl: &glow::Context,
    image: &Image,
    mips: Option<&[Image]>,
) -> Option<glow::NativeTexture> {
    let stored = upload_levels(image, mips);
    let generated = match stored {
        Some(_) => None,
        None => generated_mips(image),
    };
    let mips = stored.as_deref().or(generated.as_deref());
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe { upload_image_linear(gl, image, ImageTexels::Linear, mips, None) }
}

/// The level below `rgba` (`width` × `height` RGBA8): each texel the mean
/// of its 2×2 block, an odd edge's last texel repeated, a ½ rounded up —
/// `(sum + 2) / 4`, Halo 3's `next_level` for linear texels. The one rule
/// both Halo 2 paths build a chain by where a bitmap stores none.
pub(in crate::app::model_preview) fn mip_below(rgba: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            for channel in 0..4 {
                let sum: u32 = ys
                    .iter()
                    .flat_map(|&sy| xs.iter().map(move |&sx| u32::from(rgba[(sy * width + sx) * 4 + channel])))
                    .sum();
                out[(y * w + x) * 4 + channel] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (out, w, h)
}

/// The levels past `image` to 1×1 by [`mip_below`], for an image no game
/// bitmap stores (MIP-RULE: a bitmap's own are always its stored levels);
/// `None` for a volume (or an image short of its size), which keeps its
/// upload's own chain.
pub(in crate::app::model_preview) fn generated_mips(image: &Image) -> Option<Vec<Image>> {
    if !image.whole() {
        return None;
    }
    match image {
        Image::Flat(top) => {
            let mut levels = Vec::new();
            let (mut rgba, mut width, mut height) = (top.rgba.to_vec(), top.width, top.height);
            while width > 1 || height > 1 {
                (rgba, width, height) = mip_below(&rgba, width, height);
                levels.push(Image::Flat(crate::app::model_preview::materials::TextureImage {
                    rgba: std::sync::Arc::new(rgba.clone().into()),
                    width,
                    height,
                    repeat_x: top.repeat_x,
                    repeat_y: top.repeat_y,
                    scale: top.scale,
                }));
            }
            Some(levels)
        }
        Image::Cube { size, faces } => {
            let mut levels = Vec::new();
            let (mut faces, mut size): ([Vec<u8>; 6], usize) = (faces.each_ref().map(|face| face.to_vec()), *size);
            while size > 1 {
                faces = faces.map(|face| mip_below(&face, size, size).0);
                size /= 2;
                levels.push(Image::cube_of(size, faces.clone()));
            }
            Some(levels)
        }
        Image::Volume { .. } => None,
    }
}

/// A 1x1 black 2D texture: the bloom a pass reads when none was drawn.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_black_flat(
    gl: &glow::Context,
) -> Option<glow::NativeTexture> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe { upload_solid(gl, glow::TEXTURE_2D, [0, 0, 0, 255]) }
}

/// A 1x1 black cube, for passes whose cube map is not read: a reflection
/// that adds nothing.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_black_cube(
    gl: &glow::Context,
) -> Option<glow::NativeTexture> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe { upload_solid(gl, glow::TEXTURE_CUBE_MAP, [0, 0, 0, 255]) }
}

/// `d3d11_sampler_state_cache::get`: the border is transparent black, and
/// anisotropic filters are trilinear with a limit. A cube map takes the
/// shader's addressing like any other map (U from x, V from y, W from x):
/// Halo 3's, Reach's and Halo 4's submits set it per sampler from the baked
/// texture entry, never from the texture. Only the dynamic environment
/// cube maps are always clamped (`render_method_submit_dynamic_cubemap`),
/// which their own sampler says.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn gen3_apply_sampler(
    gl: &glow::Context,
    target: u32,
    sampler: Sampler,
) {
    let address = |mode| match mode {
        BitmapAddressMode::Clamp => glow::CLAMP_TO_EDGE,
        BitmapAddressMode::Mirror => glow::MIRRORED_REPEAT,
        BitmapAddressMode::BlackBorder => glow::CLAMP_TO_BORDER,
        _ => glow::REPEAT,
    } as i32;
    let (minify, magnify, anisotropy) = match sampler.filter {
        BitmapFilterMode::Point => (glow::NEAREST_MIPMAP_NEAREST, glow::NEAREST, 1.0),
        BitmapFilterMode::Bilinear | BitmapFilterMode::LightprobeTextureArray => {
            (glow::LINEAR_MIPMAP_NEAREST, glow::LINEAR, 1.0)
        }
        BitmapFilterMode::Anisotropic2Expensive => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR, 2.0),
        BitmapFilterMode::Anisotropic3Expensive => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR, 3.0),
        BitmapFilterMode::Anisotropic4Expensive => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR, 4.0),
        _ => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR, 1.0),
    };
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, minify as i32);
        gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, magnify as i32);
        gl.tex_parameter_f32(target, glow::TEXTURE_MAX_ANISOTROPY, anisotropy);
        gl.tex_parameter_i32(target, glow::TEXTURE_WRAP_S, address(sampler.address[0]));
        gl.tex_parameter_i32(target, glow::TEXTURE_WRAP_T, address(sampler.address[1]));
        gl.tex_parameter_i32(target, glow::TEXTURE_WRAP_R, address(sampler.address[0]));
        gl.tex_parameter_f32_slice(target, glow::TEXTURE_BORDER_COLOR, &[0.0; 4]);
    }
}

/// A screen-extern parameter's own sampler over `behind`: the game sets the
/// parameter's address and filter before it binds the extern surface
/// (`render_method_submit_volatile_per_shader`, reach_tag_test 0x140819610;
/// Ares the same for Halo 3). `behind` has one level, so the filters are
/// mip-less. With no tag sampler: the image's wrap, linear.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn gen3_picture_sampler(
    gl: &glow::Context,
    texture: &crate::app::model_preview::gen3::shaders::Gen3Texture,
) -> Option<glow::NativeSampler> {
    let wrap = |repeat: bool| if repeat { BitmapAddressMode::Wrap } else { BitmapAddressMode::Clamp };
    let sampler = texture.sampler.unwrap_or_else(|| {
        let (x, y) = match &*texture.image {
            Image::Flat(image) => (image.repeat_x, image.repeat_y),
            _ => (true, true),
        };
        Sampler { address: [wrap(x), wrap(y)], filter: BitmapFilterMode::Trilinear }
    });
    let address = |mode| match mode {
        BitmapAddressMode::Clamp => glow::CLAMP_TO_EDGE,
        BitmapAddressMode::Mirror => glow::MIRRORED_REPEAT,
        BitmapAddressMode::BlackBorder => glow::CLAMP_TO_BORDER,
        _ => glow::REPEAT,
    } as i32;
    let (filter, anisotropy) = match sampler.filter {
        BitmapFilterMode::Point => (glow::NEAREST, 1.0),
        BitmapFilterMode::Anisotropic2Expensive => (glow::LINEAR, 2.0),
        BitmapFilterMode::Anisotropic3Expensive => (glow::LINEAR, 3.0),
        BitmapFilterMode::Anisotropic4Expensive => (glow::LINEAR, 4.0),
        _ => (glow::LINEAR, 1.0),
    };
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let made = gl.create_sampler().ok()?;
        gl.sampler_parameter_i32(made, glow::TEXTURE_MIN_FILTER, filter as i32);
        gl.sampler_parameter_i32(made, glow::TEXTURE_MAG_FILTER, filter as i32);
        gl.sampler_parameter_f32(made, glow::TEXTURE_MAX_ANISOTROPY, anisotropy);
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_S, address(sampler.address[0]));
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_T, address(sampler.address[1]));
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_R, address(sampler.address[0]));
        gl.sampler_parameter_f32_slice(made, glow::TEXTURE_BORDER_COLOR, &[0.0; 4]);
        Some(made)
    }
}

/// `scene_ldr_texture`'s sampler over `behind`: clamped and bilinear, as the
/// game binds that extern (Ares `submit_extern_texture`,
/// `_render_method_extern_scene_ldr_texture`), while `behind` itself stays
/// NEAREST for its other readers.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn gen3_scene_ldr_sampler(gl: &glow::Context) -> Option<glow::NativeSampler> {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let made = gl.create_sampler().ok()?;
        gl.sampler_parameter_i32(made, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.sampler_parameter_i32(made, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        gl.sampler_parameter_i32(made, glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE as i32);
        Some(made)
    }
}

/// The engine decodes signed texels biased by 128; the card wants them back.
pub(in crate::app::model_preview) fn signed_bytes(
    rgba: &[u8],
    texels: ImageTexels,
) -> Cow<'_, [u8]> {
    match texels {
        ImageTexels::Signed => rgba.iter().map(|byte| byte.wrapping_sub(128)).collect(),
        _ => Cow::Borrowed(rgba),
    }
}

/// The internal format and texel type `texels` upload as: sRGB decoded by
/// the card, signed as `SNORM` bytes (after [`signed_bytes`]), the rest as
/// plain bytes.
pub(in crate::app::model_preview) fn gl_format(texels: ImageTexels) -> (u32, u32) {
    match texels {
        ImageTexels::Linear => (glow::RGBA8, glow::UNSIGNED_BYTE),
        ImageTexels::Srgb => (glow::SRGB8_ALPHA8, glow::UNSIGNED_BYTE),
        ImageTexels::Signed => (glow::RGBA8_SNORM, glow::BYTE),
    }
}

/// What a sampler reads where its own map did not upload, by the sampler's
/// kind: each must match the kind's target, or the bind fails and the unit
/// keeps whatever an earlier pass left on it.
#[derive(Clone, Copy, Default)]
pub(in crate::app::model_preview) struct SamplerFallbacks {
    pub(in crate::app::model_preview) flat: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) cube: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) volume: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) array: Option<glow::NativeTexture>,
}

/// Bind `texture`, or the fallback for `kind`, to the active unit at the
/// target a sampler of `kind` reads. A line or byte sampler has no fallback.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn bind_sampler(
    gl: &glow::Context,
    kind: crate::core::hlsl::parse::TextureKind,
    texture: Option<glow::NativeTexture>,
    fallbacks: SamplerFallbacks,
) {
    use crate::core::hlsl::parse::TextureKind;
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        match kind {
            TextureKind::Line => gl.bind_texture(glow::TEXTURE_1D, texture),
            TextureKind::Flat => gl.bind_texture(glow::TEXTURE_2D, texture.or(fallbacks.flat)),
            TextureKind::Cube => gl.bind_texture(glow::TEXTURE_CUBE_MAP, texture.or(fallbacks.cube)),
            TextureKind::Volume => gl.bind_texture(glow::TEXTURE_3D, texture.or(fallbacks.volume)),
            TextureKind::FlatArray => {
                gl.bind_texture(glow::TEXTURE_2D_ARRAY, texture.or(fallbacks.array))
            }
            TextureKind::Bytes => gl.bind_texture(glow::TEXTURE_BUFFER, texture),
        }
    }
}

/// `upload_image` with an sRGB format, for the curve the card decodes.
/// `sampler` is the bake's, which a cube takes too; with none, a cube is
/// clamped at its edges.
/// `mips` are the levels past `image` as its bitmap stores them: none at
/// all for a bitmap built without mips (its `mipmap count` of 0), which
/// the game samples at its one level however small it draws. `None` takes
/// the levels `image`'s bitmap decode registered ([`upload_levels`]), and
/// generates a chain only for an image no bitmap stores (MIP-RULE).
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn upload_image_linear(
    gl: &glow::Context,
    image: &Image,
    texels: ImageTexels,
    mips: Option<&[Image]>,
    sampler: Option<Sampler>,
) -> Option<glow::NativeTexture> {
    // GL reads as much as the size says, whatever the slice holds.
    if !image.whole() {
        return None;
    }
    // MIP-RULE: the stored levels up to one cut short, never a chain for
    // them; `None` only for an image no game bitmap stores.
    let levels = upload_levels(image, mips);
    let stored = levels.is_some();
    let mips: &[Image] = levels.as_deref().unwrap_or_default();
    let (format, kind) = gl_format(texels);
    let format = format as i32;
    // An image's stored mips stand in for generated ones: with them, the max
    // level set below stops sampling at the last, so generating the chain
    // first only to write over it was most of an upload's time.
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    let finish = |target, generate: bool| unsafe {
        if generate {
            gl.generate_mipmap(target);
        }
        gl.tex_parameter_i32(
            target,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR_MIPMAP_LINEAR as i32,
        );
        gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
    };
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let texture = gl.create_texture().ok()?;
        match image {
            Image::Flat(image) => {
                if image.width == 0 || image.height == 0 {
                    gl.delete_texture(texture);
                    return None;
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    format,
                    image.width as i32,
                    image.height as i32,
                    0,
                    glow::RGBA,
                    kind,
                    glow::PixelUnpackData::Slice(Some(&signed_bytes(&image.rgba, texels))),
                );
                finish(glow::TEXTURE_2D, !stored);
                for (level, mip) in mips.iter().enumerate() {
                    if let Image::Flat(mip) = mip {
                        let rgba = signed_bytes(&mip.rgba, texels);
                        let (width, height) = (mip.width as i32, mip.height as i32);
                        let pixels = glow::PixelUnpackData::Slice(Some(&rgba));
                        gl.tex_image_2d(
                            glow::TEXTURE_2D,
                            level as i32 + 1,
                            format,
                            width,
                            height,
                            0,
                            glow::RGBA,
                            kind,
                            pixels,
                        );
                    }
                }
                if stored {
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAX_LEVEL,
                        mips.len() as i32,
                    );
                }
                let wrap = |repeat: bool| if repeat { glow::REPEAT } else { glow::CLAMP_TO_EDGE } as i32;
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap(image.repeat_x));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap(image.repeat_y));
                if let Some(sampler) = sampler {
                    gen3_apply_sampler(gl, glow::TEXTURE_2D, sampler);
                }
            }
            Image::Cube { size, faces } => {
                gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(texture));
                for (face, rgba) in faces.iter().enumerate() {
                    gl.tex_image_2d(
                        glow::TEXTURE_CUBE_MAP_POSITIVE_X + face as u32,
                        0,
                        format,
                        *size as i32,
                        *size as i32,
                        0,
                        glow::RGBA,
                        kind,
                        glow::PixelUnpackData::Slice(Some(&signed_bytes(rgba, texels))),
                    );
                }
                finish(glow::TEXTURE_CUBE_MAP, !stored);
                for (level, mip) in mips.iter().enumerate() {
                    if let Image::Cube { size, faces } = mip {
                        for (face, rgba) in faces.iter().enumerate() {
                            let rgba = signed_bytes(rgba, texels);
                            let target = glow::TEXTURE_CUBE_MAP_POSITIVE_X + face as u32;
                            let side = *size as i32;
                            let pixels = glow::PixelUnpackData::Slice(Some(&rgba));
                            gl.tex_image_2d(
                                target,
                                level as i32 + 1,
                                format,
                                side,
                                side,
                                0,
                                glow::RGBA,
                                kind,
                                pixels,
                            );
                        }
                    }
                }
                if stored {
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_MAX_LEVEL,
                        mips.len() as i32,
                    );
                }
                match sampler {
                    Some(sampler) => gen3_apply_sampler(gl, glow::TEXTURE_CUBE_MAP, sampler),
                    // With no bake's sampler, a cube is clamped at its edges.
                    None => {
                        for wrap in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T, glow::TEXTURE_WRAP_R] {
                            gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, wrap, glow::CLAMP_TO_EDGE as i32);
                        }
                    }
                }
            }
            Image::Volume {
                width,
                height,
                depth,
                rgba,
            } => {
                gl.bind_texture(glow::TEXTURE_3D, Some(texture));
                gl.tex_image_3d(
                    glow::TEXTURE_3D,
                    0,
                    format,
                    *width as i32,
                    *height as i32,
                    *depth as i32,
                    0,
                    glow::RGBA,
                    kind,
                    glow::PixelUnpackData::Slice(Some(&signed_bytes(rgba, texels))),
                );
                // A volume's stored levels (MIP-RULE, SH-GAME) as the game
                // creates them; for a volume no bitmap stores, the
                // driver's chain as before.
                finish(glow::TEXTURE_3D, !stored);
                for (level, mip) in mips.iter().enumerate() {
                    if let Image::Volume { width, height, depth, rgba } = mip {
                        let rgba = signed_bytes(rgba, texels);
                        gl.tex_image_3d(
                            glow::TEXTURE_3D,
                            level as i32 + 1,
                            format,
                            *width as i32,
                            *height as i32,
                            *depth as i32,
                            0,
                            glow::RGBA,
                            kind,
                            glow::PixelUnpackData::Slice(Some(&rgba)),
                        );
                    }
                }
                if stored {
                    gl.tex_parameter_i32(glow::TEXTURE_3D, glow::TEXTURE_MAX_LEVEL, mips.len() as i32);
                }
                if let Some(sampler) = sampler {
                    gen3_apply_sampler(gl, glow::TEXTURE_3D, sampler);
                }
            }
        }
        Some(texture)
    }
}

#[cfg(test)]
mod signed_tests {
    use super::*;

    #[test]
    fn signed_texels_lose_the_engines_bias() {
        assert_eq!(
            &*signed_bytes(&[128, 255, 0, 1], ImageTexels::Signed),
            &[0, 127, 128, 129]
        );
    }

    #[test]
    fn other_texels_pass_through_untouched() {
        assert_eq!(
            &*signed_bytes(&[128, 255], ImageTexels::Linear),
            &[128, 255]
        );
        assert_eq!(&*signed_bytes(&[128, 255], ImageTexels::Srgb), &[128, 255]);
    }

    fn flat_of(rgba: Vec<u8>, side: usize) -> Image {
        Image::Flat(crate::app::model_preview::materials::TextureImage {
            rgba: std::sync::Arc::new(rgba.into()),
            width: side,
            height: side,
            repeat_x: true,
            repeat_y: false,
            scale: [2.0, 3.0],
        })
    }

    /// A ½ rounds up, an odd edge repeats its last texel; and the control:
    /// a sum that is no tie rounds to nearest (5/4 down, 7/4 up).
    #[test]
    fn a_level_below_rounds_halves_up() {
        // Channels: sums 6 (1.5), 10 (2.5), 5 (1.25), 7 (1.75).
        let level = [1, 2, 1, 1, 2, 3, 1, 2, 1, 2, 2, 2, 2, 3, 1, 2];
        assert_eq!(mip_below(&level, 2, 2), (vec![2, 3, 1, 2], 1, 1));
        // 3 × 1: the last column pairs with itself.
        let row = [0, 0, 0, 0, 4, 4, 4, 4, 9, 9, 9, 9];
        assert_eq!(mip_below(&row, 3, 1), (vec![2, 2, 2, 2], 1, 1));
    }

    /// A chain to 1×1, each level `mip_below` the one above, keeping the
    /// top's addressing; a cube's six faces each; a volume none (its upload
    /// keeps its own), nor an image short of its size.
    #[test]
    fn a_generated_chain_halves_to_one_texel() {
        let top: Vec<u8> = (0..4 * 4 * 4).map(|at| (at * 7 % 256) as u8).collect();
        let levels = generated_mips(&flat_of(top.clone(), 4)).unwrap();
        let sides: Vec<usize> = levels.iter().map(|level| match level {
            Image::Flat(flat) => {
                assert!(flat.repeat_x && !flat.repeat_y && flat.scale == [2.0, 3.0]);
                flat.width
            }
            _ => panic!("flat"),
        }).collect();
        assert_eq!(sides, [2, 1]);
        let Image::Flat(first) = &levels[0] else { unreachable!() };
        assert_eq!(*first.rgba, mip_below(&top, 4, 4).0);
        let cube = Image::cube_of(2, std::array::from_fn(|face| vec![face as u8 * 10; 16]));
        let levels = generated_mips(&cube).unwrap();
        assert_eq!(levels.len(), 1, "2 to 1: one level past the top");
        let Image::Cube { size, faces } = &levels[0] else { panic!("a cube level") };
        assert_eq!((*size, faces[3].as_slice()), (1, &vec![30u8; 4][..]));
        let volume = Image::volume_of(2, 2, 2, vec![0; 32]);
        assert!(generated_mips(&volume).is_none());
        assert!(generated_mips(&flat_of(vec![0; 4], 4)).is_none(), "short of its size");
    }

    /// MIP-RULE: a bitmap's levels go up to the first cut short or of
    /// another shape, never a generated chain for the rest; a decode's
    /// registered levels stand in for none given, and only an image no
    /// bitmap stores has none (the control).
    #[test]
    fn a_bitmaps_levels_stop_at_one_cut_short() {
        let top = flat_of(vec![1; 4 * 4 * 4], 4);
        let levels = [flat_of(vec![2; 16], 2), flat_of(vec![3; 2], 1), flat_of(vec![4; 4], 1)];
        assert_eq!(whole_levels(&top, &levels).len(), 1, "the second is cut short");
        let cube = Image::cube_of(1, std::array::from_fn(|_| vec![0; 4]));
        assert_eq!(whole_levels(&top, &[cube]).len(), 0, "a cube level past a flat");
        assert_eq!(upload_levels(&top, Some(&levels)).map(|levels| levels.len()), Some(1));
        assert!(upload_levels(&top, None).is_none(), "the control: no bitmap stores it");
        let Image::Flat(decoded) = flat_of(vec![5; 4 * 4 * 4], 4) else { unreachable!() };
        crate::app::model_preview::materials::register_flat_levels(&decoded.rgba, std::sync::Arc::from(Vec::new()));
        assert_eq!(upload_levels(&Image::Flat(decoded), None).map(|levels| levels.len()), Some(0), "built without mips: one level");
    }
}

// Only where the harness makes a GL context.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;
    use crate::app::model_preview::materials::TextureImage;

    fn flat(side: usize) -> Image {
        Image::Flat(TextureImage {
            rgba: std::sync::Arc::new(vec![255; side * side * 4].into()),
            width: side,
            height: side,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0, 1.0],
        })
    }

    /// A bitmap built without mips goes up as its one level, which the
    /// sampler then reads however small it draws (the elite's eyes in the
    /// head's diffuse); with none stored, a chain is generated; and the
    /// levels a bitmap stores are the last.
    #[test]
    fn a_bitmap_without_mips_samples_its_one_level() {
        let gl = crate::app::model_preview::harness::gl::headless_gl();
        // A machine with no GPU (Windows CI) gives GDI's GL 1.1, which has
        // no max level at all; the preview itself needs 4.1.
        let version = gl.version();
        if (version.major, version.minor) < (4, 1) {
            eprintln!("skipped: GL {}.{}", version.major, version.minor);
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let max_level = |mips: Option<&[Image]>| unsafe {
            let texture = upload_image_linear(&gl, &flat(8), ImageTexels::Linear, mips, None).unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let level = gl.get_tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_texture(texture);
            level
        };
        assert_eq!(max_level(Some(&[])), 0, "stored without mips: one level");
        assert_eq!(max_level(Some(&[flat(4), flat(2), flat(1)])), 3, "its stored levels");
        assert!(max_level(None) >= 3, "none stored: generated");
    }

    /// MIP-RULE: a game bitmap's decode goes up with exactly the levels it
    /// stores through `upload_image` (no levels given): one level for a
    /// bitmap built without mips, its two stored ones for one with them.
    /// The control: an image no bitmap stores is the only one generated.
    #[test]
    fn a_decoded_bitmap_uploads_its_stored_levels_only() {
        let gl = crate::app::model_preview::harness::gl::headless_gl();
        let version = gl.version();
        if (version.major, version.minor) < (4, 1) {
            eprintln!("skipped: GL {}.{}", version.major, version.minor);
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let max_level = |image: &Image| unsafe {
            let texture = upload_image(&gl, image).unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let level = gl.get_tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_texture(texture);
            level
        };
        let registered = |levels: Vec<Image>| {
            let image = flat(8);
            if let Image::Flat(top) = &image {
                crate::app::model_preview::materials::register_flat_levels(&top.rgba, std::sync::Arc::from(levels));
            }
            image
        };
        assert_eq!(max_level(&registered(Vec::new())), 0, "built without mips: one level");
        assert_eq!(max_level(&registered(vec![flat(4), flat(2)])), 2, "exactly its stored levels");
        assert!(max_level(&flat(8)) >= 3, "the control: no bitmap stores it, generated");
    }

    /// A dx9 map goes up with the levels its bitmap stores, level for
    /// level, and stops at the last; with none known, its levels are
    /// `generated_mips`' (the CPU rule the wgpu path shares, no driver
    /// chain). The control: the stored level is not the generated one.
    #[test]
    fn a_dx9_map_uploads_its_stored_levels() {
        let gl = crate::app::model_preview::harness::gl::headless_gl();
        let version = gl.version();
        if (version.major, version.minor) < (4, 1) {
            eprintln!("skipped: GL {}.{}", version.major, version.minor);
            return;
        }
        let solid = |side: usize, texel: [u8; 4]| texel.repeat(side * side);
        let image = |rgba: Vec<u8>, side: usize| {
            Image::Flat(TextureImage { rgba: std::sync::Arc::new(rgba.into()), width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] })
        };
        // A top whose 2×2 means are all ties, and stored levels of their own.
        let top: Vec<u8> = (0..4 * 4).flat_map(|at| if at % 2 == 0 { [10, 20, 30, 255] } else { [11, 21, 31, 255] }).collect();
        let stored = [image(solid(2, [200, 100, 50, 255]), 2), image(solid(1, [7, 8, 9, 255]), 1)];
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let levels = |mips: Option<&[Image]>| unsafe {
            let texture = upload_dx9_image(&gl, &image(top.clone(), 4), mips).unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let max = gl.get_tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL);
            let read = |level: i32, side: usize| {
                let mut texels = vec![0u8; side * side * 4];
                let pixels = glow::PixelPackData::Slice(Some(&mut texels));
                gl.get_tex_image(glow::TEXTURE_2D, level, glow::RGBA, glow::UNSIGNED_BYTE, pixels);
                texels
            };
            let read = (read(1, 2), read(2, 1));
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_texture(texture);
            (max, read)
        };
        let (max, (first, second)) = levels(Some(&stored));
        assert_eq!(max, 2, "its stored levels");
        assert_eq!((first, second), (solid(2, [200, 100, 50, 255]), solid(1, [7, 8, 9, 255])), "level for level");
        let (max, (generated, last)) = levels(None);
        let (below, _, _) = mip_below(&top, 4, 4);
        assert_eq!((max, &generated), (2, &below), "none known: the CPU chain");
        assert_eq!(last, mip_below(&below, 2, 2).0);
        assert_eq!(&below[..4], &[11, 21, 31, 255], "ties round up");
        assert_ne!(generated, solid(2, [200, 100, 50, 255]), "the control: stored is not generated");
    }

    /// A cube map takes its bake's addressing (U from x, V from y, W from
    /// x), and only a cube with no sampler is clamped at its edges.
    #[test]
    fn a_cube_map_takes_its_samplers_addressing() {
        let gl = crate::app::model_preview::harness::gl::headless_gl();
        let version = gl.version();
        if (version.major, version.minor) < (4, 1) {
            eprintln!("skipped: GL {}.{}", version.major, version.minor);
            return;
        }
        let cube = Image::cube_of(2, std::array::from_fn(|_| vec![255; 2 * 2 * 4]));
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let wraps = |sampler: Option<Sampler>| unsafe {
            let texture = upload_image_linear(&gl, &cube, ImageTexels::Linear, None, sampler).unwrap();
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(texture));
            let wraps = [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T, glow::TEXTURE_WRAP_R]
                .map(|wrap| gl.get_tex_parameter_i32(glow::TEXTURE_CUBE_MAP, wrap) as u32);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
            gl.delete_texture(texture);
            wraps
        };
        let sampler = Sampler {
            address: [BitmapAddressMode::Wrap, BitmapAddressMode::Mirror],
            filter: BitmapFilterMode::Trilinear,
        };
        assert_eq!(
            wraps(Some(sampler)),
            [glow::REPEAT, glow::MIRRORED_REPEAT, glow::REPEAT],
            "the sampler's addressing"
        );
        assert_eq!(wraps(None), [glow::CLAMP_TO_EDGE; 3], "no sampler: clamped");
    }
}
