//! Halo 2's water is blam-render's (`render::render_water_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    #![allow(unused_imports)]
    use blam_render::render::render_water_halo2::*;
    use blam_render::rasterizer::rasterizer_textures::StoredBlocksTexture as _;
    use std::collections::HashMap;
    use std::sync::Arc;
    use blam_sim::render::render_water_halo2::{Halo2Water, ROW, WaterCamera, water_grid, water_transform};
    use blam_tags::TagStruct;
    use blam_render::decorators::decorators_halo2::DecoratorVertex;
    use blam_render::decorators::decorators_halo2::decorator_layout;
    use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
    use blam_sim::render::render_layers_dx9::Dx9Layer;
    use blam_sim::render::pass_animation_dx9::animation_function;
    use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
    use crate::app::model_preview::load::reader::TagReader;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer_states::CullKey;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    use blam_render::render::render_stages::TargetRef;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_tags::math::real_math::Aabb;
    use blam_render::render::render_mesh::MeshDesc;
    use blam_render::render::render_mesh::MeshPart;

    /// With `BLAM_TEST_H2EK`: a flipbook's images are distinct textures to
    /// the cache (each its own key, each key its own pixels), so stepping
    /// the frame binds another picture. The control: the same image
    /// converted twice keeps one key.
    #[test]
    fn kit_flipbook_images_have_their_own_keys() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_flipbook_images_have_their_own_keys: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\multi\\zanzibar\\zanzibar", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_flipbook_images_have_their_own_keys: no zanzibar bsp");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("zanzibar draws water definition 0");
        let built = water_pass(&reader, &water.shader.as_ref().expect("a shader").path).unwrap_or_else(|why| panic!("{why}"));
        let flipbook = built.flipbook.as_ref().expect("zanzibar's bump animates its bitmap index");
        let keys: std::collections::HashSet<_> = flipbook.frames.iter().map(|t| t.key.clone()).collect();
        assert_eq!(keys.len(), flipbook.frames.len(), "one key an image");
        let image = blam_sim::bitmaps::bitmap_images::decode_game_image(&reader, "scenarios\\bitmaps\\water\\water_mip", blam_tags::bitmap::SamplerKind::Texture2D, 0).expect("image 0");
        assert_eq!(signed_texture(&image).unwrap().key, signed_texture(&image).unwrap().key);
    }

    /// With `BLAM_TEST_H2EK`: 03a's water bump is a 17-image flipbook over
    /// ½ s: its image moves with the time and holds at one time (the
    /// control: two reads at one time agree; a time ¼ s on binds another).
    #[test]
    fn kit_water_bump_flipbook_runs_on_the_clock() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_bump_flipbook_runs_on_the_clock: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_2", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_bump_flipbook_runs_on_the_clock: no earthcity_2");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("a water definition");
        let built = water_pass(&reader, &water.shader.as_ref().expect("a shader").path).unwrap_or_else(|why| panic!("{why}"));
        let flipbook = built.flipbook.as_ref().expect("the bump animates its bitmap index");
        assert_eq!(flipbook.slot, 0);
        assert_eq!(flipbook.frames.len(), 17);
        let frames: Vec<usize> = (0..8).map(|k| flipbook.frame_at(k as f32 * 0.06)).collect();
        eprintln!("NOTE flipbook frames {frames:?}");
        assert_eq!(flipbook.frame_at(0.1), flipbook.frame_at(0.1));
        assert_ne!(flipbook.frame_at(0.1), flipbook.frame_at(0.35));
        assert!(frames.windows(2).any(|w| w[0] != w[1]));
    }

    /// Diagnostic (F16 ripples), with `BLAM_TEST_H2EK`: 03a's water pass
    /// (`water_beach_overlay`): its texture rows at two times, its rows'
    /// animations, and each unit's image (size, the red and green range).
    #[test]
    fn kit_water_bump_diagnostic() {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_bump_diagnostic: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_2", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_bump_diagnostic: no earthcity_2");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("a water definition");
        let shader = water.shader.as_ref().expect("a shader").path.clone();
        let built = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        let pass = &built.pass;
        eprintln!("DIAG {shader}: stage {:?}, reflection stages {:?}, named {:?}, signed {:?}", pass.stage, built.reflection, built.named, built.signed);
        eprintln!("DIAG rows {:?}", pass.texture_rows);
        for time in [0.0f32, 0.37] {
            let rows = pass.texture_rows_at(blam_sim::render::pass_animation_dx9::Dx9Clock { time, values: None }, &[0.0; 4]);
            eprintln!("DIAG rows at {time}: {:?}", &rows[..4]);
        }
        eprintln!("DIAG animated rows {}, row values {}", pass.animated_rows.len(), pass.animated_row_values.len());
        eprintln!("DIAG constants {:?}", pass.constants);
        for unit in &pass.textures {
            let what = match &unit.source {
                Dx9TextureSource::Image(Some(image)) => match &**image {
                    Image::Flat(flat) => {
                        let (mut lo, mut hi) = ([255u8; 2], [0u8; 2]);
                        for px in flat.rgba.chunks(4) {
                            for c in 0..2 {
                                lo[c] = lo[c].min(px[c]);
                                hi[c] = hi[c].max(px[c]);
                            }
                        }
                        format!("flat {}x{} r {}..{} g {}..{}", flat.width, flat.height, lo[0], hi[0], lo[1], hi[1])
                    }
                    Image::Cube { size, .. } => format!("cube {size}"),
                    Image::Volume { .. } => "volume".to_owned(),
                },
                other => format!("{:?}", std::mem::discriminant(other)),
            };
            eprintln!("DIAG unit s{} {what}", unit.slot);
        }
    }

    /// With `BLAM_TEST_H2EK`: Zanzibar's water shader resolves its layer-3
    /// pass with the translated classification, binds the reflection at a
    /// stage, and links through `link_translated` (the control: a shader
    /// that does not exist is refused).
    #[test]
    fn kit_water_pass_links() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_pass_links: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\multi\\zanzibar\\zanzibar", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_pass_links: no zanzibar bsp");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("zanzibar draws water definition 0");
        let shader = water.shader.as_ref().expect("a water shader").path.clone();
        let WaterPass { pass, reflection, cull, .. } = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        eprintln!("NOTE water {shader}: reflection stages {reflection:?}, {} textures, cull {cull:?}", pass.textures.len());
        assert_eq!(cull, Some(CullKey::NONE), "water_static's cull state is none");
        assert!(!reflection.is_empty(), "the reflection extern is bound at a stage");
        let stages = blam_shade::link_dx9::link_translated(pass.vertex_source.as_deref().expect("translated"), pass.fragment.glsl()).map(blam_render::rasterizer::rasterizer_shader_definitions_halo2::H2Stages::from).unwrap_or_else(|why| panic!("{why}"));
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        for (stage, kind) in [(&stages.vertex, Stage::Vertex), (&stages.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("not GLSL") };
            blam_shade::hlsl::naga_check::naga_check(&source[..], kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        assert!(water_pass(&reader, "shaders\\none\\such").is_err());
    }

    /// H2-TUNNEL (03b, zone set Initial, `earthcity_3b` cluster 44, camera
    /// (171.52, 317.94, −10.88)): the ocean (`ec_ocean`, height −13) passes
    /// over the road tunnel, whose road lies at about −15. `water_static`'s
    /// oT2 places the mask (`refraction_map` = `ec_ocean_alpha`) over
    /// `center ± extents`: `((x, −y) − (cx, −cy)) / extents · ½ + ½`. The
    /// tunnel's far road (199.9, 315.2) falls past the mask's right edge
    /// (u ≈ 1.02). Stage 2's address state is `clamp`, so it reads the
    /// edge (alpha 0) and the alpha test (`greater` 0) kills the water; the
    /// control, the bitmap's own wrap (the draw before), reads the far left
    /// edge (opaque) and drew the ripples. The bay at the mask's centre
    /// keeps its water under both.
    #[test]
    fn kit_the_ocean_mask_clamps_at_the_tunnel() {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_the_ocean_mask_clamps_at_the_tunnel: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_3b", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_the_ocean_mask_clamps_at_the_tunnel: no earthcity_3b");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("earthcity_3b draws water definition 0");
        let shader = water.shader.as_ref().expect("a water shader").path.clone();
        let built = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        let clamp = [wgpu::AddressMode::ClampToEdge; 3];
        assert!(built.address.contains(&(2, clamp)), "ocean_static_opaque stage 2 is clamped: {:?}", built.address);
        let replaced = built.replaced_textures();
        let mask = replaced.iter().find(|(slot, _)| *slot == 2).expect("stage 2 is bound with its address state");
        assert_eq!(mask.1.sampler.address, clamp);
        // The mask's texels, and the bitmap's own wrap (the control).
        let unit = built.pass.textures.iter().find(|unit| unit.slot == 2).expect("stage 2");
        let Dx9TextureSource::Image(Some(image)) = &unit.source else { panic!("stage 2 has an image") };
        let Image::Flat(flat) = &**image else { panic!("a 2D mask") };
        assert!(flat.repeat_x, "the control: the bitmap alone wraps");
        let rows = water_vertex_rows(&water, 1000.0);
        let (c21, c22) = (rows[0], rows[1]);
        let uv = |x: f32, y: f32| [(x * c21[0] - c22[0]) * c22[2] * 0.5 + 0.5, (y * c21[1] - c22[1]) * c22[3] * 0.5 + 0.5];
        let alpha = |[u, v]: [f32; 2], wrap: bool| {
            let texel = |t: f32, n: usize| {
                let i = (t * n as f32).floor() as i64;
                if wrap { i.rem_euclid(n as i64) as usize } else { i.clamp(0, n as i64 - 1) as usize }
            };
            let (x, y) = (texel(u, flat.width), texel(v, flat.height));
            flat.rgba[(y * flat.width + x) * 4 + 3]
        };
        let tunnel = uv(199.9, 315.2);
        assert!(tunnel[0] > 1.0, "the tunnel's far road lies past the mask's edge: {tunnel:?}");
        assert_eq!(alpha(tunnel, false), 0, "clamped: the edge, no water in the tunnel");
        assert!(alpha(tunnel, true) > 0, "the control (wrapped) drew water in the tunnel");
        let bay = uv(-130.0, 360.0);
        assert!(alpha(bay, false) > 0, "the bay keeps its water");
    }
}
