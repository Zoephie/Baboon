//! Kit tests of `blam_render::render::render_lights_halo1::specular`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    use blam_shade::interface::TextureKind as InterfaceTextureKind;
    #[allow(unused_imports)]
    use blam_render::render::render_structure_halo1::CeStructureBuilder;
    #[allow(unused_imports)]
    use blam_sim::render::render_objects_static_lighting_halo1::brightness;
    use blam_render::render::render_lights_halo1::specular::*;

    /// The pixel constants the game sets per surface: brightness ×
    /// specular brightness, zero for a light the scene drops (the control:
    /// the same light with a radius is lit); `c_multiplier` 4 under
    /// `overbright`, else 2; the files by form and by `bump map is specular
    /// mask` (effect 40 flat, 41 bumped, read from the effect table at MCC
    /// `0xC553D8`).
    #[test]
    fn the_specular_constants_follow_the_light_and_the_surface() {
        let white = [1.0; 3];
        assert_eq!(specular_brightness(white, 0.0, 0.5), 0.0, "no radius: dropped");
        assert_eq!(specular_brightness([0.0; 3], 3.0, 0.5), 0.0, "black: dropped");
        let lit = specular_brightness(white, 3.0, 0.5);
        assert!(lit > 0.0 && (lit - brightness(white) * 0.5).abs() < 1e-6, "{lit}");
        assert_eq!(specular_multiplier(true), 4.0);
        assert_eq!(specular_multiplier(false), 2.0);
        assert_eq!(specular_files(false, false), (POINT_VERTEX, BUMPED_PIXEL, POINT_ENTRY));
        assert_eq!(specular_files(true, true), (SPOT_VERTEX, FLAT_PIXEL, SPOT_ENTRY));
        let state = specular_light_state();
        assert!(!state.depth_write);
        assert_eq!(state.write_mask[0] & wgpu::ColorWrites::ALPHA.bits() as u8, 0, "RGB only");
    }

    /// With the CE kit: every form of the pass (point and spot, bumped and
    /// flat) translates its own entry, links and validates in naga; the
    /// point entry binds the attenuation volume at `s1`, the spot entry the
    /// gel cube, and the colour and multiplier registers reach the pixel
    /// stage. The control: the whole file, both entries kept, samples both
    /// declarations of `t1` and is refused.
    #[test]
    fn the_specular_light_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloCe) else {
            eprintln!("the_specular_light_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit");
        for (spot, mask) in [(false, false), (false, true), (true, false), (true, true)] {
            let (vertex, pixel, entry) = specular_files(spot, mask);
            let linked = builder.shaders.pass_entry(vertex, pixel, entry).unwrap_or_else(|why| panic!("{vertex} + {pixel}#{entry}: {why}"));
            for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
                if let Err(why) = naga_check(source, kind) {
                    panic!("{pixel}#{entry}: {why}\n{source}");
                }
            }
            let s1 = linked.interface.textures.iter().find(|t| t.name == "s1").map(|t| t.kind);
            let wanted = if spot { InterfaceTextureKind::Cube } else { InterfaceTextureKind::D3 };
            assert_eq!(s1, Some(wanted), "{pixel}#{entry}: texture 1");
            for name in ["c_specular_brightness", "c_view_perpendicular_color", "c_view_parallel_color", "c_multiplier"] {
                assert!(linked.pixel_shader.register(name).is_some(), "{pixel}#{entry}: {name}");
            }
            eprintln!("NOTE {pixel}#{entry}: block {:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
        }
        let refused = builder.shaders.pass(POINT_VERTEX, BUMPED_PIXEL).map(|_| ()).unwrap_err();
        assert!(refused.contains("t1 holds"), "{refused}");
    }
}

