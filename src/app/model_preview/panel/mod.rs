//! The page of an object that is opened alone: its layout, the header's
//! menus, the view of it with its footer, the cards beside it, and the
//! animation player under it.

mod animation;
pub(in crate::app::model_preview) mod cards;
mod decorators;
mod functions;
pub(in crate::app::model_preview) mod games;
mod layout;
pub(in crate::app) mod notes;
mod rows;
mod section;
mod snapshot;
mod standalone;
#[cfg(test)]
mod tests;
mod variants;
pub(in crate::app) mod vehicle;
pub(in crate::app::model_preview) mod view_menu;
mod viewport_size;
mod weapons;

pub(in crate::app) use functions::PermutationMemo;
pub(in crate::app) use layout::*;
pub(in crate::app::model_preview) use rows::{CardRows, name_cell, name_column_width, play_row, value_slider};
pub(in crate::app) use section::*;
#[cfg(test)]
pub(in crate::app) use snapshot::snapshot_chevron_id;
pub(in crate::app::model_preview) use snapshot::{LevelSnapshot, draw_level_snapshot_menu};
pub(in crate::app) use standalone::*;
pub(in crate::app) use viewport_size::ObjectPageState;
