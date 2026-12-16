//! Moved to `blam_sim::render::chocolate_mountain_definitions`; its kit tests stay here.

/// With the kits: each game's levels read their tag and their objects take
/// their own type's element; a level with none is the control.
#[cfg(test)]
mod level_tests {
    #[allow(unused_imports)]
    use blam_sim::geometry::geometry_sampling::Sh9Light;
    #[allow(unused_imports)]
    use blam_sim::objects::object_placement::ObjectType;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_sets::BspSelection;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_state::Level;
    #[allow(unused_imports)]
    use blam_sim::tag_files::BackendTags;
    #[allow(unused_imports)]
    use blam_tags::game::GameId;

    use blam_sim::render::chocolate_mountain_definitions::*;
    use crate::app::model_preview::next::games::halo3::objects::halo3_level_objects;
    use blam_sim::objects::object_placement::Halo3ObjectInputs;

    fn kit_level(game: GameId, scenario: &str) -> Option<(Level, blam_sim::tag_files::BackendTags)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        Some((level, provider))
    }

    /// Halo 3 (guardian) and ODST (riverworld): the tag is read and every
    /// object's light carries its own type's minimum (ODST by its own
    /// enum); a light under a positive minimum and a dim sample is scaled
    /// up at draw. Control: bunkerworld names no tag, so no object is.
    #[test]
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    fn halo3_and_odst_objects_take_their_types_minimum() {
        for (game, scenario) in [(GameId::Halo3, "levels\\multi\\guardian\\guardian"), (GameId::Halo3Odst, "levels\\multi\\riverworld\\riverworld")] {
            let Some((level, provider)) = kit_level(game, scenario) else { return };
            let mut warnings = Vec::new();
            let mountain = chocolate_mountain_load(&provider, &level, &mut warnings).unwrap_or_else(|| panic!("{scenario}: no chocolate mountain ({warnings:?})"));
            let mins: Vec<f32> = mountain.per_type.iter().map(|d| d.min_luminance).collect();
            println!("{scenario}: {} {mins:?}", mountain.path);
            assert!(!mountain.per_type.is_empty(), "{scenario}");
            let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &provider);
            let mut positive = 0;
            for o in &objects.objects {
                let light = &objects.lights[o.light as usize];
                let want = mountain.for_type(game, o.kind).map_or(0.0, |d| d.min_luminance);
                assert_eq!(light.mountain_min_luminance, want, "{scenario}: {:?}", o.kind);
                if want > 0.0 {
                    positive += 1;
                    let mut dim = *light;
                    dim.sample.sh.0 = [[0.0; 9]; 3];
                    for c in 0..3 {
                        dim.sample.sh.0[c][0] = 0.001;
                    }
                    dim.constants = blam_sim::render::render_objects_static_lighting::ravi_constants(&dim.sample, 1.0);
                    assert!(dim.constants_at(1.0)[0][0] > dim.constants[0][0], "{scenario}: a dim {:?} is raised", o.kind);
                } else {
                    assert_eq!(light.constants_at(1.0), light.constants, "{scenario}: {:?} with no minimum is unchanged", o.kind);
                }
            }
            println!("{scenario}: {positive} of {} objects under a positive minimum", objects.objects.len());
        }
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\dlc\\bunkerworld\\bunkerworld") else { return };
        assert_eq!(chocolate_mountain_load(&provider, &level, &mut Vec::new()), None, "control: bunkerworld names none");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &provider);
        assert!(objects.lights.iter().all(|l| l.mountain_min_luminance == 0.0 && l.constants_at(1.0) == l.constants));
    }

    /// Reach forge_halo's `levels\shared\post_fx\forge_halo`: types 0–3
    /// (0.4, 1.7, 1, 2, 1), 4–13 (−1, 0, 0, 0.5, 0.1), except 6 (scenery) with min 0, as the tag stores them
    /// (the game tests `min > 0`, so 0 and the no-tag −1 both mean off).
    /// Control: condemned names none.
    #[test]
    fn reach_forge_halo_reads_its_per_type_mountain() {
        let Some((level, provider)) = kit_level(GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo") else { return };
        let mountain = chocolate_mountain_load(&provider, &level, &mut Vec::new()).expect("forge_halo's chocolate mountain");
        assert_eq!(mountain.path.to_ascii_lowercase(), "levels\\shared\\post_fx\\forge_halo");
        let near = MountainData { min_luminance: 0.4, max_contrast: 1.7, max_contrast_distant: 1.0, bounce_to_ambient: 2.0, bounce_scale: 1.0 };
        // The tag stores 0 for entry 6 (scenery) and −1 for the other far
        // entries (4, 5, 7–13); the game acts only on `min > 0`, so both are off.
        let scenery = MountainData { min_luminance: 0.0, max_contrast: 0.0, max_contrast_distant: 0.0, bounce_to_ambient: 0.5, bounce_scale: 0.1 };
        let far = MountainData { min_luminance: -1.0, ..scenery };
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Biped), Some(near));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Equipment), Some(near));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Scenery), Some(scenery));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::EffectScenery), Some(far));
        let Some((level, provider)) = kit_level(GameId::HaloReach, "levels\\dlc\\condemned\\condemned") else { return };
        assert_eq!(chocolate_mountain_load(&provider, &level, &mut Vec::new()), None, "control: condemned names none");
    }

    /// Reach forge_halo: objects lit by a ray onto the lightmapped ground
    /// carry a bounce from below (its direction the ground's −normal, its
    /// colour the hit's albedo under the dominant lobe); objects lit by
    /// anything else carry none (the control).
    #[test]
    fn reach_ray_lit_objects_carry_a_bounce() {
        use blam_sim::render::render_objects_static_lighting_reach::ReachLightingSource;
        let Some((level, provider)) = kit_level(GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo") else { return };
        let assembly = blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly(&level, &provider);
        let (mut rays, mut lit, mut other) = (0, 0, 0);
        for light in &assembly.object_lights {
            match (light.source, light.bounce) {
                (ReachLightingSource::Ray, Some((dir, colour))) => {
                    rays += 1;
                    if colour.iter().any(|&c| c > 0.0) {
                        lit += 1;
                        assert!(dir[2] < 0.0, "a bounce off the ground points down: {dir:?}");
                    }
                }
                (ReachLightingSource::Ray, None) => rays += 1,
                (_, bounce) => {
                    other += 1;
                    assert_eq!(bounce, None, "control: {:?} carries no bounce", light.source);
                }
            }
        }
        println!("forge_halo: {rays} ray-lit objects, {lit} with a lit bounce; {other} others");
        assert!(lit > 0, "some ray-lit object bounces");
    }
}
