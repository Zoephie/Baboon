//! Halo 4 level objects' shields at rest (SHIELD-CAMO): the walk is the
//! engine's (`blam_sim::effects::cheap_attachments_halo4`), the draw
//! blam-render's (`blam_render::render::render_objects_halo4::shield_impact`).
//! What stays here are the kit tests, which read through Baboon's kit
//! harness and the scenario view's add path.

#[cfg(test)]
mod tests {
    use crate::app::model_preview::load::TagReader;
    use blam_render::render::render_objects_halo4::H4ObjectMeshes;
    use blam_render::render::render_objects_halo4::shield_impact::{LEVEL_SHIELD_TAGS, place_h4_level_shields};
    use blam_render::render::render_scene::Scene;
    use blam_sim::effects::cheap_attachments_halo4::{h4_always_shield, h4_effect_shield_parts};
    use blam_sim::objects::object_types::object_type_from_group_tag;
    use blam_render::render::render_objects::Halo3LevelObjects;

    /// With the Halo 4 kit: the drop shield's bubble shows its live
    /// `base_shield` section's `fx\reach\shield_impacts\drop_shield`
    /// (`render always`) with no damage taken. Control: the Chief's shield
    /// shows only from damage.
    #[test]
    fn a_halo4_render_always_shield_shows_at_rest() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else {
            eprintln!("a_halo4_render_always_shield_shows_at_rest: kit skipped (no Halo 4 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let bubble = reader.load("objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield", "equipment", *b"eqip").expect("the drop shield's bubble");
        let (settings, path) = h4_always_shield(&reader, &bubble).expect("the bubble's shield renders always");
        assert_eq!(path, "fx\\reach\\shield_impacts\\drop_shield");
        assert!(settings.showing(0.0));
        let chief = reader.load("objects\\characters\\storm_masterchief\\storm_masterchief", "biped", *b"bipd").expect("the Chief");
        assert!(h4_always_shield(&reader, &chief).is_none(), "control: the Chief's shield shows only from damage");
    }

    /// With the Halo 4 kit, through the scenario view's add path
    /// (`reach::level_shield::tests::kit_objects_placing`): a drop shield
    /// bubble placed on ca_warhouse draws its own shield (`render always`)
    /// in the transparents, at the object's placement, its pass translated.
    /// Controls: no other object of the level draws one, and the level as
    /// loaded (without the bubble) draws none.
    #[test]
    fn a_placed_halo4_drop_shield_draws_its_shield() {
        use blam_render::render::render_objects_reach::shield_impact::tests::kit_objects_placing;
        use blam_sim::objects::object_placement::ObjectType;
        let scenario = "levels\\multi\\ca_warhouse\\ca_warhouse";
        let bubble = "objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield";
        let Some((objects, source, added)) = kit_objects_placing(blam_tags::game::GameId::Halo4, scenario, &[(ObjectType::Equipment, "equipment", bubble)]) else { return };
        assert_eq!(added.len(), 1, "the placed bubble is created");
        let place = |objects: &Halo3LevelObjects| {
            let mut shaders = blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let mut scene = Scene::default();
            let mut builder = H4ObjectMeshes::new(&crate::app::model_preview::load::render_host::render_host(), &source, &mut shaders);
            let shields = place_h4_level_shields(&mut scene, objects, &mut builder, &TagReader::new(&source), blam_render::render::views::render_player_view_halo4::TRANSPARENT);
            (scene, shields)
        };
        let (scene, shields) = place(&objects);
        eprintln!("NOTE placed Halo 4 bubble: {:?}", shields.notes);
        assert_eq!(shields.materials.len(), 1, "{:?}", shields.notes);
        assert!(shields.notes.iter().any(|note| note.contains(&format!("(own, render always) on object {} ", added[0]))), "{:?}", shields.notes);
        let instance = &scene.instances[shields.instances.start as usize];
        assert_eq!((instance.tags, instance.transform), (LEVEL_SHIELD_TAGS, objects.objects[added[0]].transform));
        assert!(blam_render::render::views::render_player_view_halo4::TRANSPARENTS_SELECT.intersects(LEVEL_SHIELD_TAGS));
        assert!(!scene.meshes[instance.mesh.0 as usize].desc.parts.is_empty());
        let Some((plain, _)) = blam_render::render::render_lights_reach::tests::kit_objects(blam_tags::game::GameId::Halo4, scenario) else { return };
        let (_, none) = place(&plain);
        assert!(none.materials.is_empty(), "control: {:?}", none.notes);
    }

    /// The walk is Reach's: on Reach's m52 (with Sapien's `not
    /// automatically` option) the club hologram's unscaled effect submits
    /// its shield at scale A 1. Control: Halo 4's ca_warhouse starts no
    /// `shit` part at rest (the census's zero).
    #[test]
    fn effect_shields_carry_their_effects_scale() {
        use blam_render::render::render_lights_reach::tests::{kit_objects, kit_objects_with};
        let options = blam_sim::objects::object_placement::CreationOptions { not_automatically: true, ..Default::default() };
        let Some((objects, source)) = kit_objects_with(blam_tags::game::GameId::HaloReach, "levels\\solo\\m52\\m52", None, &options) else { return };
        let gather = |objects: &Halo3LevelObjects, source: &crate::core::source::TagSource| {
            let reader = TagReader::new(source);
            let mut found = Vec::new();
            for index in 0..objects.objects.len() {
                let Some(definition) = objects.definition_of(index) else { continue };
                let Some(group) = definition.tag.group.map(u32::to_be_bytes).filter(|&tag| object_type_from_group_tag(blam_tags::game::GameId::Halo4, tag).is_some()) else { continue };
                let Ok(tag) = reader.load(&definition.tag.path, blam_sim::tag_files::reference_group_name(&definition.tag), group) else { continue };
                found.extend(h4_effect_shield_parts(objects, index, &tag, &reader));
            }
            found
        };
        let found = gather(&objects, &source);
        assert!(!found.is_empty(), "the club hologram starts its shield");
        assert!(found.iter().all(|part| part.scale_by.is_empty() && part.part.path.ends_with("m52_club_holo_shield1")), "{found:?}");
        let Some((warhouse, h4)) = kit_objects(blam_tags::game::GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse") else { return };
        assert!(gather(&warhouse, &h4).is_empty(), "control: no Halo 4 kit level starts a shield part at rest");
    }
}
