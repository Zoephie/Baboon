//! Which Campaign Evolved tag groups can actually be authored, and why not
//! when they cannot.
//! It owns the verdict and its reasoning; the wrapper bytes belong to
//! `blam-tags`, and where the answer is shown belongs to the UI modules.
//!
//! A group's Unreal identity is a **native** class,
//! `/Script/BlamSynchronization.Blam<PascalCase(group)>TagDataAsset`, compiled
//! into the game's binary. Nothing in a pak can add one, so "can I make a
//! `foo`?" is not a question about Baboon — it is a question about what the
//! binary already declares, and it has been answerable all along by reading the
//! mappings. It just was not being asked until someone tried and failed.

use super::*;

/// Why a group can or cannot be authored right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum GroupAuthorability {
    /// The game ships tags of this group, so a new one is cloned from one of
    /// them. The path with by far the most mileage on it.
    Donor { shipped: usize },
    /// Nothing shipped to clone, but the class adds nothing over
    /// `BlamTagDataAssetBase`, so the wrapper is built from the group alone.
    Derived,
    /// The class exists but declares properties that name other packages. A
    /// derived wrapper would be structurally valid and silently declare none of
    /// them, which is the failure cloning already had.
    NeedsDonor { properties: Vec<String> },
    /// No such class in the binary. Out of reach from a pak entirely, and not
    /// something more work on Baboon would fix.
    NoClass,
}

impl GroupAuthorability {
    pub(in crate::app) fn authorable(&self) -> bool {
        matches!(self, Self::Donor { .. } | Self::Derived)
    }

    /// One line for the group list, in the user's terms rather than the
    /// format's.
    pub(in crate::app) fn summary(&self) -> String {
        match self {
            Self::Donor { shipped: 1 } => "1 shipped tag to copy from".to_owned(),
            Self::Donor { shipped } => format!("{shipped} shipped tags to copy from"),
            Self::Derived => "none shipped, but this one can be built from scratch".to_owned(),
            Self::NeedsDonor { properties } => {
                let named: Vec<&str> = properties.iter().take(3).map(String::as_str).collect();
                let more = properties.len().saturating_sub(named.len());
                let list = named.join(", ");
                if more > 0 {
                    format!("nothing shipped to copy, and it needs {list} and {more} more")
                } else {
                    format!("nothing shipped to copy, and it needs {list}")
                }
            }
            Self::NoClass => "the game has no class for this group".to_owned(),
        }
    }
}

/// Work out, for one group, whether a tag of it can be created.
///
/// `shipped` is how many tags of the group the mounted paks already hold —
/// taken from the mount rather than from the definitions, because a group the
/// schemas describe and the game never shipped is exactly the case worth
/// distinguishing.
pub(in crate::app) fn group_authorability(
    group: &str,
    shipped: usize,
    usmap: &blam_tags::iostore::object::usmap::Usmap,
) -> GroupAuthorability {
    use blam_tags::iostore::asset::tag_package::{extra_properties, group_to_class};

    if shipped > 0 {
        return GroupAuthorability::Donor { shipped };
    }
    let class = group_to_class(group);
    // The class list comes from the mappings, which are dumped from the running
    // binary — so an absent class means the binary genuinely has none, not that
    // Baboon failed to look.
    if usmap.get(&class).is_none() {
        return GroupAuthorability::NoClass;
    }
    match extra_properties(&class, usmap) {
        Ok(properties) if properties.is_empty() => GroupAuthorability::Derived,
        Ok(properties) => GroupAuthorability::NeedsDonor { properties },
        // The class is declared but its schema chain does not resolve. Reported
        // as needing a donor with nothing named, rather than as having no class:
        // the class is there, and saying otherwise would be the more misleading
        // of the two wrong answers.
        Err(_) => GroupAuthorability::NeedsDonor {
            properties: Vec::new(),
        },
    }
}

/// How many tags of one group the mounted source holds.
///
/// Counts `all_entries` when a background scan has filled it and `entries`
/// otherwise, which is what every other whole-source question in Baboon does —
/// a container mount enumerates into `entries` and leaves `all_entries` empty.
/// One group only: the New Tag dialog asks on every group change, and
/// counting every group to read one was the whole entry set into a map each
/// time.
pub(in crate::app) fn shipped_count_of_group(source: &LoadedSourceData, group_tag: u32) -> usize {
    shipped_count_in(source.full_entry_set(), group_tag)
}

/// How many of `entries` are tags of `group_tag` that exist on disk or in a
/// pak. A new Campaign Evolved tag still only in memory is left out: it is
/// never a donor (`pick_container_template` skips it), so counting it would
/// promise a tag to copy from that Create will not use.
fn shipped_count_in(entries: &[TagEntry], group_tag: u32) -> usize {
    entries
        .iter()
        .filter(|entry| entry.group_tag == group_tag)
        .filter(|entry| !matches!(entry.location, TagEntryLocation::NewContainer { .. }))
        .count()
}

#[cfg(test)]
mod tests {
    //! Whether a Campaign Evolved group can be authored, and what the answer rests
    //! on.
    //!
    //! Uses the bundled Meteorite mappings, which are dumped from the game's own
    //! binary — so these are assertions about the real class table rather than about
    //! a fixture, and a group moving between verdicts would mean the game changed.

    use super::*;

    /// A new tag still only in memory is not counted as shipped, so it does
    /// not turn a derived-only group's verdict into a donor one.
    #[test]
    fn an_unsaved_new_tag_is_not_counted_as_shipped() {
        let group_tag = u32::from_be_bytes(*b"cisc");
        let entry = |location| TagEntry {
            key: "k".to_owned(),
            display_path: "cinematics\\a.cinematic_scene".to_owned(),
            group_tag,
            group_name: Some("cinematic_scene".to_owned()),
            location,
        };
        let entries = [
            entry(TagEntryLocation::NewContainer {
                template: crate::core::source::NewContainerTemplate::Derived { group: "cinematic_scene".to_owned() },
                package: "/Game/Tags/cinematics/a-cinematic_scene".to_owned(),
                group_tag,
            }),
            entry(TagEntryLocation::Container { container: 0, rel_path: "a.ubulk".to_owned() }),
        ];
        assert_eq!(shipped_count_in(&entries, group_tag), 1);
        assert_eq!(shipped_count_in(&entries[..1], group_tag), 0);
    }

    fn usmap() -> blam_tags::iostore::object::usmap::Usmap {
        blam_tags::iostore::object::usmap::Usmap::meteorite().expect("the bundled Meteorite mappings")
    }

    /// A group with shipped tags never needs deriving, whatever its class declares
    /// — cloning one is the path with the most mileage on it.
    #[test]
    fn a_group_the_game_ships_is_authorable_by_copying() {
        let verdict = group_authorability("biped", 42, &usmap());
        assert_eq!(verdict, GroupAuthorability::Donor { shipped: 42 });
        assert!(verdict.authorable());
        assert!(verdict.summary().contains("42 shipped tags"));
    }

    /// `cinematic_scene` is the reported case that started this: the game declares
    /// the class and ships no instance, and the class adds nothing over the base —
    /// so it is buildable from the group alone.
    #[test]
    fn a_bare_group_with_nothing_shipped_can_still_be_built() {
        let verdict = group_authorability("cinematic_scene", 0, &usmap());
        assert_eq!(verdict, GroupAuthorability::Derived);
        assert!(verdict.authorable());
    }

    /// Halo's abstract bases have no standalone instances by design. They are
    /// refused, and the refusal names what a wrapper would have had to declare
    /// rather than stopping at "cannot".
    #[test]
    fn an_abstract_base_group_says_what_it_would_have_needed() {
        for group in ["object", "unit", "item", "device"] {
            let verdict = group_authorability(group, 0, &usmap());
            assert!(
                !verdict.authorable(),
                "{group} is one of Halo's abstract bases"
            );
            let GroupAuthorability::NeedsDonor { properties } = &verdict else {
                panic!("{group} should have a class that declares extra properties, got {verdict:?}");
            };
            assert!(
                !properties.is_empty(),
                "{group} should name the properties in the way"
            );
            assert!(verdict.summary().contains("nothing shipped to copy"));
        }
    }

    /// The verdict that no amount of work on Baboon would change. A group whose
    /// class the binary never declared is out of reach from a pak entirely, and
    /// saying so is more useful than a generic failure.
    #[test]
    fn a_group_with_no_class_in_the_binary_is_out_of_reach() {
        let verdict = group_authorability("not_a_real_halo_group", 0, &usmap());
        assert_eq!(verdict, GroupAuthorability::NoClass);
        assert!(!verdict.authorable());
        assert!(verdict.summary().contains("no class"));
    }

    /// The summary is what the group list shows, so it has to stay short when a
    /// class declares a lot. Three names then a count.
    #[test]
    fn a_long_property_list_is_summarised_rather_than_dumped() {
        let verdict = GroupAuthorability::NeedsDonor {
            properties: ["Model", "Materials", "Physics", "Collision", "Sound"]
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        };
        let summary = verdict.summary();
        assert!(summary.contains("Model, Materials, Physics"));
        assert!(summary.contains("and 2 more"), "{summary}");
        assert!(!summary.contains("Collision"), "{summary}");
    }

    /// The count comes from the mount, and the mount answers with `entries` for a
    /// container source and `all_entries` once a loose folder has been scanned.
    /// Reading the wrong one reports every group as unshipped.
    #[test]
    fn shipped_counts_read_whichever_entry_set_the_source_filled() {
        let mut source = LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::SingleFile {
                path: PathBuf::from("C:/x.biped"),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: vec![
                TagEntry {
                    key: "a".to_owned(),
                    display_path: "a.biped".to_owned(),
                    group_tag: 0x6269_7064,
                    group_name: Some("biped".to_owned()),
                    location: TagEntryLocation::LooseFile(PathBuf::from("C:/a.biped")),
                },
                TagEntry {
                    key: "b".to_owned(),
                    display_path: "b.biped".to_owned(),
                    group_tag: 0x6269_7064,
                    group_name: Some("biped".to_owned()),
                    location: TagEntryLocation::LooseFile(PathBuf::from("C:/b.biped")),
                },
            ]
            .into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        };
        assert_eq!(shipped_count_of_group(&source, 0x6269_7064), 2);

        // Once a scan fills `all_entries`, that becomes the whole set.
        source.all_entries = source.entries.to_vec().into();
        source.all_entries.push(TagEntry {
            key: "c".to_owned(),
            display_path: "c.weapon".to_owned(),
            group_tag: 0x7765_6170,
            group_name: Some("weapon".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from("C:/c.weapon")),
        });
        assert_eq!(shipped_count_of_group(&source, 0x6269_7064), 2);
        assert_eq!(shipped_count_of_group(&source, 0x7765_6170), 1);
        assert_eq!(shipped_count_of_group(&source, 0x7363_6e72), 0);
    }
}
