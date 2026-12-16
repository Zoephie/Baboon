//! Tests of `crate::app::model_preview::h4::ik` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::animation::AnimationGroup;
#[allow(unused_imports)]
use blam_tags::math::matrix_math::Matrix4;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagStruct};
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::IkHolder;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::IkMarker;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::PoseSolver;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::two_bone_ik;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::holder_of;
#[allow(unused_imports)]
use blam_tags::math::matrix_math::rigid_inverse;

use crate::core::format::TagNameIndexExt as _;
use blam_sim::animations::ik_sets_halo4::H4IkSet;
use crate::app::model_preview::harness::kit::kit_root;
use blam_sim::animations::ik_chains_reach::ReachIkChains;
use crate::app::model_preview::*;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::load::load_model_preview;
use crate::app::model_preview::selection::default_variant_index;
use crate::app::model_preview::selection::reset_model_preview_selection;
use crate::core::format::TagNameIndex;
use crate::core::game::GameId;
use crate::core::source::{TagEntry, TagEntryLocation, TagSource};

/// The Chief biped, with the AR, posed at `clip`, from the kit at `root`.
fn h4_chief_with_rifle(
    root: &std::path::Path,
    clip: &str,
) -> (ModelPreviewData, ModelPreviewState) {
    let source = TagSource::LooseFolder {
        root: root.to_path_buf(),
        game: Some(GameId::Halo4),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let TagSource::LooseFolder {
        definitions_root, ..
    } = &source
    else {
        unreachable!()
    };
    let names = TagNameIndex::load_game(definitions_root, GameId::Halo4).unwrap();
    let path = "objects\\characters\\storm_masterchief\\storm_masterchief";
    let tag = load_referenced_tag_from_source(&source, path, "biped", *b"bipd").unwrap();
    let file = root.join("objects/characters/storm_masterchief/storm_masterchief.biped");
    let entry = TagEntry {
        key: format!("{path}.biped"),
        display_path: format!("{path}.biped"),
        group_tag: u32::from_be_bytes(*b"bipd"),
        group_name: Some("biped".into()),
        location: TagEntryLocation::LooseFile(file),
    };
    let weapon = "objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle".to_owned();
    let settings = PreviewLoadSettings {
        weapon: Some(weapon.clone()),
        ..Default::default()
    };
    let mut data = load_model_preview(&tag, &entry, &names, Some(&source), &settings).unwrap();
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
    state.weapon = Some(weapon);
    animation::pose_for_shot(&source, &entry, &mut data, &mut state, clip);
    (data, state)
}

/// The posed clip's IK set's points.
fn ik_set(state: &ModelPreviewState) -> Vec<blam_sim::animations::ik_sets_halo4::H4IkPoint> {
    let pose = state.animation.pose.as_ref().unwrap();
    pose.solvers
        .iter()
        .find_map(|solver| solver.as_any().downcast_ref::<H4IkSet>())
        .map_or_else(Vec::new, |set| set.0.clone())
}

/// Where `marker` sits in the world, on the skinning `rows` of its node.
fn marker_world(
    rows: &[[f32; 4]],
    marker: &blam_sim::animations::animation_ik::solve::IkMarker,
) -> [f32; 3] {
    let skin = &rows[marker.node * 3..marker.node * 3 + 3];
    let at = [
        marker.bind.m[0][3],
        marker.bind.m[1][3],
        marker.bind.m[2][3],
    ];
    blam_tags::math::matrix_math::rows_transform_point(skin, at)
}

/// With `BLAM_TEST_H4EK` (the kit's tags): the Chief holding the AR in
/// `combat:rifle:idle` puts each IK set point's marker on the weapon's, the
/// left hand on `left_hand_spartan`, within a millimetre.
#[test]
fn h4_chief_left_hand_holds_the_assault_rifle() {
    let Some(root) = kit_root(GameId::Halo4) else {
        return;
    };
    let (data, mut state) = h4_chief_with_rifle(&root, "combat:rifle:idle");
    let points = ik_set(&state);
    assert!(!points.is_empty(), "the clip's IK set");
    let rows = animation::animation_skinning_rows(&data, &state).expect("a posed frame");
    let posed = |marker| marker_world(&rows, marker);
    let markers = &data.model.gen3.ik_markers;
    let find = |holder, name: &str| {
        markers
            .iter()
            .find(|marker| marker.holder == holder && marker.name.eq_ignore_ascii_case(name))
    };
    let mut solved = 0;
    for point in points.iter() {
        let (Some(source), Some(destination)) = (
            find(
                blam_sim::animations::animation_ik::solve::IkHolder::Unit,
                &point.source,
            ),
            find(point.holder, &point.destination),
        ) else {
            continue;
        };
        let (from, to) = (posed(source), posed(destination));
        let apart = (0..3)
            .map(|axis| (from[axis] - to[axis]).powi(2))
            .sum::<f32>()
            .sqrt();
        eprintln!(
            "NOTE IK {} -> {} apart {apart}",
            point.source, point.destination
        );
        // A millimetre is 1/3048 of a world unit.
        assert!(
            apart < 1.0 / 3048.0,
            "{} misses {} by {apart}",
            point.source,
            point.destination
        );
        solved += 1;
    }
    assert!(solved > 0, "no point found both markers: {points:?}");
    // Without the set the animation alone leaves the hand off the grip.
    let mut pose = (**state.animation.pose.as_ref().unwrap()).clone();
    pose.solvers
        .retain(|solver| solver.as_any().downcast_ref::<H4IkSet>().is_none());
    state.animation.pose = Some(Arc::new(pose));
    let rows = animation::animation_skinning_rows(&data, &state).expect("a posed frame");
    let posed = |marker| marker_world(&rows, marker);
    let point = &points[0];
    let (from, to) = (
        posed(
            find(
                blam_sim::animations::animation_ik::solve::IkHolder::Unit,
                &point.source,
            )
            .unwrap(),
        ),
        posed(find(point.holder, &point.destination).unwrap()),
    );
    let apart = (0..3)
        .map(|axis| (from[axis] - to[axis]).powi(2))
        .sum::<f32>()
        .sqrt();
    eprintln!("NOTE IK off: apart {apart}");
    assert!(
        apart > 1.0 / 3048.0,
        "the clip alone already reaches the grip ({apart}), so this proves nothing"
    );
}

/// With `BLAM_TEST_H4EK`: the AR reload's chain events, whose unused data
/// indices are 0xFF, become chain tracks on the held weapon and solve.
#[test]
fn h4_chief_reload_reads_its_ik_chains() {
    let Some(root) = kit_root(GameId::Halo4) else {
        return;
    };
    let (data, state) = h4_chief_with_rifle(&root, "combat:rifle:ar:reload_1");
    let pose = state.animation.pose.as_ref().unwrap();
    let chains = pose
        .solvers
        .iter()
        .find_map(|solver| solver.as_any().downcast_ref::<ReachIkChains>())
        .expect("the reload's chains");
    assert!(chains.0.iter().any(|track| track.holder
        == blam_sim::animations::animation_ik::solve::IkHolder::Weapon(1)));
    let rows = animation::animation_skinning_rows(&data, &state).expect("a posed frame");
    assert!(rows.iter().flatten().all(|lane| lane.is_finite()));
}
