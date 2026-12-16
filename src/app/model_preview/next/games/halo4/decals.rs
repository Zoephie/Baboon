//! Halo 4's decals: the kit tests that read through Baboon's kits. The draw is blam-render's `effects::decals_halo4`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[allow(unused_imports)]
    use blam_render::effects::decals_halo4::*;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::Arc;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals_halo4::{Halo4DecalInputs, Halo4DecalMesh, Halo4Decals};
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::share_slot_samplers;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::translated_pass;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::ALBEDO_TARGET;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::H4Exposure;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::H4Slot;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::NORMAL_TARGET;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::h4_level_frame_value;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::LIT;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::h4_level_layout;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::normal_axis;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::write_mat3;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_sim::render::render_blend::Gen3Blend;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::Gen3Material;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3MaterialDialect;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Value;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Values;
    #[allow(unused_imports)]
    use blam_sim::render_methods::material_submit_halo4::DrawnObject;
    #[allow(unused_imports)]
    use blam_sim::render_methods::material_submit_halo4::H4Draw;
    #[allow(unused_imports)]
    use blam_sim::render_methods::material_submit_halo4::blend_constant;
    #[allow(unused_imports)]
    use blam_sim::render_methods::material_halo4::h4_blend;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::resolve_h4_effect_material;
    #[allow(unused_imports)]
    use crate::app::model_preview::load::reader::TagReader;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    #[allow(unused_imports)]
    use blam_render::effects::decals::DECAL_FLOAT_BIAS;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::constant_texture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MemberValue;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::camera_matrices;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::material_texture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::pass_state;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::sampler_groups;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::write_member;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::BlendKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::StencilKey;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::PassState;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::Aabb;
    #[allow(unused_imports)]
    use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::DrawContext;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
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
    use blam_render::render::render_stages::TargetSet;
    #[allow(unused_imports)]
    use blam_shade::interface::WgpuInterface;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;
    #[allow(unused_imports)]
    use blam_sim::render::lighting_interface_halo4::DEFAULT_LIT_CLEAR;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::h4_level_frame;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals_halo4::Halo4DecalVertex;

    /// With the Halo 4 kit: the kit's decal shaders translate, link and
    /// validate in naga on both vertex passes of `_default`; a technique the
    /// shader lacks is refused (the control).
    #[test]
    fn halo4_decal_shaders_validate_in_naga() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_decal_shaders_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        for shader in ["shaders\\material_shaders\\decals\\base", "shaders\\material_shaders\\decals\\normal", "shaders\\material_shaders\\decals\\palette_alpha"] {
            for pass in ["world", "flat_world"] {
                let (stages, _, _, interface) = translated_pass(&mut shaders, shader, shader, "_default", (pass, "_default"), &[], &|_: &str| 0, "halo4 decal test").unwrap_or_else(|e| panic!("{shader} {pass}: {e}"));
                eprintln!("NOTE {shader} {pass}: {} block bytes, {} textures", interface.block.as_ref().map_or(0, |b| b.size), interface.textures.len());
                for stage in &stages {
                    let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                    let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                    if let Err(e) = naga_check(source, kind) {
                        panic!("{shader} {pass}: {e}");
                    }
                }
            }
        }
        assert!(translated_pass(&mut shaders, "shaders\\material_shaders\\decals\\base", "shaders\\material_shaders\\decals\\base", "albedo", ("world", "_default"), &[], &|_: &str| 0, "halo4 decal test").is_err());
    }

    /// With the Halo 4 kit: Valhalla's `cracks_tough_valhalla` decal
    /// (`decals\base_alpha_normal`, `DECAL_OUTPUT_NORMAL`) reads
    /// `ps_worldspace_normal_axis`, and its block carries the camera's axes
    /// (`normal_axis`, as the level materials write it): orthonormal columns,
    /// so `EncodeWorldspaceNormal`'s `normalize(mul(n, axis))` is finite for
    /// a ground normal. The control: the zero matrix the block held before
    /// (F18, Valhalla's black cracks) encodes that normal as NaN.
    #[test]
    fn valhalla_crack_decal_writes_the_worldspace_normal_axis() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_tags::math::RealPoint3d;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo4) else {
            eprintln!("valhalla_crack_decal_writes_the_worldspace_normal_axis: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let definition = read_definition(&mut shaders, &source, "environments\\shared\\decals\\weathering\\cracks_tough_valhalla", 0, false, 0.000_1).expect("the crack decal builds");
        let material = H4DecalMaterial { definition: Arc::new(definition), exposure: Arc::new(H4Exposure::preview()) };
        let member = material.definition.interface.block.as_ref().and_then(|b| b.members.iter().find(|m| m.name == "ps_worldspace_normal_axis")).cloned().expect("the normal-output decal reads the normal axis");
        // The user's camera at the cracks (F18 shot 257).
        let view = FlyingCamera { position: RealPoint3d { x: 138.19, y: 93.0, z: 7.76 }, yaw: 2.727, pitch: -0.314, fov_y: 1.2, speed: 1.0 }.view([640, 360]);
        let bytes = material.block_at(&view, 0.0);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let axis: [[f32; 3]; 3] = std::array::from_fn(|c| std::array::from_fn(|r| float(member.offset as usize + c * 16 + r * 4)));
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let expected = normal_axis(&camera_to_world);
        assert_eq!(axis.concat(), expected.to_vec(), "the camera's axes, column by column");
        for column in axis {
            let length = column.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((length - 1.0).abs() < 1e-4, "a unit column: {axis:?}");
        }
        // `EncodeWorldspaceNormal` (DX11): normalize(mul(n, axis)), the
        // Lambert rescale; `mul(row vector, float3x3)` reads the columns as
        // GLSL holds them.
        let encode = |n: [f32; 3], axis: [[f32; 3]; 3]| -> [f32; 2] {
            let t: [f32; 3] = std::array::from_fn(|c| n[0] * axis[c][0] + n[1] * axis[c][1] + n[2] * axis[c][2]);
            let l = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
            let t = t.map(|v| v / l);
            let rescale = (t[2] * 8.0 + 8.0).max(0.0).sqrt();
            let scale = if rescale > 0.0 { rescale } else { 1.0 };
            [t[0] / scale + 512.0 / 1023.0, t[1] / scale + 512.0 / 1023.0]
        };
        let up = [0.0, 0.0, 1.0];
        assert!(encode(up, axis).iter().all(|v| v.is_finite()), "the ground's normal encodes");
        assert!(encode(up, [[0.0; 3]; 3]).iter().all(|v| v.is_nan()), "the control: the zero axis gives NaN");
    }

    /// With the Halo 4 kit: `ca_warhouse`'s and `z11_valhalla`'s decals dress
    /// as meshes and materials (every mesh one instance, tagged by its call,
    /// in a cluster) with their stages. The control: no decals add no
    /// instance, material or stage.
    #[test]
    fn warhouse_and_valhalla_decals_dress() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::structures::structure_runtime_decals_halo4::halo4_decals_load;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo4) else {
            eprintln!("warhouse_and_valhalla_decals_dress: kit skipped (no Halo 4 kit)");
            return;
        };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let exposure = Arc::new(H4Exposure::preview());
        for scenario in ["levels\\multi\\ca_warhouse\\ca_warhouse", "levels\\multi\\z11_valhalla\\z11_valhalla"] {
            let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
            let (inputs, decals) = halo4_decals_load(&provider, &level);
            let mut scene = Scene::default();
            let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let built = h4_decals_layer(&mut scene, &decals, &inputs, &source, &mut shaders, &exposure);
            println!("{scenario}: engine {:?}; built {} decals ({} albedo, {} lit), {} triangles, {} materials, {} left out", decals.counts, built.decals, built.albedo, built.post_lighting, built.triangles, built.materials, built.left_out);
            for note in built.notes.iter().take(10) {
                println!("NOTE {note}");
            }
            assert!(built.decals > 0 && built.materials > 0, "{scenario}: no decal dressed");
            assert!(built.left_out * 10 <= built.decals, "{scenario}: {} of {} decals left out", built.left_out, built.decals);
            assert_eq!(scene.instances.len(), built.decals);
            assert!(scene.instances.iter().all(|i| i.tags == DrawableTags::DECAL || i.tags == DrawableTags::DECAL_LIT));
            assert!(scene.instances.iter().filter(|i| i.cluster.is_some()).count() * 10 >= built.decals * 9, "{scenario}: decals outside every cluster");
            assert!(!built.stages().is_empty());
            let mut bare = Scene::default();
            let none = h4_decals_layer(&mut bare, &Halo4Decals::default(), &inputs, &source, &mut shaders, &exposure);
            assert!(bare.instances.is_empty() && bare.materials.is_empty() && none.stages().is_empty(), "the control: no decals, nothing added");
        }
    }
}
