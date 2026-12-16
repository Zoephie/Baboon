//! Kit tests of `blam_render::effects::decals_halo1`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
    #[allow(unused_imports)]
    use blam_render::render::render_structure_halo1::CeStructureBuilder;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo1::materials::put_register;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalMesh;
    use blam_render::effects::decals_halo1::*;

    /// The blend table, read from the image: each function's factors and
    /// operation, RGBA written for the two multiplies only.
    #[test]
    fn blends_follow_the_framebuffer_table() {
        let (multiply, mask) = decal_blend(1);
        assert_eq!((multiply.color.src_factor, multiply.color.dst_factor), (wgpu::BlendFactor::Dst, wgpu::BlendFactor::Zero));
        assert_eq!(mask, wgpu::ColorWrites::ALL.bits() as u8);
        let (double, _) = decal_blend(2);
        assert_eq!(double.color.dst_factor, wgpu::BlendFactor::Src);
        let (subtract, mask) = decal_blend(4);
        assert_eq!(subtract.color.operation, wgpu::BlendOperation::ReverseSubtract);
        assert_eq!(mask & wgpu::ColorWrites::ALPHA.bits() as u8, 0, "RGB only");
        assert_eq!(decal_blend(6).0.color.operation, wgpu::BlendOperation::Max);
        assert_eq!(decal_blend(7).0.color.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
        // Must disagree: alpha blend is not add.
        assert_ne!(decal_blend(0).0, decal_blend(3).0);
    }

    /// The branch selector and alpha reference of `set_decal_shader`.
    #[test]
    fn constants_follow_set_decal_shader() {
        assert_eq!(decal_branch(0), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(decal_branch(5), decal_branch(1));
        assert_eq!(decal_branch(6), decal_branch(3));
        assert_eq!(decal_branch(7), [0.0; 4]);
        assert!((decal_alpha_reference(3, 0.0) - (127.0 / 255.0 + 0.001)).abs() < 1e-6);
        assert_eq!(decal_alpha_reference(0, 1.0), 0.001);
        assert_eq!(decal_alpha_reference(0, 0.5), 0.0);
        assert_eq!((decal_entry(2), decal_entry(3), decal_entry(0), decal_entry(1), decal_entry(4)), (DECAL_EARLY, DECAL_EARLY, DECAL_LATE, DECAL_LATE, DECAL_WATER));
        let state = decal_state(3);
        assert!(!state.depth_write && state.bias != DepthBiasKey::NONE);
        assert_eq!(state.cull, CullKey::FRONT, "culled CCW as the game does: wgpu's front under the y turn");
        assert_eq!(state.cull, blam_render::render::render_structure_halo1::fog_pass_state().cull, "decals cull as the structure's passes");
    }

    /// 36-byte records: position, the `(a, r, g, b)` colour as RGBA, uv.
    #[test]
    fn decal_records_carry_rgba() {
        use blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalVertex;
        use blam_tags_definitions::runtime::TagReference;
        let mesh = Halo1DecalMesh {
            runtime_decal: 0,
            scenario_decal: 0,
            definition: TagReference { group: Some(u32::from_be_bytes(*b"deca")), path: "d".to_owned() },
            bsp: 0,
            cluster: 2,
            layer: 0,
            blend_function: 1,
            map: None,
            sequence: 0,
            bitmap_index: 0,
            color: [255, 51, 102, 0],
            vertices: vec![Halo1DecalVertex { position: [1.0, 2.0, 3.0], texcoord: [0.5, 0.25] }],
            indices: vec![0, 0, 0],
            triangle_planes: vec![[0.0, 0.0, 1.0, 0.0]],
            against_polygon: 0,
            wrapped_polygons: 0,
            radius: 1.0,
            intensity: 255,
            lifetime: 0.0,
            decay: 0.0,
            pages: 0,
            cache_id: None,
            locked: true,
        };
        let bytes = decal_vertices(&mesh);
        assert_eq!(bytes.len(), DECAL_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(12), float(16), float(24), float(28)), (1.0, 0.2, 0.4, 1.0, 0.5));
        let layout = decal_layout();
        let end: u32 = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, layout.stride);
    }

    /// With the CE kit: the decal pair translates, links and validates in
    /// naga, and its block holds the pixel registers the constants go to.
    #[test]
    fn the_decal_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloCe) else {
            eprintln!("the_decal_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit");
        let linked = builder.shaders.pass(DECAL_VERTEX, DECAL_PIXEL).expect("the decal pair links");
        for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
            if let Err(why) = naga_check(source, kind) {
                panic!("{why}\n{source}");
            }
        }
        let mut block = vec![0u8; linked.block.size as usize];
        put_register(&mut block, &linked.block, 0, [1.0, 2.0, 3.0, 4.0]);
        assert!(block.iter().any(|&b| b != 0), "c0 lands in the block");
        eprintln!("NOTE decal block: {:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
    }
}

