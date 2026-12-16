//! The `light`s a Reach level's objects attach, as screen-space lights
//! beside the `stli` ones ([`super::lights`]). Which shine at rest, where
//! and how bright are the engine's (`blam_sim::objects::object_lights_reach`:
//! `attachments_new`, `attachments_update`, `light_update_state`,
//! `light_update_active_status`, the started effects' `gldf` and `ligh`
//! parts and Reach's marker lookup); each is made a [`ReachScreenLight`]
//! here: the volume's origin, the light's axes, its colour (intensity and
//! scale in), attenuation and cone, a frustum's half-angle tangent and
//! height scale read back from its rotation rows. A cheap light is a sphere
//! whose colour is exposed whole (`cheap_exposure_ratio`), an effect's
//! fading out near the eye by its `closeup fading distance`.
//!
//! Not drawn: `Re-render` lights (no kit object at rest has one), the
//! per-view priority throttle's fade (each draws at full while among the
//! nearest `max screenspace dynamic lights`), and lights on a model
//! variant's child whose definition attaches none of its own.

use super::lights::ReachScreenLight;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::normalize;
use blam_sim::objects::object_lights_reach::{AttachedLit, AttachedLightCounts, ReachLightMethod, ReachLitLight, cheap_exposure_ratio};
use crate::core::source::TagSource;

/// A lit light as the level's screen-space light (module doc); `None` for
/// one that draws otherwise. `up` is the marker's up, which the light's
/// rows were squared against.
pub(in crate::app::model_preview) fn screen_light_of(lit: &ReachLitLight, up: [f32; 3]) -> Option<ReachScreenLight> {
    if lit.method != ReachLightMethod::Screenspace || lit.cheap {
        return None;
    }
    let forward = normalize(lit.forward);
    let left = normalize(cross(normalize(up), forward));
    let up = cross(forward, left);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // A frustum's rows are `0.5·(forward − up·cot/height)` and
    // `0.5·(forward − left·cot)`: the tangent is `1 / cot`, the height scale
    // the ratio of the two.
    let frustum = lit.frustum.then(|| {
        let across = dot(lit.rotation[1], left).abs();
        let high = dot(lit.rotation[0], up).abs();
        let tangent = if across > 1e-6 { 0.5 / across } else { 0.0 };
        let aspect = if high > 1e-6 { across / high } else { 1.0 };
        [tangent, aspect]
    });
    Some(ReachScreenLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.origin,
        forward,
        left,
        up,
        color: lit.color,
        specular: lit.specular,
        fade_out: f32::MAX,
        fade_start: f32::MAX,
        attenuation: lit.attenuation,
        power: lit.falloff_power,
        frustum,
        near_fading: 0.0,
    })
}

/// Every attached light of `objects` that shines at rest (the engine's
/// `object_lights_reach::reach_attached_lights`), as the level's
/// screen-space lights. The third list: the `Inline` lights of the objects'
/// started effects (REACH-FX-AUDIT), for the level's inline
/// (`simple_lights`) list. `level` (its collision and active BSPs) moves a
/// light part marked `offset origin away from geometry` off the geometry;
/// none leaves it where it is.
pub(in crate::app::model_preview) fn reach_attached_lights(objects: &Halo3LevelObjects, source: &TagSource, level: Option<&blam_sim::scenario::scenario_zone_state::Level>) -> (Vec<ReachScreenLight>, AttachedLightCounts, Vec<super::lights::ReachSimpleLight>) {
    let reader = TagReader::new(source);
    let (lights, counts) = blam_sim::objects::object_lights_reach::reach_attached_lights(objects, &reader, level);
    let mut out = Vec::new();
    let mut inline = Vec::new();
    for light in lights {
        match light {
            AttachedLit::Cheap { lit, near_fading } => out.push(cheap_screen_light(&lit, near_fading)),
            AttachedLit::EffectPart { lit, up } => match lit.method {
                ReachLightMethod::Inline => inline.push(simple_light_of(&lit, up)),
                _ => out.extend(screen_light_of(&lit, up)),
            },
            AttachedLit::Attached { lit, up } => out.extend(screen_light_of(&lit, up)),
        }
    }
    (out, counts, inline)
}

/// An effect's `Inline` light as an entry of the level's inline list
/// (`simple_lights`): its place, forward, up and colour, its cone, its
/// `attenuation end`/`start` as the inline far bounds (`simple_light_rows`'
/// reading of `ReachLitLight::range`). It joins the `stli` inline lights
/// nearest first, unfaded: how `build_simple_light_draw_list` ranks dynamic
/// lights against the level's is not traced.
fn simple_light_of(lit: &ReachLitLight, up: [f32; 3]) -> super::lights::ReachSimpleLight {
    let [end, start] = lit.range;
    let [_, _, cutoff, ratio] = lit.attenuation;
    super::lights::ReachSimpleLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.position,
        forward: normalize(lit.forward),
        up: normalize(up),
        color: lit.color,
        cone: [cutoff, ratio, lit.falloff_power],
        far: [start, end],
        fade_out: f32::INFINITY,
        fade_start: f32::INFINITY,
        spot: lit.frustum,
    }
}

/// A lit cheap light as the level's screen-space light: a sphere at its
/// place with the GL preview's attenuation, its colour carrying
/// [`cheap_exposure_ratio`], fading by `near_fading` (an effect's).
pub(in crate::app::model_preview) fn cheap_screen_light(lit: &ReachLitLight, near_fading: f32) -> ReachScreenLight {
    let ratio = cheap_exposure_ratio();
    ReachScreenLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.origin,
        forward: [1.0, 0.0, 0.0],
        left: [0.0, 1.0, 0.0],
        up: [0.0, 0.0, 1.0],
        color: lit.color.map(|channel| channel * ratio),
        specular: false,
        fade_out: f32::MAX,
        fade_start: f32::MAX,
        attenuation: lit.attenuation,
        power: lit.falloff_power,
        frustum: None,
        near_fading,
    }
}

#[cfg(test)]
pub(in crate::app::model_preview) mod tests {
    use super::*;
    

    /// A sphere keeps its attenuation and axes; a frustum's tangent and
    /// height scale come back from its rows; an inline light is no screen
    /// light (the control).
    #[test]
    fn lit_lights_become_screen_lights() {
        let forward = [1.0, 0.0, 0.0];
        let up = [0.0, 0.0, 1.0];
        let left = [0.0, 1.0, 0.0];
        let cot: f32 = 1.0 / (0.4f32).tan();
        let height = 0.5;
        let row = |side: [f32; 3], by: f32| -> [f32; 3] { std::array::from_fn(|k| 0.5 * (forward[k] - side[k] * by)) };
        let lit = ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: true,
            frustum: true,
            origin: [0.0; 3],
            position: [1.0, 0.0, 0.0],
            forward,
            color: [2.0, 1.0, 0.5],
            falloff_power: 3.0,
            attenuation: [5.0, 0.25, 0.9, 2.0],
            rotation: [row(up, cot / height), row(left, cot), forward],
            range: [5.0, 1.0],
            cheap: false,
            near_fading: 0.0,
        };
        let made = screen_light_of(&lit, up).expect("screen space");
        let [tangent, aspect] = made.frustum.expect("a frustum");
        assert!((tangent - 0.4f32.tan()).abs() < 1e-4, "{tangent}");
        assert!((aspect - height).abs() < 1e-4, "{aspect}");
        assert_eq!(made.attenuation, lit.attenuation);
        assert_eq!(made.color, lit.color);
        assert!(made.specular);
        let sphere = ReachLitLight { frustum: false, rotation: [up, left, forward], ..lit };
        assert!(screen_light_of(&sphere, up).expect("a sphere").frustum.is_none());
        let inline = ReachLitLight { method: ReachLightMethod::Inline, ..lit };
        assert!(screen_light_of(&inline, up).is_none());
    }

    /// A kit level's objects, through the engine and B-7's placement;
    /// `None` (skipped) without the kit.
    pub(in crate::app::model_preview) fn kit_objects(game: blam_tags::game::GameId, scenario: &str) -> Option<(Halo3LevelObjects, TagSource)> {
        kit_objects_with(game, scenario, None, &blam_sim::objects::object_placement::CreationOptions::default())
    }

    /// [`kit_objects`] with a zone set (by name; `None`: Sapien's first
    /// selection) and Sapien's creation options.
    pub(in crate::app::model_preview) fn kit_objects_with(
        game: blam_tags::game::GameId,
        scenario: &str,
        zone_set: Option<&str>,
        options: &blam_sim::objects::object_placement::CreationOptions,
    ) -> Option<(Halo3LevelObjects, TagSource)> {
        use crate::app::model_preview::next::games::halo3::objects::halo3_level_objects;
        use blam_sim::objects::object_placement::Halo3ObjectInputs;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let mut level = level_load(&provider, scenario, None, options).expect("the level loads");
        if let Some(name) = zone_set {
            let index = level.scenario.zone_sets.iter().position(|z| z.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("{scenario} has {name}"));
            level = level_load(&provider, scenario, Some(BspSelection::ZoneSet(index as u16)), options).expect("the zone set loads");
        }
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        Some((objects, source))
    }

    /// Reach 35_island: each warthog makes its variant's children (its
    /// chaingun at the `turret` marker); the parked vehicles' lights on
    /// `driver_seat_power` (warthog headlight and dashboard, ghost and
    /// mongoose lights) stay dark, and so does every light whose scale is a
    /// driver's; the banshee's unscaled engine light (`fx_engine_light`)
    /// shines (the control: an attached light is drawn at all).
    #[test]
    fn island_vehicles_carry_their_turrets_and_rest_dark() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\multi\\35_island\\35_island") else { return };
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\human\\warthog\\warthog").collect();
        println!(
            "35_island: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "35_island places warthogs");
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made: Vec<_> = objects.variant_children.iter().filter(|c| c.parent as usize == hog).collect();
            assert!(wants > 0, "a Reach warthog's variant lists its gun");
            assert_eq!(made.len(), wants, "warthog {hog} (variant {:?})", parent.variant);
            for child in made {
                let object = &objects.objects[child.object as usize];
                assert_eq!(object.parent, Some(hog as u32));
                assert!(path_of(child.object as usize).starts_with("objects\\vehicles\\human\\warthog\\weapons\\"), "{}", path_of(child.object as usize));
                let moved = (0..3).map(|k| (object.transform[9 + k] - parent.transform[9 + k]).powi(2)).sum::<f32>().sqrt();
                assert!(moved > 0.1, "the gun sits at the warthog's marker, off its origin");
            }
        }
        let (lights, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("35_island attached lights: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        assert!(counts.dark_scales.iter().any(|s| s == "driver_seat_power"), "parked vehicles' driver lights are placed, and dark");
        assert!(!counts.lit_scales.iter().any(|s| s == "driver_seat_power" || s == "gunner_seat_power" || s == "illumination"), "nobody drives or fires: {:?}", counts.lit_scales);
        assert!(counts.lit_scales.iter().any(String::is_empty), "the control: the banshee's unscaled engine light shines");
        // Tag lights, the objects' cheap lights and their effects' lights,
        // the inline ones drawn apart (35_island: one attached cheap light).
        assert_eq!(lights.len(), counts.lit_scales.len() + counts.cheap + counts.effect_cheap + counts.effect_lights - inline.len());
        assert!(lights.iter().all(|l| l.color.iter().any(|c| *c > 0.0) && l.attenuation[0] > 0.0));
    }

    /// A cheap light's colour stands at the exposure whole, eight times a tag
    /// light's `g_exposure.r` (the GL preview's `screen_light_exposure`);
    /// an effect's fades out within its `closeup fading distance` of the
    /// eye and is full past twice it. Control: with no closeup distance the
    /// fade is the instance fade alone, at any distance.
    #[test]
    fn cheap_lights_expose_whole_and_fade_near_the_eye() {
        use blam_sim::objects::object_lights_reach::ReachLightMethod;
        use blam_sim::objects::object_lights_reach::ReachLitLight;
        use crate::app::model_preview::next::games::reach::lights::light_fade;
        assert_eq!(cheap_exposure_ratio(), 8.0);
        let lit = ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: false,
            frustum: false,
            origin: [10.0, 0.0, 0.0],
            position: [10.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            color: [0.5, 0.25, 0.0],
            falloff_power: 5.0,
            attenuation: [2.0, 1.0, -2.0, 1.0],
            rotation: [[0.0; 3]; 3],
            range: [2.0, 0.0],
            cheap: true,
            near_fading: 0.0,
        };
        let light = cheap_screen_light(&lit, 4.0);
        assert_eq!(light.color, [4.0, 2.0, 0.0]);
        assert_eq!(light.position, [10.0, 0.0, 0.0]);
        assert_eq!(light_fade(&light, [8.0, 0.0, 0.0]), None, "within the closeup distance: not added");
        assert!((light_fade(&light, [4.0, 0.0, 0.0]).unwrap() - 0.5).abs() < 1e-6, "halfway: six from it");
        assert_eq!(light_fade(&light, [-10.0, 0.0, 0.0]), Some(1.0), "full past twice it");
        let plain = cheap_screen_light(&lit, 0.0);
        assert_eq!(light_fade(&plain, [9.0, 0.0, 0.0]), Some(1.0), "control: no closeup distance, no near fade");
    }

    /// With `BLAM_TEST_HREK` (RH-FX, REACH-REGRESS): m20's fires (the
    /// `m20_fire_*`, `m40_large_fire_*` effect scenery of its burning
    /// interior, `zoneset_interior`) place cheap lights through their
    /// effects' `gldf` parts, each with a colour and a radius. Control:
    /// ff20_courtyard carries the same fires, placed in m20's interior with
    /// no `can attach to bsp flags`, manual flags or origin BSP, so its four
    /// BSPs (m20_000/010/015/020) hold none of them and the game creates
    /// none (MCC Sapien `0x14109B1A0`: policy bits, stored flags and the
    /// geometric BSPs only); the tag lights the level's objects attach are
    /// counted apart (screen space only).
    #[test]
    fn kit_m20_fires_place_effect_cheap_lights() {
        use blam_sim::objects::object_placement::CreationOptions;
        let fires = |objects: &Halo3LevelObjects| -> usize {
            (0..objects.objects.len()).filter(|&i| objects.definition_of(i).is_some_and(|d| d.tag.path.contains("\\ambient\\") && d.tag.path.contains("fire"))).count()
        };
        let Some((objects, source)) = kit_objects_with(blam_tags::game::GameId::HaloReach, "levels\\solo\\m20\\m20", Some("zoneset_interior"), &CreationOptions::default()) else { return };
        let (lights, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("m20 zoneset_interior: {} fires; {}", fires(&objects), counts.summary());
        assert!(fires(&objects) >= 5, "the interior's fires are created");
        assert!(counts.effect_cheap >= 5, "the fires place cheap lights: {}", counts.effect_cheap);
        let cheap: Vec<_> = lights.iter().filter(|l| l.color.iter().any(|c| *c > 0.0) && l.frustum.is_none() && l.instance == u32::MAX && l.near_fading >= 0.0).collect();
        assert!(cheap.len() >= counts.effect_cheap);
        assert_eq!(lights.len(), counts.lit_scales.len() + counts.cheap + counts.effect_cheap + counts.effect_lights - inline.len(), "control: tag lights counted apart");
        assert!(lights.iter().all(|l| l.attenuation[0] > 0.0));

        let Some((courtyard, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\firefight\\ff20_courtyard\\ff20_courtyard") else { return };
        let (_, counts, _) = reach_attached_lights(&courtyard, &source, None);
        println!("ff20_courtyard: {} fires; {}", fires(&courtyard), counts.summary());
        assert_eq!((fires(&courtyard), counts.effect_cheap), (0, 0), "control: ff20's BSPs hold none of the fires");
    }

    /// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): cex_headlong's building fires
    /// (`flame30fps_direction`, a parallel effect whose one event makes the
    /// `Inline` `building_fire_small` light, `destroy light after` 0) light
    /// their places at rest: each is an inline light whose colour is the
    /// tag's at its age in seconds, none a screen light. Control: 30_settlement
    /// places no effect light.
    #[test]
    fn kit_headlong_fires_make_inline_effect_lights() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\dlc\\cex_headlong\\cex_headlong") else { return };
        let (_, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("cex_headlong: {}; {} inline", counts.summary(), inline.len());
        assert!(!inline.is_empty(), "the fires light their places");
        assert!(inline.iter().all(|light| light.color.iter().any(|c| *c > 0.0) && light.far[1] > 0.0));
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement") else { return };
        let (_, counts, inline) = reach_attached_lights(&objects, &source, None);
        assert_eq!((counts.effect_lights, inline.len()), (0, 0), "the control: no effect light part at rest");
    }

    /// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): an effect's light reads its age
    /// over `destroy light after` and is gone once that passes
    /// (`light_update_state`, `light_expired`): the destroyed warthog's
    /// `body_destroyed` (20 s) shines at 5 s and is gone at 25 s. Control:
    /// the same light with no lifetime (headlong's `building_fire_small`,
    /// 0) still shines at 25 s.
    #[test]
    fn kit_effect_lights_expire_after_their_lifetime() {
        use blam_sim::objects::object_markers::MarkerFrame;
        use blam_sim::objects::object_lights_reach::ReachLight;
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(blam_tags::game::GameId::HaloReach) else { return };
        let source = crate::app::model_preview::harness::kit::kit_source_at(&root, blam_tags::game::GameId::HaloReach);
        let reader = TagReader::new(&source);
        let place = MarkerFrame { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], position: [0.0; 3], node: 0, bind: None };
        let warthog = ReachLight::effect_light(&reader, "objects\\vehicles\\human\\warthog\\fx\\destruction\\body_destroyed", &place).expect("the light reads");
        assert_eq!(warthog.destroy_after(), 20.0);
        assert!(warthog.lit_effect(None, 5.0).is_some(), "alive at 5 s");
        assert!(warthog.lit_effect(None, 25.0).is_none(), "expired at 25 s");
        let fire = ReachLight::effect_light(&reader, "levels\\dlc\\cex_headlong\\fx\\building_fire_small", &place).expect("the light reads");
        assert_eq!(fire.destroy_after(), 0.0);
        assert!(fire.lit_effect(None, 25.0).is_some(), "the control: no lifetime, still alive");
    }
}
