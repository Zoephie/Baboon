//! Tests of `blam_render::render_methods::render_method_submit_halo1::water` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_in_any;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::render::pass_animation_dx9::PassAnimation;
#[allow(unused_imports)]
use blam_sim::render::render_blend_dx9::Dx9Blend;
#[allow(unused_imports)]
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
#[allow(unused_imports)]
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
#[allow(unused_imports)]
use blam_sim::render_methods::render_state_dx9::Dx9Compare;
#[allow(unused_imports)]
use blam_sim::render_methods::render_state_dx9::Dx9Cull;
#[allow(unused_imports)]
use blam_sim::render_methods::render_state_dx9::Dx9Depth;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawTexture;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_dx9::PASS_GLSL_VERSION;
#[allow(unused_imports)]
use blam_render::rasterizer::dx9::compile_vertex_shaders::Dx9VertexStage;
#[allow(unused_imports)]
use blam_sim::render::render_blend_halo1::FramebufferBlend;
#[allow(unused_imports)]
use blam_sim::math::random_math::high16_times_inverse_65535;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;
#[allow(unused_imports)]
use blam_shade::translate::translate_halo1::{TranslatedFxShader, translate_fx};
#[allow(unused_imports)]
use blam_tags::bitmap::SamplerKind;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_halo1::base::*;
#[allow(unused_imports)]
use blam_sim::math::periodic_functions_halo1::*;
#[allow(unused_imports)]
use blam_sim::render::pass_animation_halo1::*;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_halo1::model::*;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_halo1::transparent::*;
#[allow(unused_imports)]
use blam_sim::render::pass_animation_halo1::*;
#[allow(unused_imports)]
use blam_sim::render::render_water_halo1::water_ripple_registers;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit_halo1::camo::*;
#[allow(unused_imports)]
use blam_sim::render::pass_animation_halo1::nonzero;
#[allow(unused_imports)]
use blam_tags::TagStruct;

use blam_sim::render::render_water_halo1::*;
#[allow(unused_imports)]
use blam_sim::render::render_water_halo1::*;
use crate::app::export::load_referenced_tag_from_source;
use blam_sim::render_methods::render_state_dx9::Dx9Address;
use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
use blam_tags::game::GameId;
use std::sync::Arc;

const B30_WATER: &str = "levels\\b30\\shaders\\water";

/// A `width` × `height` white map, as a ripple map's size is all the pass reads of it.
fn map(width: usize, height: usize) -> Arc<Image> {
    Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
        rgba: Arc::new(vec![255; width * height * 4].into()),
        width,
        height,
        repeat_x: true,
        repeat_y: true,
        scale: [1.0, 1.0],
    }))
}

/// With `BLAM_TEST_HCEEK`: b30's water's passes, its maps all bound (the
/// ripple map 256², as `waves bump` is).
fn b30_water_passes() -> Option<Vec<Dx9DrawPass>> {
    let root = kit_root(GameId::HaloCe)?;
    let source = kit_source_at(root, GameId::HaloCe);
    let tag = load_referenced_tag_from_source(&source, B30_WATER, "shader_transparent_water", *b"swat").expect("b30's water loads");
    let passes = ce_transparent_passes(
        &crate::app::model_preview::load::TagReader::new(&source),
        tag.root(),
        *b"swat",
        &mut |path, kind| match kind {
            SamplerKind::Cube => Some(Arc::new(Image::cube_of(1, std::array::from_fn(|_| vec![0; 4])))),
            SamplerKind::Volume => None,
            SamplerKind::Texture2D if path.ends_with("waves bump") => Some(map(256, 256)),
            SamplerKind::Texture2D => Some(map(1, 1)),
        },
        &mut CeTranslated::default(),
        &mut Vec::new(),
    )
    .expect("b30's water resolves");
    Some(passes)
}

/// b30's water (`base map alpha modulates reflection` only): the opacity
/// pass then the reflection. The splotch fix: the base map (`water mask`, a
/// dark blot in a white field) is clamped as `rasterizer_water_draw` binds
/// it, where a wrapped map repeated the blot over the open sea. The ripple
/// map is wrapped, and the reflection reads the ripples, not a flat normal
/// (the control: its fragment no longer samples `s0` directly).
#[test]
fn b30_water_clamps_its_mask_and_reads_its_ripples() {
    let Some(passes) = b30_water_passes() else { return };
    assert_eq!(passes.len(), 2, "opacity, reflection");
    let (opacity, reflection) = (&passes[0], &passes[1]);
    let slot = |pass: &Dx9DrawPass, slot: u32| pass.textures.iter().find(|t| t.slot == slot).cloned().expect("bound");
    assert_eq!(slot(opacity, 0).address, Some([Dx9Address::Clamp; 3]), "the mask is clamped");
    assert_eq!(slot(reflection, 0).address, Some([Dx9Address::Wrap; 3]), "the ripple map is wrapped");
    assert!(reflection.fragment.contains("ce_water_bump("), "{}", reflection.fragment.to_string());
    assert!(!reflection.fragment.contains("texture(s0,"));
    assert!(opacity.own_animation.is_none() && reflection.own_animation.is_some());
}

/// The reflection's ripple registers and scroll move with the clock (b30:
/// velocity 0.03 at 270°, ripples 0.02–0.05 a second) and hold still
/// without it; the levels, weights and fade do not move.
#[test]
fn b30_ripples_move_over_time() {
    let Some(passes) = b30_water_passes() else { return };
    let reflection = &passes[1];
    let animation = reflection.own_animation.as_ref().expect("animated");
    let outputs = [0.0; 4];
    let at = |time: f32| -> Vec<[f32; 4]> {
        (RIPPLE_FIRST_REGISTER..RIPPLE_FIRST_REGISTER + RIPPLE_REGISTERS)
            .map(|register| {
                let mut value = [0.0; 4];
                animation.constant(register, &mut value, time, &[[0.0; 3]; 4], &outputs);
                value
            })
            .collect()
    };
    let rows = |time: f32| {
        let mut rows = reflection.texture_rows;
        animation.apply_rows(&mut rows, time, &outputs);
        rows
    };
    assert_eq!(at(3.0), at(3.0), "one moment, one value");
    let (early, late) = (at(0.0), at(10.0));
    for k in 0..4 {
        assert_ne!(early[k], late[k], "ripple {k} moves");
        assert_eq!(early[k][0], late[k][0], "ripple {k}'s repeats hold");
    }
    assert_eq!(early[4], late[4], "weights and levels hold");
    assert!(early[4].iter().zip([0.5, 0.5, 0.5, 4.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", early[4]);
    assert_eq!(early[5][2], 256.0, "the ripple map's size");
    assert!((early[5][1] + 0.6).abs() < 1e-6, "−detail bias");
    assert_eq!(early[0][3], 3.0, "ripple 0 is capped at the last level");
    assert!(early[1][3] > 100.0, "the other stages are not");
    let (r0, r10) = (rows(0.0), rows(10.0));
    assert_eq!(r0[2][..2], [50.0, 50.0], "ripple scale");
    // 270°: the scroll runs along −v at 0.03 a second.
    assert!(r10[2][2].abs() < 1e-5 && (r10[2][3] + 0.3).abs() < 1e-4, "{:?}", r10[2]);
}

/// The convolution's weights as `sub_622740` works them out, a pair both 0
/// taking its second as 1, and a missing ripple repeating once.
#[test]
fn contributions_weigh_as_the_game_does() {
    let mut water = CeWaterRipples {
        ripples: [CeRipple::MISSING; 4],
        scale: 1.0,
        angle: 0.0,
        velocity: 0.0,
        levels: 1,
        fade: 0.0,
        detail_bias: 0.0,
        ripple_size: 64.0,
    };
    water.ripples[0].contribution = 0.25;
    water.ripples[1].contribution = 0.75;
    water.ripples[2].contribution = 1.0;
    water.ripples[3].contribution = 1.0;
    // c2.a = (c₀ + c₁) / (c₀ + c₁ + c₂ + c₃) (`sub_622740` 0x622EF9–0x622F08).
    assert_eq!(water.constant(6, 0.0), Some([0.25, 0.5, 1.0 / 3.0, 1.0]));
    assert_eq!(water.constant(7, 0.0), Some([0.0, 0.0, 64.0, 1.0]), "fade, −bias, map size, levels");
    assert_eq!(water.constant(2, 0.0), Some([1.0, 0.0, 0.0, 0.0]), "one level: ripple 0 capped at 0");
    assert_eq!(water.constant(8, 0.0), None);
    assert_eq!(water.constant(1, 0.0), None);
    assert_eq!(water.constants().len(), RIPPLE_REGISTERS as usize);
}

/// The fragment surgery: one `texture(s0,` becomes the bump, the ripple
/// code after the uniforms; a text sampling s0 twice is refused.
#[test]
fn the_reflection_reads_the_bump_in_place_of_s0() {
    let text = "#version 330\nuniform sampler2D s0;\nfloat saturate(float x) { return x; }\nvoid f() { vec3 t0 = texture(s0, Tex0.xy).rgb; }\n";
    let out = with_ripples(text).unwrap();
    assert!(out.starts_with("#version 330\nuniform sampler2D s0;\nuniform vec4 c2;"), "{out}");
    assert!(out.contains("vec3 t0 = ce_water_bump( Tex0.xy).rgb;"));
    assert!(with_ripples(&text.replace("void f()", "vec4 g() { return texture(s0, v); }\nvoid f()")).is_err());
    assert!(with_ripples(&text.replace("float saturate", "float other")).is_err(), "no helpers to go before");
}

/// With `BLAM_TEST_HCEEK`: the reflection with its ripples is a wgpu pass:
/// its pixel stage links with the `Bumped` object stage and naga takes it.
#[test]
fn the_rippled_reflection_links_for_wgpu() {
    use blam_render::rasterizer::rasterizer_shader_definitions_halo1::PIXEL_VARYINGS;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo1::link_halo1 as link;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo1::object_vertex_stage;
    use blam_shade::hlsl::emit::Stage;
    use blam_shade::hlsl::naga_check::naga_check;
    let Some(passes) = b30_water_passes() else { return };
    let reflection = &passes[1];
    let (pixel, interface) = blam_shade::translate::wgpu_pixel_stage(&reflection.fragment, &PIXEL_VARYINGS).expect("a wgpu pixel stage");
    let vertex = object_vertex_stage(Dx9VertexStage::Bumped).expect("the bumped stage");
    let linked = link(&vertex, &pixel, &interface).expect("the pass links");
    for name in ["c2", "c7", "u_view_size"] {
        assert!(linked.block.members.iter().any(|member| member.name == name), "{name} in the block");
    }
    naga_check(&linked.pixel, Stage::Pixel).unwrap_or_else(|why| panic!("{why}\n{}", linked.pixel));
    naga_check(&linked.vertex, Stage::Vertex).unwrap_or_else(|why| panic!("{why}"));
}
