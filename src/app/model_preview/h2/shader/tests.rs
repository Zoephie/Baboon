//! Halo 2's shader kit tests: the kit's passes, templates and maps as the
//! engine (blam-sim's `render_method_definitions_halo2`) and the renderer
//! (blam-render's `render_method_submit_halo2`) read and prepare them,
//! through the preview's kit harness. The pure tests are the engine's and
//! the renderer's.

use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use blam_render::render_methods::render_method_submit_halo2::prepare_draw_pass;
use blam_shade::translate::translate_halo2::PixelShaderOptions;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_texels::TextureImage;
use blam_sim::objects::object_functions::read_change_colors;
use blam_sim::render::pass_animation_dx9::animated_vector;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render_methods::render_method_definitions_halo2::passes::{
    EMBLEM_INPUT, Parameters, h2_pass_needs_frame_texture, read_custom_channels, read_pass, resolve_h2_layer_passes,
    shader_parameters,
};
use blam_sim::render_methods::render_method_definitions_halo2::{ChannelMask, Dx9ParameterValue};
use blam_sim::render_methods::render_state_dx9::{Dx9Compare, Dx9Depth};
use blam_sim::tag_files::tag_fields::path_elements;
use crate::app::model_preview::harness::kit::{kit_read, kit_root};
use crate::core::game::GameId;
use std::collections::HashMap;

/// With `BLAM_TEST_H2EK`: a change-color shader fills texaccum on its
/// light albedo layer, the only thing its diffuse pass has to read.
#[test]
fn jackal_legs_diffuse_reads_its_light_albedo() {
    let Some(read) = kit_read(GameId::Halo2) else {
        return;
    };
    let shader = read(
        "objects\\characters\\jackal\\shaders\\jackal_legs",
        "shader",
        b"shad",
    )
    .unwrap();
    let layer = |layer: Dx9Layer| {
        resolve_h2_layer_passes(&shader, &read, layer.tag_name(), layer.implementation()).unwrap()
    };
    assert!(layer(Dx9Layer::Texaccum).is_empty());
    let albedo = layer(Dx9Layer::LightAlbedo);
    assert_eq!(albedo.len(), 1);
    assert_eq!(
        Dx9VertexStage::from_path(&albedo[0].vertex_shader),
        Some(Dx9VertexStage::Lightmap)
    );
    let diffuse = layer(Dx9Layer::LightDiffuse);
    assert_eq!(diffuse.len(), 1);
    assert!(h2_pass_needs_frame_texture(&diffuse[0], false));
    assert!(!h2_pass_needs_frame_texture(&diffuse[0], true));
}

/// With `BLAM_TEST_H2EK`: the tag's constant is 1, so a resolve that
/// ignores the shader's input would leave the emblem on.
#[test]
fn a_player_emblem_is_off_without_a_player() {
    let Some(read) = kit_read(GameId::Halo2) else {
        return;
    };
    for path in [
        "objects\\characters\\masterchief\\shaders\\mc_emblem",
        "objects\\characters\\elite\\shaders\\elite_emblem",
    ] {
        let shader = read(path, "shader", b"shad").unwrap();
        let passes =
            resolve_h2_layer_passes(&shader, &read, Dx9Layer::Overlay.tag_name(), 0).unwrap();
        let value = passes[0]
            .parameters
            .iter()
            .find(|(name, _)| name == EMBLEM_INPUT);
        assert_eq!(
            value.map(|(_, value)| value),
            Some(&Dx9ParameterValue::Value(0.0)),
            "{path}"
        );
    }
}

/// With `BLAM_TEST_H2EK`: this pass's pixel shader is solid white, which
/// shows through whatever is translucent over it unless the mask stops it.
#[test]
fn a_depth_prepass_writes_no_color() {
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    let definitions = crate::core::bundled::locate_definitions_root();
    let file = root.join("shaders/shader_passes/z_prepass/z_prepass.shader_pass");
    let pass = crate::core::source::read_tag_at_path(
        &file,
        Some(crate::core::game::GameId::Halo2),
        Some(&definitions),
        u32::from_be_bytes(*b"spas"),
    )
    .unwrap();
    let root = pass.root();
    let implementation = path_elements(root, "implementations").next().unwrap();
    assert_eq!(read_custom_channels(implementation), Some([false; 4]));
}

/// With `BLAM_TEST_H2EK`: the constant is 1, and reading it instead of
/// the function leaves a parked ghost boosting.
#[test]
fn an_idle_ghost_is_not_boosting() {
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    let definitions = crate::core::bundled::locate_definitions_root();
    let file = root.join("objects/vehicles/ghost/shaders/plasma_vent.shader");
    let shader = crate::core::source::read_tag_at_path(
        &file,
        Some(crate::core::game::GameId::Halo2),
        Some(&definitions),
        u32::from_be_bytes(*b"shad"),
    )
    .unwrap();
    let root = shader.root();
    let levels = shader_parameters(root);
    let animations = &levels["framebuffer_fade"].animations;
    assert_eq!(
        animated_vector(animations, 3.0.into()).map(|value| value[0]),
        Some(0.0)
    );
}

/// With `BLAM_TEST_H2EK`: the brute hair that drew untextured.
#[test]
fn brute_hair_resolves_from_the_kit() {
    let (Some(root), Some(read)) = (kit_root(GameId::Halo2), kit_read(GameId::Halo2)) else {
        return;
    };
    let shader = read(
        "objects\\characters\\brute\\shaders\\brute_hair",
        "shader",
        b"shad",
    )
    .unwrap();
    let passes =
        resolve_h2_layer_passes(&shader, &read, Dx9Layer::Transparent.tag_name(), 0).unwrap();
    assert_eq!(passes.len(), 1);
    let pass = &passes[0];
    let blend = pass.blend.unwrap();
    assert_eq!(blend.source, Dx9BlendFactor::One);
    assert_eq!(blend.destination, Dx9BlendFactor::OneMinusSrcAlpha);
    assert_eq!(
        pass.depth,
        Dx9Depth {
            compare: Some(Dx9Compare::LessOrEqual),
            write: false
        }
    );
    assert_eq!(pass.vertex_constants.len(), 4);
    assert_eq!(pass.vertex_constants[2].parameter, "change_color_map");
    assert_eq!(pass.vertex_constants[2].register, 2);
    assert_eq!(pass.channels, ChannelMask::ColorOnly);
    assert_eq!(pass.alpha_test, None);
    assert_eq!(pass.textures.len(), 2);
    assert_eq!(pass.textures[0].parameter, "alpha_blend_map");
    for texture in &pass.textures {
        assert!(
            matches!(&texture.value, Dx9ParameterValue::Bitmap(path) if path.contains("brute")),
            "{texture:?}"
        );
    }
    let extern_of = |name: &str| {
        pass.parameters
            .iter()
            .find(|(parameter, _)| parameter == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(
        extern_of("change_color_primary"),
        Some(Dx9ParameterValue::Extern(
            "OBJECT change color primary".to_owned()
        ))
    );
    assert_eq!(
        extern_of("global_light_hack"),
        Some(Dx9ParameterValue::Extern(
            "LIGHTMAP object direct color".to_owned()
        ))
    );

    let custom = "shaders\\shader_passes\\transparent\\alpha_detail_masked";
    let tag = read(custom, "shader_pass", b"spas").unwrap();
    let blend = read_pass(
        custom,
        tag.root(),
        0,
        &Parameters::new(),
        &Parameters::new(),
    )
    .unwrap()
    .blend
    .unwrap();
    assert_eq!(blend.source, Dx9BlendFactor::ConstantColor);
    assert_eq!(
        blend.constant,
        [0, 255, 255, 255],
        "custom blends carry their constant"
    );

    let file = root
        .join("rasterizer/pixel_shaders_dx9")
        .join(pass.pixel_shader_file());
    let source = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
    let translated = blam_shade::translate::translate_halo2::translate(
        &source,
        "#version 330\n",
        &PixelShaderOptions::default(),
    )
    .unwrap();
    assert_eq!(translated.samplers.len(), 2);

    let drawn = prepare_draw_pass(
        pass,
        &source,
        HashMap::new(),
        1.0,
        |path, _| {
            read(path, "bitmap", b"bitm")?;
            Some(std::sync::Arc::new(Image::Flat(TextureImage {
                rgba: std::sync::Arc::new(vec![0; 4].into()),
                width: 1,
                height: 1,
                repeat_x: true,
                repeat_y: true,
                scale: [1.0, 1.0],
            })))
        },
        |_| [1.0, 1.0],
        None,
    )
    .unwrap();
    assert_eq!(
        drawn.stage,
        Dx9VertexStage::from_path(&pass.vertex_shader).unwrap()
    );
    assert!(!drawn.change_colors.is_empty());
    let object = read("objects\\characters\\brute\\brute", "biped", b"bipd").unwrap();
    let colors = read_change_colors(&object);
    assert!(
        colors.iter().any(|channel| !channel.is_empty()),
        "the brute has change colors"
    );
    assert_eq!(drawn.textures.len(), 2);
    assert!(
        drawn.textures.iter().all(|texture| texture.bound_image().is_some()),
        "both maps decode"
    );
    assert!(!drawn.constants.is_empty());
    for (register, value) in &drawn.constants {
        assert!(
            value.iter().any(|component| *component != 0.0),
            "c{register} is unset: {drawn:?}"
        );
    }
}

#[cfg(test)]
mod pass_kit_tests {
    use blam_sim::render_methods::render_method_definitions_halo2::passes::read_cull;
    use blam_sim::render_methods::render_state_dx9::Dx9Cull;
    use crate::app::model_preview::harness::kit::kit_read;
    use crate::core::game::GameId;

    /// With `BLAM_TEST_H2EK`: the kit's passes as the survey found them —
    /// a lightmap pass with an empty block culls as the frame, the
    /// decorator's lightmap and `water_static` draw both sides, and
    /// `shadow_generate`'s implementations 1, 2 and 3 are CW, CCW, CW.
    #[test]
    fn kit_passes_carry_their_cull_state() {
        let Some(read) = kit_read(GameId::Halo2) else {
            eprintln!("kit_passes_carry_their_cull_state: kit skipped");
            return;
        };
        let cull = |path: &str, implementation: usize| {
            let pass = read(path, "shader_pass", b"spas").unwrap_or_else(|| panic!("cannot read {path}"));
            let implementation = pass
                .root()
                .descend(&format!("implementations[{implementation}]"))
                .unwrap_or_else(|| panic!("{path} has no implementation {implementation}"));
            read_cull(implementation)
        };
        let found = [
            ("shaders\\shader_passes\\lightmap\\lightmap_tex_detail", 0, Dx9Cull::Frame),
            ("shaders\\shader_passes\\lightmap\\decorator", 0, Dx9Cull::None),
            ("shaders\\shader_passes\\water\\water_static", 0, Dx9Cull::None),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 1, Dx9Cull::Frame),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 2, Dx9Cull::Front),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 3, Dx9Cull::Frame),
        ];
        for (path, implementation, expected) in found {
            let got = cull(path, implementation);
            eprintln!("NOTE {path} [{implementation}]: {got:?}");
            assert_eq!(got, expected, "{path} implementation {implementation}");
        }
    }

    /// F16 H2-ZANZ, with `BLAM_TEST_H2EK`: the compiler's rule
    /// (`halo2_mcc_tool.exe` `sub_8C3220`) on `tex_bump_detail_blend`.
    /// `base_map` (no `bitmap animation flags`) refuses every bitmap
    /// property; the controls: `detail_map` (flag `scale`) takes `bitmap
    /// scale x`/`y` but not `uniform` or a translation, a colour parameter
    /// takes its `color`, and a name the template lacks takes nothing.
    #[test]
    fn kit_template_flags_pick_the_animations_the_compiler_applies() {
        use blam_sim::render_methods::render_method_definitions_halo2::passes::{template_parameter, template_takes_animation};
        let Some(read) = kit_read(GameId::Halo2) else {
            eprintln!("kit_template_flags_pick_the_animations_the_compiler_applies: kit skipped");
            return;
        };
        let path = "shaders\\shader_templates\\opaque\\tex_bump_detail_blend";
        let template = read(path, "shader_template", b"stem").unwrap_or_else(|| panic!("cannot read {path}"));
        let root = template.root();
        let takes = |name: &str, property: &str| template_takes_animation(template_parameter(root, name), property);
        for property in ["bitmap scale uniform", "bitmap scale x", "bitmap scale y", "bitmap translation x", "bitmap rotation angle"] {
            assert!(!takes("base_map", property), "base_map takes no {property}");
        }
        assert!(takes("detail_map", "bitmap scale x") && takes("detail_map", "bitmap scale y"));
        assert!(!takes("detail_map", "bitmap scale uniform") && !takes("detail_map", "bitmap translation x"));
        assert!(takes("diffuse_color", "color"));
        assert!(template_parameter(root, "no_such_parameter").is_none() && !takes("no_such_parameter", "bitmap scale x"));
    }
}

#[cfg(test)]
mod stored_mip_tests {
    use blam_render::render_methods::render_method_submit_halo2::cached_h2_map;
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_sim::render_methods::render_method_definitions_halo2::template::h2_stored_mips;
    use blam_tags::bitmap::SamplerKind;
    use crate::app::model_preview::load::TagReader;
    use blam_render::rasterizer::rasterizer_shader_definitions::ResolveCaches;
    use blam_render::rasterizer::rasterizer_textures::generated_mips;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// With the Halo 2 kit: its bitmaps store whole chains, which a pass's
    /// map carries level for level (masterchief's 512² diffuse 9 levels past
    /// the top, the 128² `metal_dirty` detail both objects tile 7, the 64²
    /// armor cube 6). The control: the stored level 1 is not the chain a
    /// renderer would generate from the top (`metal_dirty`'s is its own DXT5
    /// compression of the source, not a box filter of level 0).
    #[test]
    fn halo2_bitmaps_carry_their_stored_levels() {
        let Some(source) = kit_source(GameId::Halo2) else {
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = ResolveCaches::default();
        let mut read = |path: &str, kind| cached_h2_map(&reader, &mut caches, path, kind).expect(path);
        let sides = |mips: &[Image]| -> Vec<usize> {
            mips.iter()
                .map(|level| match level {
                    Image::Flat(flat) => flat.width,
                    Image::Cube { size, .. } => *size,
                    Image::Volume { .. } => 0,
                })
                .collect()
        };
        let (detail, detail_mips) = read("objects\\bitmaps\\detail_maps\\metal_dirty", SamplerKind::Texture2D);
        let detail_mips = detail_mips.expect("metal_dirty's levels");
        eprintln!("metal_dirty: {} levels past the top", detail_mips.len());
        assert_eq!(sides(&detail_mips), [64, 32, 16, 8, 4, 2, 1]);
        let (_, chief) = read("objects\\characters\\masterchief\\bitmaps\\masterchief", SamplerKind::Texture2D);
        let chief = chief.expect("masterchief's levels");
        eprintln!("masterchief: {} levels past the top", chief.len());
        assert_eq!(sides(&chief), [256, 128, 64, 32, 16, 8, 4, 2, 1]);
        let (_, armor) = read("objects\\bitmaps\\reflection_maps\\masterchief_armor", SamplerKind::Cube);
        let armor = armor.expect("the armor cube's levels");
        eprintln!("masterchief_armor: {} cube levels past the top", armor.len());
        assert_eq!(sides(&armor), [32, 16, 8, 4, 2, 1]);
        // The control.
        let generated = generated_mips(&detail).unwrap();
        let (Image::Flat(stored), Image::Flat(made)) = (&detail_mips[0], &generated[0]) else {
            panic!("flat levels");
        };
        let differing = stored.rgba.iter().zip(made.rgba.iter()).filter(|(a, b)| a != b).count();
        eprintln!("metal_dirty level 1: {differing} of {} bytes differ from the generated", stored.rgba.len());
        assert!(differing > stored.rgba.len() / 8, "the stored level is its own, not a box filter");
    }

    /// SH-GAME, with the Halo 2 kit: the shields' 32³ `plasma_shield_noise`
    /// carries its 5 stored levels (16³ down to 1³, each a whole volume), as
    /// the game creates and samples it. The control: a decode that is not at
    /// the tag's size (a depth of 16) is not continued by them, and reads
    /// none: one level (MIP-RULE: never a generated chain).
    #[test]
    fn the_shield_noise_volume_carries_its_stored_levels() {
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("Halo 2 kit not set: skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = ResolveCaches::default();
        let path = "rasterizer\\plasma_shield_noise";
        let (image, mips) = cached_h2_map(&reader, &mut caches, path, SamplerKind::Volume).expect(path);
        let mips = mips.expect("the noise's stored levels");
        let shapes: Vec<_> = mips
            .iter()
            .map(|level| match level {
                Image::Volume { width, height, depth, .. } => (*width, *height, *depth),
                _ => (0, 0, 0),
            })
            .collect();
        eprintln!("plasma_shield_noise: {} volume levels past the top: {shapes:?}", mips.len());
        assert_eq!(shapes, [(16, 16, 16), (8, 8, 8), (4, 4, 4), (2, 2, 2), (1, 1, 1)]);
        assert!(mips.iter().all(Image::whole));
        // The control.
        let Image::Volume { width, height, rgba, .. } = &*image else {
            panic!("the noise decodes as a volume");
        };
        let half = Image::volume_of(*width, *height, 16, rgba[..width * height * 16 * 4].to_vec());
        assert_eq!(h2_stored_mips(&reader, path, &half).map(|mips| mips.len()), Some(0));
    }
}
