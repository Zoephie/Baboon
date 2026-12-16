//! Halo 2's patchy fog is blam-render's (`render::render_patchy_fog_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    #![allow(unused_imports)]
    use blam_render::render::render_patchy_fog_halo2::*;
    use std::sync::{Arc, Mutex, PoisonError};
    use blam_sim::render::render_patchy_fog_halo2::{Frame, PatchyFogDefinition, PatchyFogLayers, PatchyFogState, PatchyFogView};
    use blam_sim::scenario::scenario_fog_halo2::PatchyFog;
    use blam_render::render::render_structure_halo2::bitmap_texture;
    use blam_render::render::views::render_player_view_halo2::Z_TARGET;
    use blam_render::render::views::render_player_view_halo2::fog_blend;
    use blam_render::render::screen_postprocess_halo2::H2ScreenStage;
    use blam_render::render::screen_postprocess_halo2::LINEAR_CLAMP;
    use blam_render::render::screen_postprocess_halo2::ScreenCoord;
    use blam_render::render::screen_postprocess_halo2::ScreenVertex;
    use blam_render::rasterizer::rasterizer_vertex_definitions::screen_quad_layout;
    use blam_render::render::screen_postprocess_halo2::screen_stage;
    use blam_render::render::screen_postprocess_halo2::screen_state;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer_states::BlendKey;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::DrawContext;
    use blam_render::render_methods::render_method_submit::EntryName;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_render::render::render_stages::TargetRef;
    use blam_shade::dxbc::{Library, Role};
    use blam_tags::tag_file_backends::TagSource;
    use blam_sim::camera::flying_camera::FlyingCamera;

    /// Every patchy role translates from the user's kit, re-binds, and
    /// validates in naga; the layer passes bind four textures and the
    /// composites two (`t0`, `t2`).
    #[test]
    fn kit_patchy_roles_bind_and_validate() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_patchy_roles_bind_and_validate: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = blam_shade::dxbc::scan::cached(&root);
        let mut failures = Vec::new();
        for (role, _) in PATCHY_PASSES {
            match screen_stage(&library, role) {
                Ok(stage) => {
                    let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Wgsl(text) = &stage.fragment.source else { unreachable!() };
                    let module = naga::front::wgsl::parse_str(text).map_err(|error| error.emit_to_string(text));
                    let checked = module.and_then(|module| {
                        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).map(|_| ()).map_err(|error| format!("{error:?}"))
                    });
                    eprintln!("NOTE {}: slots {:?}, {} rows", role.name(), stage.texture_slots, stage.rows);
                    let expected = if matches!(role, Role::FogPatchyLayersUnion | Role::FogPatchyLayersSeparate) { 4 } else { 2 };
                    if stage.texture_slots.len() != expected {
                        failures.push(format!("{}: {} textures", role.name(), stage.texture_slots.len()));
                    }
                    if let Err(why) = checked {
                        failures.push(format!("{}: {why}", role.name()));
                    }
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
