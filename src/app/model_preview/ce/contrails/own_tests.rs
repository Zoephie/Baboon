//! Tests of `crate::app::model_preview::ce::contrails` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.

/// With `BLAM_TEST_HCEEK`: the Banshee's `wingtip` contrail hangs on the
/// markers of the permutation its body shows (`model_get_marker_by_name`
/// skips the others): two of the four, and the damaged pair once that
/// permutation is picked.
#[test]
fn a_contrail_hangs_on_the_shown_permutations_markers() {
    use crate::app::model_preview::harness::kit::{kit_preview_with, kit_root};
    use blam_sim::models::render_model_markers::ModelRegionSelection;
    use crate::app::model_preview::load::PreviewLoadSettings;
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let wingtips = |permutation: Option<&str>| {
        let mut settings = PreviewLoadSettings::default();
        settings.ce.picks = permutation.map(|permutation| {
            [(
                "__unnamed".to_owned(),
                ModelRegionSelection {
                    enabled: true,
                    permutation: permutation.to_owned(),
                },
            )]
            .into()
        });
        let data = kit_preview_with(
            &root,
            GameId::HaloCe,
            "vehicles\\banshee\\banshee",
            "vehicle",
            *b"vehi",
            &settings,
        );
        let markers: Vec<[f32; 3]> = data.model.ce.contrails[0]
            .markers
            .iter()
            .map(|(_, position, _)| *position)
            .collect();
        let wingtip: Vec<(String, [f32; 3])> = data
            .model
            .markers
            .iter()
            .filter(|marker| marker.name == "wingtip")
            .map(|marker| (marker.only_under.clone().unwrap().1, marker.position))
            .collect();
        (markers, wingtip)
    };
    let (base, every) = wingtips(None);
    assert_eq!(every.len(), 4, "the model has two pairs");
    assert_eq!(base.len(), 2, "the shown permutation's pair alone");
    let of = |permutation: &str| -> Vec<[f32; 3]> {
        every
            .iter()
            .filter(|(at, _)| *at == permutation)
            .map(|(_, position)| *position)
            .collect()
    };
    assert_eq!(base, of("__base"));
    let (damaged, _) = wingtips(Some("~damaged"));
    assert_eq!(damaged, of("~damaged"));
}
