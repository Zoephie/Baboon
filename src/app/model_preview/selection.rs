//! The variant, region and permutation selection: which variant and
//! permutations a preview starts in, and which regions it draws.

use crate::app::ModelVariantRegionChoice;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::data::ModelPreviewLayer;
use crate::app::model_preview::data::ModelVariantPreview;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::load::PHYSICS_REGION;
use std::collections::HashMap;

/// The variant to select on load: the one an object names, else one literally
/// named `default`, else the first (the canonical entry — `chief`, `minor`,
/// `minor_scl`). `None` for models with no variants (CE gbxmodels), which fall
/// back to base permutations.
pub(super) fn default_variant_index(data: &ModelPreviewData) -> Option<usize> {
    let named = |name: &str| {
        data.variants
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name))
    };
    data.default_variant
        .as_deref()
        .and_then(named)
        .or_else(|| named("default"))
        .or((!data.variants.is_empty()).then_some(0))
}

pub(super) fn reset_model_preview_selection(
    state: &mut ModelPreviewState,
    data: &ModelPreviewData,
    variant: Option<usize>,
) {
    state.selected_variant = variant;
    state.region_selections = compute_variant_selection(data, variant);
}

/// The region selection (enabled + permutation per region) that selecting
/// `variant` (`None` = base/`<None>`) produces. Pure — used both to apply a
/// variant and to reverse-detect which variant the live selection matches.
pub(super) fn compute_variant_selection(
    data: &ModelPreviewData,
    variant: Option<usize>,
) -> HashMap<String, ModelRegionSelection> {
    selection_of(
        &data.preview,
        variant.and_then(|idx| data.variants.get(idx)),
    )
}

/// The selection a preview starts in with no variant chosen, as Halo CE's
/// load resolves an object's markers with before the panel has any.
pub(super) fn base_selection(
    preview: &RenderModelPreview,
) -> HashMap<String, ModelRegionSelection> {
    selection_of(preview, None)
}

/// The region selection `selected_variant` (`None` = base) gives
/// `preview`; an attached object's own, when it chooses its instances as it
/// joins its parent ([`super::load::AttachedVariant`]).
pub(super) fn selection_of(
    preview: &RenderModelPreview,
    selected_variant: Option<&ModelVariantPreview>,
) -> HashMap<String, ModelRegionSelection> {
    let mut selections = HashMap::new();
    for region in &preview.regions {
        let (enabled, permutation) = region_choice(preview, selected_variant, region);
        selections.insert(
            region.name.clone(),
            ModelRegionSelection {
                enabled,
                permutation: permutation.to_owned(),
            },
        );
    }
    selections
}

/// Whether `region` draws under `selected_variant`, and in which
/// permutation.
fn region_choice<'a>(
    preview: &RenderModelPreview,
    selected_variant: Option<&'a ModelVariantPreview>,
    region: &'a RenderModelPreviewRegion,
) -> (bool, &'a str) {
    let named = selected_variant.and_then(|variant| variant.regions.get(&region.name));
    let hidden =
        selected_variant.is_some_and(|variant| variant.hidden_regions.contains(&region.name));
    match named {
        Some(name) if region.permutations.contains(name) => (true, name.as_str()),
        // The game resolves a name the render model lacks to no permutation.
        Some(_) => (false, default_permutation_of(region)),
        None => {
            let empty = preview.instances.empty_regions.contains(&region.name);
            (
                !hidden && !empty && !region.permutations.is_empty(),
                default_permutation_of(region),
            )
        }
    }
}

/// Whether `selections` is what selecting `variant` produces
/// ([`compute_variant_selection`]), told without building it: a region
/// named twice counts once, at its last entry, as the map keeps it.
fn selection_matches(
    data: &ModelPreviewData,
    variant: Option<usize>,
    selections: &HashMap<String, ModelRegionSelection>,
) -> bool {
    let preview = &data.preview;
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

/// [`default_permutation`], borrowed.
fn default_permutation_of(region: &RenderModelPreviewRegion) -> &str {
    region
        .permutations
        .iter()
        .find(|permutation| !permutation.starts_with('~'))
        .or(region.permutations.first())
        .map_or("", String::as_str)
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
    data.preview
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
    for batch in &data.preview.batches {
        other_layers |= batch.layer != ModelPreviewLayer::Physics;
        if batch.region_name == region.name {
            physics_part |= batch.layer == ModelPreviewLayer::Physics;
            render_part |= batch.layer == ModelPreviewLayer::Render;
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
    use crate::app::model_preview::data::ModelVariantPreview;
    use crate::app::model_preview::data::RenderModelPreview;
    use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
    use crate::app::model_preview::data::model_preview_data;
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn an_object_s_default_variant_comes_first() {
        let variant = |name: &str| ModelVariantPreview {
            name: name.to_owned(),
            regions: HashMap::new(),
            hidden_regions: Default::default(),
            muted_nodes: Vec::new(),
        };
        let mut data = model_preview_data(
            String::new(),
            String::new(),
            RenderModelPreview::default(),
            vec![variant("first"), variant("default"), variant("chosen")],
        );
        assert_eq!(default_variant_index(&data), Some(1));
        data.default_variant = Some("chosen".to_owned());
        assert_eq!(default_variant_index(&data), Some(2));
        data.default_variant = Some("gone".to_owned());
        assert_eq!(default_variant_index(&data), Some(1));
        data.variants.remove(1);
        assert_eq!(default_variant_index(&data), Some(0));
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
        let preview = RenderModelPreview {
            regions: vec![
                region("body", &["base", "damaged"]),
                region("head", &["~bare", "helmet"]),
                region("body", &["base", "burnt"]),
                region("empty", &[]),
            ],
            ..RenderModelPreview::default()
        };
        let variant = |name: &str, regions: &[(&str, &str)], hidden: &[&str]| ModelVariantPreview {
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
