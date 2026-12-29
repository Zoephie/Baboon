//! The games Baboon edits, and what Baboon knows about each beyond the tags:
//! names, editing-kit folders and launch flags, the programs a kit ships.
//!
//! Every per-game fact lives here, in one `match` per fact, keyed by the
//! engine's [`GameId`]; nothing else in Baboon spells out a game id. Saved
//! files keep the id string, so an id this build does not know survives a
//! round trip; it is parsed into a `GameId` where it is used.

pub(crate) use blam_tags::game::GameId;

/// What Baboon knows about a game, as methods on [`GameId`].
pub(crate) trait GameFacts: Copy {
    /// The game's name as the UI shows it.
    fn display_name(self) -> &'static str;
    /// The editing kit's short name (`H3EK`), or `None` for a game without a
    /// standalone editing kit (Campaign Evolved, Halo 5).
    fn kit_name(self) -> Option<&'static str>;
    /// The program an editing kit runs a scenario in, or `None` for a game
    /// without one.
    fn tag_test_executable(self) -> Option<&'static str>;
    /// Whether the kit's Sapien takes a scenario on its command line; Halo
    /// CE's does not.
    fn sapien_takes_scenario_argument(self) -> bool;
    /// Whether a scenario can be launched from the kit at all.
    fn launches_scenarios(self) -> bool;
    /// The console command that loads a scenario at startup.
    fn scenario_startup_command(self) -> &'static str;
    /// The kit tool's `monitor-*` verbs, which run until stopped.
    fn monitor_commands(self) -> &'static [&'static str];
    /// Whether HaloScript documentation exists for the game.
    fn has_script_docs(self) -> bool;
    /// Whether the kit's tools take `-tags_dir`/`-data_dir`, so a kit can
    /// edit tags and data folders other than its own. Only the Halo CE and
    /// Halo 2 tools do; the Halo 3-era tools open `tags\` and `data\` beside
    /// themselves and take no option to change it (checked in IDA for the
    /// Halo 3 and Reach `tool.exe`).
    fn tools_take_folder_arguments(self) -> bool;
    /// Which engine family the game's tags are of, for how near two games
    /// are when Port Tags converts between them: Halo CE, Halo 2, the Halo 3
    /// engines, then Reach and the engines built on it. `None` for a game
    /// outside that line (Campaign Evolved, Halo 5).
    fn engine_family(self) -> Option<u8>;
}

impl GameFacts for GameId {
    fn display_name(self) -> &'static str {
        match self {
            GameId::HaloCe => "Halo: Combat Evolved",
            GameId::Halo2 => "Halo 2",
            GameId::Halo2Amp => "Halo 2 Anniversary Multiplayer",
            GameId::Halo3 => "Halo 3",
            GameId::Halo3Odst => "Halo 3: ODST",
            GameId::HaloReach => "Halo: Reach",
            GameId::Halo4 => "Halo 4",
            GameId::CampaignEvolved => "Halo: Campaign Evolved",
            GameId::Halo5 => "Halo 5: Guardians",
            GameId::HaloCeSpeartest => "Halo: Combat Evolved 1999",
        }
    }

    fn kit_name(self) -> Option<&'static str> {
        Some(match self {
            GameId::HaloCe => "HCEEK",
            GameId::Halo2 => "H2EK",
            GameId::Halo2Amp => "H2AMPEK",
            GameId::Halo3 => "H3EK",
            GameId::Halo3Odst => "H3ODSTEK",
            GameId::HaloReach => "HREK",
            GameId::Halo4 => "H4EK",
            GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => return None,
        })
    }

    fn tag_test_executable(self) -> Option<&'static str> {
        Some(match self {
            GameId::HaloCe => "halo_tag_test.exe",
            GameId::Halo2 => "halo2_tag_test.exe",
            GameId::Halo2Amp => "halo2a_tag_test.exe",
            GameId::Halo3 => "halo3_tag_test.exe",
            GameId::Halo3Odst => "atlas_tag_test.exe",
            GameId::HaloReach => "reach_tag_test.exe",
            GameId::Halo4 => "halo4_tag_test.exe",
            GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => return None,
        })
    }

    fn sapien_takes_scenario_argument(self) -> bool {
        self.launches_scenarios() && self != GameId::HaloCe
    }

    fn launches_scenarios(self) -> bool {
        self.kit_name().is_some()
    }

    fn scenario_startup_command(self) -> &'static str {
        if self == GameId::HaloCe {
            "map_name"
        } else {
            "game_start"
        }
    }

    fn monitor_commands(self) -> &'static [&'static str] {
        match self {
            GameId::Halo2 => &[
                "monitor-bitmaps",
                "monitor-bitmaps-data-and-tags",
                "monitor-models",
                "monitor-structures",
            ],
            GameId::Halo3 | GameId::Halo3Odst => &[
                "monitor-bitmaps",
                "monitor-models",
                "monitor-models-draft",
                "monitor-strings",
                "monitor-structures",
            ],
            GameId::HaloReach => &[
                "monitor-bitmaps",
                "monitor-models",
                "monitor-models-draft",
                "monitor-strings",
            ],
            GameId::Halo4 => &["monitor-bitmaps", "monitor-strings"],
            GameId::HaloCe | GameId::Halo2Amp | GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => &[],
        }
    }

    fn has_script_docs(self) -> bool {
        !matches!(self, GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest)
    }

    fn tools_take_folder_arguments(self) -> bool {
        matches!(self, GameId::HaloCe | GameId::Halo2)
    }

    fn engine_family(self) -> Option<u8> {
        match self {
            GameId::HaloCe => Some(0),
            GameId::Halo2 => Some(1),
            GameId::Halo3 | GameId::Halo3Odst => Some(2),
            GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => Some(3),
            GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => None,
        }
    }
}

/// The game a folder name stands for: an editing kit's folder (`H3EK`, and
/// older spellings such as `H1EK`) or a game id (`halo3_mcc`), in any case.
/// Users often keep tags under a folder named after the game rather than the
/// kit.
pub(crate) fn game_for_kit_folder(name: &str) -> Option<GameId> {
    let upper = name.to_ascii_uppercase();
    let older = match upper.as_str() {
        "H1EK" | "HALOCEEK" => Some(GameId::HaloCe),
        "HALO2EK" => Some(GameId::Halo2),
        "H2AEK" => Some(GameId::Halo2Amp),
        _ => None,
    };
    older.or_else(|| {
        GameId::ALL.into_iter().find(|game| {
            game.kit_name() == Some(upper.as_str())
                || (game.kit_name().is_some() && game.as_str().eq_ignore_ascii_case(name))
        })
    })
}

/// The game a saved game id names. Settings written by older builds may differ
/// in case, so the comparison ignores it.
pub(crate) fn game_for_saved_id(id: &str) -> Option<GameId> {
    GameId::ALL
        .into_iter()
        .find(|game| game.as_str().eq_ignore_ascii_case(id))
}

/// The game a `-H3EK`-style command-line flag opens, in any case, including
/// the older `-H1EK` and `-H2AEK`.
pub(crate) fn game_for_launch_flag(flag: &str) -> Option<GameId> {
    let kit = flag.strip_prefix('-')?.to_ascii_uppercase();
    match kit.as_str() {
        "H1EK" => Some(GameId::HaloCe),
        "H2AEK" => Some(GameId::Halo2Amp),
        _ => GameId::ALL
            .into_iter()
            .find(|game| game.kit_name() == Some(kit.as_str())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_game_has_its_own_name_and_kit() {
        let names: HashSet<_> = GameId::ALL.iter().map(|game| game.display_name()).collect();
        assert_eq!(names.len(), GameId::ALL.len());
        let kits: Vec<_> = GameId::ALL.iter().filter_map(|game| game.kit_name()).collect();
        assert_eq!(kits.len(), 7, "every MCC game has a kit; Campaign Evolved has none");
        assert_eq!(kits.iter().collect::<HashSet<_>>().len(), kits.len());
    }

    #[test]
    fn kit_folders_name_their_game_in_any_case() {
        for game in GameId::ALL {
            let Some(kit) = game.kit_name() else {
                continue;
            };
            assert_eq!(game_for_kit_folder(kit), Some(game), "{kit}");
            assert_eq!(game_for_kit_folder(&kit.to_ascii_lowercase()), Some(game), "{kit}");
            assert_eq!(game_for_kit_folder(game.as_str()), Some(game));
            assert_eq!(game_for_kit_folder(&game.as_str().to_ascii_uppercase()), Some(game));
        }
        for (older, game) in [
            ("H1EK", GameId::HaloCe),
            ("HaloCEEK", GameId::HaloCe),
            ("Halo2EK", GameId::Halo2),
            ("H2AEK", GameId::Halo2Amp),
        ] {
            assert_eq!(game_for_kit_folder(older), Some(game), "{older}");
        }
        // Campaign Evolved has no kit folder, and other folders name no game.
        assert_eq!(game_for_kit_folder("haloce_evolved"), None);
        assert_eq!(game_for_kit_folder("tags"), None);
        assert_eq!(game_for_kit_folder("H5EK"), None);
    }

    #[test]
    fn launch_flags_name_their_game_and_kit() {
        for game in GameId::ALL {
            if let Some(kit) = game.kit_name() {
                assert_eq!(game_for_launch_flag(&format!("-{kit}")), Some(game));
                assert_eq!(game_for_launch_flag(&format!("-{}", kit.to_ascii_lowercase())), Some(game));
            }
        }
        assert_eq!(game_for_launch_flag("-H1EK"), Some(GameId::HaloCe));
        assert_eq!(game_for_launch_flag("-H2AEK"), Some(GameId::Halo2Amp));
        assert_eq!(game_for_launch_flag("H3EK"), None, "a flag starts with a dash");
        assert_eq!(game_for_launch_flag("-halo3_mcc"), None);
        assert_eq!(game_for_launch_flag("-H5EK"), None);
    }

    #[test]
    fn only_kit_games_launch_scenarios_and_halo_ce_starts_them_by_map_name() {
        for game in GameId::ALL {
            assert_eq!(game.launches_scenarios(), game.tag_test_executable().is_some(), "{game}");
        }
        // Per game, as the kits' tools behave: every kit's Sapien takes the
        // scenario on its command line except Halo CE's, and Campaign Evolved
        // has no kit tools at all.
        for (game, launches, takes_argument) in [
            (GameId::HaloCe, true, false),
            (GameId::Halo2, true, true),
            (GameId::Halo2Amp, true, true),
            (GameId::Halo3, true, true),
            (GameId::Halo3Odst, true, true),
            (GameId::HaloReach, true, true),
            (GameId::Halo4, true, true),
            (GameId::CampaignEvolved, false, false),
        ] {
            assert_eq!(game.launches_scenarios(), launches, "{game}");
            assert_eq!(game.sapien_takes_scenario_argument(), takes_argument, "{game}");
        }
        assert!(!GameId::CampaignEvolved.launches_scenarios());
        assert_eq!(GameId::HaloCe.scenario_startup_command(), "map_name");
        assert_eq!(GameId::HaloReach.scenario_startup_command(), "game_start");
    }
}
