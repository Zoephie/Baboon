//! The meter, water and plasma shaders' passes, and the pass for a shader nothing draws.

use blam_sim::effects::halo1::shader_animation::CeMeter;
use blam_sim::effects::halo1::shader_animation::CeModelAnimation;
use blam_sim::effects::halo1::shader_animation::CePlasma;
use blam_sim::effects::halo1::shader_animation::CePlasmaNoise;
use blam_sim::effects::halo1::shader_animation::function_source;
use blam_sim::effects::halo1::shader_animation::nonzero;
use super::base::{
    METER_FILE, PLASMA_FILE, ShaderFlags, SimplePass, WATER_OPACITY_FILE, WATER_REFLECTION_FILE,
    WHITE, flat, flat_normal, normalization, plain_blend, texture, CeShaderSource,
};
use super::glass::bumped_rows;
use blam_sim::effects::halo1::shader_water::CeWaterRipples;
use blam_sim::effects::halo1::shader_water::with_ripples;
use super::{
    DX9_TEXTURE_ROWS, Dx9BlendFactor, Dx9Compare, Dx9Depth, Dx9DrawPass, Dx9DrawTexture,
    Dx9VertexStage, Image, PASS_GLSL_VERSION, SamplerKind,
};
use crate::app::model_preview::dx9::passes::Dx9Address;
use blam_sim::tag_files::tag_fields as fields;
use blam_tags::TagStruct;
use std::sync::Arc;

/// The `shader_transparent_meter` case of
/// `rasterizer_transparent_geometry_group_draw`.
pub(super) fn meter_pass(
    source: &mut CeShaderSource<'_>,
    root: TagStruct<'_>,
    flags: &ShaderFlags<'_>,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Dx9DrawPass, String> {
    let rgb = |name: &str| fields::rgb(root, name);
    let has = |flag: &str| flags.has(flag);
    let real = |name: &str| fields::real_or(root, name, 0.0);
    let meter = CeMeter {
        sources: [
            function_source(root, "meter brightness source"),
            function_source(root, "flash brightness source"),
            function_source(root, "value source"),
            function_source(root, "flash-extension source"),
        ],
        flash: rgb("flash color"),
        maximum: rgb("gradient max color"),
        minimum: rgb("gradient min color"),
        background: rgb("background color"),
        tint: rgb("tint color"),
        transparency: has("tint mode-2")
            .then(|| [real("meter transparency"), real("background transparency")]),
        negative: has("flash color is negative"),
    };
    let image = fields::ref_path(root, "map").and_then(|path| bitmap(&path, SamplerKind::Texture2D));
    let shader = source.translate(METER_FILE, &[])?;
    let mut pass = SimplePass {
        stage: Dx9VertexStage::CeMeter,
        fragment: shader.entry("pixel_main(i)"),
        blend: plain_blend(Dx9BlendFactor::One, Dx9BlendFactor::One),
        two_sided: has("two-sided"),
        write_depth: false,
        channels: [true, true, true, false],
        textures: vec![texture(
            0,
            SamplerKind::Texture2D,
            image.or_else(|| Some(flat(WHITE))),
        )],
        constants: (0..6).map(|register| (register, [0.0; 4])).collect(),
        rows: [[0.0; 4]; DX9_TEXTURE_ROWS],
    }
    .build();
    pass.own_animation = Some(Arc::new(CeModelAnimation {
        meter: Some(meter),
        ..Default::default()
    }));
    Ok(pass)
}

/// `rasterizer_water_draw` (MCC `sub_623200`): the base map's opacity and
/// background passes, then the reflection, bumped by the ripples
/// ([`super::water`]). The base map is bound clamped on both axes, as the draw
/// sets stage 0's address (`sub_613470(0, 1 | 2, 3)`): a mask such as b30's
/// `water mask` (a dark blot in a white field) covers one stretch of the water,
/// not every repeat of it. The ripple map is wrapped (stage 0's address `1`
/// in `rasterizer_water_build_bumpmap`).
pub(super) fn water_passes(
    source: &mut CeShaderSource<'_>,
    root: TagStruct<'_>,
    flags: &ShaderFlags<'_>,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Vec<Dx9DrawPass>, String> {
    let has = |flag: &str| flags.has(flag);
    let path = |name: &str| fields::ref_path(root, name);
    let base = path("base map")
        .and_then(|path| bitmap(&path, SamplerKind::Texture2D))
        .or_else(|| Some(flat(WHITE)));
    let clamped = |image: Option<Arc<Image>>| Dx9DrawTexture {
        address: Some([Dx9Address::Clamp; 3]),
        ..texture(0, SamplerKind::Texture2D, image)
    };
    let reflection = path("reflection map").and_then(|path| bitmap(&path, SamplerKind::Cube));
    let perpendicular = root
        .read_real("view perpendicular brightness")
        .unwrap_or(0.0);
    let parallel = nonzero(root.read_real("view parallel brightness"), 1.0);
    let modulates_reflection = has("base map alpha modulates reflection");
    let opacity = source.translate(WATER_OPACITY_FILE, &[])?;
    let constants = vec![(0, [perpendicular; 4]), (1, [parallel; 4]), (2, [0.0; 4])];
    let mut passes = Vec::new();
    let surface = |call: &str, blend, channels, textures, constants| {
        SimplePass {
            stage: Dx9VertexStage::CeWaterOpacity,
            fragment: opacity.entry(call),
            blend,
            two_sided: true,
            write_depth: false,
            channels,
            textures,
            constants,
            rows: [[0.0; 4]; DX9_TEXTURE_ROWS],
        }
        .build()
    };
    if modulates_reflection {
        passes.push(surface(
            "main_T0_P0(i)",
            plain_blend(Dx9BlendFactor::One, Dx9BlendFactor::Zero),
            [false, false, false, true],
            vec![clamped(base.clone()), normalization(1)],
            constants.clone(),
        ));
    }
    if has("base map color modulates background") {
        passes.push(surface(
            "main_T0_P1(i)",
            plain_blend(Dx9BlendFactor::Zero, Dx9BlendFactor::SrcColor),
            [true, true, true, false],
            vec![clamped(base), normalization(1)],
            constants,
        ));
    }
    let shader = source.translate(WATER_REFLECTION_FILE, &[])?;
    let source = if modulates_reflection {
        Dx9BlendFactor::DstAlpha
    } else {
        Dx9BlendFactor::One
    };
    // c0 the tint (white, alpha 0, for a group with no plane: `xmmword_9E0040`;
    // a coplanar structure surface's is worked out per draw), c1 the fog flag.
    let mut constants = vec![(0, [1.0, 1.0, 1.0, 0.0]), (1, [0.0; 4])];
    let ripple_map = path("ripple maps").and_then(|path| bitmap(&path, SamplerKind::Texture2D));
    let ripple_size = ripple_map.as_deref().and_then(|image| match image {
        Image::Flat(flat) => Some(flat.width.max(flat.height) as f32),
        _ => None,
    });
    let (fragment, bump, water) = match (ripple_map, ripple_size) {
        (Some(map), Some(size)) => {
            let water = CeWaterRipples::read(root, size);
            constants.extend(water.constants());
            let wrapped = Dx9DrawTexture {
                address: Some([Dx9Address::Wrap; 3]),
                ..texture(0, SamplerKind::Texture2D, Some(map))
            };
            (with_ripples(&shader.entry("pixel_main(i)"))?, wrapped, Some(water))
        }
        // No ripple map: the target holds no ripples, a flat normal.
        _ => (shader.entry("pixel_main(i)"), texture(0, SamplerKind::Texture2D, Some(flat_normal())), None),
    };
    let mut pass = SimplePass {
        stage: Dx9VertexStage::Bumped,
        fragment,
        blend: plain_blend(source, Dx9BlendFactor::One),
        two_sided: true,
        write_depth: true,
        channels: [true, true, true, false],
        textures: vec![bump, texture(3, SamplerKind::Cube, reflection)],
        constants,
        rows: bumped_rows(1.0),
    }
    .build();
    if let Some(water) = water {
        let mut rows = pass.texture_rows;
        water.apply_rows(&mut rows, 0.0);
        pass.texture_rows = rows;
        pass.own_animation = Some(Arc::new(CeModelAnimation {
            water: Some(water),
            ..Default::default()
        }));
    }
    passes.push(pass);
    Ok(passes)
}

/// `rasterizer_plasma_energy_draw`. All the kit's are shield hits, unseen until
/// `recent shield damage` raises their intensity. `tint color source` is none
/// on all of them, so it is not read.
pub(super) fn plasma_pass(
    source: &mut CeShaderSource<'_>,
    root: TagStruct<'_>,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Dx9DrawPass, String> {
    let real = |name: &str| fields::real_or(root, name, 0.0);
    let tinted = |brightness: &str, tint: &str| {
        let color = root.read_rgb(tint);
        [color.red, color.green, color.blue, real(brightness)]
    };
    let noise = |name: &str| {
        let direction = root.read_vec3(&format!("{name} animation direction"));
        CePlasmaNoise {
            period: nonzero(root.read_real(&format!("{name} animation period")), 1.0),
            direction: [direction.i, direction.j, direction.k],
            scale: real(&format!("{name} noise map scale")),
        }
    };
    let plasma = CePlasma {
        intensity_source: function_source(root, "intensity source"),
        intensity_exponent: nonzero(root.read_real("intensity exponent"), 1.0),
        offset_source: function_source(root, "offset source"),
        offset_exponent: nonzero(root.read_real("offset exponent"), 1.0),
        offset_amount: real("offset amount"),
        perpendicular: tinted("perpendicular brightness", "perpendicular tint color"),
        parallel: tinted("parallel brightness", "parallel tint color"),
        primary: noise("primary"),
        secondary: noise("secondary"),
    };
    let mut volume = |slot, name: &str| {
        let image = fields::ref_path(root, name).and_then(|path| bitmap(&path, SamplerKind::Volume));
        texture(slot, SamplerKind::Volume, image)
    };
    let textures = vec![
        volume(0, "primary noise map"),
        volume(1, "secondary noise map"),
    ];
    let shader = source.translate(PLASMA_FILE, &[])?;
    let mut pass = SimplePass {
        stage: Dx9VertexStage::CePlasma,
        fragment: shader.entry("pixel_main(i)"),
        blend: plain_blend(Dx9BlendFactor::SrcAlpha, Dx9BlendFactor::One),
        two_sided: true,
        write_depth: false,
        channels: [true, true, true, false],
        textures,
        constants: Vec::new(),
        rows: [[0.0; 4]; DX9_TEXTURE_ROWS],
    }
    .build();
    pass.own_animation = Some(Arc::new(CeModelAnimation {
        plasma: Some(plasma),
        ..Default::default()
    }));
    Ok(pass)
}

/// A pass that draws nothing, for a surface with nothing to show a lone model.
pub(super) fn unseen_pass() -> Dx9DrawPass {
    let fragment = format!(
        "{PASS_GLSL_VERSION}in vec4 v_color0;\nout vec4 out_color;\nvoid main() {{ discard; }}\n"
    );
    let depth = Dx9Depth {
        compare: Some(Dx9Compare::LessOrEqual),
        write: false,
    };
    let mut pass = Dx9DrawPass::new(Dx9VertexStage::CeMeter, fragment, depth);
    pass.channels = [false; 4];
    pass
}
