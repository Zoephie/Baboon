//! The model preview side panel: its layout, the setup cards, the
//! animation player, the view menu and the viewport footer.

mod layout;
pub(in crate::app) use layout::*;
mod animation;
mod decorators;
mod section;
mod setup;
mod snapshot;
#[cfg(test)]
pub(in crate::app) use snapshot::snapshot_chevron_id;
pub(in crate::app) use section::*;
mod functions;
pub(in crate::app::model_preview) use functions::setup_section;
pub(in crate::app) use functions::PermutationMemo;
pub(in crate::app::model_preview) mod games;
mod rows;
pub(in crate::app::model_preview) use rows::{CardRows, name_cell, name_column_width, play_row, value_slider};
mod view_menu;
mod viewport_size;
pub(in crate::app) use viewport_size::MaterialNoteMemo;
#[cfg(test)]
pub(in crate::app::model_preview) use viewport_size::{game_shaders_note, texture_resolve_note};
mod weapons;
pub(in crate::app::model_preview) use weapons::{HandPick, carry_through_reload, draw_held_regions, weapon_dropdown};
mod standalone;
pub(in crate::app) use standalone::*;
#[cfg(test)]
mod tests;
mod variants;
pub(in crate::app) mod vehicle;

fn frame_caches_off() -> bool {
    blam_render::render::render::frame_caches_off("campaign_object_ui")
}
