//! What each game's loads do differently, as one value per game. Each game's
//! folder defines its own, `load/games.rs` picks it by the kit's game, and the
//! shared readers read its flags rather than naming a game. What its panel
//! adds (its own controls, its view menu) is `panel::games`'.

use crate::app::model_preview::gen3::rules::Gen3Rules;
#[allow(unused_imports)]
use blam_sim::game::game_rules::SimRules;
use blam_sim::game::game_rules::LoadRules;

/// One game's choices, flag by flag.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GameRules {
    /// What its loads do differently, which it derefs to.
    pub(crate) load: LoadRules,
    /// What its simulation does differently.
    pub(crate) sim: SimRules,
    /// The Halo 3 family's choices.
    pub(crate) gen3: Gen3Rules,
    /// Whether the panel offers Default Lights, PRT, Bloom and Self Shadow,
    /// which change what its models draw.
    pub(crate) lit_options: bool,
}

impl GameRules {
    /// A game with none of its own: what the shared readers do unless told.
    pub(crate) const DEFAULT: Self = Self {
        load: LoadRules::DEFAULT,
        sim: SimRules::DEFAULT,
        gen3: Gen3Rules::DEFAULT,
        lit_options: true,
    };
}

impl std::ops::Deref for GameRules {
    type Target = LoadRules;

    fn deref(&self) -> &LoadRules {
        &self.load
    }
}
