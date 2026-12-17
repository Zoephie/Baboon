//! Halo 2's patchy fog is blam-render's (`render::render_patchy_fog_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    use blam_render::render::render_patchy_fog_halo2::*;
    use blam_render::render::screen_postprocess_halo2::screen_stage;
    use blam_shade::dxbc::Role;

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
