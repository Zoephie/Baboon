//! Halo CE's animations, read through the kit: the object's
//! `model_animations` and gbxmodel, loaded, listed and decoded by the
//! engine (`animations::model_animations`, `animations::animation_data_halo1`).

use crate::app::TagSource;
use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use crate::app::export::load_referenced_tag_from_source;
use blam_tags::TagFile;

/// The engine's tag reads, through `source` as the export reads it.
fn read_of(source: &TagSource) -> impl Fn(&str, &str, [u8; 4]) -> anyhow::Result<TagFile> + '_ {
    move |path, extension, group| load_referenced_tag_from_source(source, path, extension, group)
}

/// A Halo CE object's `model_animations`.
#[cfg(test)]
pub(in crate::app::model_preview) fn load_object_animations(
    source: &TagSource,
    object: &TagFile,
) -> Result<TagFile, String> {
    blam_sim::animations::model_animations::load_object_animations(&read_of(source), object)
}

/// A Halo CE object's animations as the preview lists them, from the
/// `model_animations` it names.
pub(in crate::app::model_preview) fn list_ce_animations(
    source: &TagSource,
    object: &TagFile,
) -> Result<Vec<PreviewAnimationEntry>, String> {
    blam_sim::animations::model_animations::list_ce_animations(&read_of(source), object)
}

/// The Halo CE half of `decode_held_animation` (in `animation::decode`): the
/// object's graph and gbxmodel, decoded by the engine.
pub(in crate::app::model_preview) fn decode_ce_animation(
    source: &TagSource,
    object: &TagFile,
    animation_index: usize,
) -> Result<DecodedAnimationPose, String> {
    blam_sim::animations::model_animations::decode_ce_animation(&read_of(source), object, animation_index)
}

#[cfg(test)]
mod tests {

    use crate::app::export::load_referenced_tag_from_source;
    use super::{decode_ce_animation, load_object_animations};
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_tags::animation::classic::CeAnimations;

    /// With `BLAM_TEST_HCEEK`: an action's clip plays over the idle, so the
    /// nodes it leaves alone stand where the idle puts them, not at bind.
    #[test]
    fn a_ce_replacement_clip_leaves_its_unanimated_nodes_to_the_idle() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            return;
        };
        let path = "characters\\cyborg\\cyborg";
        let object = load_referenced_tag_from_source(&source, path, "biped", *b"bipd").unwrap();
        let antr = load_object_animations(&source, &object).unwrap();
        let animations = CeAnimations::new(&antr);
        let index = |name: &str| {
            animations
                .iter()
                .position(|clip| clip.name.as_deref() == Some(name))
                .unwrap()
        };
        let pose = |name| decode_ce_animation(&source, &object, index(name)).unwrap();
        let melee = pose("stand pistol b melee");
        let idle = pose("stand pistol idle");
        let flags = |name: &str| {
            animations
                .get(index(name))
                .unwrap()
                .decode()
                .node_flags
                .unwrap()
        };
        let (clip, aim, look) = (
            flags("stand pistol b melee"),
            flags("stand pistol aim-still"),
            flags("stand look"),
        );
        // The idle also takes the aiming screens, which an action shuts off.
        let left_alone: Vec<_> = (0..melee.skeleton_names.len())
            .filter(|node| {
                ![&clip, &aim, &look]
                    .iter()
                    .any(|flags| flags.animated_rotation.bit(*node))
            })
            .collect();
        assert!(!left_alone.is_empty());
        for node in left_alone {
            assert_eq!(
                melee.frames[8][node].rotation,
                idle.frames[8][node].rotation
            );
        }
    }
}
