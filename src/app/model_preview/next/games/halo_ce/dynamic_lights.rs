//! Kit tests of `blam_render::render::render_lights_halo1`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::render::render_structure_halo1::CeStructureBuilder;
    use blam_render::render::render_lights_halo1::*;

    /// With the CE kit: the diffuse light pair (`environment_diffuse_light.vsh`
    /// and `env_diffuse_lights.psh`) translates, links and validates in naga.
    /// The psh multiplies a `float3` by a `float4` inside `saturate`
    /// (`saturate((t1.rgb) * (t2))`), which HLSL cuts down and GLSL refuses:
    /// stretch 5's level frames failed every pipeline on it.
    #[test]
    fn the_diffuse_light_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloCe) else {
            eprintln!("the_diffuse_light_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit");
        let linked = builder.shaders.pass(DIFFUSE_LIGHT_VERTEX, DIFFUSE_LIGHT_PIXEL).expect("the diffuse light pair links");
        for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
            if let Err(why) = naga_check(source, kind) {
                panic!("{why}\n{source}");
            }
        }
        let registers: Vec<_> = ["c0", "c1"].into_iter().filter(|name| linked.pixel_shader.register(name).is_some()).collect();
        eprintln!("NOTE diffuse light block: {:?}; pixel registers {registers:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
        assert_eq!(registers.len(), 2, "the light's colour and the material colour reach the pixel stage");
    }
}

