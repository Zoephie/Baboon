//! Halo 4's object imposters: the kit test that reads through Baboon's kits. The draw is blam-render's `render::render_objects_halo4::imposters`; the model LOD read is blam-sim's `objects::object_lod_halo4`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::imposters::object_imposter_layout;
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::imposters::read_imposter_geometry;
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::imposters::*;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::Arc;
    #[allow(unused_imports)]
    use std::sync::atomic::{AtomicU32, Ordering};
    #[allow(unused_imports)]
    use blam_sim::geometry::geometry_sampling::object_struct;
    #[allow(unused_imports)]
    use blam_sim::objects::object_lod_halo4::{EPSILON, H4ModelLodRead, Halo4ImposterPolicy, Halo4ModelLod, Halo4ModelLodFields, halo4_lod_distance, halo4_model_bounding_radius, impo_matches, read_model_lod, region_meshes};
    #[allow(unused_imports)]
    use blam_tags::{TagFieldData, TagFile};
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::h4_stencil_mode;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::share_slot_samplers;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::translated_pass;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::ALBEDO_TARGET;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::NORMAL_TARGET;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4LevelGlobals;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_sim::tag_files::tag_fields::elements;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Value;
    #[allow(unused_imports)]
    use blam_render::render::lighting_interface_halo4::h4_frame_value;
    #[allow(unused_imports)]
    use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::h4_explicit_path;
    #[allow(unused_imports)]
    use crate::app::model_preview::load::reader::TagReader;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::constant_texture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MemberValue;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::node_rows;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::write_member;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_SELECT;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_STENCIL_REFERENCE;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_TAGS;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::PassState;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::Aabb;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::BoundingSphere;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::SphereTest;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::sphere_test;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::DistanceFade;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::DrawContext;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexAttribute;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexFormat;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::FadeRange;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::Instance;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::InstanceLighting;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshPart;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::PartKind;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::PassRef;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::PickId;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::VertexKind;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::PassFilter;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::Select;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageView;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetSet;
    #[allow(unused_imports)]
    use blam_shade::interface::WgpuInterface;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;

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
