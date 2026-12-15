//! Tests of the engine's model features (`blam_sim::models::model_features`) over
//! the preview's loads.

use std::collections::BTreeSet;

use blam_sim::models::model_features::*;
use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::data::ModelPreviewData;

fn paths(group: &dyn Features) -> Vec<&'static str> {
    let mut found = Vec::new();
    group.each(&mut |path, _| found.push(path));
    found
}

#[test]
fn each_group_lists_its_features_by_their_gate_paths() {
    let preview = LoadedRenderModel::default();
    assert_eq!(
        paths(&preview.ce),
        [
            "ce.lights",
            "ce.antennas",
            "ce.effects",
            "ce.contrails",
            "ce.light_volumes",
            "ce.lightning",
            "ce.glows",
            "ce.flags",
            "ce.particle_systems",
        ]
    );
    assert_eq!(
        paths(&preview.h2),
        [
            "h2.flares",
            "h2.point_lights",
            "h2.gel_lights",
            "h2.light_volumes",
            "h2.contrails",
            "h2.liquids"
        ]
    );
    assert_eq!(
        paths(&preview.gen3),
        [
            "gen3.cheap_emitters",
            "gen3.flares",
            "gen3.light_volumes",
            "gen3.strips",
            "gen3.screen_effects"
        ]
    );
    assert_eq!(paths(&preview.h3), ["h3.lights", "h3.leaves"]);
    assert_eq!(
        paths(&preview.reach),
        ["reach.lights", "reach.cheap_lights"]
    );
    assert_eq!(
        paths(&preview.h4),
        ["h4.lights", "h4.cheap_lights", "h4.flares", "h4.tracers"]
    );
    let mut all = Vec::new();
    preview.each_feature(&mut |path, _| all.push(path));
    assert_eq!(all.len(), 3 + 6 + 5 + 2 + 2 + 4 + 9);
    assert_eq!(all[..3], ["particles", "antennas", "cloth"]);
}

/// Every object the load gate loads, by game.
fn gate_objects() -> Vec<(String, ModelPreviewData)> {
    let mut loaded = Vec::new();
    for (game, objects) in crate::app::model_preview::gates::LOAD_SET {
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(*game) else {
            continue;
        };
        for (path, extension, group) in *objects {
            let data = crate::app::model_preview::harness::kit::kit_preview(
                &root, *game, path, extension, **group,
            );
            loaded.push((format!("{game:?} {path}"), data));
        }
    }
    loaded
}

/// A stand-in kind with early and late inputs.
struct Named(&'static str, &'static str);

impl Feature for Named {
    fn inputs(&self, _object: u8) -> Vec<&str> {
        vec![self.0]
    }

    fn late_inputs(&self, _object: u8) -> Vec<&str> {
        vec![self.1]
    }
}

#[test]
fn a_list_offers_every_ones_inputs_before_any_ones_late_inputs() {
    let list = vec![
        Named("scale a", "object a"),
        Named("scale b", ""),
        Named("", "object c"),
    ];
    assert_eq!(
        list.inputs_of(0),
        ["scale a", "scale b", "object a", "object c"]
    );
}

#[test]
fn a_feature_is_cleared_by_its_path_and_both_walks_agree() {
    let mut reading = Vec::new();
    LoadedRenderModel::default().each_feature(&mut |path, _| reading.push(path));
    let mut changing = Vec::new();
    let mut preview = LoadedRenderModel::default();
    preview.each_feature_mut(&mut |path, _| changing.push(path));
    assert_eq!(reading, changing);
    assert!(!preview.clear_feature("h2.prt"), "not a feature");
    for (name, data) in &gate_objects() {
        let mut filled = Vec::new();
        data.preview.each_feature(&mut |path, list| {
            if !list.is_empty() {
                filled.push(path);
            }
        });
        for path in filled {
            let mut preview = (*data.preview).clone();
            assert!(preview.clear_feature(path), "{name}: {path}");
            preview.each_feature(&mut |at, list| {
                assert_eq!(
                    list.is_empty(),
                    at == path || data.preview.feature_is_empty(at),
                    "{name}: clearing {path} left {at}"
                );
            });
        }
    }
}

#[test]
fn every_feature_with_slider_inputs_is_a_slider_source_once() {
    use crate::app::model_preview::frame::{SLIDER_SOURCES, SliderSource};
    let listed: Vec<&str> = SLIDER_SOURCES
        .iter()
        .filter_map(|source| match source {
            SliderSource::Feature(path) => Some(*path),
            SliderSource::Gen3Materials => None,
        })
        .collect();
    let unique: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(unique.len(), listed.len(), "a path listed twice");
    let mut paths = Vec::new();
    LoadedRenderModel::default().each_feature(&mut |path, _| paths.push(path));
    for path in &listed {
        assert!(paths.contains(path), "{path} is no feature");
    }
    for (name, data) in &gate_objects() {
        for object in 0..=8 {
            data.preview.each_feature(&mut |path, list| {
                let offers = !list.inputs_of(object).is_empty();
                assert!(
                    !offers || listed.contains(&path),
                    "{name}: {path} offers inputs but is not a slider source"
                );
            });
        }
    }
}

#[test]
fn every_path_asked_about_is_a_feature_and_none_is_spelled_by_hand() {
    let mut visited = Vec::new();
    LoadedRenderModel::default().each_feature(&mut |path, _| visited.push(path));
    for path in paths::ALL {
        assert!(visited.contains(path), "{path} is no feature");
    }
    // The drawing code reads the frame's `shown` only through the
    // constants: no call of its `is` or `list` with a string literal.
    // rustfmt splits most calls across lines (`frame\n.shown\n.is(..)`,
    // `.is(\n "..."`), so the text is searched with its whitespace taken
    // out. Built in pieces, so this file's own text holds neither.
    let spelled = [concat!("shown", ".is(\""), concat!("shown", ".list(\"")];
    let spells_by_hand = |text: &str| {
        let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        spelled.iter().any(|spelled| squeezed.contains(spelled))
    };
    // The check sees a call split as rustfmt splits it.
    let split = concat!("frame\n    .shown\n    .", "is(\n        \"h4.lights\",\n    index)");
    assert!(spells_by_hand(split), "a split call goes unseen");
    assert!(!spells_by_hand("frame\n    .shown\n    .is(paths::H4_LIGHTS, index)"));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/model_preview");
    let mut stack = vec![root];
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(&folder).expect("the source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                assert!(!spells_by_hand(&text), "{}: a path spelled by hand", path.display());
            }
        }
    }
}

/// With `BLAM_TEST_HREK`: the marine's radio antenna is drawn only while
/// its `trooper_radio` backpack is.
#[test]
fn kit_reach_antenna_shows_only_with_its_permutation() {
    use crate::app::model_preview::harness::kit::kit_root;
    use crate::app::model_preview::state::ModelPreviewState;
    use blam_sim::models::render_model_markers::ModelRegionSelection;
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloReach) else {
        return;
    };
    let path = "objects\\characters\\marine\\marine";
    let data = crate::app::model_preview::harness::kit::kit_preview(
        &root,
        crate::core::game::GameId::HaloReach,
        path,
        "biped",
        *b"bipd",
    );
    let shown = |permutation: &str| {
        let mut state = ModelPreviewState::default();
        let selection = ModelRegionSelection {
            enabled: true,
            permutation: permutation.to_owned(),
        };
        state
            .region_selections
            .insert("flair_backpack".to_owned(), selection);
        let shown = FeatureShown::of(&data.preview, &state.region_selections);
        shown.list(blam_sim::models::model_features::paths::ANTENNAS).to_vec()
    };
    assert_eq!(shown("trooper_radio"), [true]);
    assert_eq!(shown("trooper"), [false]);
}
