//! Reading a Halo 2 shader template's passes is the engine's
//! (`render_methods::render_method_definitions_halo2::passes`); its kit
//! tests read through the preview's kit harness.

pub(in crate::app::model_preview) use blam_sim::render_methods::render_method_definitions_halo2::passes::*;

#[cfg(test)]
mod kit_tests {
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
