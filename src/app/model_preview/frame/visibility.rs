//! Which batches, instances, markers and layers a frame draws.

use blam_sim::models::models::LoadedRenderModel;
use blam_render::render_methods::render_method_submit::ResolvedMaterial;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::models::RenderModelLayer;

/// Leave out what only a shield draws, once the materials are known.
pub(in crate::app::model_preview) fn without_shield_parts(
    visible: &mut Vec<usize>,
    preview: &LoadedRenderModel,
    textures: Option<&[ResolvedMaterial]>,
) {
    let Some(textures) = textures else {
        return;
    };
    visible.retain(|&batch| {
        let material = preview
            .batches
            .get(batch)
            .map_or(0, |batch| batch.material_index as usize);
        !textures
            .get(material)
            .is_some_and(|texture| texture.shield_only)
    });
}

/// The batches the current toggles and region selections draw.
///
/// The overlay toggles are draw-time filters: the collision and physics
/// layers sit merged in the geometry from the moment the worker delivers
/// them, and showing or hiding them costs one batch-list rebuild — not the
/// tag re-reads that froze the frame when the toggles re-merged the preview.
/// Gated on `overlays_loaded` so a standalone collision/physics tag — whose
/// MAIN content uses these region names — is never filtered.
///
/// An overlay region shares its selection with the render region of the same
/// name, so it follows the variant when its permutations are named like the
/// render model's. When they aren't — a Halo CE gbxmodel names its monitor
/// permutations `monitor`/`lightning-100` while the collision model's only
/// one is `__base` — the selected name matches no overlay batch, and the
/// overlay draws its region's first permutation instead of vanishing.
pub(in crate::app::model_preview) fn visible_batch_indices(
    preview: &LoadedRenderModel,
    state: &ModelPreviewState,
) -> Vec<usize> {
    let overlay_has_selected = |layer: RenderModelLayer, region: &str, permutation: &str| {
        preview.batches.iter().any(|batch| {
            batch.layer == layer
                && batch.region_name == region
                && batch.permutation_name == permutation
        })
    };
    let overlay_first_permutation = |layer: RenderModelLayer, region: &str| {
        preview
            .batches
            .iter()
            .find(|batch| batch.layer == layer && batch.region_name == region)
            .map(|batch| batch.permutation_name.as_str())
    };
    let instances = visible_instances(preview, state);
    preview
        .batches
        .iter()
        .enumerate()
        .filter_map(|(index, batch)| {
            if !model_layer_visible(state, batch.layer) {
                return None;
            }
            if let Some(instance) = preview.instances.batches.get(&index) {
                // A mask holds 128 placements; one past them is never chosen.
                let chosen = u32::try_from(*instance)
                    .ok()
                    .and_then(|shift| instances.checked_shr(shift));
                return (chosen.unwrap_or(0) & 1 != 0).then_some(index);
            }
            let selection = state.region_selections.get(&batch.region_name)?;
            if !selection.enabled {
                return None;
            }
            if selection.permutation == batch.permutation_name {
                return Some(index);
            }
            // An overlay or stand-in without the permutation picked draws
            // its first.
            let is_overlay = matches!(
                batch.layer,
                RenderModelLayer::LodModel | RenderModelLayer::Imposter
            ) || (state.overlays_loaded && batch.layer != RenderModelLayer::Render);
            (is_overlay
                && !overlay_has_selected(batch.layer, &batch.region_name, &selection.permutation)
                && overlay_first_permutation(batch.layer, &batch.region_name)
                    == Some(batch.permutation_name.as_str()))
            .then_some(index)
        })
        .collect()
}

/// `model_compute_instance_bitfield_visible`: what the selected permutations
/// allow of what the variant's instance group chose.
fn visible_instances(preview: &LoadedRenderModel, state: &ModelPreviewState) -> u128 {
    let instances = &preview.instances;
    let chosen = state
        .selected_variant
        .and_then(|variant| instances.variants.get(variant));
    let allowed = state
        .region_selections
        .iter()
        .filter(|(_, selection)| selection.enabled);
    let allowed = allowed.filter_map(|(region, selection)| {
        instances
            .masks
            .get(region.as_str())?
            .get(selection.permutation.as_str())
    });
    chosen.copied().unwrap_or(0) & allowed.fold(0, |mask, permutation| mask | permutation)
}

#[allow(unused_imports)]
use blam_sim::models::render_model_markers::marker_active;

pub(in crate::app::model_preview) fn model_layer_visible(
    state: &ModelPreviewState,
    layer: RenderModelLayer,
) -> bool {
    // The LOD model is drawn in the render model's place, and only while
    // the render model is shown.
    let lod_swapped = state.show_lod_model && state.show_render;
    if layer == RenderModelLayer::LodModel {
        return lod_swapped;
    }
    if layer == RenderModelLayer::Render && lod_swapped {
        return false;
    }
    if layer == RenderModelLayer::Imposter {
        return state.show_imposter;
    }
    if !state.overlays_loaded {
        // A bare render/collision/physics tag is the primary preview, not an
        // optional overlay. `show_render` remains true for that path.
        return state.show_render;
    }
    match layer {
        RenderModelLayer::Render => state.show_render,
        RenderModelLayer::Collision => state.show_collision,
        RenderModelLayer::Physics => state.show_physics,
        RenderModelLayer::LodModel => lod_swapped,
        RenderModelLayer::Imposter => state.show_imposter,
    }
}

#[cfg(test)]
mod tests {
    use blam_render::render_methods::render_method_submit::ResolvedMaterial;
    use blam_sim::models::models::RenderModelLayer;
    use blam_sim::models::models::LoadedRenderModel;
    use blam_sim::models::models::RenderModelBatch;
    use crate::app::model_preview::state::ModelPreviewState;
    use blam_sim::models::render_model_markers::ModelRegionSelection;
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn a_shields_parts_leave_the_ordinary_passes_once_materials_are_known() {
        let batch = |material_index| RenderModelBatch {
            material_index,
            ..Default::default()
        };
        let preview = LoadedRenderModel {
            batches: vec![batch(0), batch(1), batch(0)],
            ..Default::default()
        };
        let textures = [
            ResolvedMaterial::default(),
            ResolvedMaterial::from(blam_sim::render_methods::material_resolve::textures::MaterialTextures {
                shield_only: true,
                ..Default::default()
            }),
        ];
        let mut visible = vec![0, 1, 2];
        without_shield_parts(&mut visible, &preview, None);
        assert_eq!(visible, [0, 1, 2], "nothing is known yet");
        without_shield_parts(&mut visible, &preview, Some(&textures));
        assert_eq!(visible, [0, 2]);
    }

    /// The instances drawn are those the variant's group chose and an
    /// enabled region's selected permutation allows; a disabled region's or
    /// an unselected permutation's mask allows none.
    #[test]
    fn the_selected_permutations_masks_allow_the_variants_instances() {
        let mut preview = LoadedRenderModel::default();
        preview.instances.variants = vec![0b1111];
        let masks = &mut preview.instances.masks;
        masks.entry("hull".to_owned()).or_default().insert("base".to_owned(), 0b0011);
        masks.entry("hull".to_owned()).or_default().insert("damaged".to_owned(), 0b0100);
        masks.entry("gun".to_owned()).or_default().insert("base".to_owned(), 0b1000);
        let mut state = ModelPreviewState { selected_variant: Some(0), ..Default::default() };
        let select = |enabled: bool, permutation: &str| ModelRegionSelection { enabled, permutation: permutation.to_owned() };
        state.region_selections.insert("hull".to_owned(), select(true, "base"));
        state.region_selections.insert("gun".to_owned(), select(false, "base"));
        assert_eq!(visible_instances(&preview, &state), 0b0011);
        state.region_selections.insert("gun".to_owned(), select(true, "base"));
        assert_eq!(visible_instances(&preview, &state), 0b1011);
        state.region_selections.insert("hull".to_owned(), select(true, "missing"));
        assert_eq!(visible_instances(&preview, &state), 0b1000);
    }

    #[test]
    fn a_marker_of_one_permutation_goes_with_that_permutation() {
        let selections = HashMap::from([(
            "f_hull".to_owned(),
            ModelRegionSelection {
                enabled: true,
                permutation: "base".to_owned(),
            },
        )]);
        let of = |region: &str, permutation: &str| (region.to_owned(), permutation.to_owned());
        assert!(marker_active(&of("f_hull", "base"), &selections));
        assert!(!marker_active(&of("f_hull", "minor"), &selections));
        assert!(!marker_active(&of("hull", "base"), &selections));
        let mut off = selections;
        off.get_mut("f_hull").unwrap().enabled = false;
        assert!(!marker_active(&of("f_hull", "base"), &off));
    }

    #[test]
    fn error_visibility_follows_its_owning_model_layer() {
        let mut state = ModelPreviewState {
            overlays_loaded: true,
            show_render: true,
            show_collision: false,
            show_physics: true,
            ..Default::default()
        };
        assert!(model_layer_visible(&state, RenderModelLayer::Render));
        assert!(!model_layer_visible(&state, RenderModelLayer::Collision));
        assert!(model_layer_visible(&state, RenderModelLayer::Physics));

        state.show_render = false;
        assert!(!model_layer_visible(&state, RenderModelLayer::Render));
        assert!(model_layer_visible(&state, RenderModelLayer::Physics));
    }

    #[test]
    fn the_lod_model_takes_the_render_models_place_while_it_is_shown() {
        let mut state = ModelPreviewState {
            show_render: true,
            ..Default::default()
        };
        let visible = |state: &ModelPreviewState| {
            [RenderModelLayer::Render, RenderModelLayer::LodModel]
                .map(|layer| model_layer_visible(state, layer))
        };
        assert_eq!(visible(&state), [true, false]);
        state.show_lod_model = true;
        assert_eq!(visible(&state), [false, true]);
        state.show_render = false;
        assert_eq!(visible(&state), [false, false], "hiding the render model hides both");
    }
}
