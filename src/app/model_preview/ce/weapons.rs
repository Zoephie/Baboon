//! The kit listing of what a Halo CE biped can hold, and what a load reads
//! of the last. The unit's weapons themselves are the engine's
//! (`units::units_halo1`).

use blam_tags::TagFile;

use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::load::loose_weapon_paths;
use crate::app::editor::object_reference;
use crate::app::tag_path;
use blam_sim::units::units::WeaponOption;
use blam_sim::units::units_halo1::{CeEquippable, weapon_hold};
use std::collections::HashMap;

/// What a Halo CE load reads of the last: the biped's weapons, when an
/// earlier load found them, and the permutations the panel shows, which the
/// object's markers are found under.
#[derive(Clone, Default)]
pub(in crate::app::model_preview) struct CeLoadSettings {
    pub(in crate::app::model_preview) equippable: Option<Vec<CeEquippable>>,
    /// The panel's region picks, once a load of the object gave it some.
    pub(in crate::app::model_preview) picks: Option<HashMap<String, ModelRegionSelection>>,
}

impl CeLoadSettings {
    pub(in crate::app::model_preview) fn of(
        data: Option<&Result<crate::app::model_preview::data::ModelPreviewData, String>>,
        picks: &HashMap<String, ModelRegionSelection>,
    ) -> Self {
        Self {
            picks: match data {
                Some(Ok(data)) if data.ce.marker_picks.is_some() => Some(picks.clone()),
                _ => None,
            },
            equippable: match data {
                Some(Ok(data)) => data
                    .ce
                    .weapons
                    .as_ref()
                    .and_then(|weapons| weapons.equippable.clone()),
                _ => None,
            },
        }
    }
}

/// The weapons `unit_can_use_weapon` lets this unit hold in its resting seat:
/// the biped has no say, only its animations do. Every `.weapon` in the kit
/// is read, so this runs on a worker, when the picker first opens.
pub(in crate::app::model_preview) fn list_ce_weapons(
    reader: &TagReader,
    object: &TagFile,
) -> Vec<CeEquippable> {
    object_reference(object, "animation graph")
        .and_then(|graph| reader.load(&graph, "model_animations", *b"antr").ok())
        .map_or_else(Vec::new, |graph| equippable_of(reader, &graph))
}

fn equippable_of(reader: &TagReader, graph: &TagFile) -> Vec<CeEquippable> {
    let Some(root) = reader.source().loose_root() else {
        return Vec::new();
    };
    let mut equippable: Vec<_> = loose_weapon_paths(root)
        .into_iter()
        .filter_map(|path| {
            let weapon = reader.load(&path, "weapon", *b"weap").ok()?;
            let label = weapon.root().read_string("label")?;
            let class = weapon_hold(graph, &label)?.class;
            Some(CeEquippable {
                option: WeaponOption {
                    name: tag_path::name(&path).to_owned(),
                    path,
                    class,
                },
                label,
            })
        })
        .collect();
    equippable.sort_by(|a, b| {
        (&a.option.class, &a.option.name).cmp(&(&b.option.class, &b.option.name))
    });
    equippable
}

#[cfg(test)]
mod tests {
    use crate::app::export::load_referenced_tag_from_source;
    use super::*;
    use blam_sim::tag_files::tag_fields::elements;
    use blam_sim::units::units_halo1::{biped_weapons, resting_aim};
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    struct CeAnimationsForTest(Vec<String>);

    impl CeAnimationsForTest {
        fn new(graph: &TagFile) -> Self {
            let clips = elements(graph.root(), "animations");
            Self(
                clips
                    .iter()
                    .map(|clip| clip.read_string("name").unwrap_or_default())
                    .collect(),
            )
        }

        fn name(&self, index: usize) -> &str {
            &self.0[index]
        }
    }

    /// With `BLAM_TEST_HCEEK`: the kit's markers, by the Chief's rifle and the
    /// Warthog's gun, and the empty pair a tank's gun leaves.
    #[test]
    fn a_unit_finds_its_weapons_markers_in_its_animations() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            return;
        };
        let graph = |path: &str| {
            load_referenced_tag_from_source(&source, path, "model_animations", *b"antr").unwrap()
        };
        let hold = |path: &str, label: &str| weapon_hold(&graph(path), label);
        let hand = |path: &str, label: &str| hold(path, label).map(|hold| hold.hand);
        assert_eq!(
            hand("vehicles\\warthog\\warthog", "cg").as_deref(),
            Some("gun")
        );
        assert_eq!(
            hand("vehicles\\scorpion\\scorpion", "cannon").as_deref(),
            Some("")
        );
        assert_eq!(hand("vehicles\\scorpion\\scorpion", "nothing"), None);
        let rifle = hold("characters\\cyborg\\cyborg", "ar").unwrap();
        assert_eq!(rifle.class, "rifle");
        assert_eq!(rifle.hand, "right hand");
        assert_eq!(
            rifle.ik_points,
            [("left hand".to_owned(), "left hand cyborg".to_owned())]
        );

        let cyborg_graph = graph("characters\\cyborg\\cyborg");
        let names = CeAnimationsForTest::new(&cyborg_graph);
        let name_of = |index: usize| names.name(index);
        let aim = resting_aim(&cyborg_graph, "stand rifle idle");
        assert_eq!(name_of(aim[0].0), "stand rifle aim-still");
        assert_eq!(aim[0].1, 4);
        assert_eq!(name_of(aim[1].0), "stand look");
        assert!(resting_aim(&cyborg_graph, "stand rifle ar melee").is_empty());

        let cyborg = load_referenced_tag_from_source(
            &source,
            "characters\\cyborg\\cyborg",
            "biped",
            *b"bipd",
        )
        .unwrap();
        let marine = graph("characters\\marine\\marine");
        assert_eq!(weapon_hold(&marine, "ar").unwrap().class, "rifle");
        assert_eq!(weapon_hold(&marine, "fb"), None);
        let held = |label: &str, path: &str| {
            let equippable = [CeEquippable {
                option: WeaponOption {
                    path: path.to_owned(),
                    name: String::new(),
                    class: String::new(),
                },
                label: label.to_owned(),
            }];
            let hidden = biped_weapons(
                &crate::app::model_preview::load::TagReader::new(&source),
                &cyborg,
                Some(path),
                Some(&equippable),
            )
            .unwrap()
            .hidden_clips;
            let tag = graph("characters\\cyborg\\cyborg");
            let clips: Vec<_> = elements(tag.root(), "animations")
                .iter()
                .map(|clip| clip.read_string("name").unwrap_or_default())
                .collect();
            move |name: &str| {
                let index = clips.iter().position(|clip| clip == name).unwrap();
                hidden.contains(&index)
            }
        };
        let rifle = held("ar", "rifle");
        assert!(!rifle("stand rifle idle"));
        assert!(!rifle("stand rifle ar reload-1"));
        assert!(rifle("stand rifle sg reload-1"));
        assert!(rifle("stand pistol idle"));
        assert!(rifle("stand unarmed move-front"));
        let pistol = held("hp", "pistol");
        assert!(!pistol("stand pistol idle"));
        assert!(pistol("stand rifle idle"));
        let unarmed = biped_weapons(
            &crate::app::model_preview::load::TagReader::new(&source),
            &cyborg,
            None,
            Some(&[]),
        )
        .unwrap()
        .hidden_clips;
        assert!(
            unarmed.is_empty(),
            "nothing held, nothing hidden: {} clips",
            unarmed.len()
        );
        // `alert` has no rocket launcher, so it falls back on its last weapon.
        let tag = graph("characters\\cyborg\\cyborg");
        let alert_rifle = elements(tag.root(), "animations")
            .iter()
            .filter_map(|clip| clip.read_string("name"))
            .find(|name| name.starts_with("alert rifle "))
            .unwrap();
        let launcher = held("rl", "launcher");
        assert!(launcher(&alert_rifle));
        assert!(!launcher("alert unarmed move-front"));
        let nothing = held("", "unused");
        assert!(!nothing("stand unarmed move-front"));
        assert!(nothing("stand rifle idle"));
    }
}
