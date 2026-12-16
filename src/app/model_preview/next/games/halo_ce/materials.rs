//! Kit tests of `blam_render::render_methods::render_method_submit_halo1::materials`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    use blam_render::cache::texture_cache::TextureSource as _;
    use blam_render::render_methods::render_method_submit::MaterialPasses as _;
    use blam_shade::interface::TextureKind as InterfaceTextureKind;
    use blam_render::rasterizer::rasterizer_textures::TextureKind;
    #[allow(unused_imports)]
    use blam_render::cache::texture_cache::OwnedTexture;
    #[allow(unused_imports)]
    use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::DrawContext;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::VertexKind;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_dx9::Dx9DrawTexture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
    #[allow(unused_imports)]
    use blam_sim::bitmaps::bitmap_images::Image;
    #[allow(unused_imports)]
    use blam_sim::render::render_blend_dx9::Dx9Blend;
    #[allow(unused_imports)]
    use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
    #[allow(unused_imports)]
    use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_state_dx9::Dx9Compare;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_state_dx9::Dx9Cull;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render_methods::render_method_submit_halo1::materials::*;
    use blam_sim::render_methods::render_state_dx9::Dx9Depth;

    fn pass() -> Dx9DrawPass {
        Dx9DrawPass::new(Dx9VertexStage::CeModel, String::new(), Dx9Depth { compare: Some(Dx9Compare::LessOrEqual), write: true })
    }

    /// MIP-RULE: a Halo CE map decoded from a bitmap loads exactly the
    /// levels the bitmap stores (`hcex_tex_2d_copytohw` 0x823F0478:
    /// `mipmap count + 1`), as the GL preview's `upload_dx9_image` does:
    /// one for a bitmap built without mips, top plus its stored level for
    /// one with it; a cube's each face. The control: an image no bitmap
    /// stores (none registered) loads the generated chain to 1×1.
    #[test]
    fn a_halo_ce_map_loads_its_stored_levels_only() {
        use blam_sim::bitmaps::bitmap_texels::TextureImage;
        use blam_sim::bitmaps::bitmap_stored::register_flat_levels;
        use blam_sim::bitmaps::bitmap_stored::register_whole_levels;
        let flat = |rgba: Arc<blam_sim::bitmaps::bitmap_texels::Texels>, side: usize| Image::Flat(TextureImage { rgba, width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] });
        let load = |image: Arc<Image>| match (CeImageSource { image }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes, .. } => (mips, bytes),
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        };
        let bare = Arc::new(vec![40u8; 4 * 4 * 4].into());
        register_flat_levels(&bare, Arc::from(Vec::new()));
        assert_eq!(load(Arc::new(flat(Arc::clone(&bare), 4))), (1, bare.to_vec()), "built without mips: one level");
        let mipped = Arc::new(vec![40u8; 4 * 4 * 4].into());
        register_flat_levels(&mipped, Arc::from(vec![flat(Arc::new(vec![9u8; 2 * 2 * 4].into()), 2)]));
        let (mips, bytes) = load(Arc::new(flat(Arc::clone(&mipped), 4)));
        assert_eq!((mips, &bytes[64..]), (2, &[9u8; 16][..]), "its one stored level, not the means (40)");
        let cube = Arc::new(Image::cube_of(2, std::array::from_fn(|_| vec![50u8; 16])));
        register_whole_levels(&cube, Arc::from(Vec::new()));
        assert_eq!(load(Arc::clone(&cube)).0, 1, "a cube built without mips");
        // The control.
        let (mips, _) = load(Arc::new(flat(Arc::new(vec![40u8; 4 * 4 * 4].into()), 4)));
        assert_eq!(mips, 3, "no bitmap stores it: generated to 1×1");
    }

    /// A model pass tests GE under reversed depth, writes depth and three
    /// channels, culls back faces by the frame's rule; a blended decal pass
    /// biases toward the camera (positive) and writes no depth.
    #[test]
    fn dx9_state_maps_to_reversed_depth() {
        let mut draw = pass();
        draw.channels = [true, true, true, false];
        let state = pass_state(&draw, false);
        assert_eq!(state.depth_compare.function(), wgpu::CompareFunction::GreaterEqual);
        assert!(state.depth_write);
        assert_eq!(state.write_mask[0], 7);
        assert_eq!(state.cull, CullKey::BACK);
        assert_eq!(pass_state(&draw, true).cull, CullKey::NONE, "Render Backfaces draws both");
        draw.cull = Dx9Cull::Front;
        assert_eq!(pass_state(&draw, true).cull, CullKey::FRONT, "a pass's own culling holds");
        draw.depth = Dx9Depth { compare: None, write: true };
        let off = pass_state(&draw, false);
        assert!(!off.depth_write && off.depth_compare.function() == wgpu::CompareFunction::Always, "no test, no write");
        draw.depth_bias = -5.5e-5;
        assert!(pass_state(&draw, false).bias.state().constant > 0, "toward the camera under reversed depth");
    }

    /// GL's constant alpha is a constant of the alpha in every channel; a
    /// constant colour keeps its RGB; max ignores its factors.
    #[test]
    fn blends_follow_gl() {
        let blend = Dx9Blend { equation: Dx9BlendEquation::Add, source: Dx9BlendFactor::ConstantAlpha, destination: Dx9BlendFactor::One, constant: [51, 255, 0, 0] };
        assert_eq!(blend_constant(blend), [0.2; 4]);
        let colour = Dx9Blend { source: Dx9BlendFactor::ConstantColor, ..blend };
        assert_eq!(blend_constant(colour), [1.0, 0.0, 0.0, 0.2]);
        let max = Dx9Blend { equation: Dx9BlendEquation::Max, source: Dx9BlendFactor::Zero, ..blend };
        assert_eq!(blend_state(max).color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(blend_state(blend).color.src_factor, wgpu::BlendFactor::Constant);
    }

    /// A unit's image binds when its shape fits; otherwise, and for no
    /// unit, the placeholder of the kind the shader samples.
    #[test]
    fn units_bind_their_image_or_the_placeholder() {
        let flat = Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
            rgba: Arc::new(vec![9; 16].into()),
            width: 2,
            height: 2,
            repeat_x: false,
            repeat_y: true,
            scale: [1.0; 2],
        }));
        let unit = Dx9DrawTexture::image(0, blam_tags::bitmap::SamplerKind::Texture2D, Some(flat));
        let bound = unit_texture(Some(&unit), InterfaceTextureKind::D2);
        assert!(bound.key.tag.starts_with("<ce image"));
        assert_eq!(bound.sampler.address[0], wgpu::AddressMode::ClampToEdge);
        let Ok(OwnedTexture::Raw { mips, bytes, .. }) = bound.source.load() else { panic!("a raw texture") };
        assert_eq!((mips, bytes.len()), (2, 16 + 4), "the chain to 1 × 1");
        let wrong = unit_texture(Some(&unit), InterfaceTextureKind::Cube);
        assert!(wrong.key.tag.starts_with("<ce solid"), "a flat image in a cube unit is the placeholder");
        let normal = Dx9DrawTexture { slot: 3, kind: blam_tags::bitmap::SamplerKind::Cube, source: Dx9TextureSource::Normalization, mips: None, address: None };
        let Ok(OwnedTexture::Raw { kind, bytes, .. }) = unit_texture(Some(&normal), InterfaceTextureKind::Cube).source.load() else { panic!() };
        assert_eq!((kind, bytes.len()), (TextureKind::Cube, 6 * 64 * 64 * 4));
    }

    /// The model call switches to the "ComplexFog" technique and the four
    /// fog registers are read from the defines; text without the call, or
    /// without every define, gives none (the control).
    #[test]
    fn object_fog_reads_the_complex_technique_and_its_registers() {
        let text = "#define c_fog_color_correction_0 c1\n#define c_fog_color_correction_E c2\n#define c_fog_color_correction_1 c3\n#define c_fog_color c6\n\
            vec4 ShaderModel(PS_INPUT i, float a, float b, float c, const bool x, const bool y) { return vec4(0.0); }\n\
            void main() { out_color = ShaderModel(i, m, n, o, true, false); }\n";
        let fogged = complex_fog(text).expect("the call is there");
        assert!(fogged.contains("ShaderModel(i, m, n, o, true, true);"), "{fogged}");
        assert!(fogged.contains("const bool y)"), "the definition is left alone");
        assert_eq!(fog_registers(text), Some([1, 2, 3, 6]));
        assert_eq!(complex_fog("void main() { out_color = vec4(1.0); }"), None);
        assert_eq!(fog_registers("#define c_fog_color c6\n"), None);
    }

    /// With `BLAM_TEST_HCEEK`: the reflection pass of water shader `path`,
    /// as a structure material sharing `frame`, or with none.
    fn water_reflection(path: &str, frame: Option<&Arc<CeWaterFrame>>) -> Option<CePassMaterial> {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use blam_tags::game::GameId;
        let root = kit_root(GameId::HaloCe)?;
        let source = kit_source_at(root, GameId::HaloCe);
        let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "shader_transparent_water", *b"swat").expect("the water loads");
        let ripple_map = |side: usize| {
            Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
                rgba: Arc::new(vec![128; side * side * 4].into()),
                width: side,
                height: side,
                repeat_x: true,
                repeat_y: true,
                scale: [1.0, 1.0],
            }))
        };
        let passes = blam_render::render_methods::render_method_submit_halo1::ce_transparent_passes(
            &crate::app::model_preview::load::TagReader::new(&source),
            tag.root(),
            *b"swat",
            &mut |_, kind| match kind {
                blam_tags::bitmap::SamplerKind::Cube => Some(Arc::new(Image::cube_of(1, std::array::from_fn(|_| vec![0; 4])))),
                blam_tags::bitmap::SamplerKind::Volume => None,
                blam_tags::bitmap::SamplerKind::Texture2D => Some(ripple_map(256)),
            },
            &mut blam_render::render_methods::render_method_submit_halo1::CeTranslated::default(),
            &mut Vec::new(),
        )
        .expect("the water resolves");
        let reflection = passes.into_iter().find(|pass| pass.stage == Dx9VertexStage::Bumped).expect("a reflection pass");
        let layout = blam_render::rasterizer::rasterizer_vertex_definitions::skinned_layout().id();
        let made = CePassMaterial::new(reflection, blam_render::render::render_structure_halo1::TRANSPARENT_WATER, layout, false).expect("a wgpu pass");
        Some(match frame {
            Some(frame) => made.with_ripple_frame(frame),
            None => made,
        })
    }

    /// Register `register` of `material`'s block for a draw from `view` at `time`.
    fn ripple_register(material: &CePassMaterial, view: &blam_sim::render::render_view::View, scene: &blam_render::render::render_scene::Scene, register: u32) -> [f32; 4] {
        let pass = material.pass(material.entry(), VertexKind::World).expect("its pass");
        let instances = [0];
        let draw = DrawContext { stage: "transparent water", view, scene, instance: 0, instances: &instances, mesh: blam_render::render::render_mesh::MeshId(0), part: 0, pass: &pass };
        // As the executor prepares a draw: its textures, then its block.
        let _ = material.draw_textures(material.entry(), &draw);
        let block = material.block_for(&draw);
        let member = material.block().members.iter().find(|m| m.name == format!("c{register}")).expect("the register");
        let at = member.offset as usize;
        std::array::from_fn(|k| f32::from_le_bytes(block[at + 4 * k..at + 4 * k + 4].try_into().unwrap()))
    }

    /// Every water reads the ripples of the first water drawn in its frame
    /// (`rasterizer_water_build_bumpmap` runs once a frame, from the first
    /// water `rasterizer_water_draw` draws). b30's ocean and c10's swamp: in
    /// a frame b30 draws first, the swamp reads b30's ripple registers; in
    /// the next frame (another view) the swamp draws first and b30 reads
    /// the swamp's; the drawing water keeps its own detail bias. Control: a
    /// water with no frame reads its own.
    #[test]
    fn every_water_reads_the_first_waters_ripples() {
        use blam_sim::render::render_view::{look_along, reversed_infinite_projection};
        let frame = Arc::new(CeWaterFrame::default());
        let (Some(ocean), Some(swamp), Some(alone)) = (
            water_reflection("levels\\b30\\shaders\\water", Some(&frame)),
            water_reflection("levels\\c10\\shaders\\swamp_a_water", Some(&frame)),
            water_reflection("levels\\c10\\shaders\\swamp_a_water", None),
        ) else {
            return;
        };
        let mut scene = blam_render::render::render_scene::Scene::default();
        scene.constants.view.time = 7.0;
        let view = |forward: [f32; 3]| blam_sim::render::render_view::View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 16.0 / 9.0, 0.05),
            size: [1280, 720],
            forward,
            depth: DepthConvention::Direct,
        };
        let (first, second) = (view([1.0, 0.0, 0.0]), view([0.0, 1.0, 0.0]));
        let own_ocean = ripple_register(&ocean, &first, &scene, 2);
        let own_swamp = ripple_register(&alone, &first, &scene, 2);
        assert_ne!(own_ocean, own_swamp, "the two waters' ripples differ");
        assert_eq!(ripple_register(&alone, &second, &scene, 2), own_swamp, "control: no frame, its own");
        // Frame 1: the ocean first.
        assert_eq!(ripple_register(&ocean, &first, &scene, 2), own_ocean);
        assert_eq!(ripple_register(&swamp, &first, &scene, 2), own_ocean, "the swamp reads the ocean's ripples");
        let swamp_c7 = ripple_register(&swamp, &first, &scene, 7);
        let alone_c7 = ripple_register(&alone, &first, &scene, 7);
        assert_eq!(swamp_c7[1], alone_c7[1], "its own detail bias");
        // Frame 2: the swamp first.
        assert_eq!(ripple_register(&swamp, &second, &scene, 2), own_swamp);
        assert_eq!(ripple_register(&ocean, &second, &scene, 2), own_swamp, "the ocean reads the swamp's ripples");
    }

    #[test]
    fn object_rows_take_columns_then_translation() {
        let t = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0];
        assert_eq!(object_rows(&t)[0], [1.0, 4.0, 7.0, 10.0]);
        assert_eq!(object_rows(&t)[2], [3.0, 6.0, 9.0, 12.0]);
    }
}

