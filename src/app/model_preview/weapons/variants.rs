//! A model variant's child objects are the engine's
//! (`blam_sim::models::models::attach_variant_objects`); their kit tests stay.

#[cfg(test)]
mod tests {
    use blam_sim::models::models::{ModelVariant, placed_variant_index};
    use crate::app::model_preview::harness::kit::{kit_root, try_kit_preview_with};
    use crate::app::model_preview::load::PreviewLoadSettings;
    use crate::core::game::GameId;

    /// H2-HOLO: a placed object takes only its own variant's children
    /// (`object_create_children`, H2 MCC Sapien `0x9CB360`). 05a's projector
    /// (`holo_gen_static`, no variant named: the first, `default`, which has
    /// none) is its render model's 674 vertices alone. The controls: placed
    /// as `texture_camera` it gets that variant's `holo_cam` (21 more); the
    /// Halo 2 warthog placed plainly gets its `default` variant's chaingun
    /// turret, as `troop` nothing; and the object view (no placement) keeps
    /// every variant's.
    #[test]
    fn a_placed_object_takes_only_its_variants_children() {
        let Some(root) = kit_root(GameId::Halo2) else { return };
        let load = |path: &str, extension: &str, group: [u8; 4], variant: Option<&str>| {
            let settings = PreviewLoadSettings { variant_children: variant.map(str::to_owned), ..PreviewLoadSettings::default() };
            try_kit_preview_with(&root, GameId::Halo2, path, extension, group, &settings).unwrap_or_else(|error| panic!("{error}"))
        };
        let projector = |variant| load("objects\\gear\\covenant\\military\\holo_generator\\holo_gen_static\\holo_gen_static", "scenery", *b"scen", variant);
        let placed = projector(Some(""));
        assert_eq!((placed.model.vertices.len(), placed.attached.len()), (674, 0), "the default variant's object alone");
        let camera = projector(Some("texture_camera"));
        assert_eq!((camera.model.vertices.len(), camera.attached.len()), (674 + 21, 1), "the control: its variant's holo_cam");
        assert_eq!(projector(None).model.vertices.len(), 674 + 21, "the object view keeps every variant's children");
        let warthog = |variant| load("objects\\vehicles\\warthog\\warthog", "vehicle", *b"vehi", variant);
        assert_eq!(warthog(Some("")).attached.len(), 1, "the control: the default variant's chaingun");
        assert_eq!(warthog(Some("troop")).attached.len(), 0, "troop names none");
    }

    /// `0x9C76D0` / `0x61E300`: the placement's name, else the object's
    /// default, found by name (case ignored) or none; no name at all, the
    /// first variant. The controls: a name the model lacks is none, not a
    /// fallback; no variants, none.
    #[test]
    fn a_placed_variant_is_found_as_sapien_finds_it() {
        let variant = |name: &str| ModelVariant { name: name.to_owned(), regions: Default::default(), hidden_regions: Default::default(), muted_nodes: Vec::new() };
        let variants = [variant("blue"), variant("default"), variant("texture_camera")];
        assert_eq!(placed_variant_index(&variants, "TEXTURE_CAMERA", None), Some(2));
        assert_eq!(placed_variant_index(&variants, "", None), Some(0), "no name: the first, not `default`");
        assert_eq!(placed_variant_index(&variants, "", Some("default")), Some(1));
        assert_eq!(placed_variant_index(&variants, "texture_camera", Some("default")), Some(2), "the placement's name first");
        assert_eq!(placed_variant_index(&variants, "missing", None), None);
        assert_eq!(placed_variant_index(&variants, "", Some("missing")), None);
        assert_eq!(placed_variant_index(&[], "", None), None);
    }
}
