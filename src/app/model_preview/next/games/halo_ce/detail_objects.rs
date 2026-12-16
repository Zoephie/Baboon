//! Kit tests of `blam_render::structures::structure_detail_objects_halo1::level`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::render::render_structure_halo1::CeStructureBuilder;
    use blam_render::structures::structure_detail_objects_halo1::level::*;

    /// Six vertices an instance, the data's x frame, y type, z corner in
    /// 0, 1, 2, 0, 2, 3 order (×255.01 in the shader gives back the
    /// integers by truncation).
    #[test]
    fn instances_are_six_corners() {
        let mut bytes = Vec::new();
        detail_vertices([1.0, 2.0, 3.0], [255, 0, 51], 7, 2, &mut bytes);
        assert_eq!(bytes.len(), 6 * DETAIL_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let corner = |v: usize| (float(v * DETAIL_STRIDE as usize + 36) * 255.01) as u32;
        assert_eq!((0..6).map(corner).collect::<Vec<_>>(), [0, 1, 2, 0, 2, 3]);
        assert_eq!((float(28) * 255.01) as u32, 7);
        assert_eq!((float(32) * 255.01) as u32, 2);
        assert!((float(20) - 0.2).abs() < 1e-6);
        let state = detail_state();
        assert_eq!(state.cull, CullKey::NONE);
        assert!(!state.depth_write);
    }

    /// With the CE kit: both detail-object vertex stages translate and link
    /// with the translated `eff_normal_tint_alpha_blend.psh` (its `void
    /// main` form) and validate in naga.
    #[test]
    fn the_detail_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloCe) else {
            eprintln!("the_detail_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit");
        for file in ["detail_object_type0.vsh", "detail_object_type1.vsh"] {
            let linked = builder.shaders.pass_writing(file, DETAIL_PIXEL).unwrap_or_else(|why| panic!("{file}: {why}"));
            for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
                if let Err(why) = naga_check(source, kind) {
                    panic!("{file}: {why}\n{source}");
                }
            }
            assert!(linked.block.members.iter().any(|m| m.name == "c" && m.count >= REGISTERS), "{file}: the register array");
        }
    }
}

