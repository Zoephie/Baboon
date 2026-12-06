//! Sound, dialogue, looping-sound, and material-effects presentation.
//! It owns tag-editor presentation and deferred edit construction; source loading and application lifecycle coordination belong elsewhere.

use super::*;

mod h2;
pub(in crate::app) use h2::*;
mod mini_player;
mod player;

use player::{PlayerDeck, deck_id, random_other};
pub(in crate::app) use mini_player::{
    draw_sound_mini_player, sound_player_drawing, sound_player_drawn,
};
#[cfg(test)]
pub(super) use player::clip_selection_id;
pub(in crate::app) use player::{forget_closed_players, forget_unplayable_previews};
use player::*;
use std::fmt::Write as _;
mod classes;
pub(in crate::app) use classes::*;
mod model;
pub(in crate::app) use model::*;
mod languages;
pub(in crate::app) use languages::*;
mod controls;
pub(super) use controls::*;
mod extract;
pub(in crate::app) use extract::*;
mod cards;
use cards::*;
mod page;
pub(in crate::app) use page::*;
mod dialogue;
pub(in crate::app) use dialogue::*;
mod looping;
pub(in crate::app) use looping::*;
mod material_effects;
pub(in crate::app) use material_effects::*;
#[cfg(test)]
mod tests;
