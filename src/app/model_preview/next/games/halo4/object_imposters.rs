//! Halo 4's object imposters: the kit test that reads through Baboon's kits. The draw is blam-render's `render::render_objects_halo4::imposters`; the model LOD read is blam-sim's `objects::object_lod_halo4`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    use blam_render::render::render_objects_halo4::imposters::object_imposter_layout;
    use blam_render::render::render_objects_halo4::imposters::read_imposter_geometry;
    use blam_render::render::render_objects_halo4::imposters::*;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use crate::app::model_preview::load::reader::TagReader;

    use crate::app::model_preview::harness::kit::kit_source;
    use blam_tags::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    /// With the Halo 4 kit: explicit 116 is `render_imposter`, its
    /// `_default` technique translates and validates on the
    /// `object_imposter` pass, reading the brightness constant; a technique
    /// it lacks is refused (the control). A kit imposter reads (vertices,
    /// a span per permutation, its own layout as its render model's).
    #[test]
    fn halo4_object_imposter_pass_and_geometry() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_object_imposter_pass_and_geometry: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let (pass, interface, stages, path) = h4_object_imposter_pass(&mut shaders, &source, "_default").unwrap_or_else(|e| panic!("_default: {e}"));
        let members: Vec<&str> = interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
        eprintln!("NOTE explicit {OBJECT_IMPOSTER_EXPLICIT}: {path}; members {members:?}; textures {:?}", interface.textures.iter().map(|t| t.name.as_str()).collect::<Vec<_>>());
        assert!(path.contains("render_imposter"), "explicit {OBJECT_IMPOSTER_EXPLICIT} is {path}");
        assert_eq!(pass.layout, object_imposter_layout().unwrap().id());
        assert!(members.iter().any(|m| m.contains("imposter_adjustment_constants")), "the brightness is read: {members:?}");
        for stage in &stages {
            let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
            let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
            if let Err(e) = naga_check(source, kind) {
                panic!("_default: {e}");
            }
        }
        assert!(h4_object_imposter_pass(&mut shaders, &source, "no_such_technique").is_err());
        let reader = TagReader::new(&source);
        let path = r"environments\shared\crates\cov\cov_antennae2\cov_antennae2";
        let Ok(impo) = reader.load(path, "imposter_model", *b"impo") else {
            eprintln!("halo4_object_imposter_pass_and_geometry: {path} not in this kit");
            return;
        };
        let geometry = read_imposter_geometry(&impo).expect("the antenna's imposter reads");
        let records = geometry.vertices.len() / OBJECT_IMPOSTER_STRIDE as usize;
        println!("{path}: {records} vertices, {} indices, spans {:?}, bounds {:?}", geometry.indices.len(), geometry.spans, geometry.bounds);
        assert!(records > 100 && geometry.indices.len() >= 3 && geometry.indices.len().is_multiple_of(3));
        assert!(geometry.indices.iter().all(|&i| (i as usize) < records));
        assert!(geometry.spans.iter().flatten().any(Option::is_some));
        // Decompressed: the bounds are the compression box's, not 0..1.
        assert!(geometry.bounds.max[2] - geometry.bounds.min[2] > 1.2, "{:?}", geometry.bounds);
    }
}
