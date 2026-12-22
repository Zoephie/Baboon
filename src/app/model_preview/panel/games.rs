//! What a game's object page offers. The only place that decides it: a
//! switch a game has no use for is not drawn, never drawn gray.

use crate::app::GameId;

/// The switches of the Shading and View menus one game's object page has.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct StudioRules {
    /// The game's own path for an object in a level without lightmaps.
    pub(in crate::app) default_lights: bool,
    /// Transfer or occlusion baked into the vertices, which can be left out.
    pub(in crate::app) prt: bool,
    pub(in crate::app) self_shadow: bool,
    pub(in crate::app) bloom: bool,
    pub(in crate::app) camo: bool,
    pub(in crate::app) visr: bool,
    /// The plain look is lit as the game lights an object. Off, its surfaces
    /// are shaded by the way they face alone.
    pub(in crate::app) lit_plain: bool,
}

const HALO_CE: StudioRules = StudioRules {
    default_lights: false,
    prt: false,
    self_shadow: false,
    bloom: false,
    camo: true,
    visr: false,
    lit_plain: false,
};

const HALO_2: StudioRules = StudioRules {
    default_lights: true,
    prt: true,
    self_shadow: true,
    bloom: true,
    camo: true,
    visr: false,
    lit_plain: true,
};

/// Halo 3 and Reach.
const HALO_3: StudioRules = StudioRules { default_lights: false, ..HALO_2 };

const ODST: StudioRules = StudioRules { visr: true, ..HALO_3 };

/// Halo 4 and Halo 2 Anniversary, whose models carry no transfer to leave
/// out.
const HALO_4: StudioRules = StudioRules { prt: false, ..HALO_3 };

/// A game the preview draws in the plain look alone.
const PLAIN: StudioRules = StudioRules {
    default_lights: false,
    prt: false,
    self_shadow: false,
    bloom: false,
    camo: false,
    visr: false,
    lit_plain: true,
};

impl StudioRules {
    pub(in crate::app) fn of(game: Option<GameId>) -> &'static StudioRules {
        match game {
            Some(GameId::HaloCe) => &HALO_CE,
            Some(GameId::Halo2) => &HALO_2,
            Some(GameId::Halo3 | GameId::HaloReach) => &HALO_3,
            Some(GameId::Halo3Odst) => &ODST,
            Some(GameId::Halo4 | GameId::Halo2Amp) => &HALO_4,
            Some(GameId::CampaignEvolved | GameId::Halo5) | None => &PLAIN,
        }
    }
}

/// Whether the plain look has the model's own textures. Off, the Shading menu
/// offers Wireframe and Solid alone.
pub(super) fn draws_textures(game: Option<GameId>) -> bool {
    match game {
        Some(
            GameId::HaloCe
            | GameId::Halo2
            | GameId::Halo2Amp
            | GameId::Halo3
            | GameId::Halo3Odst
            | GameId::HaloReach
            | GameId::Halo4,
        ) => true,
        Some(GameId::CampaignEvolved | GameId::Halo5) | None => false,
    }
}

/// The names of a model's levels of detail, the coarsest first, as its
/// permutations store them. Empty: the game's models have none to pick.
pub(super) fn detail_level_names(game: Option<GameId>) -> &'static [&'static str] {
    match game {
        Some(GameId::HaloCe) => &["Super Low", "Low", "Medium", "High", "Super High"],
        Some(GameId::Halo2) => &["L1 Super Low", "L2 Low", "L3 Medium", "L4 High", "L5 Super High", "L6 Hollywood"],
        Some(
            GameId::Halo2Amp
            | GameId::Halo3
            | GameId::Halo3Odst
            | GameId::HaloReach
            | GameId::Halo4
            | GameId::CampaignEvolved
            | GameId::Halo5,
        )
        | None => &[],
    }
}

/// Whether a `.model` has a field for a simpler render model, so that one
/// without it says so.
pub(super) fn has_lod_models(game: Option<GameId>) -> bool {
    match game {
        Some(GameId::Halo3 | GameId::Halo3Odst) => true,
        Some(
            GameId::HaloCe
            | GameId::Halo2
            | GameId::Halo2Amp
            | GameId::HaloReach
            | GameId::Halo4
            | GameId::CampaignEvolved
            | GameId::Halo5,
        )
        | None => false,
    }
}

/// Halo CE has no physics models; every other game's model may name one.
pub(super) fn has_physics_models(game: Option<GameId>) -> bool {
    match game {
        Some(GameId::HaloCe) => false,
        Some(
            GameId::Halo2
            | GameId::Halo2Amp
            | GameId::Halo3
            | GameId::Halo3Odst
            | GameId::HaloReach
            | GameId::Halo4
            | GameId::CampaignEvolved
            | GameId::Halo5,
        )
        | None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only Halo 2 has default lights and only ODST a vision mode; a game
    /// with no shaders of its own drawn offers none of the switches.
    #[test]
    fn a_switch_is_offered_by_the_games_that_read_it() {
        let games = |has: fn(&StudioRules) -> bool| {
            GameId::ALL.iter().copied().filter(|&game| has(StudioRules::of(Some(game)))).collect::<Vec<_>>()
        };
        assert_eq!(games(|rules| rules.default_lights), [GameId::Halo2]);
        assert_eq!(games(|rules| rules.visr), [GameId::Halo3Odst]);
        for plain in [None, Some(GameId::CampaignEvolved), Some(GameId::Halo5)] {
            let rules = StudioRules::of(plain);
            assert!(!(rules.prt || rules.self_shadow || rules.bloom || rules.camo), "{plain:?}");
        }
    }
}
