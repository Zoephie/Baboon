//! Tests of `crate::app::model_preview::ce::markers` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::marker_active;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::ModelRegionSelection;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
#[allow(unused_imports)]
use std::collections::HashMap;

#[allow(unused_imports)]
use blam_sim::objects::object_markers_halo1::*;

fn marker(
    name: &str,
    region: &str,
    permutation: &str,
    node: i16,
    x: f32,
) -> RenderModelPreviewMarker {
    RenderModelPreviewMarker {
        name: name.to_owned(),
        node_index: node,
        position: [x, 0.0, 0.0],
        axes: MarkerFrame::ORIGIN.axes,
        scale: 1.0,
        only_under: Some((region.to_owned(), permutation.to_owned())),
    }
}

fn regions() -> Vec<RenderModelPreviewRegion> {
    vec![
        RenderModelPreviewRegion {
            name: "body".into(),
            permutations: vec!["base".into(), "damaged".into()],
        },
        RenderModelPreviewRegion {
            name: "arm".into(),
            permutations: vec!["base".into()],
        },
    ]
}

fn picks(body: &str) -> HashMap<String, ModelRegionSelection> {
    [("body", body), ("arm", "base")]
        .into_iter()
        .map(|(region, permutation)| {
            (
                region.to_owned(),
                ModelRegionSelection {
                    enabled: true,
                    permutation: permutation.to_owned(),
                },
            )
        })
        .collect()
}

/// `model_get_marker_by_name`: only the shown permutation's, the lowest
/// region, permutation and node first, whatever order the tag lists
/// them in; the name matched in any case.
#[test]
fn a_name_finds_the_shown_permutations_markers_in_the_tools_order() {
    let markers = [
        marker("Light", "arm", "base", 0, 4.0),
        marker("light", "body", "damaged", 0, 3.0),
        marker("light", "body", "base", 2, 2.0),
        marker("light", "body", "base", 1, 1.0),
    ];
    let at = |body: &str, most: usize| {
        CeObjectMarkers::of_markers(&markers, &regions(), &picks(body), CeMarker::ORIGIN)
            .get("LIGHT", most)
            .found()
            .iter()
            .map(|marker| marker.position[0])
            .collect::<Vec<_>>()
    };
    assert_eq!(at("base", 8), [1.0, 2.0, 4.0]);
    assert_eq!(at("damaged", 8), [3.0, 4.0]);
    assert_eq!(at("base", 1), [1.0], "asked for one, the first");
}

/// `object_get_marker_by_name`: no name is the origin, found; a missing
/// name finds nothing but leaves the origin in the first slot.
#[test]
fn no_name_is_the_origin_and_a_missing_one_finds_nothing() {
    let origin = CeMarker {
        node: 3,
        position: [5.0, 6.0, 7.0],
        axes: MarkerFrame::ORIGIN.axes,
        scale: 1.0,
    };
    let markers = CeObjectMarkers::none(origin);
    let empty = markers.get("", 8);
    assert_eq!(empty.found(), [origin]);
    let missing = markers.get("gun", 8);
    assert!(missing.found().is_empty());
    assert_eq!(missing.first(), origin);
}

/// A load records the picks of regions a pick could move a marker in,
/// and a pick there no longer matches it.
#[test]
fn only_a_pick_that_moves_a_marker_is_recorded() {
    let markers = [marker("light", "body", "base", 0, 1.0)];
    let loaded = marker_picks(&markers, &regions(), &picks("base"));
    assert_eq!(loaded, [("body".to_owned(), Some("base".to_owned()))]);
    assert!(picks_match(&loaded, &picks("base")));
    assert!(!picks_match(&loaded, &picks("damaged")));
}

/// Unticking a region of one permutation hides its markers as well, so
/// the load records it and the untick no longer matches.
#[test]
fn unticking_a_one_permutation_region_with_markers_no_longer_matches() {
    let markers = [marker("light", "arm", "base", 0, 1.0)];
    let loaded = marker_picks(&markers, &regions(), &picks("base"));
    assert_eq!(loaded, [("arm".to_owned(), Some("base".to_owned()))]);
    let mut unticked = picks("base");
    unticked.get_mut("arm").unwrap().enabled = false;
    assert!(!picks_match(&loaded, &unticked));
}
