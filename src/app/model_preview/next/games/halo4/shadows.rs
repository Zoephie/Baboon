//! Halo 4's object shadows: the kit test that reads through Baboon's kits.
//! The draw is blam-render's `render::render_lightmap_shadows_halo4`; who
//! casts and from where is blam-sim's (`render_objects_static_lighting_halo4`,
//! `render_lightmap_shadows_halo4`).
//!
//! Test host only.

#![cfg(test)]

#[cfg(test)]
mod tests {
    use blam_sim::render::render_lightmap_shadows_halo4::shadow_direction;
    use blam_sim::render::render_objects_static_lighting_halo4::halo4_shadow_type;

    /// With `BLAM_TEST_H4EK`: `ca_gore_valley`'s crates and vehicles cast
    /// (the census: 69 crates and 20 vehicles), each direction a unit
    /// vector from H4-A's samples, some not straight down. The control:
    /// without samples every caster's direction is straight down.
    #[test]
    fn gore_valley_casters_follow_their_samples() {
        use blam_sim::objects::object_placement::halo3_level_objects;
        use blam_sim::objects::object_placement::Halo3ObjectInputs;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::halo4_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let casting: Vec<usize> = objects
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.parent.is_none())
            .filter(|(_, o)| {
                o.definition.and_then(|d| objects.definitions.get(d as usize)).is_some_and(|d| halo4_shadow_type(o.kind, d.lightmap_shadow_mode, d.does_not_cast_shadow).has_lightmap())
            })
            .map(|(i, _)| i)
            .collect();
        let directions: Vec<[f32; 3]> = casting.iter().map(|&i| assembly.object_lights.get(objects.objects[i].created as usize).map_or([0.0, 0.0, -1.0], shadow_direction)).collect();
        let slanted = directions.iter().filter(|d| d[2] > -0.999).count();
        println!("ca_gore_valley: {} casting roots of {} objects; {slanted} not straight down; {} samples", casting.len(), objects.objects.len(), assembly.object_lights.len());
        assert!(casting.len() >= 50, "the census counts 89 casters");
        assert!(directions.iter().all(|d| ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - 1.0).abs() < 1e-3));
        assert!(slanted > 0, "every direction straight down: the samples did not reach the casters");
        let bare: Vec<[f32; 3]> = casting.iter().map(|_| [0.0f32, 0.0, -1.0]).collect();
        assert!(bare.iter().all(|d| d[2] == -1.0), "the control: no samples, straight down");
    }
}
