//! Tests of blam-sim's `render::render_shield_halo4` that read through the preview (its kits and
//! reader); they move beside it with the load.

#[cfg(test)]
mod tests {
    use blam_tags::TagFile;
    use blam_sim::render::render_shield_reach::shield_impact_path;
    use blam_sim::render::render_shield_halo4::*;
    use crate::app::export::load_referenced_tag_from_source;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// The Chief and the Elite take their live `shield` sections' impacts,
    /// past the Elite's armour lock and engineer sections that start
    /// inactive; neither shows at rest, and both show once hit. A Grunt has
    /// no shield.
    #[test]
    fn the_kits_bipeds_take_their_live_shield() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        let chief = model(
            &source,
            "objects\\characters\\storm_masterchief\\storm_masterchief",
        );
        assert_eq!(
            shield_impact_path(&chief).as_deref(),
            Some("fx\\reach\\shield_impacts\\spartan_3p")
        );
        let elite = model(
            &source,
            "objects\\characters\\storm_elite_ai\\storm_elite_ai",
        );
        assert_eq!(
            shield_impact_path(&elite).as_deref(),
            Some("fx\\reach\\shield_impacts\\elite_3p")
        );
        let grunt = model(&source, "objects\\characters\\storm_grunt\\storm_grunt");
        assert_eq!(shield_impact_path(&grunt), None);
        let shield = read_h4_shield(
            &crate::app::model_preview::load::TagReader::new(&source),
            &chief,
        )
        .expect("the Chief's shield");
        assert!(!shield.settings.showing(0.0));
        assert!(shield.settings.showing(0.5));
        assert_eq!(shield.textures.len(), 4);
        assert!(
            shield
                .textures
                .iter()
                .any(|texture| texture.uniform == "vs_shield_impact_noise_texture1_texture")
        );
        // `shield_vitality` reads full: the edge glow's intensity is on it.
        let values = shield.values(1.0, 0.5, None, [0.0; 3]);
        let (_, edge_glow) = values
            .iter()
            .find(|(name, _)| *name == "edge_glow")
            .expect("the edge glow");
        assert!(
            edge_glow[..3].iter().any(|channel| *channel > 0.0),
            "{edge_glow:?}"
        );
    }

    fn model(source: &TagSource, path: &str) -> TagFile {
        load_referenced_tag_from_source(source, path, "model", *b"hlmt").unwrap()
    }
}
