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

use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;

#[cfg(test)]
use super::level_frame::H4Slot;
use super::light_cones::cone_forward;
use crate::app::model_preview::next::games::halo3::flares::{FlareOwner, FlareSource, Halo3FlareTag, Halo3Flares, halo3_flare_sources};
use crate::app::model_preview::next::games::halo3::lights::Halo3Lights;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::reach::flares::reach_flare_tag;
#[cfg(test)]
use crate::app::model_preview::next::games::reach::level_frame::ReachSlot;

/// The owner a `structure_meta` flag's flare carries: Halo 3's owners name
/// lights, objects and skies; a flag is none of them, so it is a "sky"
/// numbered past every sky, `attachment` its place in H4-A's list.
pub const FLAG_OWNER_SKY: u32 = u32::MAX;

/// A `lens_flare` tag as Halo 3's flare layer draws it, Halo 4's fields in
/// place of Halo 3's (module doc).
pub fn halo4_flare_tag(path: &str, root: &blam_tags::TagStruct<'_>) -> Halo3FlareTag {
    let mut tag = reach_flare_tag(path, root);
    let reflection = root.field("reflections").and_then(|f| f.as_block()).and_then(|b| b.iter().next());
    if let Some(own) = reflection.and_then(|r| r.read_tag_ref_path("bitmap override")).filter(|p| !p.is_empty()) {
        tag.bitmap = Some(own);
    }
    tag
}

/// The source for one flag's flare (tag `tag` in the table).
pub fn flag_source(flag: &Halo4AttachedAtFlag, place: u32, tag: u32) -> FlareSource {
    FlareSource {
        owner: FlareOwner::Sky { sky: FLAG_OWNER_SKY, attachment: place },
        tag,
        position: flag.position,
        forward: cone_forward(flag.facing),
        tint: [1.0; 3],
        scale: 1.0,
    }
}

/// The level's flares: objects' and the sky's attachments (re-read as Halo
/// 4's), then each `structure_meta` flag's.
pub fn halo4_flare_sources(level: &Level, objects: &Halo3LevelObjects, flags: &[Halo4AttachedAtFlag], p: &mut dyn TagProvider) -> Halo3Flares {
    let mut flares = halo3_flare_sources(level, objects, &Halo3Lights::default(), 0.0, p);
    for tag in &mut flares.tags {
        if let Ok(read) = p.read_tag("lens_flare", &tag.path) {
            *tag = halo4_flare_tag(&tag.path, &read.root());
        }
    }
    for (place, flag) in flags.iter().enumerate() {
        if flag.tag.group != "lens_flare" {
            continue;
        }
        let known = flares.tags.iter().position(|t| t.path.eq_ignore_ascii_case(&flag.tag.path));
        let tag = match known {
            Some(known) => known as u32,
            None => match p.read_tag("lens_flare", &flag.tag.path) {
                Ok(read) => {
                    let flare = halo4_flare_tag(&flag.tag.path, &read.root());
                    if flare.first_person_only {
                        continue;
                    }
                    flares.tags.push(flare);
                    (flares.tags.len() - 1) as u32
                }
                Err(error) => {
                    flares.warnings.push(format!("lens_flare {}: {error}", flag.tag.path));
                    continue;
                }
            },
        };
        if flares.tags.get(tag as usize).is_some_and(|t| t.first_person_only) {
            continue;
        }
        flares.sources.push(flag_source(flag, place as u32, tag));
    }
    flares
}

/// The owner's object for a flare of an effect at a `structure_meta` flag:
/// no object.
pub const FLAG_OWNER_OBJECT: u32 = u32::MAX;

/// G-FL: the `lens_flare` parts of the effects `structure_meta` places at its
/// cutscene flags (H4-A's `Halo4LevelAssembly::effects`), added to
/// `flares`: each part of the effect's first event (`read_effect_flare_parts`,
/// Halo 3's `effect_generate_lens_flares` rule, `[inferred for Halo 4]`) at
/// its flag facing the flag's forward (an effect at a point has no markers:
/// every location is its origin `[inferred]`), scaled `1 − falloff(0)` when
/// its event lasts.
pub fn halo4_effect_flag_flares(flares: &mut Halo3Flares, effects: &[Halo4AttachedAtFlag], p: &mut dyn TagProvider) {
    use crate::app::model_preview::next::games::halo3::flares::{effect_flare_scale, read_effect_flare_parts};
    for (place, flag) in effects.iter().enumerate() {
        if flag.tag.group != "effect" {
            continue;
        }
        let parts = match p.read_tag("effect", &flag.tag.path) {
            Ok(file) => read_effect_flare_parts(&file.root()),
            Err(error) => {
                flares.warnings.push(format!("effect {}: {error}", flag.tag.path));
                continue;
            }
        };
        for (part_index, part) in parts.iter().enumerate() {
            let known = flares.tags.iter().position(|t| t.path.eq_ignore_ascii_case(&part.flare.path));
            let tag = match known {
                Some(known) => known as u32,
                None => match p.read_tag("lens_flare", &part.flare.path) {
                    Ok(read) => {
                        flares.tags.push(halo4_flare_tag(&part.flare.path, &read.root()));
                        (flares.tags.len() - 1) as u32
                    }
                    Err(error) => {
                        flares.warnings.push(format!("lens_flare {}: {error}", part.flare.path));
                        continue;
                    }
                },
            };
            let Some(flare) = flares.tags.get(tag as usize) else { continue };
            if flare.first_person_only {
                continue;
            }
            let scale = effect_flare_scale(flare.falloff, part.lasts);
            if scale <= 0.0 {
                continue;
            }
            flares.sources.push(FlareSource {
                owner: FlareOwner::Effect { object: FLAG_OWNER_OBJECT, attachment: place as u32, part: part_index as u32 },
                tag,
                position: flag.position,
                forward: cone_forward(flag.facing),
                tint: [1.0; 3],
                scale,
            });
        }
    }
}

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

    /// A flag's flare sits at the flag facing its forward, at scale 1, as
    /// no light and no object (the control: a turned flag faces elsewhere).
    #[test]
    fn a_flags_flare_faces_the_flag() {
        let flag = Halo4AttachedAtFlag {
            bsp: 0,
            position: [1.0, 2.0, 3.0],
            facing: [std::f32::consts::FRAC_PI_2, 0.0, 0.0],
            tag: blam_sim::tag_files::TagRef { group: "lens_flare".to_owned(), path: "fx\\lens".to_owned() },
        };
        let source = flag_source(&flag, 4, 7);
        assert_eq!((source.position, source.tag, source.scale), ([1.0, 2.0, 3.0], 7, 1.0));
        assert!(source.forward[0].abs() < 1e-6 && (source.forward[1] - 1.0).abs() < 1e-6, "yaw 90° faces +y: {:?}", source.forward);
        assert_eq!(source.owner, FlareOwner::Sky { sky: FLAG_OWNER_SKY, attachment: 4 });
        let turned = flag_source(&Halo4AttachedAtFlag { facing: [0.0; 3], ..flag }, 4, 7);
        assert!((turned.forward[0] - 1.0).abs() < 1e-6);
    }

    /// Reach's flare stages land in Halo 4's table: the draw at stage 17.
    #[test]
    fn flare_stages_take_halo4s_slots() {
        assert_eq!(halo4_flare_slot(ReachSlot::Transparents), H4Slot::Flares);
        assert_eq!(halo4_flare_slot(ReachSlot::Lights), H4Slot::Lights);
    }
}
