use super::*;
use crate::app::model_preview::gl::glslang::{assert_links_under_glslang, glslang_missing};
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;
use crate::core::shader_translate::h2::{PixelShaderOptions, translate};

const STAGES: [Dx9VertexStage; 47] = [
    Dx9VertexStage::CeActiveCamo,
    Dx9VertexStage::CePlasma,
    Dx9VertexStage::CeGlassLit,
    Dx9VertexStage::CeGlassFlat,
    Dx9VertexStage::CeMeter,
    Dx9VertexStage::CeWaterOpacity,
    Dx9VertexStage::CeModel,
    Dx9VertexStage::CeTransparent,
    Dx9VertexStage::CeTransparentReflection,
    Dx9VertexStage::CeTransparentObject,
    Dx9VertexStage::CeTransparentViewer,
    Dx9VertexStage::CeTransparentScreen,
    Dx9VertexStage::LightDiffuseTarget,
    Dx9VertexStage::LightDiffuseDetail,
    Dx9VertexStage::LightDiffuse,
    Dx9VertexStage::LightGel,
    Dx9VertexStage::LightGelTarget,
    Dx9VertexStage::LightGelDetail,
    Dx9VertexStage::LightSpecular,
    Dx9VertexStage::LightFrustum,
    Dx9VertexStage::LightFrustumTarget,
    Dx9VertexStage::LightFrustumDetail,
    Dx9VertexStage::Emissive,
    Dx9VertexStage::Environment,
    Dx9VertexStage::LightmapTarget,
    Dx9VertexStage::LightmapTargetEye,
    Dx9VertexStage::ActiveCamo,
    Dx9VertexStage::ShadowCaster,
    Dx9VertexStage::ShadowMask,
    Dx9VertexStage::TextureCamera,
    Dx9VertexStage::Water,
    Dx9VertexStage::Hologram,
    Dx9VertexStage::Prt,
    Dx9VertexStage::PrtDetail,
    Dx9VertexStage::LightmapEye,
    Dx9VertexStage::LightmapEyeBlend,
    Dx9VertexStage::Texaccum,
    Dx9VertexStage::Lightmap,
    Dx9VertexStage::LightmapEnv,
    Dx9VertexStage::LightmapMark,
    Dx9VertexStage::LightmapEnvStencil,
    Dx9VertexStage::LightmapMarkStencil,
    Dx9VertexStage::LightmapStencil,
    Dx9VertexStage::Default,
    Dx9VertexStage::Reflection,
    Dx9VertexStage::Offset,
    Dx9VertexStage::Bumped,
];

/// Stages must link with what the translator produces, so a varying
/// renamed on one side fails here rather than as a preview drawing nothing.
#[test]
fn every_stage_links_with_a_translated_pixel_shader() {
    if glslang_missing() {
        return;
    }
    let source = "float4 c1 : register(C1);\nfloat4 main(\n)\n{\n    float4 r0;\n    \
                      r0= color0 * color1 + tc0 + tc1 + tc2 + tc3 + tc7 + fog;\n    \
                      return r0 * c1;\n}\n";
    let fragment = translate(source, "#version 330\n", &PixelShaderOptions::default())
        .unwrap()
        .glsl;
    for stage in STAGES {
        let vertex = stage.source("#version 330\n");
        assert_links_under_glslang(&format!("{stage:?}"), &vertex, &fragment);
    }
}

/// With `BLAM_TEST_H2EK`: the texaccum shader links with its stage.
#[test]
fn the_texaccum_stage_links_with_the_kit_shader() {
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    if glslang_missing() {
        return;
    }
    let file = std::path::Path::new(&root)
        .join("rasterizer/pixel_shaders_dx9")
        .join("shaders_shader_passes_texture_mapping_default_texture_zwrite_0.psh");
    let source = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
    let vertex = Dx9VertexStage::Texaccum.source("#version 330\n");
    let shader = translate(&source, "#version 330\n", &PixelShaderOptions::default()).unwrap();
    assert_links_under_glslang("the texaccum pass", &vertex, &shader.glsl);
}

/// With `BLAM_TEST_H2EK`: real object lightmap shaders link with their
/// stages, in every specular variant.
#[test]
fn lightmap_stages_link_with_the_kit_shaders() {
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    if glslang_missing() {
        return;
    }
    let directory = std::path::Path::new(&root).join("rasterizer/pixel_shaders_dx9");
    for (pass, stage) in [
        ("lightmap_tex_detail", Dx9VertexStage::Lightmap),
        ("lightmap_tex_env", Dx9VertexStage::LightmapEnv),
        (
            "lightmap_tex_four_change_color",
            Dx9VertexStage::LightmapMark,
        ),
        (
            "lightmap_tex_env_detail",
            Dx9VertexStage::LightmapEnvStencil,
        ),
        (
            "lightmap_tex_detail_blend_specular",
            Dx9VertexStage::LightmapMarkStencil,
        ),
        ("lightmap_honor_guard", Dx9VertexStage::LightmapStencil),
        ("lightmap_env", Dx9VertexStage::LightmapTarget),
    ] {
        let file = directory.join(format!("shaders_shader_passes_lightmap_{pass}_3.psh"));
        let source = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
        let vertex = stage.source("#version 330\n");
        // A variant that does not translate is skipped, but a pass none of
        // whose variants translate would link nothing and pass unseen.
        let mut translated = 0;
        for specular_type in 0..4 {
            let options = PixelShaderOptions {
                cases: std::collections::HashMap::from([(
                    "specular_type".to_owned(),
                    specular_type,
                )]),
                alpha_test: None,
            };
            let Ok(shader) = translate(&source, "#version 330\n", &options) else {
                continue;
            };
            translated += 1;
            let name = format!("{pass} specular {specular_type}");
            assert_links_under_glslang(&name, &vertex, &shader.glsl);
        }
        assert!(translated > 0, "{pass}: no specular variant translated");
    }
}

/// Every stage's source, and the shadow passes' fragments, is a whole
/// program with a `main`; and each goes through the shader dump
/// (`BABOON_SHADER_DUMP`), so a change to how they are built is checked even
/// for the stages no shot draws.
#[test]
fn every_stage_source_has_a_main_and_goes_through_the_shader_dump() {
    use crate::app::model_preview::gl::glsl::record_source;
    for stage in STAGES {
        let source = stage.source("#version 330\n");
        assert!(source.contains("void main"), "{stage:?} has no main");
        record_source(&source);
    }
    for (name, pass) in crate::app::model_preview::load::shadow_passes() {
        assert!(pass.fragment.contains("void main"), "{name:?} has no main");
        record_source(&pass.fragment);
    }
}
