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
