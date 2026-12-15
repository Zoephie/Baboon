//! Active camouflage: its settings and its pass.

use super::base::{
    CAMO_FILE, SimplePass, plain_blend, read_shader_source, shader_directory, source_error,
    texture,
};
use super::{
    DX9_TEXTURE_ROWS, Dx9BlendFactor, Dx9DrawPass, Dx9DrawTexture, Dx9TextureSource,
    Dx9VertexStage, Image, PASS_GLSL_VERSION,
    SamplerKind, TagReader, has_flag, translate_fx,
};
use blam_sim::tag_files::tag_fields as fields;
use std::sync::Arc;

/// What `globals` gives every object's active camouflage.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct CeCamoSettings {
    fragment: String,
    effect_register: u32,
    screen_register: u32,
    pub(super) refraction: f32,
    falloff: f32,
    tint: [f32; 3],
    pub(super) distortion: Option<String>,
}

/// `globals\globals`'s rasterizer data, and the kit's shader for it, or why
/// there is none, for the footer: without it Active Camo draws the plain
/// model.
pub(in crate::app::model_preview) fn read_ce_camo_settings(
    reader: &TagReader,
) -> Result<CeCamoSettings, String> {
    let directory = shader_directory(reader)
        .ok_or_else(|| "the shader source is read from an editing kit's folder".to_owned())?;
    let globals = reader
        .load("globals\\globals", "globals", *b"matg")
        .map_err(|error| format!("active camo reads globals\\globals: {error}"))?;
    let root = globals.root();
    let data = root
        .descend("rasterizer data[0]")
        .ok_or_else(|| "active camo reads globals\\globals's rasterizer data, which has none".to_owned())?;
    let tint = data.read_rgb("tint color");
    let read = |name: &str| read_shader_source(&directory, name);
    let shader = translate_fx(CAMO_FILE, PASS_GLSL_VERSION, &[], read)
        .map_err(|error| source_error(&directory, &error))?;
    let register = |name: &str| {
        shader
            .register(name)
            .ok_or_else(|| format!("the active camo shader has no {name}"))
    };
    let entry = if has_flag(data, "flags", "tint edge density") {
        "main_T0_P1(i)"
    } else {
        "main_T0_P0(i)"
    };
    Ok(CeCamoSettings {
        fragment: shader.entry(entry),
        effect_register: register("c_effect_intensity")?,
        screen_register: register("c_split_screen_offset_and_scale")?,
        refraction: data.read_real("refraction amount").unwrap_or(0.0),
        falloff: data.read_real("distance falloff").unwrap_or(0.0),
        tint: [tint.red, tint.green, tint.blue],
        distortion: fields::ref_path(data, "active camouflage distortion"),
    })
}

/// `rasterizer_active_camouflage_draw` at full intensity. A cheap copy of the
/// frame behind stands in for its own primary target, as Halo 2's camo does.
pub(in crate::app::model_preview) fn ce_camo_pass(
    settings: &CeCamoSettings,
    two_sided: bool,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Dx9DrawPass {
    /// `refraction amount` is in pixels of the half-width the game draws at.
    const HALF_WIDTH: f32 = 320.0;
    let distortion = settings
        .distortion
        .as_deref()
        .and_then(|path| bitmap(path, SamplerKind::Cube));
    let frame = Dx9DrawTexture {
        slot: 2,
        kind: SamplerKind::Texture2D,
        source: Dx9TextureSource::FrameCopy,
        mips: None,
        address: None,
    };
    let mut rows = [[0.0; 4]; DX9_TEXTURE_ROWS];
    rows[0] = [settings.refraction / HALF_WIDTH, settings.falloff, 0.0, 0.0];
    let [red, green, blue] = settings.tint;
    rows[1] = [red, green, blue, 0.0];
    SimplePass {
        stage: Dx9VertexStage::CeActiveCamo,
        fragment: settings.fragment.clone(),
        blend: plain_blend(Dx9BlendFactor::One, Dx9BlendFactor::Zero),
        two_sided,
        write_depth: true,
        channels: [true, true, true, false],
        textures: vec![texture(0, SamplerKind::Cube, distortion), frame],
        constants: vec![
            (settings.effect_register, [1.0; 4]),
            (settings.screen_register, [0.0, 1.0, 0.0, 1.0]),
        ],
        rows,
    }
    .build()
}
