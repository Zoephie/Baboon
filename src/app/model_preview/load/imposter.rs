//! Reach's and Halo 2 Anniversary's imposters are the engine's
//! (`models::imposter_models_reach`); an `.imposter_model` opened on its own
//! is loaded as a preview here.

use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::data::model_preview_data;
use crate::app::TagEntry;
use blam_tags::TagFile;
pub(super) use blam_sim::models::imposter_models_reach::append_imposter;
pub(in crate::app::model_preview) use blam_sim::models::imposter_models_reach::imposter_model_geometry as build_imposter_preview;

/// An `.imposter_model` opened on its own.
pub(super) fn load_imposter_tag(
    tag: &TagFile,
    entry: &TagEntry,
) -> Result<ModelPreviewData, String> {
    let preview = build_imposter_preview(tag)?;
    Ok(model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests {
    use blam_sim::models::imposter_models_reach::triangle_color;
    use blam_sim::models::models::RenderModelLayer;
    use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
    use crate::core::game::GameId;

    #[test]
    fn a_triangle_takes_its_corners_rounded_colour() {
        let colors = [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let [red, green, blue] = triangle_color(&colors, [0, 1, 2]);
        assert!(red > 160 && red < 180, "{red}");
        assert_eq!(green, 0);
        assert!(blue > 75 && blue < 95, "{blue}");
        assert_eq!(triangle_color(&[], [0, 1, 2]), [128; 3]);
    }

    /// Reach's banshee: its imposter opens on its own tab, coloured from its
    /// baked vertices, and its `.model` carries it on the Imposter layer.
    #[test]
    fn a_shipped_imposter_draws_alone_and_with_its_model() {
        let Some(root) = kit_root(GameId::HaloReach) else {
            return;
        };
        let path = r"objects\vehicles\covenant\banshee\banshee";
        let alone = kit_preview(&root, GameId::HaloReach, path, "imposter_model", *b"impo");
        let preview = &alone.preview;
        assert!(preview.indices.len() / 3 > 100, "{} triangles", preview.indices.len() / 3);
        assert!(preview.regions.iter().any(|region| region.name == "region_00"));
        let colors: std::collections::HashSet<_> =
            preview.batches.iter().filter_map(|batch| batch.flat_color).collect();
        assert!(colors.len() > 4, "{colors:?}");

        let model = kit_preview(&root, GameId::HaloReach, path, "model", *b"hlmt");
        let imposter = model.preview.imposter.as_ref().expect("an imposter");
        assert_eq!(imposter.missing, None);
        assert_eq!(imposter.triangles, preview.indices.len() / 3);
        let on_layer = |layer| model.preview.batches.iter().filter(move |batch| batch.layer == layer);
        assert!(on_layer(RenderModelLayer::Imposter).count() > 0);
        // Every imposter batch names a material that exists, its own.
        assert!(preview.batches.iter().all(|batch| usize::from(batch.material_index) < preview.materials.len()));
        assert!(
            on_layer(RenderModelLayer::Imposter)
                .all(|batch| usize::from(batch.material_index) < model.preview.materials.len())
        );
        assert!(on_layer(RenderModelLayer::Render).count() > 0);
        assert!(
            !model.preview.regions.iter().any(|region| region.name.starts_with("region_")),
            "the imposter's regions joined the model's"
        );
        // Its parts take the model's names by position: region 3, the left
        // rudder, has the model's two permutations.
        let rudder: std::collections::BTreeSet<_> = on_layer(RenderModelLayer::Imposter)
            .filter(|batch| batch.region_name == "rudder_left")
            .map(|batch| batch.permutation_name.as_str())
            .collect();
        assert!(rudder.contains("default") && rudder.contains("major"), "{rudder:?}");
        assert!(
            on_layer(RenderModelLayer::Imposter)
                .all(|batch| !batch.region_name.starts_with("region_")),
            "an imposter part kept its own name"
        );
    }

    #[test]
    fn an_imposter_out_of_step_with_its_model_is_left_out() {
        use blam_sim::models::imposter_models_reach::take_model_names;
        use blam_sim::models::models::LoadedRenderModel;
        use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
        let region = |name: &str, permutations: &[&str]| RenderModelPreviewRegion {
            name: name.to_owned(),
            permutations: permutations.iter().map(|name| (*name).to_owned()).collect(),
        };
        let model = [region("hull", &["base", "damaged"])];
        let mut imposter = LoadedRenderModel {
            regions: vec![region("region_00", &["permutation_00"])],
            ..Default::default()
        };
        let error = take_model_names(&mut imposter, &model).unwrap_err();
        assert!(error.contains("generating again"), "{error}");
    }
}
