use super::*;

/// The Didact's whole suit glowed and the Chief turned to chrome while
/// `control_map_spglrf` missed `control_map_SpGlRfTexture` and the white
/// placeholder stood in for it.
#[test]
fn a_parameter_finds_its_sampler_whatever_the_source_spells_it() {
    let wanted = vec![
        ("color_mapTexture".to_owned(), TextureKind::Flat),
        ("control_map_SpGlRfTexture".to_owned(), TextureKind::Flat),
        ("reflection_mapTexture".to_owned(), TextureKind::Cube),
    ];
    assert_eq!(
        texture_uniform(&wanted, "control_map_spglrf").map(|(name, _)| name),
        Some("control_map_SpGlRfTexture")
    );
    assert_eq!(
        texture_uniform(&wanted, "reflection_map").map(|(_, kind)| *kind),
        Some(TextureKind::Cube)
    );
    assert_eq!(
        texture_uniform(&wanted, "control_map"),
        None,
        "a prefix is not a match"
    );
}

#[test]
fn blend_modes_take_the_preview_states_their_names_describe() {
    use blam_tags::material::MaterialAlphaBlendMode as Mode;
    assert_eq!(h4_blend(Mode::Opaque), Gen3Blend::Opaque);
    assert_eq!(
        h4_blend(Mode::OpaqueAlphaBlend),
        Gen3Blend::Opaque,
        "opaque_alpha_blend counts as opaque"
    );
    assert_eq!(h4_blend(Mode::AlphaBlend), Gen3Blend::AlphaBlend);
    assert_eq!(h4_blend(Mode::AlphaBlendMax), Gen3Blend::AlphaBlend);
    assert_eq!(
        h4_blend(Mode::AlphaBlendAdditiveTransparent),
        Gen3Blend::Additive,
        "alpha_blend_additive_transparent"
    );
    assert_eq!(h4_blend(Mode::AddSrcTimesSrcAlpha), Gen3Blend::AddSrcTimesSrcAlpha);
    assert_eq!(h4_blend(Mode::InvAlphaBlend), Gen3Blend::InvAlphaBlend);
}

/// The effect shaders' `BLEND_MODE_<mode>` defines are the engine enum's
/// options by name and index, as `vs_alpha_blend_mode` sends them.
#[test]
fn every_blend_mode_is_defined_by_its_name_and_index() {
    use blam_tags::SchemaEnum;
    use blam_tags::material::MaterialAlphaBlendMode as Mode;
    assert_eq!(H4_DEFINES.len(), 1 + Mode::variants().len());
    assert_eq!(H4_DEFINES[0], ("DX_VERSION", "11"));
    for &mode in Mode::variants() {
        let name = format!("BLEND_MODE_{}", mode.schema_name());
        let index = (mode as u8).to_string();
        assert!(
            H4_DEFINES.iter().any(|&(define, value)| define == name && value == index),
            "{name} = {index}"
        );
    }
    assert!(H4_DEFINES.iter().any(|&(define, value)| define == "BLEND_MODE_alpha_blend_additive_transparent" && value == "24"));
}

/// ZAN-FOAM: `ca_zan_water_foam_01`'s colour maps set `bitmap min mipmap`
/// 3 (flag 0x80), clamp in v and filter mode 4. The game samples them with
/// `MaxLOD` 3 and anisotropy 4 (the `level of smallest mipmap to use`
/// goes to `MaxLOD`: tag_test 0x14087FAD0 → sapien 0x140C269C0 →
/// 0x140C96E60). The control, `ca_zan_water_foam_03`, sets no mip range:
/// both ends open.
#[test]
fn h2amp_foam_colour_maps_take_their_mip_range_as_lod_clamps() {
    use crate::app::model_preview::load::TagReader;
    use crate::app::model_preview::materials::ResolveCaches;
    use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
    let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo2Amp) else { return };
    let reader = TagReader::new(&source);
    let mut caches = ResolveCaches::default();
    let mut samplers = |path: &str| -> Vec<(String, Sampler, u8)> {
        let tag = reader.load(path, "material", *b"mat ").expect("the material reads");
        let material = blam_tags::material::Material::from_tag(&tag);
        let shader = reader.load(&material.shader, "material_shader", *b"mats").expect("the material shader reads");
        let shader = blam_tags::material::MaterialShader::from_tag(&shader);
        let baked = bake_material(&reader, &material, &shader, &mut caches);
        baked.textures.iter().filter(|t| t.parameter.starts_with("color_map") || t.parameter == "normal_map").map(|t| (t.parameter.clone(), h4_sampler(t), t.mip_bias_mode)).collect()
    };
    let foam_01 = samplers("levels\\sway\\ca_zanzibar\\materials\\ca_zan_water_foam_01");
    let foam_03 = samplers("levels\\sway\\ca_zanzibar\\materials\\ca_zan_water_foam_03");
    println!("foam_01 {foam_01:?}\nfoam_03 {foam_03:?}");
    let color_map = |list: &[(String, Sampler, u8)]| list.iter().find(|(name, _, _)| name == "color_map").map(|(_, s, _)| *s).expect("a color_map");
    let ours = color_map(&foam_01);
    assert_eq!(ours.mips, [None, Some(3)], "foam_01's color_map: MaxLOD 3");
    assert_eq!(ours.address, [BitmapAddressMode::Wrap, BitmapAddressMode::Clamp]);
    assert_eq!(ours.filter, BitmapFilterMode::Anisotropic4Expensive, "filter mode 4 is 4× anisotropic");
    assert!(foam_01.iter().filter(|(name, _, _)| name.starts_with("color_map")).all(|(_, s, _)| s.mips == [None, Some(3)]), "color_map2 sets the same range");
    // The LOD bias (`2 − 0.25 × mode`): sharpen mode 12 under flag 0x20 is
    // −1; the control, the normal map without the flag, keeps mode 8 (none).
    let bias = |list: &[(String, Sampler, u8)], name: &str| list.iter().find(|(known, _, _)| known == name).map(|(_, _, mode)| crate::app::model_preview::common::image::LodBias { mode: *mode, by_height: false }.at(0)).expect("the texture");
    assert_eq!(bias(&foam_01, "color_map"), -1.0, "foam_01's color_map sharpens");
    assert_eq!(bias(&foam_01, "normal_map"), 0.0, "control: the normal map sets no sharpen mode");
    assert_eq!(color_map(&foam_03).mips, [None, None], "control: foam_03 sets no range");
}
