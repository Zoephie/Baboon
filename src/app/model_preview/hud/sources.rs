//! The HUDs an object page can preview: a Reach weapon's own and its alt
//! state's, a vehicle's or biped's HUD interfaces and each seat's, and a
//! player biped's, which the globals' player representations pair with it.

use blam_tags::TagFile;

use blam_sim::tag_files::tag_fields::{bounds, elements, holder_of, ref_path};
use crate::app::model_preview::load::TagReader;

/// The game globals, whose player representations give each player biped
/// its HUD.
const GAME_GLOBALS_PATH: &str = r"globals\globals";

/// The skins' names, in the order the HUD globals list them.
pub(crate) const SKIN_NAMES: [&str; 6] =
    ["Default", "Dervish", "Monitor", "Multiplayer FFA", "Multiplayer Red Team", "Multiplayer Blue Team"];

/// One HUD an object page offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HudChoice {
    /// What the HUD picker calls it ("Driver Seat").
    pub(crate) label: String,
    /// The `chud_definition`'s tag path.
    pub(crate) path: String,
    /// The skin it draws in: a player biped's own, else the default.
    pub(crate) skin: usize,
}

/// Whether a page of `group_tag` can reference HUDs.
pub(crate) fn may_reference_huds(group_tag: u32) -> bool {
    [*b"weap", *b"vehi", *b"bipd"].map(u32::from_be_bytes).contains(&group_tag)
}

/// The HUDs `tag` (at `tag_path`, a tag path with or without its
/// extension) references, in the order its fields hold them.
#[cfg(test)]
pub(crate) fn object_huds(reader: &TagReader, tag: &TagFile, tag_path: &str) -> Vec<HudChoice> {
    let mut choices = player_huds(reader, tag_path);
    for own in own_huds(tag) {
        if !choices.iter().any(|choice| choice.path == own.path) {
            choices.push(own);
        }
    }
    choices
}

/// The HUDs the game globals give the object at `tag_path`, a player
/// biped: read from the globals, so once a page rather than every edit.
pub(crate) fn player_huds(reader: &TagReader, tag_path: &str) -> Vec<HudChoice> {
    let mut choices = Vec::new();
    let mut add = |label: String, path: Option<String>, skin: usize| {
        if let Some(path) = path
            && !choices.iter().any(|choice: &HudChoice| choice.path == path)
        {
            choices.push(HudChoice { label, path, skin });
        }
    };
    // A player biped's HUD, and the skin of its representation: the
    // globals list Spartan, Elite and Monitor as the skins are listed.
    if let Ok(globals) = reader.load(GAME_GLOBALS_PATH, "globals", *b"matg") {
        let own = tag_path_key(tag_path);
        // The block is named with its `@` mark.
        for (index, representation) in elements(globals.root(), "@player representation").into_iter().enumerate() {
            if ref_path(representation, "third person unit").is_some_and(|unit| tag_path_key(&unit) == own) {
                let skin = if index < 3 { index } else { 0 };
                add("Player HUD".to_owned(), ref_path(representation, "chud reference"), skin);
            }
        }
    }
    choices
}

/// The HUDs `tag` names in its own fields.
pub(crate) fn own_huds(tag: &TagFile) -> Vec<HudChoice> {
    let mut choices = Vec::new();
    let mut add = |label: String, path: Option<String>, skin: usize| {
        if let Some(path) = path
            && !choices.iter().any(|choice: &HudChoice| choice.path == path)
        {
            choices.push(HudChoice { label, path, skin });
        }
    };
    let root = tag.root();
    // Halo 2's.
    if let Some(weapon) = holder_of(root, "new hud interface") {
        add("HUD".to_owned(), ref_path(weapon, "new hud interface"), 0);
    }
    if let Some(unit) = holder_of(root, "NEW HUD INTERFACES") {
        for interface in elements(unit, "NEW HUD INTERFACES") {
            add("HUD".to_owned(), ref_path(interface, "new unit hud interface"), 0);
        }
    }
    if let Some(weapon) = holder_of(root, "chud interface") {
        add("HUD".to_owned(), ref_path(weapon, "chud interface"), 0);
        add("Alt State HUD".to_owned(), ref_path(weapon, "alt state chud interface"), 0);
    }
    if let Some(unit) = holder_of(root, "NEW HUD INTERFACES") {
        for interface in elements(unit, "NEW HUD INTERFACES") {
            add("HUD".to_owned(), ref_path(interface, "chud interface"), 0);
        }
    }
    // Halo CE's: a weapon's `hud interface`, a unit's.
    if let Some(weapon) = holder_of(root, "hud interface") {
        add("HUD".to_owned(), ref_path(weapon, "hud interface"), 0);
    }
    if let Some(unit) = holder_of(root, "NEW HUD INTERFACES") {
        for interface in elements(unit, "NEW HUD INTERFACES") {
            add("HUD".to_owned(), ref_path(interface, "unit hud interface"), 0);
        }
    }
    if let Some(unit) = holder_of(root, "seats") {
        for seat in elements(unit, "seats") {
            let marker = seat.read_string_id("marker name").unwrap_or_default();
            let label = seat_label(&marker);
            for interface in elements(seat, "unit hud interface") {
                add(label.clone(), ref_path(interface, "chud interface"), 0);
            }
        }
    }
    choices
}

/// The HUD of the first grenade CE's game globals list.
pub(crate) fn ce_grenade_hud(reader: &TagReader) -> Option<String> {
    let globals = reader.load(GAME_GLOBALS_PATH, "globals", *b"matg").ok()?;
    elements(globals.root(), "grenades").into_iter().find_map(|grenade| ref_path(grenade, "hud interface"))
}

/// The grenades the game globals list, by name ("frag grenade"), in their
/// order: the order a HUD's grenade collection is drawn in.
pub(crate) fn grenade_names(reader: &TagReader) -> Vec<String> {
    let Ok(globals) = reader.load(GAME_GLOBALS_PATH, "globals", *b"matg") else {
        return Vec::new();
    };
    elements(globals.root(), "grenades")
        .into_iter()
        .enumerate()
        .map(|(index, grenade)| {
            ref_path(grenade, "equipment")
                .and_then(|path| path.rsplit('\\').next().map(|name| name.replace('_', " ")))
                .unwrap_or_else(|| format!("grenade {}", index + 1))
        })
        .collect()
}

/// A weapon's own HUD, its `chud interface`.
pub(crate) fn weapon_hud(weapon: &TagFile) -> Option<String> {
    // Halo 2's `new hud interface`.
    let field = ["chud interface", "new hud interface", "hud interface"]
        .into_iter()
        .find(|field| holder_of(weapon.root(), field).is_some())?;
    ref_path(holder_of(weapon.root(), field)?, field)
}

/// The game values a weapon's HUD reads at rest that aren't nothing: its
/// bloom (`weapon barrel error scale`), the first barrel's least error over
/// its most, as a gun at rest still has its least error. Measured in game,
/// the magnum's and assault rifle's crosshair dashes rest there.
pub(crate) fn resting_values(weapon: &TagFile, ce: bool) -> Vec<(String, f32)> {
    // Halo CE's ammo counts (`ce`): a full magazine and the rounds a weapon
    // starts with. Every game's weapons have these fields, but only CE's
    // HUD reads them, and the others rest at their bloom.
    if ce
        && let Some(magazine) = holder_of(weapon.root(), "magazines").and_then(|holder| elements(holder, "magazines").first().copied())
        && let (Some(loaded), Some(total)) =
            (magazine.read_int_any("rounds loaded maximum"), magazine.read_int_any("rounds total initial"))
    {
        let (loaded, total) = (loaded as f32, total as f32);
        let mut values = vec![("weapon loaded ammo".to_owned(), loaded), ("weapon total ammo".to_owned(), total)];
        if loaded > 0.0 {
            values.push(("weapon magazines".to_owned(), (total / loaded).floor()));
        }
        return values;
    }
    let Some(barrel) = elements(weapon.root(), "barrels").first().copied() else {
        return Vec::new();
    };
    match bounds(barrel, "error angle") {
        [least, most] if least > 0.0 && most > least => vec![("weapon barrel error scale".to_owned(), least / most)],
        _ => Vec::new(),
    }
}

/// The weapon whose own HUD is `hud_path`, in a loose kit: each weapon's
/// file is searched for the path before the one naming it is read.
pub(crate) fn weapon_of_hud(reader: &TagReader, hud_path: &str) -> Option<String> {
    let root = reader.source().loose_root()?;
    let key = tag_path_key(hud_path);
    let needle = key.as_bytes();
    crate::app::model_preview::load::loose_weapon_paths(root).into_iter().find_map(|path| {
        let mut file = root.join(crate::core::tag_path::to_relative(&path));
        file.set_extension("weapon");
        let bytes = std::fs::read(&file).ok()?;
        bytes.windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle)).then_some(())?;
        let weapon = reader.load(&path, "weapon", *b"weap").ok()?;
        weapon_hud(&weapon).is_some_and(|hud| tag_path_key(&hud) == key).then_some(path)
    })
}

/// A seat's HUD as the picker names it: "Driver Seat" for `driver`.
fn seat_label(marker: &str) -> String {
    let words: Vec<String> = marker
        .split(['_', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
        })
        .collect();
    if words.is_empty() { "Seat".to_owned() } else { format!("{} Seat", words.join(" ")) }
}

/// A tag path compared without its case, extension or kind of slash.
pub(crate) fn tag_path_key(path: &str) -> String {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    let file_start = path.rfind('\\').map_or(0, |slash| slash + 1);
    match path[file_start..].rfind('.') {
        Some(dot) => path[..file_start + dot].to_owned(),
        None => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_is_named_by_its_marker() {
        assert_eq!(seat_label("driver"), "Driver Seat");
        assert_eq!(seat_label("warthog_b_d"), "Warthog B D Seat");
        assert_eq!(seat_label(""), "Seat");
    }

    #[test]
    fn tag_paths_match_whatever_their_spelling() {
        assert_eq!(tag_path_key("objects/Characters/spartans/spartans.biped"), r"objects\characters\spartans\spartans");
        assert_eq!(tag_path_key(r"objects\characters\spartans\spartans"), r"objects\characters\spartans\spartans");
        // A dot in a folder name is not an extension.
        assert_eq!(tag_path_key(r"a.b\c"), r"a.b\c");
    }
}
