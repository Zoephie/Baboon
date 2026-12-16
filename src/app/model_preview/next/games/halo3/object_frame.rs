//! Kit tests of `blam_render::render::views::object_view` that read through Baboon's preview (its harness, load and state); the code moved
//! to blam-render and these stay here.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_render::render::render_objects::RegionMask;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::DrawOrder;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::LIT;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::SKINNED_STRIDE;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::skinned_layout;
    #[allow(unused_imports)]
    use blam_sim::models::models::RenderModelVertex;
    #[allow(unused_imports)]
    use blam_sim::objects::object_definitions::Halo3ObjectModel;
    #[allow(unused_imports)]
    use blam_sim::render::render_quads::layered_distance;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render::views::object_view::*;
    use blam_render::render_methods::render_method_submit::ALBEDO;
    use blam_sim::render::render_quads::GlobalSortLayer;

    /// The frame is the GL pipeline's order, its albedo stage writes both
    /// targets (`RGBA16F`, as the GL preview's), and
    /// the composite reads the accumulation onto the LDR target cleared to
    /// the background.
    #[test]
    fn the_object_frame_follows_the_gl_pipeline() {
        let frame = halo3_object_frame(ShaderId(7), [0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["albedo", "static lighting", "transparents", "composite"]);
        assert_eq!((frame.targets[0].format, frame.targets[1].format), (ALBEDO_FORMAT, NORMAL_FORMAT));
        assert_eq!(NORMAL_FORMAT, wgpu::TextureFormat::Rgba16Float, "the GL preview's RGBA16F");
        assert_eq!(frame.stages[0].entry, ALBEDO);
        assert_eq!(frame.stages[1].entry, LIT);
        assert_eq!(frame.stages[2].order, DrawOrder::BackToFront);
        let composite = &frame.stages[3];
        assert!(matches!(composite.kind, StageKind::FullScreen(ShaderId(7))));
        assert_eq!(composite.targets.inputs, [TargetRef::Hdr]);
        assert_eq!(composite.clear.and_then(|clear| clear.color), Some([0.1f32 as f64, 0.2f32 as f64, 0.3f32 as f64, 1.0]));
    }

    /// The camo sort as `blended_transparents` runs it: `far_to_near` over
    /// `layered_distance`s, the camo pushed last at the origin in the
    /// normal layer. A normal part farther than the origin draws ahead of
    /// the camo, a nearer one after; a tie keeps the part first; a pre-pass
    /// part is ahead however near, a post-pass one after however far. The
    /// control: plain distance (no layers) would put the near pre-pass part
    /// after the camo.
    #[test]
    fn the_camo_splits_the_blended_sort_as_gl_does() {
        let camo = layered_distance(GlobalSortLayer::Normal, 5.0);
        let part = |layer, distance| draws_behind_camo(layered_distance(layer, distance), camo);
        assert!(part(GlobalSortLayer::Normal, 7.0));
        assert!(!part(GlobalSortLayer::Normal, 3.0));
        assert!(part(GlobalSortLayer::Normal, 5.0), "a tie keeps the part ahead");
        assert!(part(GlobalSortLayer::PrePass, 0.5));
        assert!(!part(GlobalSortLayer::PostPass, 500.0));
        assert!(!draws_behind_camo(0.5, 5.0), "the control: distance alone");
        // The same answer as sorting the elements the GL way.
        let mut elements: Vec<(f64, &str)> = vec![(layered_distance(GlobalSortLayer::Normal, 7.0), "far"), (layered_distance(GlobalSortLayer::Normal, 3.0), "near"), (camo, "camo")];
        elements.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        assert_eq!(elements.iter().map(|(_, name)| *name).collect::<Vec<_>>(), ["far", "camo", "near"]);
    }

    /// The default composite is the identity colour matrix at unit exposure
    /// and contrast, and its tone curve takes white to white as
    /// `h3/composite.rs` pins; another exposure is another stage.
    #[test]
    fn the_composite_carries_its_settings() {
        let settings = CompositeSettings::default();
        assert_eq!((settings.exposure, settings.contrast, settings.view_scale), (1.0, 1.0, 1.0));
        assert_eq!(settings.hue_saturation[0], [1.0, 0.0, 0.0, 0.0]);
        let [limit, first, second, third] = tone_curve();
        let toned = |value: f32| {
            let value = value.min(limit);
            ((value * third + second) * value + first) * value
        };
        assert!((toned(1.0) - 1.0).abs() < 1e-4);
        let stage = composite_stage(&settings);
        let brighter = composite_stage(&CompositeSettings { exposure: 2.0, ..settings });
        assert_ne!(stage.id(), brighter.id());
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        assert!(text.contains("fn fs_halo3_composite") && !text.contains("inf") && !text.contains("NaN"));
        assert_eq!(literal(0.1), "0.1");
    }

    /// B-7's builder on the kit: the Chief's render model under an empty
    /// mask (each region at its first permutation) makes one mesh with
    /// parts and materials; built again it adds a mesh but no material (one
    /// material per render method); a mask that draws no region adds nothing.
    #[test]
    fn object_meshes_build_once_per_render_method() {
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo3) else {
            eprintln!("object_meshes_build_once_per_render_method: kit skipped");
            return;
        };
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let mut meshes = Halo3ObjectMeshes::new(&crate::app::model_preview::load::render_host::render_host(), &source, &mut shaders, DepthConvention::Direct, None);
        let model = Halo3ObjectModel {
            render_model: "objects\\characters\\masterchief\\masterchief".to_owned(),
            lod_render_model: None,
            regions: Vec::new(),
            markers: Vec::new(),
            missing_marker_gives_none: false,
            nodes: Vec::new(),
        };
        let mut scene = Scene::default();
        // No region list: no region is known, so nothing draws.
        assert!(meshes.build(&mut scene, &model, &RegionMask::default()).is_empty());
        // The regions as the preview names them, each at its first permutation.
        let preview_regions = {
            let tag = crate::app::export::load_referenced_tag_from_source(&source, &model.render_model, "render_model", *b"mode").expect("the Chief reads");
            let regions = blam_sim::tag_files::tag_fields::elements(tag.root(), "regions");
            regions
                .into_iter()
                .map(|region| {
                    let name = region.read_string_id("name").unwrap_or_default();
                    let permutations = blam_sim::tag_files::tag_fields::elements(region, "permutations")
                        .into_iter()
                        .map(|permutation| permutation.read_string_id("name").unwrap_or_default())
                        .collect();
                    (name, permutations)
                })
                .collect::<Vec<(String, Vec<String>)>>()
        };
        let model = Halo3ObjectModel { regions: preview_regions, ..model };
        let first = meshes.build(&mut scene, &model, &RegionMask::default());
        for note in &meshes.notes {
            eprintln!("NOTE {note}");
        }
        assert_eq!(first.len(), 1, "one mesh");
        assert_eq!(first[0].1, IDENTITY_FRAME);
        let parts = scene.meshes[0].desc.parts.len();
        let materials = scene.materials.len();
        eprintln!("NOTE masterchief: {parts} parts, {materials} materials");
        assert!(parts > 0 && materials > 0);
        let again = meshes.build(&mut scene, &model, &RegionMask::default());
        assert_eq!((again.len(), scene.meshes.len(), scene.materials.len()), (1, 2, materials), "materials are shared");
        // A second placement (another mask) of the same model: loaded once,
        // its arrays shared (one GPU upload), no material resolved again.
        let resolved = meshes.stats.materials_resolved;
        let first_region_only = RegionMask { permutations: (0..model.regions.len()).map(|at| (at == 0).then_some(0)).collect() };
        let other = meshes.build(&mut scene, &model, &first_region_only);
        eprintln!("NOTE {}", meshes.stats);
        assert_eq!(meshes.stats.models_loaded, 1, "two placements of one model load it once");
        assert_eq!(meshes.stats.materials_resolved, resolved, "no render method resolved twice");
        if let Some((mesh, _)) = other.first() {
            let (a, b) = (&scene.meshes[first[0].0.0 as usize].desc, &scene.meshes[mesh.0 as usize].desc);
            assert!(Arc::ptr_eq(&a.vertices, &b.vertices) && Arc::ptr_eq(&a.indices, &b.indices), "one vertex array for every mesh of a model");
            assert!(b.parts.len() <= a.parts.len());
        }
        let none = RegionMask { permutations: vec![None; model.regions.len()] };
        assert!(meshes.build(&mut scene, &model, &none).is_empty(), "a mask drawing no region draws nothing");
        assert_eq!(meshes.stats.models_loaded, 1);
    }

    /// zanzibar's container (`crate_tech_semi_short_closed`): its TRAXUS logo
    /// is a part drawn with `panel_logo_decal`, a pre-lighting decal. A
    /// level object's materials build decals, so the logo answers the decal
    /// pass the level's object albedo decals stage draws
    /// (`c_object_renderer::render_albedo_decals`); before, the method was
    /// refused and the logo never drew. Control: the body's `panel_crate`
    /// draws its albedo pass and no decal pass.
    #[test]
    fn a_level_object_draws_its_decal_parts() {
        use blam_render::render_methods::render_method_submit::ALBEDO;
        use blam_render::render_methods::render_method_submit::DECAL;
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo3) else {
            eprintln!("a_level_object_draws_its_decal_parts: kit skipped");
            return;
        };
        let render_model = "objects\\gear\\human\\industrial\\crate_tech_semi_short_closed\\crate_tech_semi_short_closed".to_owned();
        let regions = vec![("default".to_owned(), vec!["default".to_owned()])];
        let model = Halo3ObjectModel { render_model, lod_render_model: None, regions, markers: Vec::new(), missing_marker_gives_none: false, nodes: Vec::new() };
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let mut meshes = Halo3ObjectMeshes::new(&crate::app::model_preview::load::render_host::render_host(), &source, &mut shaders, DepthConvention::Direct, None);
        let mut scene = Scene::default();
        assert_eq!(meshes.build(&mut scene, &model, &RegionMask::default()).len(), 1, "{:?}", meshes.notes);
        assert!(!meshes.notes.iter().any(|note| note.contains("panel_logo_decal")), "the logo is refused: {:?}", meshes.notes);
        let method = |name: &str| {
            let at = meshes.made_materials().iter().find(|((path, _), _)| path.rsplit('\\').next().and_then(|last| last.split('.').next()) == Some(name)).and_then(|(_, made)| *made).map(|(id, _)| id);
            let at = at.unwrap_or_else(|| panic!("{name} built: {:?}", meshes.notes));
            meshes.built_materials().iter().find(|(id, _)| *id == at).map(|(_, m)| Arc::clone(m)).expect("kept")
        };
        let logo = method("panel_logo_decal");
        assert!(logo.decal(), "the logo draws as a pre-lighting decal");
        let body = method("panel_crate");
        assert!(!body.decal() && body.entries().iter().any(|(entry, _)| *entry == ALBEDO), "control: the body is opaque");
        assert!(!body.entries().iter().any(|(entry, _)| *entry == DECAL));
    }

    /// salvation's sky (`levels\multi\salvation\sky\sky`): its mesh 1,
    /// `tower_shadow` (alpha blend, a pure blue albedo with the shadow in its
    /// alpha), is flagged `mesh has vertex color` and bakes every vertex
    /// black. The game draws it with `static_per_vertex_color` (`vert_color
    /// · albedo`: black, so the blend only darkens the sand), so its parts
    /// build in a mesh of their own with the colour stream bound and their
    /// material's lit pass is that entry, on the colour stream's layout.
    /// Control: a plain mesh's material (the tower, `salvation_tower`, mesh
    /// 3) keeps its probe-lit `static_sh` on the plain layout, which lit
    /// the shadow's blue albedo by the bright sky probe.
    #[test]
    fn a_vertex_coloured_sky_mesh_draws_static_per_vertex_color() {
        use blam_render::render_methods::render_method_submit::VERTEX_COLOR_ENTRY_SOURCE;
        use blam_render::render_methods::render_method_submit::vertex_color_layout_id;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render::render_mesh::StreamKind;
        use blam_render::render_methods::render_method_submit::VertexKind;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo3) else {
            eprintln!("a_vertex_coloured_sky_mesh_draws_static_per_vertex_color: kit skipped");
            return;
        };
        let render_model = "levels\\multi\\salvation\\sky\\sky".to_owned();
        let tag = crate::app::export::load_referenced_tag_from_source(&source, &render_model, "render_model", *b"mode").expect("the sky reads");
        let regions: Vec<(String, Vec<String>)> = blam_sim::tag_files::tag_fields::elements(tag.root(), "regions")
            .into_iter()
            .map(|region| {
                let permutations = blam_sim::tag_files::tag_fields::elements(region, "permutations").into_iter().map(|p| p.read_string_id("name").unwrap_or_default()).collect();
                (region.read_string_id("name").unwrap_or_default(), permutations)
            })
            .collect();
        let model = Halo3ObjectModel { render_model, lod_render_model: None, regions, markers: Vec::new(), missing_marker_gives_none: false, nodes: Vec::new() };
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let mut meshes = Halo3ObjectMeshes::new(&crate::app::model_preview::load::render_host::render_host(), &source, &mut shaders, DepthConvention::Direct, None);
        let mut scene = Scene::default();
        let built = meshes.build(&mut scene, &model, &RegionMask::default());
        for note in &meshes.notes {
            eprintln!("NOTE {note}");
        }
        assert_eq!(built.len(), 2, "a plain mesh and a vertex-coloured one");
        let built_of = |material: MaterialId| meshes.built_materials().iter().find(|(id, _)| *id == material).map(|(_, m)| Arc::clone(m));
        let source_of = |material: MaterialId, entry: EntryName| -> Option<String> {
            built_of(material)?.entries().iter().find(|(known, _)| *known == entry).map(|(_, name)| name.clone())
        };
        let plain = &scene.meshes[built[0].0.0 as usize].desc;
        let colored = &scene.meshes[built[1].0.0 as usize].desc;
        assert!(plain.streams.is_empty(), "control: the plain mesh binds no stream");
        assert_eq!(colored.streams.len(), 1);
        assert_eq!(colored.streams[0].kind, Some(StreamKind::VertexColor));
        let colors = colored.streams[0].bytes.as_ref().expect("bound");
        assert_eq!(colors.len(), colored.vertices.len() / SKINNED_STRIDE as usize * 12, "a colour a vertex");
        let preview = &meshes.loaded_preview(&model.render_model).expect("loaded");
        // The tower shadow's parts: every vertex they name is black.
        let shadow = preview.materials.iter().position(|m| m.shader_path.ends_with("tower_shadow")).expect("the tower shadow's material");
        let shadow_batches: Vec<_> = preview.h3.vertex_color_batches.iter().filter(|&&at| usize::from(preview.batches[at].material_index) == shadow).collect();
        assert!(!shadow_batches.is_empty(), "the tower shadow is a vertex-coloured mesh's");
        for &&at in &shadow_batches {
            let batch = &preview.batches[at];
            for &vertex in &preview.indices[batch.index_start as usize..(batch.index_start + batch.index_count) as usize] {
                assert_eq!(preview.h3.vertex_colors[vertex as usize], [0.0; 3], "the shadow bakes black");
            }
        }
        let shadow_part = colored.parts.iter().find(|part| built_of(part.material).is_some_and(|m| m.blended())).expect("a blended vertex-coloured part");
        assert_eq!(source_of(shadow_part.material, LIT).as_deref(), Some(VERTEX_COLOR_ENTRY_SOURCE));
        let lit_layout = |material: MaterialId| scene.materials[material.0 as usize].passes.pass(LIT, VertexKind::Skinned).map(|pass| pass.layout);
        assert_eq!(lit_layout(shadow_part.material), Some(vertex_color_layout_id()));
        // Control: the plain mesh's parts keep the probe-lit entry.
        let plain_part = plain.parts.first().expect("plain parts");
        assert_eq!(source_of(plain_part.material, LIT).as_deref(), Some("static_sh"));
        assert_eq!(lit_layout(plain_part.material), Some(skinned_layout().id()));
    }

    fn vertex(indices: [f32; 4], weights: [f32; 4]) -> RenderModelVertex {
        RenderModelVertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.25],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: indices,
            node_weights: weights,
        }
    }

    /// Records are 88 bytes; a weightless vertex rides the spare node at
    /// full weight; a weighted index at or past the spare is refused.
    #[test]
    fn vertices_pack_with_a_spare_for_the_weightless() {
        let bytes = skinned_vertices(&[vertex([3.0, 1.0, 0.0, 0.0], [0.75, 0.25, 0.0, 0.0]), vertex([0.0; 4], [0.0; 4])], 69).unwrap();
        assert_eq!(bytes.len(), 2 * SKINNED_STRIDE as usize);
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(&bytes, 56), float(&bytes, 60), float(&bytes, 64)), (3.0, 1.0, 0.0));
        assert_eq!(float(&bytes, 72), 0.75);
        let second = &bytes[SKINNED_STRIDE as usize..];
        assert_eq!((float(second, 56), float(second, 68)), (69.0, 69.0));
        assert_eq!(float(second, 72), 1.0);
        assert!(skinned_vertices(&[vertex([69.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])], 69).is_err());
        assert!(skinned_vertices(&[vertex([80.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0])], 69).is_ok(), "an unweighted index is never read");
    }

    /// A skeleton past what `Nodes` holds before its spare (ODST's Engineer
    /// weights node 84, switch-failures-3) is split by part: `names_past`
    /// finds it, and the PRT stream follows the copied vertices to their
    /// sources. The controls: a vertex within the block, or an unweighted
    /// index past it, needs no split; without a split the stream is as it was.
    #[test]
    fn a_skeleton_past_the_block_splits_by_part() {
        use blam_sim::geometry::geometry_definitions::COEFFICIENTS;
        let vertices = [vertex([84.0, 2.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]), vertex([2.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])];
        assert!(names_past(&vertices, 69));
        assert!(!names_past(&vertices[1..], 69), "the control: within the block");
        assert!(!names_past(&[vertex([84.0, 0.0, 0.0, 0.0], [0.0; 4])], 69), "an unweighted index is never read");
        let prt: Vec<[f32; COEFFICIENTS]> = (0..3).map(|v| [v as f32; COEFFICIENTS]).collect();
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let split = prt_bytes(&prt, Some(&[2, 0]));
        assert_eq!(split.len(), 2 * COEFFICIENTS * 4);
        assert_eq!((float(&split, 0), float(&split, COEFFICIENTS * 4)), (2.0, 0.0));
        let whole = prt_bytes(&prt, None);
        assert_eq!(whole.len(), 3 * COEFFICIENTS * 4);
        assert_eq!(float(&whole, COEFFICIENTS * 4), 1.0);
    }
}
