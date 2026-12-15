//! A model's stand-in (Halo 3's and ODST's `lod_render_model`) is the
//! engine's (`models::model_definitions`); its kit tests read through the
//! preview's load.

pub(super) use blam_sim::models::model_definitions::append_lod_model;

#[cfg(test)]
mod tests {
    use blam_sim::models::models::RenderModelLayer;
    use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
    use crate::core::game::GameId;

    #[test]
    fn a_stand_ins_error_points_bind_to_the_models_nodes_by_name() {
        use blam_sim::models::models::ModelErrorPoint;
        use blam_sim::models::models::ModelErrorPrimitive;
        use blam_sim::models::models::ModelErrorShape;
        use blam_sim::models::models::LoadedRenderModel;
        use blam_sim::models::render_model_markers::RenderModelPreviewNode;
        let node = |name: &str| RenderModelPreviewNode { name: name.to_owned(), ..Default::default() };
        let mut preview = LoadedRenderModel {
            nodes: vec![node("root"), node("hand")],
            ..Default::default()
        };
        let stand_in = LoadedRenderModel {
            nodes: vec![node("HAND")],
            errors: vec![ModelErrorPrimitive {
                label: "open edge".into(),
                non_critical: false,
                color: [255; 4],
                layer: RenderModelLayer::Render,
                shape: ModelErrorShape::Point(ModelErrorPoint {
                    position: [0.0; 3],
                    node_indices: [0, -1, -1, -1],
                    node_weights: [1.0, 0.0, 0.0, 0.0],
                }),
            }],
            ..Default::default()
        };
        blam_sim::models::model_definitions::append_stand_in(&mut preview, stand_in, RenderModelLayer::LodModel);
        let ModelErrorShape::Point(point) = &preview.errors[0].shape else {
            panic!("a point");
        };
        assert_eq!(point.node_indices, [1, -1, -1, -1]);
        assert_eq!(preview.errors[0].layer, RenderModelLayer::LodModel);
    }

    /// A stand-in's instanced geometry draws with it, chosen by the model's
    /// own instance mask at the same placement number.
    #[test]
    fn a_stand_ins_instances_draw_by_the_models_instance_mask() {
        use crate::app::model_preview::state::ModelPreviewState;
        use blam_sim::models::render_model_markers::ModelRegionSelection;
        use blam_sim::models::models::LoadedRenderModel;
        use blam_sim::models::models::RenderModelBatch;
        use blam_sim::models::models::RenderModelVertex;
        let batch = |region: &str| RenderModelBatch {
            region_name: region.to_owned(),
            permutation_name: if region.is_empty() { String::new() } else { "base".to_owned() },
            material_index: 0,
            index_start: 0,
            index_count: 3,
            flat_color: None,
            layer: RenderModelLayer::Render,
            outline: Default::default(),
            sort_position: None,
        };
        let mut preview = LoadedRenderModel {
            vertices: vec![RenderModelVertex::default(); 3],
            indices: vec![0, 1, 2],
            batches: vec![batch("hull")],
            ..Default::default()
        };
        preview.instances.variants = vec![0b10];
        preview
            .instances
            .masks
            .entry("hull".to_owned())
            .or_default()
            .insert("base".to_owned(), 0b11);
        // The stand-in: one region batch, then an instance batch of its
        // placement 1, and one of placement 0 the variant does not choose.
        let mut stand_in = LoadedRenderModel {
            vertices: vec![RenderModelVertex::default(); 3],
            indices: vec![0, 1, 2],
            batches: vec![batch("hull"), batch(""), batch("")],
            ..Default::default()
        };
        stand_in.instances.batches.insert(1, 1);
        stand_in.instances.batches.insert(2, 0);
        blam_sim::models::model_definitions::append_stand_in(&mut preview, stand_in, RenderModelLayer::LodModel);
        assert_eq!(preview.instances.batches.get(&2), Some(&1));
        assert_eq!(preview.instances.batches.get(&3), Some(&0));

        let mut state = ModelPreviewState {
            selected_variant: Some(0),
            show_render: true,
            show_lod_model: true,
            ..Default::default()
        };
        state.region_selections.insert(
            "hull".to_owned(),
            ModelRegionSelection { enabled: true, permutation: "base".to_owned() },
        );
        let visible = crate::app::model_preview::frame::visible_batch_indices(&preview, &state);
        assert_eq!(visible, [1, 2], "the stand-in's hull and its chosen instance");
    }

    /// Halo 3's Covenant cruiser names an LOD render model: it loads on its
    /// own layer, bound to the cruiser's nodes, and counts apart.
    #[test]
    fn a_shipped_model_carries_its_lod_model() {
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let path = r"objects\vehicles\cov_cruiser\cov_cruiser";
        let data = kit_preview(&root, GameId::Halo3, path, "model", *b"hlmt");
        let preview = &data.preview;
        let lod = preview.lod_model.as_ref().expect("an LOD model");
        assert!(lod.path.ends_with("cov_cruiser_lod"), "{lod:?}");
        assert_eq!(lod.missing, None);
        assert!(lod.triangles > 0 && lod.vertices > 0, "{lod:?}");
        let on_layer = |layer| preview.batches.iter().filter(move |batch| batch.layer == layer);
        assert!(on_layer(RenderModelLayer::LodModel).count() > 0);
        assert!(on_layer(RenderModelLayer::Render).count() > 0);
        let nodes = preview.nodes.len() as f32;
        assert!(
            preview.vertices[preview.vertices.len() - lod.vertices..]
                .iter()
                .all(|vertex| vertex.node_indices.iter().all(|&node| node < nodes.max(1.0))),
            "an LOD vertex binds past the cruiser's nodes"
        );
    }
}
