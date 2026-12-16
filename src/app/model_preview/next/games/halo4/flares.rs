//! Halo 4's lens flares in a level (stage 17, [`H4Slot::Flares`]), through
//! Halo 3's flare layer as Reach draws it (`reach::flares::ReachFlares`: the
//! occlusion resolve, a texel per flare, and reflection 0's draw).
//!
//! The sources:
//!
//! - the `structure_meta` `attached lens flares` at their cutscene flags
//!   (`CopyMarkers`, M `0x140162460`; H4-A's
//!   `Halo4LevelAssembly::lens_flares`), facing the flag's forward
//!   ([`super::light_cones::cone_forward`]);
//! - objects' and the sky's `lens_flare` attachments and the `lens_flare`
//!   parts of the effects objects' attachments start (G-FL), as Halo 3's
//!   `halo3_flare_sources` finds them `[inferred for Halo 4]`.
//!
//! The tag is read as Reach's ([`reach_flare_tag`]): Halo 4's reflections
//! keep Reach's `radius curve` and `brightness curve` (taken at scale 1), and
//! its occlusion box grows from the real `occlusion inner radius scale`
//! toward the whole flare as the flare shrinks on screen unless `use simple
//! occlusion box test` (`lens_flare_render_internal`, MCC `0x1408CF390`, as
//! the GL preview's `h4::flares` reads it: `inner + (1 − inner)(1 −
//! saturate((w + h) / 600))`, the same rule). Halo 4 names the reflection's
//! own map `bitmap override` where Halo 3 says `bitmapOverride`.
//!
//! The draw adds `brightness × exposure` into the lit target, its exposure
//! the executor's header (`scene.constants.view.exposure`), which the compose
//! sets to the level's `E/8` at the starting camera fx (the scene's
//! constants are fixed for a load: a camera moving between camera fx keeps
//! that exposure on its flares) `[deviation, named]`.
//!
//! Not drawn here (the GL preview's `h4::flares` has them for objects):
//! reflections past the first, explicit shader 46's own pixel rule, the
//! near/far fades and the falloff/cutoff cone, the time and age functions.
//!
//! Where the flares are is the engine's
//! (`blam_sim::render::render_lens_flares_halo4::{halo4_flare_sources,
//! halo4_effect_flag_flares}`); this keeps Halo 4's slot for Reach's stages.

#[cfg(test)]
use super::level_frame::H4Slot;
#[cfg(test)]
use crate::app::model_preview::next::games::reach::level_frame::ReachSlot;

/// Halo 4's slot for a stage Reach's flare layer gives (its flares are
/// stage 16 there, 17 here).
#[cfg(test)]
pub fn halo4_flare_slot(slot: ReachSlot) -> H4Slot {
    match slot {
        ReachSlot::Lights => H4Slot::Lights,
        ReachSlot::ShadowMask => H4Slot::ShadowMask,
        _ => H4Slot::Flares,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reach's flare stages land in Halo 4's table: the draw at stage 17.
    #[test]
    fn flare_stages_take_halo4s_slots() {
        assert_eq!(halo4_flare_slot(ReachSlot::Transparents), H4Slot::Flares);
        assert_eq!(halo4_flare_slot(ReachSlot::Lights), H4Slot::Lights);
    }
}
