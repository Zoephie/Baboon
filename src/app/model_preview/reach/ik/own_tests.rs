//! Tests of `crate::app::model_preview::reach::ik` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::animation::{AnimationGroup, ExtendedChannel, decode_extended_block};
#[allow(unused_imports)]
use blam_tags::{Skeleton, TagFile};
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::IkHolder;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::IkMarker;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::PoseSolver;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::transform_point;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::two_bone_ik;
#[allow(unused_imports)]
use blam_sim::animations::animation_ik::solve::unscaled;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_tags::math::matrix_math::Matrix4;
#[allow(unused_imports)]
use blam_tags::math::{RealPoint3d, RealQuaternion};
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewNode;

#[allow(unused_imports)]
use blam_sim::animations::ik_chains_reach::*;

/// The skeleton's index finds the effector when the posed nodes keep the
/// skeleton's order; when they do not, the name still does (WP17b-13).
#[test]
fn an_effector_is_found_at_its_skeleton_index_else_by_name() {
    let node = |name: &str| RenderModelPreviewNode { name: name.to_owned(), ..Default::default() };
    let nodes = [node("pelvis"), node("l_hand"), node("r_hand")];
    let track = |at: Option<usize>| ReachIkTrack {
        rank: 0,
        effector: "r_hand".to_owned(),
        effector_node: at,
        holder: IkHolder::Unit,
        marker: String::new(),
        effector_frames: Vec::new(),
        weights: Vec::new(),
        poles: None,
    };
    assert_eq!(effector_index(&nodes, &track(Some(2))), Some(2));
    assert_eq!(effector_index(&nodes, &track(Some(1))), Some(2), "another node at the index");
    assert_eq!(effector_index(&nodes, &track(Some(9))), Some(2), "an index past the nodes");
    assert_eq!(effector_index(&nodes, &track(None)), Some(2));
    assert_eq!(effector_index(&nodes[..2], &track(Some(2))), None);
}
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;

/// With `BLAM_TEST_HREK`: the Spartan's rifle idle holds both hands to
/// its primary weapon, the left arm first by rank, at full weight.
#[test]
fn the_spartans_rifle_idle_reaches_for_its_primary_weapon() {
    let Some(root) = kit_root(GameId::HaloReach) else {
        return;
    };
    let path = std::path::Path::new(&root)
        .join("objects/characters/spartans/spartans.model_animation_graph");
    let graph = TagFile::read(path).unwrap();
    let animation = blam_tags::Animation::new(&graph).unwrap();
    let idle = animation.find("combat:rifle:idle").unwrap();
    let tracks = read_reach_ik_tracks(&[&graph], idle);
    let summary: Vec<_> = tracks
        .iter()
        .map(|track| {
            (
                track.rank,
                track.effector.as_str(),
                track.marker.as_str(),
                track.holder,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (2, "b_l_hand", "left_hand_spartan", IkHolder::Weapon(1)),
            (3, "b_r_hand", "right_hand_spartan", IkHolder::Weapon(1)),
        ]
    );
    assert!(tracks.iter().all(|track| {
        track
            .weights
            .iter()
            .all(|weight| (weight - 1.0).abs() < 1e-3)
    }));
    assert_eq!(tracks[0].effector_frames.len(), 156);
}
