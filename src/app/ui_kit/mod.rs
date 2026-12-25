//! The UI kit: the theme and its colours, button and tag-group icons, and game
//! artwork. It knows nothing about features, and about tags only what picking
//! a group's icon takes: `tag_icons` maps group tags and names to icons,
//! following the bundled group hierarchy from `help`.

use super::*;
mod focus;
mod frame_pass;
pub(in crate::app) use frame_pass::frame_pass;
pub(in crate::app) mod pace;
pub(in crate::app) use pace::{Pace, pace};
pub(in crate::app) mod autoscroll;
pub(in crate::app) use focus::{install_focus_outlines, surrender_keyboard_focus, workspace_has_focus};
pub(in crate::app) mod scroll;
pub(in crate::app) mod dock;
pub(in crate::app) mod pane_grid;
pub(in crate::app) mod pane_layouts;

pub(in crate::app) mod style;
#[cfg(test)]
mod palette_gate;
pub(in crate::app) use style::*;
mod input;
pub(in crate::app) use input::*;
mod text_focus;
pub(in crate::app) use text_focus::install_text_focus;
mod table_header;
pub(in crate::app) use table_header::*;
mod dropdown;
pub(in crate::app) mod wheel;
pub(in crate::app) mod window_header;
pub(in crate::app) use window_header::WindowHeader;
pub(in crate::app) mod text_fit;
mod texture;
pub(in crate::app) use texture::load_png_texture;
pub(in crate::app) mod review_rows;
pub(in crate::app) use dropdown::{ValueComboBox, ValueComboUi, value_dropdown_contents};
pub(in crate::app) mod button_icons;
pub(in crate::app) use button_icons::*;
mod close;
pub(in crate::app) use close::paint_close_control;
mod keyword_pill;
pub(in crate::app) use keyword_pill::{keyword_pill_width, paint_keyword_pill};
pub(in crate::app) mod tag_icons;
pub(in crate::app) use tag_icons::*;
pub(in crate::app) mod game_assets;
pub(in crate::app) use game_assets::*;

mod slider;
pub(in crate::app) use slider::{plain_railed_slider, railed_slider};
pub(in crate::app) mod checkbox;
pub(in crate::app) use checkbox::*;

pub(in crate::app) mod radio;
pub(in crate::app) use radio::*;

mod selection_art;
pub(in crate::app) use selection_art::{
    SelectionState, native_selection_response, paint_selection_control,
};
/// The theme registry and the installed theme. (Not `theme`: egui has one.)
pub(in crate::app) mod themes;

mod icon_cache;
mod recoloured_icons;
pub(in crate::app) use recoloured_icons::{forget_icon_images, forget_recoloured_icons};
pub(in crate::app) mod search_field;
pub(in crate::app) mod picker;
pub(in crate::app) mod clipboard;
pub(in crate::app) use clipboard::paint_clipboard_mark;
pub(in crate::app) mod file_cache;
