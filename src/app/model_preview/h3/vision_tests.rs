//! Tests of blam-sim's `render::render_hud_camera_view_odst` that read through the preview (its kits and
//! reader); they move beside it with the load.

#[cfg(test)]
mod tests {
    use crate::app::export::load_referenced_tag_from_source;
    use blam_sim::render::render_hud_camera_view_odst::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use blam_tags::game::GameId;

    /// A creature's team is its own `default team`, not a unit's: ODST's
    /// glowbug is on the player's, its lod banshee the covenant's.
    #[test]
    fn a_creature_is_classed_by_its_own_default_team() {
        let Some(source) = kit_source(GameId::Halo3Odst) else {
            return;
        };
        let class = |path: &str| {
            let tag =
                load_referenced_tag_from_source(&source, path, "creature", *b"crea").expect(path);
            vision_class(&tag)
        };
        assert_eq!(
            class("objects\\levels\\multi\\guardian\\glowbug\\glowbug"),
            1
        );
        assert_eq!(
            class("objects\\characters\\ambient_life\\lod_banshee\\lod_banshee"),
            0
        );
    }

    /// VISR's settings need only the globals and the main object's class, not
    /// the object that turned it on: an attachment's screen effect reads them
    /// with the class the main object's load kept.
    #[test]
    fn vision_reads_from_the_globals_and_a_class_alone() {
        let Some(source) = kit_source(GameId::Halo3Odst) else {
            eprintln!("skipping: no ODST kit");
            return;
        };
        let reader = crate::app::model_preview::load::reader::TagReader::new(&source);
        let glowbug = load_referenced_tag_from_source(
            &source,
            "objects\\levels\\multi\\guardian\\glowbug\\glowbug",
            "creature",
            *b"crea",
        )
        .expect("the glowbug");
        let by_object = read_h3_vision(&reader, &glowbug).expect("the glowbug's VISR");
        let by_class = read_h3_vision_for_class(&reader, vision_class(&glowbug)).expect("VISR by class");
        assert_eq!(
            (by_object.color, by_object.ping_color, by_object.intensity),
            (by_class.color, by_class.ping_color, by_class.intensity)
        );
    }
}
