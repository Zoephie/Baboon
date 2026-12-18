//! The variant, region and permutation selection: which variant and
//! permutations a preview starts in, and which regions it draws.

use crate::app::ModelVariantRegionChoice;
use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::models::RenderModelLayer;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::load::PHYSICS_REGION;
use std::collections::HashMap;
pub(super) use blam_sim::models::models::{default_permutation_of, region_choice, selection_of};

/// The variant to select on load: the one the object is made as with no
/// variant asked for, by the game's one rule
/// ([`blam_sim::models::models::choose_variant_index`] with an empty name:
/// the object's `default model variant`, else the model's first;
/// `object_lookup_variant_index_from_name`, Ares `objects.cpp:3804`, and
/// `model_find_variant_by_name`, Ares `models.cpp:141`). A default the
/// model lacks finds none (the base selection), whatever the game: the
/// Reach / Halo 4 / H2AMP retry repeats that same default. A `.model`
/// previewed alone has no object default and takes the first. `None` also
/// for models with no variants (CE gbxmodels), which fall back to base
/// permutations.
/// The engine's `LoadedObject::default_variant_index` is the same rule.
pub(super) fn default_variant_index(data: &ModelPreviewData) -> Option<usize> {
    data.object.default_variant_index()
}

pub(super) fn reset_model_preview_selection(
    state: &mut ModelPreviewState,
    data: &ModelPreviewData,
    variant: Option<usize>,
) {
    state.selected_variant = variant;
    state.region_selections = compute_variant_selection(data, variant);
}

/// The region picks in `selections` that differ from what selecting
/// `variant` gives: what the user changed by hand, by region name, for a
/// reload of the same model to pick again ([`restore_region_picks`]).
pub(super) fn picks_beyond_variant(
    data: &ModelPreviewData,
    variant: Option<usize>,
    selections: &HashMap<String, ModelRegionSelection>,
) -> HashMap<String, ModelRegionSelection> {
    let given = compute_variant_selection(data, variant);
    selections
        .iter()
        .filter(|(region, selection)| given.get(*region) != Some(*selection))
        .map(|(region, selection)| (region.clone(), selection.clone()))
        .collect()
}

/// Pick `picks` again over `selections` (a model loaded again), by name: a
/// region the model no longer has is dropped, and a permutation it no
/// longer has leaves the region as its variant gives it (only a region
/// hidden by hand stays hidden).
pub(super) fn restore_region_picks(
    data: &ModelPreviewData,
    selections: &mut HashMap<String, ModelRegionSelection>,
    picks: HashMap<String, ModelRegionSelection>,
) {
    for (name, pick) in picks {
        let Some(region) = data.model.regions.iter().find(|region| region.name == name) else {
            continue;
        };
        let Some(kept) = selections.get_mut(&name) else {
            continue;
        };
        if region.permutations.contains(&pick.permutation) {
            *kept = pick;
        } else if !pick.enabled {
            kept.enabled = false;
        }
    }
}

/// The region selection (enabled + permutation per region) that selecting
/// `variant` (`None` = base/`<None>`) produces. Pure — used both to apply a
/// variant and to reverse-detect which variant the live selection matches.
pub(super) fn compute_variant_selection(
    data: &ModelPreviewData,
    variant: Option<usize>,
) -> HashMap<String, ModelRegionSelection> {
    selection_of(
        &data.model,
        variant.and_then(|idx| data.variants.get(idx)),
    )
}

/// Whether `selections` is what selecting `variant` produces
/// ([`compute_variant_selection`]), told without building it: a region
/// named twice counts once, at its last entry, as the map keeps it.
fn selection_matches(
    data: &ModelPreviewData,
    variant: Option<usize>,
    selections: &HashMap<String, ModelRegionSelection>,
) -> bool {
    let preview = &data.model;
    let variant = variant.and_then(|index| data.variants.get(index));
    let regions = &preview.regions;
    let mut distinct = 0;
    for (index, region) in regions.iter().enumerate() {
        if regions[index + 1..].iter().any(|later| later.name == region.name) {
            continue;
        }
        distinct += 1;
        let (enabled, permutation) = region_choice(preview, variant, region);
        let same = selections
            .get(&region.name)
            .is_some_and(|held| held.enabled == enabled && held.permutation == permutation);
        if !same {
            return false;
        }
    }
    distinct == selections.len()
}

/// What `model_select_initial_permutation` falls back on: an ordinary
/// permutation, as a name starting `~` keeps one out of its choosing.
pub(super) fn default_permutation(region: &RenderModelPreviewRegion) -> String {
    default_permutation_of(region).to_owned()
}

/// Which variant the live region selection matches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app::model_preview) enum ActiveVariant {
    /// `<None>`: the base selection, no variant.
    Base,
    /// The named variant at this index.
    Variant(usize),
    /// No known variant: "(custom)".
    Custom,
}

impl ActiveVariant {
    /// The variant `choice` names: none for the base selection.
    pub(in crate::app::model_preview) fn of(choice: Option<usize>) -> Self {
        choice.map_or(Self::Base, Self::Variant)
    }

    /// The choice it is, as `selected_variant` holds it; none when custom.
    pub(in crate::app::model_preview) fn choice(self) -> Option<Option<usize>> {
        match self {
            Self::Base => Some(None),
            Self::Variant(index) => Some(Some(index)),
            Self::Custom => None,
        }
    }
}

/// Reverse-sync: which variant the live region selection currently matches,
/// or [`ActiveVariant::Custom`] when it matches no known variant. Checks the
/// active selection first so an exact match stays put.
pub(super) fn detect_active_variant(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> ActiveVariant {
    let matches =
        |choice: Option<usize>| selection_matches(data, choice, &state.region_selections);
    let current = state.selected_variant;
    if matches(current) {
        return ActiveVariant::of(current);
    }
    if current.is_some() && matches(None) {
        return ActiveVariant::Base;
    }
    for idx in 0..data.variants.len() {
        let choice = Some(idx);
        if choice != current && matches(choice) {
            return ActiveVariant::Variant(idx);
        }
    }
    ActiveVariant::Custom
}

pub(super) fn selected_variant_regions(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Vec<ModelVariantRegionChoice> {
    data.model
        .regions
        .iter()
        .filter_map(|region| {
            // Physics is an overlay toggle, not a .model variant region.
            if is_model_physics_overlay_region(data, region) {
                return None;
            }
            let selection = state.region_selections.get(&region.name)?;
            if !selection.enabled
                || selection.permutation.is_empty()
                || !region
                    .permutations
                    .iter()
                    .any(|p| p == &selection.permutation)
            {
                return None;
            }
            Some(ModelVariantRegionChoice {
                region_name: region.name.clone(),
                permutation_name: selection.permutation.clone(),
            })
        })
        .collect()
}

/// The physics overlay uses a synthetic `physics/default` draw batch. Hide it
/// from Model Setup while preserving its internal selection for draw filtering.
/// A genuine render region named `physics` (or a standalone physics tag) must
/// still appear normally.
///
/// Told by the model drawn, not by whether its overlays have loaded: the
/// page drawn from a model while it loads again has its overlays though the
/// new load's are yet to come. A physics tag opened on its own is physics
/// alone.
pub(super) fn is_model_physics_overlay_region(
    data: &ModelPreviewData,
    region: &RenderModelPreviewRegion,
) -> bool {
    // Asked of every region, every frame: only the one name can be it, so
    // the parts are walked for that one alone, and once.
    if region.name != PHYSICS_REGION {
        return false;
    }
    let (mut other_layers, mut physics_part, mut render_part) = (false, false, false);
    for batch in &data.model.batches {
        other_layers |= batch.layer != RenderModelLayer::Physics;
        if batch.region_name == region.name {
            physics_part |= batch.layer == RenderModelLayer::Physics;
            render_part |= batch.layer == RenderModelLayer::Render;
        }
    }
    other_layers && physics_part && !render_part
}

pub(super) fn normalized_new_variant_name(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Option<String> {
    let name = state.new_variant_name.trim();
    if name.is_empty() {
        return None;
    }
    if data
        .variants
        .iter()
        .any(|variant| variant.name.eq_ignore_ascii_case(name))
    {
        return None;
    }
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use blam_sim::models::models::ModelVariant;
    use blam_sim::models::models::LoadedRenderModel;
    use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
    use crate::app::model_preview::data::model_preview_data;
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn an_object_s_default_variant_comes_first() {
        let variant = |name: &str| ModelVariant {
            name: name.to_owned(),
            regions: HashMap::new(),
            hidden_regions: Default::default(),
            muted_nodes: Vec::new(),
        };
        let mut data = model_preview_data(
            String::new(),
            String::new(),
            LoadedRenderModel::default(),
            vec![variant("first"), variant("default"), variant("chosen")],
        );
        // No object default (a `.model` alone): the first, never a variant
        // merely named `default` (`model_find_variant_by_name` with an empty
        // name).
        assert_eq!(default_variant_index(&data), Some(0));
        data.default_variant = Some("Chosen".to_owned());
        assert_eq!(default_variant_index(&data), Some(2), "the object's default, letter case ignored");
        // A default the model lacks finds none: the base selection.
        data.default_variant = Some("gone".to_owned());
        assert_eq!(default_variant_index(&data), None);
        data.default_variant = None;
        data.variants.clear();
        assert_eq!(default_variant_index(&data), None);
    }

    /// `selection_matches` agrees with comparing against the built
    /// selection, a region named twice included, and disagrees where the
    /// selection differs.
    #[test]
    fn a_selection_matches_a_variant_as_its_built_selection_does() {
        let region = |name: &str, permutations: &[&str]| RenderModelPreviewRegion {
            name: name.to_owned(),
            permutations: permutations.iter().map(|name| (*name).to_owned()).collect(),
        };
        let preview = LoadedRenderModel {
            regions: vec![
                region("body", &["base", "damaged"]),
                region("head", &["~bare", "helmet"]),
                region("body", &["base", "burnt"]),
                region("empty", &[]),
            ],
            ..LoadedRenderModel::default()
        };
        let variant = |name: &str, regions: &[(&str, &str)], hidden: &[&str]| ModelVariant {
            name: name.to_owned(),
            regions: regions
                .iter()
                .map(|(region, permutation)| ((*region).to_owned(), (*permutation).to_owned()))
                .collect(),
            hidden_regions: hidden.iter().map(|name| (*name).to_owned()).collect(),
            muted_nodes: Vec::new(),
        };
        let data = model_preview_data(
            String::new(),
            String::new(),
            preview,
            vec![
                variant("burnt", &[("body", "burnt")], &[]),
                variant("damaged", &[("body", "damaged"), ("head", "gone")], &["head"]),
                variant("plain", &[], &["head"]),
            ],
        );
        let choices = [None, Some(0), Some(1), Some(2), Some(9)];
        for held in choices {
            let selections = compute_variant_selection(&data, held);
            for choice in choices {
                let built = compute_variant_selection(&data, choice);
                assert_eq!(
                    selection_matches(&data, choice, &selections),
                    built == selections,
                    "{held:?} against {choice:?}"
                );
            }
            let mut changed = selections.clone();
            if let Some(body) = changed.get_mut("body") {
                body.enabled = !body.enabled;
            }
            assert!(!selection_matches(&data, held, &changed), "{held:?} changed");
            let mut extra = selections;
            extra.insert("other".to_owned(), ModelRegionSelection { enabled: true, permutation: String::new() });
            assert!(!selection_matches(&data, held, &extra), "{held:?} with a region more");
        }
    }

    #[test]
    fn a_tilde_permutation_is_never_the_default() {
        let region = |permutations: &[&str]| RenderModelPreviewRegion {
            name: String::new(),
            permutations: permutations.iter().map(|name| (*name).to_owned()).collect(),
        };
        assert_eq!(default_permutation(&region(&["~hidden", "base"])), "base");
        assert_eq!(default_permutation(&region(&["~only"])), "~only");
    }
}
