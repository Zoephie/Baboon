use super::*;
use blam_render::harness::glslang::assert_links_under_glslang;
use blam_render::harness::glslang::glslang_missing;
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;
use blam_shade::translate::translate_halo2::{PixelShaderOptions, translate};

/// Every stage whose source the preview holds, from the one list that
/// cannot miss a new one ([`Dx9VertexStage::PLAIN`]).
const STAGES: [Dx9VertexStage; 47] = Dx9VertexStage::PLAIN;

/// The list is every plain stage once: a new variant must be listed (or
/// named as carrying its own source) before the crate builds, so it is
/// never left out of the link tests below (WP14b-23).
#[test]
fn the_plain_stage_list_has_each_stage_once() {
    let distinct: std::collections::HashSet<_> = STAGES.iter().collect();
    assert_eq!(distinct.len(), STAGES.len());
    assert!(STAGES.iter().all(|stage| stage.is_plain()));
}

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
    use blam_render::rasterizer::rasterizer_shader_include::record_source;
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

/// `water_pool`'s fresnel lookup is the kit vertex shader's `oT3.xy =
/// normalize(c7 − position).xy·½ + ½`: looking straight down reads the
/// map's middle (alpha 0 in `scenarios\bitmaps\water\fresnel`: all
/// refraction), across the water its edge (the reflection). The control:
/// the old `(½, eye.z·½ + ½)` put a glancing view at the middle, all
/// refraction, so the pool was invisible from the side (coagulation).
#[test]
fn the_water_pool_fresnel_reads_the_eye_vector_horizontally() {
    let source = Dx9VertexStage::Water.source("#version 330\n");
    assert!(source.contains("v_tc3.xy = normalize(to_eye).xy * 0.5 + 0.5;"), "{source}");
    assert!(!source.contains("normalize(to_eye).z * 0.5"));
    let read = |eye: [f32; 3]| {
        let length = (eye[0] * eye[0] + eye[1] * eye[1] + eye[2] * eye[2]).sqrt();
        [eye[0] / length * 0.5 + 0.5, eye[1] / length * 0.5 + 0.5]
    };
    let down = read([0.0, 0.0, 1.0]);
    let across = read([1.0, 0.0, 0.05]);
    assert_eq!(down, [0.5, 0.5]);
    assert!(across[0] > 0.99 && (across[1] - 0.5).abs() < 1e-6);
}
