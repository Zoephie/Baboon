//! Kit tests of Halo 4's screen-space light passes, which read through the
//! viewer's kit harness. The passes are blam-render's
//! (`render::render_lights_halo4::{screen, shadows}`); what each light is,
//! blam-sim's (`objects::object_lights_halo4`).

#[cfg(test)]
mod tests {
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use blam_render::render::render_lights_halo4::screen::light_pixel_stage;
    use blam_shade::hlsl::emit::Stage;
    use blam_sim::objects::object_lights_halo4::{GOBO_SPECULAR, POINT_PHYSICALLY_CORRECT};
    use crate::app::model_preview::load::TagReader;

    /// With the Halo 4 kit: explicit 187's and 204's techniques with and
    /// without the gobo bit translate for wgpu and validate in naga; the gobo
    /// ones bind `gobo_samplerTexture`, in a sampler slot of its own.
    #[test]
    fn halo4_gobo_light_techniques_validate_in_naga() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_gobo_light_techniques_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let reader = TagReader::new(&source);
        for index in [GOBO_SPECULAR, POINT_PHYSICALLY_CORRECT] {
            for technique in [0usize, 1, 4, 5, 8, 9, 12, 13] {
                let (stage, interface) = light_pixel_stage(&mut shaders, &reader, index, technique).unwrap_or_else(|e| panic!("explicit {index} technique {technique}: {e}"));
                let StageSource::Glsl { source: text, .. } = &stage.source else { panic!("a GLSL stage") };
                if let Err(e) = naga_check(text, Stage::Pixel) {
                    panic!("explicit {index} technique {technique}: {e}");
                }
                let gobo = interface.textures.iter().find(|t| t.name == "gobo_samplerTexture");
                eprintln!("NOTE explicit {index} technique {technique}: {} textures, gobo bound {}", interface.textures.len(), gobo.is_some());
                // The translator keeps a branch on a constant argument, so a
                // technique without the bit may still declare the gobo.
                assert!(gobo.is_some() || technique & 1 == 0, "explicit {index} technique {technique} reads no gobo");
                if let Some(gobo) = gobo {
                    let mut others = interface.textures.iter().filter(|t| t.name != "gobo_samplerTexture");
                    assert!(others.all(|t| t.sampler_slot != gobo.sampler_slot), "the gobo shares its sampler slot");
                }
            }
        }
    }

    /// With the Halo 4 kit: explicit 187's and 204's techniques with the
    /// shadow bit (2) translate for wgpu and validate in naga. 187's bind the
    /// map (`ps_shadow_depth_map…`) in the depth's point-clamp sampler slot
    /// and declare the Poisson taps and the light constants the block is
    /// written with (by name: a renamed member would be left at 0), and
    /// differ from their unshadowed twins (`useShadow` passed true, not
    /// false). 204's source ignores `useShadow`: each shadow technique binds
    /// its unshadowed twin's textures and no map (the disagreeing case for
    /// 187's map).
    #[test]
    fn halo4_shadow_light_techniques_bind_the_map() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_shadow_light_techniques_bind_the_map: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let reader = TagReader::new(&source);
        for index in [GOBO_SPECULAR, POINT_PHYSICALLY_CORRECT] {
            for technique in [2usize, 3, 6, 7, 14, 15] {
                let (stage, interface) = light_pixel_stage(&mut shaders, &reader, index, technique).unwrap_or_else(|e| panic!("explicit {index} technique {technique}: {e}"));
                let StageSource::Glsl { source: text, .. } = &stage.source else { panic!("a GLSL stage") };
                if let Err(e) = naga_check(text, Stage::Pixel) {
                    panic!("explicit {index} technique {technique}: {e}");
                }
                let names: Vec<&str> = interface.textures.iter().map(|t| t.name.as_str()).collect();
                eprintln!("NOTE explicit {index} technique {technique}: textures {names:?}");
                if index == POINT_PHYSICALLY_CORRECT {
                    // `PointPhysicallyCorrect.fx`'s `default_ps` takes
                    // `useShadow` and never reads it (no `shadows.fxh`): its
                    // shadow techniques are its unshadowed ones, so the map
                    // is drawn (`RenderSpotlight` does not ask the shader)
                    // and never sampled. A map bound here would mean the
                    // translation is not the source's.
                    assert!(!names.iter().any(|n| n.starts_with("ps_shadow_depth_map")), "explicit {index} technique {technique} binds a map its source never reads");
                    let (_, plain_interface) = light_pixel_stage(&mut shaders, &reader, index, technique & !2).unwrap_or_else(|e| panic!("explicit {index} technique {}: {e}", technique & !2));
                    let plain_names: Vec<&str> = plain_interface.textures.iter().map(|t| t.name.as_str()).collect();
                    assert_eq!(plain_names, names, "explicit {index}: technique {technique} binds other textures than its unshadowed twin");
                    continue;
                }
                // The translator keeps a branch on a constant argument (as
                // `halo4_gobo_light_techniques_validate_in_naga` says of the
                // gobo), so 187's unshadowed twin declares the map too (its
                // light binds white there: depth 1, lit, and never read with
                // `useShadow` false). The twin is still another technique:
                // its stage passes `useShadow` false where this one passes
                // true, so the two texts differ. The disagreeing case for the
                // map itself is 204 above, which binds none.
                let (plain_stage, _) = light_pixel_stage(&mut shaders, &reader, index, technique & !2).unwrap_or_else(|e| panic!("explicit {index} technique {}: {e}", technique & !2));
                let StageSource::Glsl { source: plain_text, .. } = &plain_stage.source else { panic!("a GLSL stage") };
                assert_ne!(plain_text, text, "explicit {index}: technique {technique} translates as its unshadowed twin {}", technique & !2);
                let map = interface.textures.iter().find(|t| t.name.starts_with("ps_shadow_depth_map")).unwrap_or_else(|| panic!("explicit {index} technique {technique} binds no shadow map"));
                if let Some(depth) = interface.textures.iter().find(|t| t.name == "depth_samplerTexture") {
                    assert_eq!(map.sampler_slot, depth.sampler_slot, "the map shares the depth's point-clamp slot");
                }
                let block = interface.block.as_ref().expect("a uniform block");
                for member in ["ps_midgraph_poisson_shadow_taps", "ps_screen_space_light_constants"] {
                    assert!(block.members.iter().any(|m| m.name == member), "explicit {index} technique {technique}: no {member}");
                }
            }
        }
    }
}
