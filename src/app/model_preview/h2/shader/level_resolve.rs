//! Halo 2's level shader resolve is the engine's: the description half blam-sim's (render::render_primitive_halo2), the resolver blam-render's (render::render_structure_halo2); its kit tests stay here.

#[cfg(test)]
mod tests {
    use blam_render::render::render_structure_halo2::*;
    use blam_sim::render::render_primitive_halo2::{H2LevelUse, H2LightmapMode};
    #[allow(unused_imports)]
    use std::fmt::Write as _;
    #[allow(unused_imports)]
    use blam_sim::render::render_layers_dx9::Dx9Layer;
    #[allow(unused_imports)]
    use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
    #[allow(unused_imports)]
    use blam_sim::bitmaps::bitmap_images::Image;
    #[allow(unused_imports)]
    use blam_shade::translate::translate_halo2::{PixelShaderOptions, translate};

    /// F16 H2-MAT, the kit: 05b's `cliff_walls` (lightmap specular
    /// brightness 0.1) and `rock_a` (0) put their own brightness in the
    /// per-pixel lightmap pass's `c1.a` (`lightmap_tex_detail`'s `#const
    /// C1.a= $lightmap_specular_brightness`); the control, `temple_stone`
    /// (1, same template), reads 1 as before.
    #[test]
    fn kit_lightmap_passes_read_their_shaders_specular_brightness() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_lightmap_passes_read_their_shaders_specular_brightness: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        for (shader, brightness) in [
            ("scenarios\\shaders\\solo\\deltatemple\\cliff_walls", 0.1f32),
            ("scenarios\\shaders\\solo\\deltatemple\\rock_a", 0.0),
            ("scenarios\\shaders\\solo\\deltatemple\\temple_stone", 1.0),
        ] {
            let resolved = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            let pass = resolved.passes.iter().find(|p| p.layer == Dx9Layer::Lightmap).unwrap_or_else(|| panic!("{shader}: no lightmap pass ({:?})", resolved.notes));
            let c1 = pass.pass.constants.iter().find(|(register, _)| *register == 1).unwrap_or_else(|| panic!("{shader}: no c1")).1;
            assert!((c1[3] - brightness).abs() < 1e-6, "{shader}: c1.a {} is not the shader's lightmap specular brightness {brightness}", c1[3]);
        }
    }

    /// F16 H2-MAT: a PRT pass's level stage reads the cluster and weights
    /// from the level vertex's world-lightmap slots (the GL stage's own
    /// inputs gone); the control: any other vertex shader has none.
    /// The kit, level path: coagulation's cave pool (`coag_water_pool`,
    /// water_pool_cube, its template's `bump_map` flagged `index`) resolves
    /// its transparent pass with a 17-image bump flipbook on stage 0 whose
    /// image moves with the time and holds at one time; `temple_stone` (no
    /// `bitmap index` authored) has none (the control). `index_frame`
    /// steps: 0 below 1, the floor of the value modulo the count.
    #[test]
    fn kit_level_flipbooks_follow_the_bitmap_index() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        assert_eq!((index_frame(0.5, 17), index_frame(1.0, 17), index_frame(16.6, 17), index_frame(17.0, 17), index_frame(f32::NAN, 17)), (0, 1, 16, 0, 0));
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_level_flipbooks_follow_the_bitmap_index: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let pool = resolver.shader("scenarios\\shaders\\multi\\halo\\coagulation\\coag_water_pool", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let flipbook = pool.passes.iter().flat_map(|p| &p.flipbooks).next().unwrap_or_else(|| panic!("no flipbook ({:?})", pool.notes));
        assert_eq!(flipbook.slot, 0);
        assert_eq!(flipbook.frames.len(), 17);
        let count = flipbook.frames.len();
        let frames: Vec<usize> = (0..8).map(|k| flipbook.animation.frame_at(k as f32 * 0.06, count)).collect();
        eprintln!("NOTE coag_water_pool frames {frames:?}");
        assert!(frames.windows(2).any(|w| w[0] != w[1]), "{frames:?}");
        assert_eq!(flipbook.animation.frame_at(0.2, count), flipbook.animation.frame_at(0.2, count));
        let stone = resolver.shader("scenarios\\shaders\\solo\\deltatemple\\temple_stone", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!stone.passes.is_empty() && stone.passes.iter().all(|p| p.flipbooks.is_empty()));
    }

    /// F16 H2-ZANZ, the kit: zanzibar's beach (`tex_bump_detail_blend`)
    /// authors `bitmap scale x/y` 0.04 on `base_map`, whose template
    /// parameter sets no `bitmap animation flags`, so the compiler never
    /// applies it (`passes::template_takes_animation`): the texture pass's
    /// base row is the template's untiled 1 and nothing animates it. The
    /// control: `detail_map` and `secondary_detail_map` (flag `scale`) keep
    /// their own 128 × 64 and 32 × 16, animated as before.
    #[test]
    fn kit_template_flags_gate_the_shaders_bitmap_scales() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_template_flags_gate_the_shaders_bitmap_scales: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let shader = "scenarios\\shaders\\multi\\zanzibar\\zanzibar_ground_beach";
        let resolved = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pass = resolved.passes.iter().find(|p| p.layer == Dx9Layer::Texaccum).unwrap_or_else(|| panic!("{shader}: no texture pass ({:?})", resolved.notes));
        // `detail_blend_texture_zwrite`: base_map in row 0, detail_map 1, secondary_detail_map 2.
        let rows = pass.pass.texture_rows;
        assert_eq!(&rows[0][..2], &[1.0, 1.0], "base_map: the template's scale, not the shader's 0.04");
        assert_eq!(&rows[1][..2], &[128.0, 64.0], "control: detail_map keeps its own");
        assert_eq!(&rows[2][..2], &[32.0, 16.0], "control: secondary_detail_map keeps its own");
        let animated: Vec<usize> = pass.pass.animated_rows.iter().map(|row| row.register).collect();
        assert!(!animated.contains(&0), "base_map's refused animations drive no row: {animated:?}");
        assert!(animated.contains(&1) && animated.contains(&2), "control: the detail maps' rows still animate: {animated:?}");
    }

    /// F16 H2-MAT, the kit: 05b's gondola (`prt_simple`) resolves an object
    /// `sh prt` pass through its level stage, and that stage links on the
    /// level path; the control: the structure use resolves no PRT pass.
    #[test]
    fn kit_gondola_resolves_a_prt_pass() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_gondola_resolves_a_prt_pass: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let shader = "scenarios\\objects\\solo\\deltatemple\\gondola\\shaders\\gondola_wall";
        let object = resolver.shader(shader, H2LevelUse::Object, H2LightmapMode::Dynamic);
        let prt: Vec<&H2LevelPass> = object.passes.iter().filter(|p| p.layer == Dx9Layer::Prt).collect();
        assert!(!prt.is_empty(), "no PRT pass: {:?}", object.notes);
        for pass in &prt {
            assert!(pass.pass.vertex_source.as_deref().is_some_and(|s| s.contains("vec4(a_lightmap_texcoord.y, a_incident_radiosity)")));
            blam_render::rasterizer::rasterizer_shader_definitions_halo2::level_pass_stages(&pass.pass).expect("the level PRT stage links");
        }
        let structure = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!structure.passes.iter().any(|p| p.layer == Dx9Layer::Prt));
    }

    /// H2-TUNNEL (03b's pylon pools, earthcity_4 cluster 195), the kit:
    /// `nm_nonrefrac_water` (`water_pool_static`) draws through the kit's own
    /// vertex shader, which reflects the eye vector about the normal in the
    /// world (`c[7]` the eye, `c[6].w` the scale) and places the mask by the
    /// texture coordinates (`c[172]`, `c[18]`), and that stage links on the
    /// level path. The control: the written-out `Water` stage reads both at
    /// the screen position (`gl_Position.xy / gl_Position.w`), so its
    /// reflection turned with the view. The pass's address states come
    /// through per stage: the reflection (stage 1) clamped, the bump, mask
    /// and fresnel wrapped.
    #[test]
    fn kit_pool_water_reads_its_own_vertex_shader_and_address_states() {
        use blam_render::render_methods::render_method_submit_dx9::Dx9Address;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_pool_water_reads_its_own_vertex_shader_and_address_states: kit skipped (no Halo 2 kit)");
            return;
        };
        let written = Dx9VertexStage::Water.source("#version 330\n");
        assert!(written.contains("gl_Position.xy / gl_Position.w"), "the control reads the screen position");
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let shader = "scenarios\\shaders\\solo\\earthcity\\new_mombassa\\nm_nonrefrac_water";
        let water = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pass = water.passes.iter().find(|p| p.layer == Dx9Layer::Transparent).unwrap_or_else(|| panic!("no transparent pass: {:?}", water.notes));
        let vertex = "rasterizer\\vertex_shaders_dx9\\water_pool_static";
        let slot = blam_sim::decorators::decorators_halo2::DecoratorSlot::World;
        let direct = blam_render::host::loader(&crate::app::model_preview::load::render_host::render_host(), &source)
            .load(vertex, "vertex_shader", *b"vrtx")
            .map_err(|error| format!("{vertex}: {error}"))
            .and_then(|tag| blam_shade::translate::decorator_vertex_shaders_halo2::decorator_vertex_source(&tag, vertex, slot.classification(), &slot));
        assert!(direct.is_ok(), "the kit's stage translates: {direct:?}");
        let translated = pass.pass.vertex_source.as_deref().unwrap_or_else(|| panic!("the kit's stage is carried ({:?})", pass.pass.stage));
        assert!(translated.contains("c[7]") && !translated.contains("gl_Position.xy / gl_Position.w"), "{translated}");
        blam_render::rasterizer::rasterizer_shader_definitions_halo2::level_pass_stages(&pass.pass).expect("the pool's stage links");
        let (wrap, clamp) = ([Dx9Address::Wrap; 3], [Dx9Address::Clamp; 3]);
        let addresses: Vec<(u32, Option<[Dx9Address; 3]>)> = pass.pass.textures.iter().map(|unit| (unit.slot, unit.address)).collect();
        assert_eq!(addresses, vec![(0, Some(wrap)), (1, Some(clamp)), (2, Some(wrap)), (3, Some(wrap))]);
        // `park_pond` (`water_pool`, the pylons' pond): the same stage, its
        // refraction the frame copy read at the screen projection, linked
        // turned in its bank (the reflection read by the world reflect).
        let pond = resolver.shader("scenarios\\shaders\\solo\\earthcity\\park_pond", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pond = pond.passes.iter().find(|p| p.layer == Dx9Layer::Transparent).unwrap_or_else(|| panic!("no transparent pass: {:?}", pond.notes));
        assert!(pond.pass.vertex_source.as_deref().is_some_and(|s| s.contains("c[7]")), "park_pond carries the kit's stage");
        // Its `bumpenv1..3` (c0–c2) have no parameter of the pass: the draw
        // reads `render_water`'s turns from the constant cache. The control:
        // a plain structure shader leaves none to it.
        assert_eq!(pond.carried_bumpenv, vec![0, 1, 2]);
        assert_eq!(pass.carried_bumpenv, vec![0, 1, 2], "nm_nonrefrac_water's too");
        let stone = resolver.shader("scenarios\\shaders\\solo\\deltatemple\\temple_stone", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!stone.passes.is_empty() && stone.passes.iter().all(|p| p.carried_bumpenv.is_empty()));
        {
            assert!(blam_render::rasterizer::rasterizer_shader_definitions_halo2::level_bank_is_turned(&pond.pass));
            blam_render::rasterizer::rasterizer_shader_definitions_halo2::level_pass_stages(&pond.pass).expect("the pond's stage links");
        }
    }

    /// F15 H2-BRIDGE (05a's bridge, "too bright"), the kit: what the game
    /// defines of the bridge's two object passes. `prt_simple`'s vertex
    /// shader scales the transfer by `PRT_SCALE` = `c[18 + 3].x`, the
    /// pass's `vs constants[2]` (`prt_diffuse_scale`, bank Cn, register 3,
    /// mask `x (value)`), which `delta_bridge` sets to 0.6. Control: the
    /// template's and the pass's default is 1. `default_texture_zwrite`'s
    /// texaccum is `2 · base · detail · diffuse_color`, so both maps must
    /// decode (a unit without its image draws white): the base map's
    /// stored DXT5 colour averages (0.338, 0.327, 0.292) and the detail map
    /// (`metal_crackle`, DXT1) about 0.5. Control: white reads 1.
    #[test]
    fn kit_05a_bridge_passes_carry_the_shaders_values() {
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_05a_bridge_passes_carry_the_shaders_values: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let shader = "scenarios\\objects\\solo\\deltatemple\\bridge\\shaders\\delta_bridge";
        let object = resolver.shader(shader, H2LevelUse::Object, H2LightmapMode::Dynamic);
        eprintln!("delta_bridge layers {:?} notes {:?}", object.passes.iter().map(|p| p.layer).collect::<Vec<_>>(), object.notes);
        let prt = object.passes.iter().find(|p| p.layer == Dx9Layer::Prt).expect("a PRT pass");
        eprintln!("prt rows {:?} constants {:?}", prt.pass.texture_rows, prt.pass.constants);
        for unit in &prt.pass.textures {
            let what = match &unit.source {
                Dx9TextureSource::Image(Some(image)) => match &**image {
                    blam_sim::bitmaps::bitmap_images::Image::Cube { size, faces } => {
                        let texels = faces.iter().map(|f| f.len() / 4).sum::<usize>().max(1);
                        let sum: [f32; 4] = std::array::from_fn(|c| faces.iter().flat_map(|f| f.as_chunks::<4>().0.iter().map(move |t| f32::from(t[c]))).sum::<f32>() / texels as f32 / 255.0);
                        format!("cube {size} mean {sum:?}")
                    }
                    blam_sim::bitmaps::bitmap_images::Image::Flat(flat) => format!("flat {}x{}", flat.width, flat.height),
                    blam_sim::bitmaps::bitmap_images::Image::Volume { .. } => "volume".to_owned(),
                },
                other => format!("{other:?}"),
            };
            eprintln!("prt unit {} {:?}: {what}", unit.slot, unit.kind);
        }
        assert!((prt.pass.texture_rows[3][0] - 0.6).abs() < 1e-6, "PRT_SCALE is the shader's prt_diffuse_scale: {:?}", prt.pass.texture_rows[3]);
        assert!((prt.pass.texture_rows[3][0] - 1.0).abs() > 0.1, "control: not the template's default");
        let mean = |image: &blam_sim::bitmaps::bitmap_images::Image| -> [f32; 3] {
            let blam_sim::bitmaps::bitmap_images::Image::Flat(flat) = image else { panic!("a 2D map") };
            let texels = flat.rgba.len() / 4;
            std::array::from_fn(|c| flat.rgba.as_chunks::<4>().0.iter().map(|t| f32::from(t[c])).sum::<f32>() / texels as f32 / 255.0)
        };
        let texaccum = object.passes.iter().find(|p| p.layer == Dx9Layer::Texaccum).expect("a texaccum pass");
        eprintln!("texaccum stage {:?} rows {:?} constants {:?}", texaccum.pass.stage, texaccum.pass.texture_rows, texaccum.pass.constants);
        let means: Vec<[f32; 3]> = texaccum
            .pass
            .textures
            .iter()
            .map(|unit| match &unit.source {
                Dx9TextureSource::Image(Some(image)) => mean(image),
                other => panic!("texaccum unit {} has no image: {other:?}", unit.slot),
            })
            .collect();
        eprintln!("texaccum unit means {means:?}");
        let [base, detail] = means[..] else { panic!("two units: {means:?}") };
        for (got, want) in base.iter().zip([0.338, 0.327, 0.292]) {
            assert!((got - want).abs() < 0.03, "base map {base:?}");
        }
        assert!(detail.iter().all(|c| (c - 0.5).abs() < 0.06), "detail map {detail:?}");
        assert!(detail.iter().all(|c| (c - 1.0).abs() > 0.3), "control: not a white placeholder");
    }

    /// The kit's ascension structure shaders resolve: a per-pixel lightmap
    /// pass carries its world stage and the `LIGHTMAP` stage; per-vertex
    /// takes the per-vertex stage; default lighting draws the dynamic stage
    /// with no lightmap texture (the control).
    #[test]
    fn kit_structure_shaders_resolve_per_mode() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_structure_shaders_resolve_per_mode: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        // Ascension's sbsp materials 1, 3 and 4.
        let alternatives = [
            "scenarios\\shaders\\multi\\ascension\\ascension_cliff",
            "scenarios\\shaders\\forerunner\\industrial\\metals\\panels_generic_ext",
            "scenarios\\shaders\\forerunner\\industrial\\metals\\flat_dark_scratchy",
        ];
        let mut checked = 0;
        for shader in alternatives {
            let pixel = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            let lightmap: Vec<&H2LevelPass> = pixel.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).collect();
            eprintln!("NOTE {shader}: {} passes, {} lightmap, notes {:?}", pixel.passes.len(), lightmap.len(), pixel.notes);
            if lightmap.is_empty() {
                continue;
            }
            checked += 1;
            assert!(lightmap.iter().any(|p| p.pass.vertex_source.is_some() && p.lightmap_slot.is_some()), "{shader}: a per-pixel pass binds LIGHTMAP");
            let vertex = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerVertex);
            assert!(vertex.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).all(|p| p.pass.vertex_source.as_deref().is_some_and(|s| s.contains("a_lightmap_color"))));
            let fallback = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::Default);
            assert!(fallback.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).all(|p| p.pass.vertex_source.is_none() && p.lightmap_slot.is_none()));
        }
        assert!(checked > 0, "no shader of {alternatives:?} had a lightmap layer");
        // W9d: the light use resolves the diffuse layer at a sphere's
        // implementation, binding `LIGHT falloff`; the control: the
        // structure use resolves no light layer.
        let mut lit = 0;
        for shader in alternatives {
            let light = resolver.shader(shader, H2LevelUse::Light { contrast: 0 }, H2LightmapMode::Default);
            eprintln!("NOTE {shader} light: {} passes, notes {:?}", light.passes.len(), light.notes);
            assert!(light.passes.iter().all(|p| matches!(p.layer, Dx9Layer::LightDiffuse | Dx9Layer::LightAlbedo)));
            if light.passes.iter().any(|p| p.extern_textures.iter().any(|(_, name)| name == "LIGHT falloff")) {
                lit += 1;
            }
            let structure = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            assert!(!structure.passes.iter().any(|p| p.layer == Dx9Layer::LightDiffuse));
        }
        assert!(lit > 0, "no shader of {alternatives:?} had a diffuse light pass binding LIGHT falloff");
    }
}