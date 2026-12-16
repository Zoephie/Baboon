//! Reach's lens flares on the wgpu renderer (stage 16), through Halo 3's
//! flare layer (`halo3::flares`: the occlusion resolve, a texel per flare,
//! and reflection 0's draw), which B-7's `Halo3LightingRig` carries.
//!
//! The sources are Reach's (3-reach §3, read in X):
//!
//! - every created `stli` light with a `lens flare reference`, bake-only
//!   lights included (`light_submit_lens_flares`, X `0x82B7AED0`, runs over
//!   the visible-light list with no "produces light" test), at R-E's
//!   `lens_flare_position` (a spot's moved along its forward by the near
//!   attenuation minimum), facing its forward, tinted by the light's colour;
//!   a light is out of the list once the eye is past its `fade out
//!   distance` (X `0x82B75BB0`), so its flare is too;
//! - objects' and the sky's `lens_flare` attachments (the sky's at
//!   `sun_flare`), and the `lens_flare` parts of the effects objects'
//!   attachments start (G-FL), as Halo 3's `halo3_flare_sources` finds them
//!   `[inferred: Reach keeps Halo 3's three lens_flares_create callers]`.
//!
//! The tag is Reach's: a reflection's `radius` and `brightness` bounds are
//! runtime fields the kit leaves 0 (every kit flare read so far); Reach
//! takes the `radius curve` and `brightness curve` at the flare's scale
//! instead (`lens_flare_evaluate_parameters`, X `0x826A9978`, as the GL
//! preview's `gen3::effects::flares` ports it), and its `occlusion inner
//! radius scale` is a real fraction where Halo 3's is an enum, and its
//! occlusion box grows from that fraction toward the whole flare as the flare
//! shrinks on screen (`reach_occlusion_share`).
//! [`reach_flare_tag_at`] reads both into Halo 3's tag at the flare's scale:
//! an `stli` light's is its colour's brightest channel past 1
//! (`lens_flares_create_internal`, X `0x826A8950`; the light's own scale 1),
//! an attachment's 1. The colour itself (normalised) is not drawn: Halo 3's
//! draw takes the tag's. Not drawn: Reach's near and far
//! fade distances and its falloff / cutoff cone on the corona.
//!
//! What is Halo 3's and not read for Reach (`lens_flares_create`, occlusion
//! and fade are open, 3-reach §9.11) `[inferred: Reach descends from it]`:
//! the patch, the resolve's count (G-FL's shared taps, passed over the
//! whole area as Ares' `expected_pixel_count`), `k_minimum_visible_lens_flare`,
//! the falloff function and the single reflection drawn. The kit's `lens_flare`
//! carries the fields Halo 3's reader names.

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::BackendTags;

use super::level_frame::{ALBEDO_TARGET, NORMAL_TARGET, ReachSlot};
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo3::flares::{FLARE, halo3_flare_sources};
use blam_sim::render::render_lens_flares::{FlareOwner, FlareSource, Halo3FlareTag, Halo3Flares, MAX_FLARES};
use crate::app::model_preview::next::games::halo3::level_frame::{Halo3Layer, Halo3Slot};
use blam_sim::render::render_lights::LightCaps;
use blam_sim::objects::lights::Halo3Lights;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::halo3::shadows::{Halo3LightingRig, RigFrame, RigTargets};
use blam_sim::render::render_lightmap_shadows::ShadowSettings;
use crate::app::model_preview::next::scene::{Scene, VisibleSet};
use crate::app::model_preview::next::stages::{StageDesc, StageView, TargetDesc, TargetRef};

/// A `lens_flare` as Halo 3's flare layer draws it, Reach's fields in place
/// of Halo 3's (module doc): the radius and brightness from their curves at
/// scale 1, the inner share as Reach's fraction.
pub fn reach_flare_tag(path: &str, root: &blam_tags::TagStruct<'_>) -> Halo3FlareTag {
    reach_flare_tag_at(path, root, 1.0)
}

/// The flare scale `lens_flares_create_internal` (X `0x826A8950`) keeps for
/// a light's colour: a colour brighter than 1 in any channel is divided by
/// that channel and the scale multiplied by it; `base` is the light's own
/// scale (`light_submit_lens_flares` passes the datum's, 1 at rest
/// `[inferred]`).
pub fn flare_scale_of_colour(base: f32, colour: [f32; 3]) -> f32 {
    let peak = colour[0].max(colour[1]).max(colour[2]);
    if peak > 1.0 { base * peak } else { base }
}

/// [`reach_flare_tag`] with the curves taken at `scale`.
pub fn reach_flare_tag_at(path: &str, root: &blam_tags::TagStruct<'_>, scale: f32) -> Halo3FlareTag {
    use blam_sim::math::function_definitions::tag_function_at;
    let mut tag = Halo3FlareTag::read(path, root);
    let reflection = root.field("reflections").and_then(|f| f.as_block()).and_then(|b| b.iter().next());
    if let Some(reflection) = reflection {
        let curve = |name: &str| reflection.descend(name).and_then(|c| tag_function_at(&c, "function"));
        if let (Some(radius), Some(brightness)) = (curve("radius curve"), curve("brightness curve")) {
            let r = radius.evaluate(scale, 0.0);
            let b = brightness.evaluate(scale, 0.0);
            tag.radius = [r, r];
            tag.brightness = [b, b];
            // Reach's occlusion box (`lens_flare_render_internal`, X
            // `0x826A8CE0`): the patch is `inner + (1 − inner)(1 −
            // saturate((width + height in pixels) / 600))` of the flare, or
            // `inner` alone with `use simple occlusion box test` (Halo 3's
            // fixed share). A negative share asks Halo 3's resolve for the
            // former (the lead's line in `halo3::flares::flare_resolve_source`).
            let inner = root.read_real("occlusion inner radius scale").unwrap_or(1.0).clamp(0.0, 1.0);
            let simple = root.read_flag_names("flags").unwrap_or_default().iter().any(|(_, n)| n.starts_with("use simple occlusion box test"));
            tag.inner_share = if simple { inner } else { -inner };
        }
    }
    tag
}

/// Reach's occlusion share for a flare `pixels` wide plus high on screen
/// (the CPU twin of the resolve's rule): `inner + (1 − inner)(1 −
/// saturate(pixels / 600))`.
#[cfg(test)]
pub fn reach_occlusion_share(inner: f32, pixels: f32) -> f32 {
    inner + (1.0 - inner) * (1.0 - (pixels / 600.0).clamp(0.0, 1.0))
}

/// What hangs a flare on an `stli` light: the light's origin and fade out
/// distance (the flare is dropped with the light).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightFlare {
    pub origin: [f32; 3],
    pub fade_out: f32,
    /// The light's colour (definition colour × intensity) and the flare
    /// scale it gives ([`flare_scale_of_colour`]).
    pub colour: [f32; 3],
    pub scale: f32,
}

/// The level's flares: Halo 3's sources plus every `stli` light's, and per
/// source the light it rides (`None` for an attachment).
pub fn reach_flare_sources(level: &Level, objects: &Halo3LevelObjects, assembly: &ReachLevelAssembly, p: &BackendTags) -> (Halo3Flares, Vec<Option<LightFlare>>) {
    let mut flares = halo3_flare_sources(level, objects, &Halo3Lights::default(), 0.0, p);
    // The attachments' tags, read again as Reach's.
    for tag in &mut flares.tags {
        if let Ok(read) = p.read_tag("lens_flare", &tag.path) {
            *tag = reach_flare_tag(&tag.path, &read.root());
        }
    }
    let mut riding: Vec<Option<LightFlare>> = vec![None; flares.sources.len()];
    let mut light_index = 0u32;
    for bsp in &assembly.bsps {
        for light in &bsp.lights {
            let index = light_index;
            light_index += 1;
            let Some(reference) = &light.lens_flare else { continue };
            // The light's colour sets the flare's scale, at which its curves
            // are read: a tag per (path, scale).
            let scale = flare_scale_of_colour(1.0, [light.color.red, light.color.green, light.color.blue]);
            let flare = match p.read_tag("lens_flare", &reference.path) {
                Ok(read) => reach_flare_tag_at(&reference.path, &read.root(), scale),
                Err(error) => {
                    flares.warnings.push(format!("lens_flare {}: {error}", reference.path));
                    continue;
                }
            };
            if flare.first_person_only {
                continue;
            }
            let tag = match flares.tags.iter().position(|t| *t == flare) {
                Some(known) => known as u32,
                None => {
                    flares.tags.push(flare);
                    (flares.tags.len() - 1) as u32
                }
            };
            let at = light.lens_flare_position;
            flares.sources.push(FlareSource {
                owner: FlareOwner::Light(index),
                tag,
                position: [at.x, at.y, at.z],
                forward: [light.forward.i, light.forward.j, light.forward.k],
                tint: [light.color.red, light.color.green, light.color.blue],
                scale: 1.0,
            });
            riding.push(Some(LightFlare {
                origin: [light.origin.x, light.origin.y, light.origin.z],
                fade_out: light.fade_out_distance,
                colour: [light.color.red, light.color.green, light.color.blue],
                scale,
            }));
        }
    }
    (flares, riding)
}

/// Whether source `k` draws for an eye at `eye`: an attachment always, a
/// light's while the eye is inside its fade out distance.
pub fn flare_drawn(riding: Option<&LightFlare>, eye: [f32; 3]) -> bool {
    riding.is_none_or(|l| (0..3).map(|i| (l.origin[i] - eye[i]).powi(2)).sum::<f32>().sqrt() < l.fade_out)
}

/// Halo 3's slot for a rig stage in Reach's table (flares at stage 16).
pub fn reach_rig_slot(slot: Halo3Slot) -> ReachSlot {
    match slot {
        Halo3Slot::Shadows => ReachSlot::ShadowMask,
        Halo3Slot::Lights => ReachSlot::Lights,
        _ => ReachSlot::Flares,
    }
}

/// The rig's targets over Reach's frame (`base` own targets before them).
pub fn reach_rig_targets(base: u32) -> RigTargets {
    RigTargets { base, depth: TargetRef::Depth, albedo: Some(ALBEDO_TARGET), normal: Some(NORMAL_TARGET), lit: vec![TargetRef::Hdr] }
}

/// The level's flares in the scene and each view's stages.
pub struct ReachFlares {
    pub flares: Halo3Flares,
    pub riding: Vec<Option<LightFlare>>,
    rig: Halo3LightingRig,
    /// The scene index of the rig layer's first instance.
    pub base: u32,
    objects: Halo3LevelObjects,
    lights: Halo3Lights,
}

impl ReachFlares {
    /// The rig over no casters, no lights and only these flares (its layer
    /// then holds the flare quads alone, source `k` its instance `k`); the
    /// layer to add to the scene at `base`.
    pub fn new(flares: Halo3Flares, riding: Vec<Option<LightFlare>>, source: &crate::core::source::TagSource, frame_targets: u32, base: u32) -> (Self, Halo3Layer) {
        let (objects, lights) = (Halo3LevelObjects::default(), Halo3Lights::default());
        let mut rig = Halo3LightingRig::new(&Scene::default(), &objects, &lights, &flares, source, reach_rig_targets(frame_targets));
        let layer = rig.take_layer();
        (Self { flares, riding, rig, base, objects, lights }, layer)
    }

    /// The flare quads built.
    pub fn quads(&self) -> usize {
        self.rig.stats.flares
    }

    /// The rig's three targets, after the frame's own.
    pub fn targets() -> Vec<TargetDesc> {
        RigTargets::descs()
    }

    /// The scene instances of the flares `view` draws.
    pub fn drawn(&self, view: &View) -> Vec<u32> {
        (0..self.flares.sources.len().min(MAX_FLARES).min(self.quads()))
            .filter(|&k| flare_drawn(self.riding.get(k).and_then(Option::as_ref), view.position))
            .map(|k| self.base + k as u32)
            .collect()
    }

    /// This view's resolve and draw (stage 16), the lights' flares past
    /// their fade out distance left out.
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let drawn = self.drawn(view);
        if drawn.is_empty() {
            return Vec::new();
        }
        let shadows = ShadowSettings::default();
        let caps = LightCaps::default();
        let frame = RigFrame { objects: &self.objects, lights: &self.lights, view, shadows: &shadows, caps: &caps, flares: true };
        self.rig
            .frame_stages(self.base, &frame)
            .into_iter()
            .filter(|(_, stage)| stage.select.tags.intersects(FLARE))
            .map(|(slot, mut stage)| {
                if let Some(own) = stage.view.clone() {
                    let instances: Vec<(u32, f32)> = own.visible.as_ref().map_or(Vec::new(), |v| v.instances.iter().copied().filter(|(i, _)| drawn.contains(i)).collect());
                    stage.view = Some(Arc::new(StageView { view: own.view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: own.viewport }));
                }
                (reach_rig_slot(slot), stage)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An attachment's flare always draws; a light's only inside its fade
    /// out distance (the control: the same light from past it).
    #[test]
    fn a_lights_flare_goes_with_the_light() {
        let lamp = LightFlare { origin: [0.0; 3], fade_out: 50.0, colour: [1.0; 3], scale: 1.0 };
        assert!(flare_drawn(None, [1000.0, 0.0, 0.0]));
        assert!(flare_drawn(Some(&lamp), [49.0, 0.0, 0.0]));
        assert!(!flare_drawn(Some(&lamp), [50.0, 0.0, 0.0]));
    }

    /// A small flare tests nearly its whole radius, a big one its inner
    /// share (the control: Halo 3's rule keeps the inner share at any size).
    #[test]
    fn reachs_occlusion_box_grows_as_the_flare_shrinks() {
        assert_eq!(reach_occlusion_share(0.125, 0.0), 1.0);
        assert_eq!(reach_occlusion_share(0.125, 600.0), 0.125);
        assert_eq!(reach_occlusion_share(0.125, 1200.0), 0.125);
        assert!((reach_occlusion_share(0.125, 300.0) - 0.5625).abs() < 1e-6);
        assert_ne!(reach_occlusion_share(0.125, 60.0), 0.125, "Halo 3's fixed share must disagree for a small flare");
    }

    /// A light brighter than 1 scales its flare by its brightest channel; a
    /// dim one keeps scale 1 (the control).
    #[test]
    fn a_bright_light_scales_its_flare() {
        assert_eq!(flare_scale_of_colour(1.0, [8.0, 4.0, 2.0]), 8.0);
        assert_eq!(flare_scale_of_colour(1.0, [0.5, 0.9, 0.2]), 1.0);
    }

    /// The rig's flare stages land at stage 16 in Reach's table, and its
    /// targets follow the frame's own.
    #[test]
    fn rig_stages_take_reachs_slots() {
        assert_eq!(reach_rig_slot(Halo3Slot::AfterTransparents), ReachSlot::Flares);
        assert_eq!(reach_rig_slot(Halo3Slot::Lights), ReachSlot::Lights);
        let targets = reach_rig_targets(5);
        assert_eq!(targets.flare_occlusion(), TargetRef::Frame(7));
        assert_eq!(ReachFlares::targets().len(), 3);
    }
}
