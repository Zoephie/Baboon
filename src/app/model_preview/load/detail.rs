//! Halo CE and Halo 2 levels of detail, loaded from the kits: the code is
//! blam-sim's `models::render_model_definitions_dx9`; this test reads through
//! the preview's load and moves beside it with the load.

#[cfg(test)]
mod tests {
    /// A shipped Halo CE gbxmodel and Halo 2 render model list their levels,
    /// draw the highest by default, and draw less at the lowest.
    #[test]
    fn shipped_models_draw_the_level_picked() {
        use crate::app::model_preview::harness::kit::{kit_preview_with, kit_root};
        use crate::app::model_preview::load::PreviewLoadSettings;
        use crate::core::game::GameId;
        let cases = [
            (GameId::HaloCe, r"characters\cyborg\cyborg", "gbxmodel", b"mod2", 5),
            (GameId::Halo2, r"objects\characters\brute\brute", "render_model", b"mode", 6),
        ];
        for (game, path, extension, group, count) in cases {
            let Some(root) = kit_root(game) else {
                continue;
            };
            let at = |detail_level| {
                let settings = PreviewLoadSettings {
                    detail_level,
                    ..Default::default()
                };
                kit_preview_with(&root, game, path, extension, *group, &settings).object.model
            };
            let highest = at(None);
            let levels = highest.detail_levels.clone().expect("levels of detail");
            assert_eq!(levels.labels.len(), count, "{path}");
            let top = levels.available.iter().rposition(|&has| has).unwrap();
            assert_eq!(levels.shown, top, "{path}: the highest by default");
            let lowest = levels.available.iter().position(|&has| has).unwrap();
            assert!(lowest < top, "{path}: one level only: {levels:?}");
            let low = at(Some(lowest));
            assert_eq!(low.detail_levels.as_ref().unwrap().shown, lowest);
            assert!(
                low.indices.len() < highest.indices.len(),
                "{path}: {} indices at {}, {} at {}",
                low.indices.len(),
                levels.labels[lowest],
                highest.indices.len(),
                levels.labels[top],
            );
        }
    }
}
