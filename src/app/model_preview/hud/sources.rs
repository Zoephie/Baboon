//! The one HUD source the preview reads from the loose kit's files rather
//! than through the engine: the weapon a HUD's own page belongs to.
//!
//! Everything else an object page offers (player, own, seat and grenade
//! HUDs, the resting values, the tag-path key) lives in the engine
//! (`blam_sim::interface::chud::chud_sources`); this module forwards to its
//! `weapon_hud` and `tag_path_key`.
//!
//! TODO(engine-move): [`weapon_of_hud`] searches the loose kit's weapon
//! files for the one that references a HUD, which only the host can do (it
//! walks the kit on disk), so it has no engine counterpart and stays here.

use blam_sim::interface::chud::chud_sources::{tag_path_key, weapon_hud};
use crate::app::model_preview::load::TagReader;

/// The weapon whose own HUD is `hud_path`, in a loose kit: each weapon's
/// file is searched for the path before the one naming it is read.
pub(crate) fn weapon_of_hud(reader: &TagReader, hud_path: &str) -> Option<String> {
    let root = reader.source().loose_root()?;
    let game = reader.game()?;
    let key = tag_path_key(hud_path);
    let needle = key.as_bytes();
    crate::app::model_preview::load::loose_weapon_paths(root).into_iter().find_map(|path| {
        let mut file = root.join(crate::core::tag_path::to_relative(&path));
        file.set_extension("weapon");
        let bytes = std::fs::read(&file).ok()?;
        bytes.windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle)).then_some(())?;
        let weapon = reader.load(&path, "weapon", *b"weap").ok()?;
        weapon_hud(&weapon, game).is_some_and(|hud| tag_path_key(&hud) == key).then_some(path)
    })
}
